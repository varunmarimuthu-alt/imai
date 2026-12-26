// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! Focus peaking and the clipping view, drawn on the GPU: a small shader reads the photo's
//! pixels and lights edges (peaking) or blown and blocked pixels (clipping) over the photo on
//! screen, with the same rules as `imai_vision::overlay`. The pixels go up once per photo and
//! level; switching an overlay on or off costs nothing more. Where the window has no wgpu
//! renderer, the overlays are not drawn and the status bar says so.

use std::collections::HashMap;
use std::num::NonZeroU64;
use std::sync::Arc;

use eframe::egui_wgpu::{self, wgpu};
use egui::Rect;

/// Which overlay.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// Focus peaking.
    Peaking,
    /// Blown highlights and blocked shadows.
    Clipping,
}

/// The shader's parameters (std140: 16-byte rows).
#[repr(C)]
#[derive(Debug, Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Uniforms {
    /// The part of the image drawn: uv of the top-left and bottom-right.
    uv: [f32; 4],
    /// Peaking's colour, or the highlight colour for clipping.
    colour: [f32; 4],
    /// The shadow colour for clipping.
    shadow: [f32; 4],
    /// Image width and height in texels, the mode (0 peaking, 1 clipping), the threshold.
    params: [f32; 4],
    /// Highlight and shadow levels (of 255).
    levels: [f32; 4],
}

const SHADER: &str = r"
struct U {
    uv: vec4<f32>,
    colour: vec4<f32>,
    shadow: vec4<f32>,
    params: vec4<f32>,
    levels: vec4<f32>,
};
@group(0) @binding(0) var img: texture_2d<f32>;
@group(0) @binding(1) var<uniform> u: U;

struct Out {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs(@builtin(vertex_index) i: u32) -> Out {
    var corners = array<vec2<f32>, 6>(
        vec2(0.0, 0.0), vec2(1.0, 0.0), vec2(0.0, 1.0),
        vec2(0.0, 1.0), vec2(1.0, 0.0), vec2(1.0, 1.0),
    );
    let c = corners[i];
    var o: Out;
    o.pos = vec4(c.x * 2.0 - 1.0, 1.0 - c.y * 2.0, 0.0, 1.0);
    o.uv = mix(u.uv.xy, u.uv.zw, c);
    return o;
}

fn px(p: vec2<i32>) -> vec3<f32> {
    let size = vec2<i32>(u.params.xy);
    let q = clamp(p, vec2(0), size - vec2(1));
    return textureLoad(img, q, 0).rgb * 255.0;
}

// As imai_vision::sharpness::grey: 54, 183 and 19 of 256, rounded down after adding 128.
fn luma(p: vec2<i32>) -> f32 {
    return floor((dot(px(p), vec3(54.0, 183.0, 19.0)) + 128.0) / 256.0);
}

// The 3 x 3 box sum, as in imai_vision (9 x the mean).
fn box3(p: vec2<i32>) -> f32 {
    var s = 0.0;
    for (var dy = -1; dy <= 1; dy++) {
        for (var dx = -1; dx <= 1; dx++) {
            s += luma(p + vec2(dx, dy));
        }
    }
    return s;
}

@fragment
fn fs(o: Out) -> @location(0) vec4<f32> {
    let size = vec2<i32>(u.params.xy);
    let p = clamp(vec2<i32>(floor(o.uv * u.params.xy)), vec2(0), size - vec2(1));
    if (u.params.z < 0.5) {
        // Peaking: the squared Sobel gradient of the blurred image, in grey levels.
        if (p.x < 2 || p.y < 2 || p.x >= size.x - 2 || p.y >= size.y - 2) { discard; }
        let gx = (box3(p + vec2(1, -1)) + 2.0 * box3(p + vec2(1, 0)) + box3(p + vec2(1, 1)))
               - (box3(p + vec2(-1, -1)) + 2.0 * box3(p + vec2(-1, 0)) + box3(p + vec2(-1, 1)));
        let gy = (box3(p + vec2(-1, 1)) + 2.0 * box3(p + vec2(0, 1)) + box3(p + vec2(1, 1)))
               - (box3(p + vec2(-1, -1)) + 2.0 * box3(p + vec2(0, -1)) + box3(p + vec2(1, -1)));
        let g2 = (gx / 36.0) * (gx / 36.0) + (gy / 36.0) * (gy / 36.0);
        if (g2 <= u.params.w) { discard; }
        return u.colour;
    }
    let c = px(p);
    if (max(c.r, max(c.g, c.b)) >= u.levels.x) { return u.colour; }
    if (max(c.r, max(c.g, c.b)) > u.levels.y) { discard; }
    // The last way out returns a colour: Direct3D's compiler refuses a function that ends in
    // a discard.
    return u.shadow;
}
";

/// An image and an overlay: the pixels' address, width, height, and the mode. Each overlay
/// has its own uniforms, so peaking and clipping can both be drawn over one photo in a frame.
type ImageKey = (usize, u32, u32, u8);
/// A photo on the GPU for one overlay: texture, uniform buffer, bind group, the frame it was
/// last used, and the image itself, held so its address cannot be reused by another image
/// while the entry lives.
type Uploaded = (
    wgpu::Texture,
    wgpu::Buffer,
    wgpu::BindGroup,
    u64,
    Arc<egui::ColorImage>,
);

/// The GPU side: the pipeline and each photo's texture.
struct Resources {
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    /// By image (its pixels' address and size): texture view, uniform buffer, bind group,
    /// and the frame it was last used.
    images: HashMap<ImageKey, Uploaded>,
}

/// The most photo textures kept: the compare view's four, with both overlays.
const KEEP: usize = 8;

/// Marks a context whose window draws overlays on the GPU.
#[derive(Debug, Clone, Copy)]
struct Available;

/// What an error scope caught. On the desktop the answer is there at once.
fn caught(scope: wgpu::ErrorScopeGuard) -> Option<wgpu::Error> {
    let mut answer = std::pin::pin!(scope.pop());
    let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
    match answer.as_mut().poll(&mut cx) {
        std::task::Poll::Ready(e) => e,
        std::task::Poll::Pending => None,
    }
}

/// Sets up the overlays for a window with a wgpu renderer (call at creation). A graphics driver
/// that refuses them costs only the overlays, not the program.
pub fn install(cc: &eframe::CreationContext<'_>) {
    let Some(rs) = cc.wgpu_render_state.as_ref() else {
        return;
    };
    let device = &rs.device;
    let scopes = [
        device.push_error_scope(wgpu::ErrorFilter::Validation),
        device.push_error_scope(wgpu::ErrorFilter::Internal),
    ];
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("imai overlays"),
        source: wgpu::ShaderSource::Wgsl(SHADER.into()),
    });
    let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("imai overlays"),
        entries: &[
            wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: false },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 1,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: NonZeroU64::new(std::mem::size_of::<Uniforms>() as u64),
                },
                count: None,
            },
        ],
    });
    let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("imai overlays"),
        bind_group_layouts: &[Some(&layout)],
        immediate_size: 0,
    });
    let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("imai overlays"),
        layout: Some(&pipeline_layout),
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: Some("vs"),
            buffers: &[],
            compilation_options: wgpu::PipelineCompilationOptions::default(),
        },
        fragment: Some(wgpu::FragmentState {
            module: &shader,
            entry_point: Some("fs"),
            targets: &[Some(wgpu::ColorTargetState {
                format: rs.target_format,
                blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                write_mask: wgpu::ColorWrites::ALL,
            })],
            compilation_options: wgpu::PipelineCompilationOptions::default(),
        }),
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: None,
        multisample: wgpu::MultisampleState::default(),
        multiview_mask: None,
        cache: None,
    });
    // Last in, first out.
    let errors = scopes.into_iter().rev().filter_map(caught);
    if let Some(e) = errors.fold(None, |first, e| first.or(Some(e))) {
        tracing::error!(op = "overlays", error = %e, "focus peaking and clipping are not available");
        return;
    }
    rs.renderer.write().callback_resources.insert(Resources {
        pipeline,
        layout,
        images: HashMap::new(),
    });
    cc.egui_ctx
        .data_mut(|d| d.insert_temp(egui::Id::unique("imai-gpu-overlays"), Available));
}

/// Whether this window draws overlays on the GPU.
pub fn available(ctx: &egui::Context) -> bool {
    ctx.data(|d| d.get_temp::<Available>(egui::Id::unique("imai-gpu-overlays")))
        .is_some()
}

/// One overlay to draw over a photo.
pub struct Overlay {
    /// The photo's pixels (the level drawn).
    pub image: Arc<egui::ColorImage>,
    /// Which overlay.
    pub mode: Mode,
    /// Peaking's colour (RGB).
    pub colour: [u8; 3],
    /// Peaking's threshold (squared gradient, grey levels).
    pub threshold: f32,
    /// The part of the image drawn, in uv (set by [`paint`]).
    pub uv: Rect,
    /// egui's pass when it was painted (set by [`paint`]).
    pub pass: u64,
}

impl Overlay {
    fn key(&self) -> ImageKey {
        let [w, h] = self.image.resolution();
        (
            self.image.as_raw().as_ptr() as usize,
            u32::try_from(w).unwrap_or(0),
            u32::try_from(h).unwrap_or(0),
            match self.mode {
                Mode::Peaking => 0,
                Mode::Clipping => 1,
            },
        )
    }

    fn uniforms(&self) -> Uniforms {
        let [w, h] = self.image.resolution();
        let c = |rgb: [u8; 3], a: f32| {
            [
                f32::from(rgb[0]) / 255.0 * a,
                f32::from(rgb[1]) / 255.0 * a,
                f32::from(rgb[2]) / 255.0 * a,
                a,
            ]
        };
        let (colour, shadow) = match self.mode {
            Mode::Peaking => (c(self.colour, 0.95), [0.0; 4]),
            Mode::Clipping => (c(CLIP_HIGHLIGHT, 0.85), c(CLIP_SHADOW, 0.85)),
        };
        #[allow(clippy::cast_precision_loss)] // image sizes are far below 2^24
        Uniforms {
            uv: [self.uv.min.x, self.uv.min.y, self.uv.max.x, self.uv.max.y],
            colour,
            shadow,
            params: [
                w as f32,
                h as f32,
                match self.mode {
                    Mode::Peaking => 0.0,
                    Mode::Clipping => 1.0,
                },
                self.threshold,
            ],
            levels: [
                f32::from(imai_vision::overlay::HIGHLIGHT),
                f32::from(imai_vision::overlay::SHADOW),
                0.0,
                0.0,
            ],
        }
    }
}

/// The clipping view's colour for blown highlights.
pub const CLIP_HIGHLIGHT: [u8; 3] = [255, 40, 40];
/// …and for blocked shadows.
pub const CLIP_SHADOW: [u8; 3] = [40, 120, 255];

impl egui_wgpu::CallbackTrait for Overlay {
    fn prepare(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        _screen: &egui_wgpu::ScreenDescriptor,
        _encoder: &mut wgpu::CommandEncoder,
        resources: &mut egui_wgpu::CallbackResources,
    ) -> Vec<wgpu::CommandBuffer> {
        let Some(r) = resources.get_mut::<Resources>() else {
            return Vec::new();
        };
        // Stamped with egui's pass, so entries drawn in this frame are never the ones evicted.
        let frame = self.pass;
        let key = self.key();
        // Larger than the GPU can hold (a full preview on a small GPU): no overlay.
        let max = device.limits().max_texture_dimension_2d;
        if key.1 == 0 || key.2 == 0 || key.1 > max || key.2 > max {
            return Vec::new();
        }
        if r.images
            .get(&key)
            .is_some_and(|e| !Arc::ptr_eq(&e.4, &self.image))
        {
            r.images.remove(&key);
        }
        if !r.images.contains_key(&key) {
            // Room first: drop the least recently used, never one drawn in this frame (a Survey
            // of a long moment may need more than KEEP for a while).
            while r.images.len() >= KEEP {
                let Some(old) = r
                    .images
                    .iter()
                    .filter(|(_, v)| v.3 < frame)
                    .min_by_key(|(_, v)| v.3)
                    .map(|(k, _)| *k)
                else {
                    break;
                };
                r.images.remove(&old);
            }
            let size = wgpu::Extent3d {
                width: key.1,
                height: key.2,
                depth_or_array_layers: 1,
            };
            let texture = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("imai overlay photo"),
                size,
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                // Plain bytes, as the CPU rules read them: no sRGB decoding on load.
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            });
            queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &texture,
                    mip_level: 0,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                self.image.as_raw(),
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(4 * key.1),
                    rows_per_image: Some(key.2),
                },
                size,
            );
            let buffer = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("imai overlay uniforms"),
                size: std::mem::size_of::<Uniforms>() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
            let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("imai overlay"),
                layout: &r.layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(&view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: buffer.as_entire_binding(),
                    },
                ],
            });
            r.images
                .insert(key, (texture, buffer, bind, frame, self.image.clone()));
        }
        if let Some(e) = r.images.get_mut(&key) {
            e.3 = frame;
            queue.write_buffer(&e.1, 0, bytemuck::bytes_of(&self.uniforms()));
        }
        Vec::new()
    }

    fn paint(
        &self,
        _info: egui::PaintCallbackInfo,
        render_pass: &mut wgpu::RenderPass<'static>,
        resources: &egui_wgpu::CallbackResources,
    ) {
        let Some(r) = resources.get::<Resources>() else {
            return;
        };
        let Some(e) = r.images.get(&self.key()) else {
            return;
        };
        render_pass.set_pipeline(&r.pipeline);
        render_pass.set_bind_group(0, &e.2, &[]);
        render_pass.draw(0..6, 0..1);
    }
}

/// Paints `overlay` over `img` (where the photo is drawn), clipped to `clip`.
pub fn paint(painter: &egui::Painter, img: Rect, mut overlay: Overlay) {
    let visible = img.intersect(painter.clip_rect());
    if visible.width() <= 0.0 || visible.height() <= 0.0 {
        return;
    }
    let to_uv = |p: egui::Pos2| {
        egui::Pos2::new(
            (p.x - img.min.x) / img.width(),
            (p.y - img.min.y) / img.height(),
        )
    };
    overlay.uv = Rect::from_min_max(to_uv(visible.min), to_uv(visible.max));
    overlay.pass = painter.ctx().cumulative_pass_nr();
    painter.add(egui_wgpu::Callback::new_paint_callback(visible, overlay));
}
