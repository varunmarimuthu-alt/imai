// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! The viewer: an opened folder's photos, the loupe, the filmstrip, the Info, Histogram and
//! Close-up panels, and the work behind them (metadata, decoding, RAW histograms, watching a
//! card), all on worker threads. The UI thread only reads results and paints.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

use egui::epaint::{CornerRadius, Stroke};
use egui::{Color32, Pos2, Rect, RichText, Sense, TextureHandle, TextureOptions, Ui, Vec2};
use imai_raw::ReadMode;

use crate::decoder::{CARD_REMOVED, RawDecoder};
use crate::library::{self, Kind, Library, PhotoMeta, StandaloneJpegs};
use crate::pipeline::{self, Decode, Key, Level, Pipeline};
use crate::session::{Decision, Session};
use crate::theme::{self, UNIT, tokens};

/// A folder being opened: listing and card detection on a worker.
pub struct Opening {
    rx: Receiver<Result<Opened, String>>,
    /// The folder.
    pub root: PathBuf,
}

/// The result of listing a folder.
pub struct Opened {
    /// The photos, naturally sorted, without metadata yet.
    pub lib: Library,
    /// On removable media.
    pub removable: bool,
    /// The folder's session record (decisions from an earlier run), read on the worker too.
    pub session: Session,
}

impl Opening {
    /// Lists `root` on a worker thread, which also takes its session record from `saved`
    /// (a [`crate::storage::Store::read_later`] answer) and parses it.
    pub fn start(
        root: PathBuf,
        recursive: bool,
        standalone: StandaloneJpegs,
        saved: Receiver<Option<Vec<u8>>>,
    ) -> Self {
        let (tx, rx) = mpsc::channel();
        let r = root.clone();
        std::thread::Builder::new()
            .name("imai-open".into())
            .spawn(move || {
                let removable = imai_raw::media::is_removable(&r);
                let result = library::list(&r, recursive)
                    .map(|entries| {
                        let saved = saved.recv().ok().flatten();
                        Opened {
                            lib: library::build(&r, entries, standalone),
                            removable,
                            session: Session::new(&r, saved.as_deref()),
                        }
                    })
                    .map_err(|e| {
                        tracing::error!(op = "open_folder", error = %e, "folder could not be listed");
                        e.to_string()
                    });
                let _ = tx.send(result);
            })
            .map_err(|e| tracing::error!(op = "open_folder", error = %e, "worker not started"))
            .ok();
        Self { rx, root }
    }

    /// The listing, once done.
    pub fn poll(&self) -> Option<Result<Opened, String>> {
        self.rx.try_recv().ok()
    }
}

/// Fit, or a zoom factor (1 = 100 %: one preview pixel per screen pixel) about a centre.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Zoom {
    /// `None` is fit.
    pub scale: Option<f32>,
    /// Centre of the view in image pixels (full-preview coordinates).
    pub center: Vec2,
}

impl Default for Zoom {
    fn default() -> Self {
        Self {
            scale: None,
            center: Vec2::ZERO,
        }
    }
}

/// Uploaded textures, least recently used dropped first.
#[derive(Default)]
struct Textures {
    map: HashMap<Key, (TextureHandle, u64)>,
    tick: u64,
    counts: [usize; 3],
}

fn level_index(l: Level) -> usize {
    match l {
        Level::Thumb => 0,
        Level::Screen => 1,
        Level::Full => 2,
    }
}

impl Textures {
    fn get(&mut self, key: Key) -> Option<TextureHandle> {
        self.tick += 1;
        let t = self.tick;
        self.map.get_mut(&key).map(|(h, used)| {
            *used = t;
            h.clone()
        })
    }

    fn insert(&mut self, key: Key, h: TextureHandle) {
        self.tick += 1;
        if self.map.insert(key, (h, self.tick)).is_none() {
            self.counts[level_index(key.1)] += 1;
        }
        // Kept on the GPU: plenty of thumbnails, a few screen previews, two full ones. Only
        // the inserted level is checked, and only when over its limit.
        let max = match key.1 {
            Level::Thumb => 800,
            Level::Screen => 8,
            Level::Full => 2,
        };
        while self.counts[level_index(key.1)] > max {
            let oldest = self
                .map
                .iter()
                .filter(|(k, _)| k.1 == key.1 && **k != key)
                .min_by_key(|(_, (_, t))| *t)
                .map(|(k, _)| *k);
            let Some(k) = oldest else { break };
            self.map.remove(&k);
            self.counts[level_index(key.1)] -= 1;
        }
    }

    fn clear(&mut self) {
        self.map.clear();
        self.counts = [0; 3];
    }
}

enum MetaMsg {
    One(usize, PhotoMeta),
    Done,
}

/// RAW histograms kept in memory before the oldest are forgotten.
const RAW_HISTOGRAMS_KEPT: usize = 256;

/// The panels, by settings name.
pub const PANELS: [(&str, &str); 3] = [
    ("info", "Info"),
    ("histogram", "Histogram"),
    ("close-up", "Close-up"),
];

/// An opened folder in the viewer.
// Independent view and progress flags, each shown or tested on its own.
#[allow(clippy::struct_excessive_bools)]
pub struct Viewer {
    /// The photos.
    pub lib: Library,
    /// Index into `lib.photos`.
    pub cur: usize,
    /// On removable media.
    pub removable: bool,
    /// Copied into memory (card) or mapped (fixed disk).
    pub mode: ReadMode,
    /// Decisions.
    pub session: Session,
    /// Loupe zoom.
    pub zoom: Zoom,
    /// Space held: 100 % at the focus point.
    pub peeking: bool,
    /// Show the focus box on the loupe.
    pub show_focus: bool,
    /// Metadata read for every photo, and the library sorted by time.
    pub ready: bool,
    /// Metadata read so far.
    pub meta_done: usize,
    /// The card's folder has gone (pulled out).
    pub card_gone: bool,
    /// Read-ahead depth.
    pub read_ahead: usize,
    paths: Arc<RwLock<Vec<PathBuf>>>,
    pipeline: Pipeline,
    textures: Textures,
    meta_rx: Receiver<MetaMsg>,
    meta_total: usize,
    raw_hist: HashMap<usize, Result<imai_raw::Histogram, String>>,
    raw_rx: Option<Receiver<(usize, Result<imai_raw::Histogram, String>)>>,
    cur_since: Instant,
    watch_rx: Option<Receiver<bool>>,
    strip_offset: f32,
    visible: std::ops::Range<usize>,
    /// Image rect on screen last frame, for zoom-at-cursor.
    image_rect: Option<Rect>,
    /// When Ctrl + wheel last stepped the zoom.
    last_wheel_zoom: Option<Instant>,
    standalone: StandaloneJpegs,
}

impl Viewer {
    /// A viewer for a listed folder. Starts reading metadata and, for a card, watching for its
    /// removal.
    pub fn new(
        ctx: &egui::Context,
        opened: Opened,
        cache_bytes: usize,
        read_ahead: usize,
        standalone: StandaloneJpegs,
    ) -> Self {
        let Opened {
            lib,
            removable,
            session,
        } = opened;
        let mode = if removable {
            ReadMode::Copied
        } else {
            ReadMode::Mapped
        };
        let paths = Arc::new(RwLock::new(lib.paths_by_id()));
        let decoder: Arc<dyn Decode> =
            Arc::new(RawDecoder::new(Arc::clone(&paths), lib.root.clone(), mode));
        let repaint_ctx = ctx.clone();
        let on_ready: Arc<dyn Fn() + Send + Sync> = Arc::new(move || repaint_ctx.request_repaint());
        let threads = std::thread::available_parallelism()
            .map_or(2, std::num::NonZero::get)
            .saturating_sub(1)
            .clamp(2, 6);
        let pipeline = Pipeline::new(&decoder, threads, cache_bytes, &on_ready);

        // Metadata for every photo, shown and hidden, on a few workers.
        let (tx, meta_rx) = mpsc::channel();
        let work: Arc<Vec<(usize, PathBuf)>> = Arc::new(
            lib.photos
                .iter()
                .chain(&lib.hidden)
                .map(|p| (p.id, p.path.clone()))
                .collect(),
        );
        let meta_total = work.len();
        let next = Arc::new(AtomicUsize::new(0));
        let workers = threads.min(4);
        let left = Arc::new(AtomicUsize::new(workers));
        for n in 0..workers {
            let (work, next, tx, left, ctx) = (
                Arc::clone(&work),
                Arc::clone(&next),
                tx.clone(),
                Arc::clone(&left),
                ctx.clone(),
            );
            std::thread::Builder::new()
                .name(format!("imai-meta-{n}"))
                .spawn(move || {
                    loop {
                        let i = next.fetch_add(1, Ordering::Relaxed);
                        let Some((id, path)) = work.get(i) else { break };
                        let meta = library::read_metadata(path, mode);
                        if tx.send(MetaMsg::One(*id, meta)).is_err() {
                            return;
                        }
                        if i % 64 == 0 {
                            ctx.request_repaint();
                        }
                    }
                    if left.fetch_sub(1, Ordering::SeqCst) == 1 {
                        let _ = tx.send(MetaMsg::Done);
                        ctx.request_repaint();
                    }
                })
                .map_err(
                    |e| tracing::error!(op = "read_metadata", error = %e, "worker not started"),
                )
                .ok();
        }

        let watch_rx = removable.then(|| watch(lib.root.clone(), ctx.clone()));
        tracing::info!(
            photos = lib.photos.len(),
            hidden = lib.hidden.len(),
            skipped = lib.skipped.len(),
            removable,
            "folder opened"
        );
        Self {
            lib,
            cur: 0,
            removable,
            mode,
            session,
            zoom: Zoom::default(),
            peeking: false,
            show_focus: true,
            ready: meta_total == 0,
            meta_done: 0,
            card_gone: false,
            read_ahead,
            paths,
            pipeline,
            textures: Textures::default(),
            meta_rx,
            meta_total,
            raw_hist: HashMap::new(),
            raw_rx: None,
            cur_since: Instant::now(),
            watch_rx,
            strip_offset: 0.0,
            visible: 0..0,
            image_rect: None,
            last_wheel_zoom: None,
            standalone,
        }
    }

    /// The current photo.
    pub fn current(&self) -> Option<&library::Photo> {
        self.lib.photos.get(self.cur)
    }

    /// Photos in the filmstrip.
    pub fn len(&self) -> usize {
        self.lib.photos.len()
    }

    /// No photos.
    pub fn is_empty(&self) -> bool {
        self.lib.photos.is_empty()
    }

    /// Metadata progress (done, total).
    pub fn meta_progress(&self) -> (usize, usize) {
        (self.meta_done, self.meta_total)
    }

    /// Decodes queued or running, for the status bar and tests.
    pub fn busy(&self) -> usize {
        self.pipeline.busy()
    }

    /// Whether the current photo's screen preview is on the GPU (shown sharp at fit).
    pub fn current_screen_ready(&mut self) -> bool {
        self.current()
            .map(|p| p.id)
            .is_some_and(|id| self.textures.get((id, Level::Screen)).is_some())
    }

    /// Goes to photo index `i` (clamped).
    pub fn go(&mut self, i: usize) {
        if self.lib.photos.is_empty() {
            return;
        }
        let i = i.min(self.lib.photos.len() - 1);
        if i != self.cur {
            self.cur = i;
            self.cur_since = Instant::now();
            if self.zoom.scale.is_some() {
                // Keep the zoom level, re-centred on the new photo's focus point.
                self.zoom.center = self.focus_center().unwrap_or(Vec2::ZERO);
            }
        }
    }

    /// Next photo.
    pub fn next(&mut self) {
        self.go(self.cur.saturating_add(1));
    }

    /// Previous photo.
    pub fn prev(&mut self) {
        self.go(self.cur.saturating_sub(1));
    }

    /// Sets a decision on the current photo; with `advance`, moves on.
    pub fn decide(&mut self, d: Option<Decision>, advance: bool) {
        if let Some(p) = self.lib.photos.get(self.cur).cloned() {
            self.session.decide(&p, d);
            if advance && d.is_some() {
                self.next();
            }
        }
    }

    /// Undoes the last decision and shows that photo.
    pub fn undo(&mut self) {
        if let Some(rel) = self.session.undo()
            && let Some(i) = self.lib.photos.iter().position(|p| p.rel == rel)
        {
            self.go(i);
        }
    }

    /// Applies the standalone-JPEG setting, keeping the current photo.
    pub fn set_standalone(&mut self, s: StandaloneJpegs) {
        self.standalone = s;
        let id = self.current().map(|p| p.id);
        self.lib.apply_standalone(s);
        self.reselect(id);
    }

    /// Changes the cache size.
    pub fn set_cache_bytes(&self, bytes: usize) {
        self.pipeline.set_cache_bytes(bytes);
    }

    fn reselect(&mut self, id: Option<usize>) {
        if let Some(i) = id.and_then(|id| self.lib.photos.iter().position(|p| p.id == id)) {
            self.cur = i;
        } else {
            self.cur = self.cur.min(self.lib.photos.len().saturating_sub(1));
        }
    }

    /// The full preview's upright size in pixels, if known.
    fn full_size(&self) -> Option<Vec2> {
        let p = self.current()?;
        let i = p.meta.as_ref()?.inspection.as_ref()?;
        let prev = i.preview.as_ref()?;
        let (w, h) = prev.upright_size(i.metadata.orientation);
        #[allow(clippy::cast_precision_loss)] // image sizes are far below 2^24
        Some(Vec2::new(w as f32, h as f32))
    }

    /// The focus point of the current photo in full-preview pixels.
    fn focus_center(&self) -> Option<Vec2> {
        let size = self.full_size()?;
        let f = self.focus()?;
        #[allow(clippy::cast_possible_truncation)] // fractions of an image size
        Some(Vec2::new(f.x as f32 * size.x, f.y as f32 * size.y))
    }

    /// The current photo's focus area (upright fractions), if recorded and shown.
    pub fn focus(&self) -> Option<imai_raw::FocusArea> {
        self.current()?
            .meta
            .as_ref()?
            .inspection
            .as_ref()?
            .metadata
            .focus
            .clone()
    }

    /// Fit ↔ 100 % at the focus point (or the centre).
    pub fn toggle_zoom(&mut self) {
        if self.zoom.scale.is_some() {
            self.zoom.scale = None;
        } else {
            let c = self
                .focus_center()
                .or_else(|| self.full_size().map(|s| s / 2.0))
                .unwrap_or(Vec2::ZERO);
            self.zoom = Zoom {
                scale: Some(1.0),
                center: c,
            };
        }
    }

    /// Steps through fit → 100 % → 200 % (or back), about the focus point when coming from fit.
    pub fn zoom_step(&mut self, up: bool) {
        let next = match (self.zoom.scale, up) {
            (None, true) => Some(1.0),
            (Some(s), true) if s < 1.5 => Some(2.0),
            (Some(_), true) => Some(2.0),
            (Some(s), false) if s > 1.5 => Some(1.0),
            (Some(_) | None, false) => None,
        };
        if self.zoom.scale.is_none() && next.is_some() {
            self.zoom.center = self
                .focus_center()
                .or_else(|| self.full_size().map(|s| s / 2.0))
                .unwrap_or(Vec2::ZERO);
        }
        self.zoom.scale = next;
    }

    /// Back to fit.
    pub fn fit(&mut self) {
        self.zoom.scale = None;
    }

    /// Collects worker results; call once per frame before drawing.
    #[allow(clippy::too_many_lines)] // metadata, card, histogram, decode and upload in turn
    pub fn update(&mut self, ctx: &egui::Context, closeup_open: bool, histogram_open: bool) {
        // Metadata.
        let mut finished = false;
        let mut index: Option<HashMap<usize, (bool, usize)>> = None;
        while let Ok(msg) = self.meta_rx.try_recv() {
            match msg {
                MetaMsg::One(id, meta) => {
                    let idx = index.get_or_insert_with(|| {
                        let mut m = HashMap::new();
                        for (i, p) in self.lib.photos.iter().enumerate() {
                            m.insert(p.id, (true, i));
                        }
                        for (i, p) in self.lib.hidden.iter().enumerate() {
                            m.insert(p.id, (false, i));
                        }
                        m
                    });
                    if let Some(&(shown, i)) = idx.get(&id) {
                        let list = if shown {
                            &mut self.lib.photos
                        } else {
                            &mut self.lib.hidden
                        };
                        if let Some(p) = list.get_mut(i) {
                            p.meta = Some(meta);
                        }
                    }
                    self.meta_done += 1;
                }
                MetaMsg::Done => finished = true,
            }
        }
        if finished && !self.ready {
            let id = self.current().map(|p| p.id);
            self.lib.finish(self.standalone);
            self.reselect(id);
            self.ready = true;
            tracing::info!(
                photos = self.lib.photos.len(),
                skipped = self.lib.skipped.len(),
                "metadata read; sorted by capture time"
            );
        }

        // The card.
        if let Some(rx) = &self.watch_rx {
            while let Ok(present) = rx.try_recv() {
                if present && self.card_gone {
                    tracing::info!("card is back");
                    self.pipeline.retry_failed();
                }
                if !present && !self.card_gone {
                    tracing::warn!(op = "watch_card", "card removed during culling");
                }
                self.card_gone = !present;
            }
        }

        // RAW histogram for the current photo, once it has been shown for a moment.
        if let Some(rx) = &self.raw_rx {
            match rx.try_recv() {
                Ok((id, r)) => {
                    // A few hundred kept is plenty for going back and forth; each is small, but
                    // a long session would otherwise keep one per photo looked at.
                    if self.raw_hist.len() >= RAW_HISTOGRAMS_KEPT {
                        self.raw_hist.clear();
                    }
                    self.raw_hist.insert(id, r);
                    self.raw_rx = None;
                }
                // The worker stopped without an answer: let the next photo start a new one.
                Err(mpsc::TryRecvError::Disconnected) => self.raw_rx = None,
                Err(mpsc::TryRecvError::Empty) => {}
            }
        } else if histogram_open
            && let Some(p) = self.current()
            && !self.raw_hist.contains_key(&p.id)
            && self.cur_since.elapsed() > Duration::from_millis(300)
            && !self.card_gone
        {
            let (id, path, mode) = (p.id, p.path.clone(), self.mode);
            let (tx, rx) = mpsc::channel();
            let ctx2 = ctx.clone();
            if std::thread::Builder::new()
                .name("imai-raw-histogram".into())
                .spawn(move || {
                    let r = imai_raw::RawFile::open_with(&path, mode)
                        .and_then(|f| f.histogram())
                        .map_err(|e| e.to_string());
                    let _ = tx.send((id, r));
                    ctx2.request_repaint();
                })
                .is_ok()
            {
                self.raw_rx = Some(rx);
            }
        } else if histogram_open && self.cur_since.elapsed() <= Duration::from_millis(300) {
            ctx.request_repaint_after(Duration::from_millis(320));
        }

        // What to decode, most urgent first (pipeline keys are photo ids).
        let n = self.lib.photos.len();
        let full = self.zoom.scale.is_some() || self.peeking || closeup_open;
        let wanted: Vec<Key> =
            pipeline::wanted_for(self.cur, n, self.read_ahead, full, self.visible.clone())
                .into_iter()
                .filter_map(|(i, l)| self.lib.photos.get(i).map(|p| (p.id, l)))
                .collect();
        self.pipeline.want(&wanted);

        // Upload what is ready, current photo first; a few others per frame so a frame never
        // stalls on uploads.
        let mut budget_screen = 2;
        let mut budget_thumb = 48;
        let mut pending = false;
        for (k, key) in wanted.iter().enumerate() {
            if self.textures.map.contains_key(key) {
                continue;
            }
            let urgent = k < 3;
            let allowed = urgent
                || match key.1 {
                    Level::Thumb => budget_thumb > 0,
                    Level::Screen | Level::Full => budget_screen > 0,
                };
            if !allowed {
                pending = true;
                continue;
            }
            if let Some(d) = self.pipeline.get(*key) {
                // Built on the worker: no pixel is converted or copied here.
                let img = egui::ImageData::Color(Arc::clone(&d.image));
                let opts = if key.1 == Level::Thumb {
                    TextureOptions::LINEAR
                } else {
                    TextureOptions {
                        magnification: egui::TextureFilter::Nearest,
                        minification: egui::TextureFilter::Linear,
                        ..TextureOptions::LINEAR
                    }
                };
                let h = ctx.load_texture(format!("photo-{}-{:?}", key.0, key.1), img, opts);
                self.textures.insert(*key, h);
                match key.1 {
                    Level::Thumb => budget_thumb -= 1,
                    _ => budget_screen -= 1,
                }
            }
        }
        if pending {
            ctx.request_repaint();
        }
    }

    /// Forgets decoded images (cache size changed a lot, or the theme).
    pub fn drop_textures(&mut self) {
        self.textures.clear();
        self.pipeline.reset();
        *self
            .paths
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = self.lib.paths_by_id();
    }

    /// The loupe: the current photo at fit or zoomed, with the focus box.
    #[allow(clippy::too_many_lines, clippy::many_single_char_names)] // one drawing, top to bottom
    pub fn loupe(&mut self, ui: &mut Ui) {
        let p = theme::current(ui.ctx());
        let rect = ui.available_rect_before_wrap();
        let response = ui.allocate_rect(rect, Sense::click_and_drag());
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, CornerRadius::ZERO, p.bg);
        let Some(photo) = self.current().cloned() else {
            return;
        };
        let id = photo.id;
        let ppp = ui.ctx().pixels_per_point();
        let peek = self.peeking;
        let zoomed = self.zoom.scale.is_some() || peek;
        let tex = if zoomed {
            self.textures
                .get((id, Level::Full))
                .or_else(|| self.textures.get((id, Level::Screen)))
        } else {
            self.textures.get((id, Level::Screen))
        }
        .or_else(|| self.textures.get((id, Level::Thumb)));
        let Some(tex) = tex else {
            let msg = self
                .pipeline
                .error((id, Level::Screen))
                .unwrap_or_else(|| "Loading…".to_owned());
            let msg = if self.card_gone {
                CARD_REMOVED.to_owned()
            } else {
                msg
            };
            painter.text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                msg,
                egui::FontId::proportional(tokens::SIZE_BODY),
                p.text2,
            );
            return;
        };
        let tex_size = tex.resolution_vec2();
        let full = self.full_size().unwrap_or(tex_size);
        let margin = UNIT;
        let view = rect.shrink(margin);

        // Where the image goes.
        let (img_rect, scale_pts) = if !peek && self.zoom.scale.is_none() {
            let s = (view.width() / full.x).min(view.height() / full.y).min(4.0);
            (Rect::from_center_size(view.center(), full * s), s)
        } else {
            {
                let factor = if peek {
                    1.0
                } else {
                    self.zoom.scale.unwrap_or(1.0)
                };
                let s = factor / ppp;
                let center = if peek {
                    self.focus_center().unwrap_or(full / 2.0)
                } else {
                    self.zoom.center
                };
                let size = full * s;
                // Clamp so the image never leaves a gap on a side it could fill.
                let mut c = center;
                for axis in 0..2 {
                    let half_view = view.size()[axis] / 2.0 / s;
                    if size[axis] <= view.size()[axis] {
                        c[axis] = full[axis] / 2.0;
                    } else {
                        c[axis] = c[axis].clamp(half_view, full[axis] - half_view);
                    }
                }
                if !peek {
                    self.zoom.center = c;
                }
                let min = view.center() - c * s;
                (Rect::from_min_size(min, size), s)
            }
        };
        self.image_rect = Some(img_rect);
        painter.image(
            tex.id(),
            img_rect,
            Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
            Color32::WHITE,
        );

        // Focus box.
        if self.show_focus
            && let Some(f) = self.focus()
        {
            #[allow(clippy::cast_possible_truncation)] // fractions
            let (cx, cy, w, h) = (f.x as f32, f.y as f32, f.width as f32, f.height as f32);
            let c = img_rect.min + Vec2::new(cx * img_rect.width(), cy * img_rect.height());
            let size = Vec2::new(
                (w * img_rect.width()).max(2.0 * UNIT),
                (h * img_rect.height()).max(2.0 * UNIT),
            );
            let colour = if f.in_focus == Some(false) {
                tokens::SUGGEST
            } else {
                p.accent
            };
            painter.rect_stroke(
                Rect::from_center_size(c, size),
                CornerRadius::same(2),
                Stroke::new(1.5, colour),
                egui::StrokeKind::Outside,
            );
        }

        // Pan by dragging when zoomed.
        if self.zoom.scale.is_some() && response.dragged() {
            self.zoom.center -= response.drag_delta() / scale_pts;
        }
        // Double-click: fit ↔ 100 % at the cursor.
        if response.double_clicked() {
            if self.zoom.scale.is_some() {
                self.zoom.scale = None;
            } else if let Some(pos) = response.interact_pointer_pos() {
                let at = (pos - img_rect.min) / scale_pts;
                self.zoom = Zoom {
                    scale: Some(1.0),
                    center: at,
                };
            }
        }
        // Ctrl + wheel: zoom at the cursor between fit, 100 % and 200 %. egui turns Ctrl +
        // wheel into a zoom factor, never a scroll, so read the wheel events themselves; one
        // step per notch (a touchpad sends many small events: at most one step per 200 ms).
        let scroll = ui.input(|i| i.smooth_scroll_delta.y);
        let wheel_zoom: f32 = ui.input(|i| {
            i.events
                .iter()
                .filter_map(|e| match e {
                    egui::Event::MouseWheel {
                        delta, modifiers, ..
                    } if modifiers.command => Some(delta.y),
                    _ => None,
                })
                .sum()
        });
        let cooled = self
            .last_wheel_zoom
            .is_none_or(|t| t.elapsed() > Duration::from_millis(200));
        if response.hovered() && wheel_zoom.abs() > 0.0 {
            if cooled && let Some(pos) = response.hover_pos() {
                self.last_wheel_zoom = Some(Instant::now());
                let at = (pos - img_rect.min) / scale_pts;
                let before = self.zoom.scale;
                self.zoom_step(wheel_zoom > 0.0);
                if before.is_none() && self.zoom.scale.is_some() {
                    self.zoom.center = at;
                }
            }
        } else if response.hovered() && self.zoom.scale.is_some() && scroll.abs() > 0.0 {
            let d = ui.input(|i| i.smooth_scroll_delta);
            self.zoom.center -= d / scale_pts;
        }
        let label = match (peek, self.zoom.scale) {
            (true, _) => Some("100 % (Space)".to_owned()),
            (false, Some(s)) => Some(format!("{:.0} %", s * 100.0)),
            (false, None) => None,
        };
        if let Some(l) = label {
            let r = Rect::from_min_size(
                rect.min + Vec2::splat(UNIT),
                Vec2::new(12.0 * UNIT, 3.0 * UNIT),
            );
            painter.rect_filled(
                r,
                CornerRadius::same(tokens::RADIUS),
                p.surface.gamma_multiply(0.9),
            );
            painter.text(
                r.center(),
                egui::Align2::CENTER_CENTER,
                l,
                egui::FontId::proportional(tokens::SIZE_SMALL),
                p.text,
            );
        }
    }

    /// The filmstrip: the current photo centred, decision borders, JPEG and Pre-capture badges.
    /// Only the visible cells are drawn and decoded.
    #[allow(clippy::too_many_lines, clippy::many_single_char_names)] // one drawing, top to bottom
    pub fn filmstrip(&mut self, ui: &mut Ui, reduced_motion: bool) -> Option<usize> {
        let p = theme::current(ui.ctx());
        let rect = ui.available_rect_before_wrap();
        let response = ui.allocate_rect(rect, Sense::click());
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, CornerRadius::ZERO, p.surface);
        let n = self.lib.photos.len();
        if n == 0 {
            self.visible = 0..0;
            return None;
        }
        let cell_h = rect.height() - 2.0 * UNIT;
        let cell_w = (cell_h * 1.5).round();
        let gap = UNIT;
        let step = cell_w + gap;
        #[allow(clippy::cast_precision_loss)] // indices far below 2^24
        let target = self.cur as f32 * step + cell_w / 2.0 - rect.width() / 2.0;
        if reduced_motion || (target - self.strip_offset).abs() > rect.width() * 3.0 {
            self.strip_offset = target;
        } else {
            let d = target - self.strip_offset;
            self.strip_offset += d * 0.35;
            if d.abs() > 0.5 {
                ui.ctx().request_repaint();
            } else {
                self.strip_offset = target;
            }
        }
        #[allow(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            clippy::cast_precision_loss
        )]
        let first = ((self.strip_offset / step).floor().max(0.0)) as usize;
        #[allow(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            clippy::cast_precision_loss
        )]
        let last =
            (((self.strip_offset + rect.width()) / step).ceil().max(0.0) as usize + 1).min(n);
        // Decode a little beyond the edges so scrolling shows thumbnails at once.
        self.visible = first.saturating_sub(4)..(last + 4).min(n);
        let mut clicked = None;
        for i in first..last {
            let Some(photo) = self.lib.photos.get(i).cloned() else {
                break;
            };
            #[allow(clippy::cast_precision_loss)]
            let x = rect.min.x + i as f32 * step - self.strip_offset;
            let cell =
                Rect::from_min_size(Pos2::new(x, rect.min.y + UNIT), Vec2::new(cell_w, cell_h));
            painter.rect_filled(cell, CornerRadius::same(tokens::RADIUS / 2), p.bg);
            if let Some(t) = self.textures.get((photo.id, Level::Thumb)) {
                let s = t.resolution_vec2();
                let k = (cell.width() / s.x).min(cell.height() / s.y);
                let r = Rect::from_center_size(cell.center(), s * k);
                painter.image(
                    t.id(),
                    r,
                    Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                    Color32::WHITE,
                );
            }
            let decision = self.session.decision(&photo);
            let border = match decision {
                Some(Decision::Pick) => Some(tokens::PICK),
                Some(Decision::Reject) => Some(tokens::REJECT),
                None => None,
            };
            if let Some(c) = border {
                painter.rect_stroke(
                    cell,
                    CornerRadius::same(tokens::RADIUS / 2),
                    Stroke::new(3.0, c),
                    egui::StrokeKind::Inside,
                );
            }
            if decision == Some(Decision::Reject) {
                painter.rect_filled(
                    cell.shrink(3.0),
                    CornerRadius::same(tokens::RADIUS / 2),
                    Color32::from_black_alpha(90),
                );
            }
            if i == self.cur {
                painter.rect_stroke(
                    cell.expand(2.0),
                    CornerRadius::same(tokens::RADIUS / 2 + 2),
                    Stroke::new(2.0, p.accent),
                    egui::StrokeKind::Outside,
                );
            }
            // Badges.
            let mut bx = cell.min.x + UNIT / 2.0;
            let pre = photo.meta.as_ref().is_some_and(|m| m.pre_capture);
            for (show, text) in [(photo.kind == Kind::Jpeg, "JPEG"), (pre, "Pre-capture")] {
                if !show {
                    continue;
                }
                let font = egui::FontId::proportional(10.0);
                let galley = painter.layout_no_wrap(text.to_owned(), font, Color32::WHITE);
                let r = Rect::from_min_size(
                    Pos2::new(bx, cell.min.y + UNIT / 2.0),
                    galley.size() + Vec2::new(6.0, 2.0),
                );
                let fill = if text == "JPEG" {
                    Color32::from_black_alpha(170)
                } else {
                    tokens::SUGGEST.gamma_multiply(0.9)
                };
                painter.rect_filled(r, CornerRadius::same(3), fill);
                painter.galley(r.min + Vec2::new(3.0, 1.0), galley, Color32::WHITE);
                bx = r.max.x + 3.0;
            }
            if response.clicked()
                && let Some(pos) = response.interact_pointer_pos()
                && cell.contains(pos)
            {
                clicked = Some(i);
            }
        }
        // Wheel over the filmstrip steps through photos.
        if response.hovered() {
            let s = ui.input(|i| i.smooth_scroll_delta);
            let d = if s.x.abs() > s.y.abs() { -s.x } else { -s.y };
            if d > 10.0 {
                clicked = Some((self.cur + 1).min(n - 1));
            } else if d < -10.0 {
                clicked = Some(self.cur.saturating_sub(1));
            }
        }
        clicked
    }

    /// The Info panel's rows.
    pub fn info_rows(&self) -> Vec<(&'static str, String)> {
        let Some(photo) = self.current() else {
            return Vec::new();
        };
        let mut rows = vec![("File", photo.rel.clone())];
        let Some(i) = photo.meta.as_ref().and_then(|m| m.inspection.as_ref()) else {
            rows.push(("", "Reading…".to_owned()));
            return rows;
        };
        let m = &i.metadata;
        let camera = [m.make.as_deref(), m.model.as_deref()]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" ");
        if !camera.is_empty() {
            rows.push(("Camera", camera));
        }
        if let Some(l) = &m.lens {
            rows.push(("Lens", l.clone()));
        }
        let mut exp = Vec::new();
        if let Some(s) = m.shutter_s {
            exp.push(shutter_text(s));
        }
        if let Some(a) = m.aperture {
            exp.push(format!("f/{}", trim(a, 1)));
        }
        if let Some(iso) = m.iso {
            exp.push(format!("ISO {iso}"));
        }
        if let Some(ev) = m.exposure_compensation_ev
            && ev.abs() > 0.01
        {
            exp.push(format!("{ev:+.1} EV"));
        }
        if !exp.is_empty() {
            rows.push(("Exposure", exp.join(" · ")));
        }
        if let Some(f) = m.focal_length_mm {
            rows.push(("Focal length", format!("{} mm", trim(f, 0))));
        }
        if let Some(t) = &m.captured {
            rows.push(("Date", t.to_string()));
        }
        if let Some(g) = &m.gps {
            rows.push((
                "GPS",
                format!(
                    "{:.5}° {}, {:.5}° {}",
                    g.latitude.abs(),
                    if g.latitude >= 0.0 { "N" } else { "S" },
                    g.longitude.abs(),
                    if g.longitude >= 0.0 { "E" } else { "W" }
                ),
            ));
        }
        let focus = match (&m.af_area_mode, &m.focus) {
            (Some(mode), Some(_)) => format!("{mode} · point shown"),
            (Some(mode), None) => format!("{mode} · no point shown"),
            (None, Some(_)) => "Point shown".to_owned(),
            (None, None) => "Not recorded".to_owned(),
        };
        rows.push(("Focus", focus));
        if let Some(c) = &m.raw_compression {
            rows.push(("Compression", c.clone()));
        }
        if let Some(pv) = &i.preview {
            let (w, h) = pv.upright_size(m.orientation);
            rows.push(("Preview", format!("{w} × {h}")));
        }
        if photo.sidecar.is_some() {
            rows.push(("Sidecar", "JPEG saved with the RAW".to_owned()));
        }
        rows
    }

    /// The Histogram panel.
    #[allow(clippy::many_single_char_names, clippy::too_many_lines)] // one drawing; p, w, h, f, k, v
    pub fn histogram_panel(&self, ui: &mut Ui) {
        let p = theme::current(ui.ctx());
        let Some(photo) = self.current() else { return };
        let (w, h) = (32.0 * UNIT, 12.0 * UNIT);
        let (rect, _) = ui.allocate_exact_size(Vec2::new(w, h), Sense::hover());
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, CornerRadius::same(tokens::RADIUS / 2), p.bg);
        let raw = self.raw_hist.get(&photo.id);
        let (series, label): (Option<[Vec<f32>; 4]>, String) = match raw {
            Some(Ok(hist)) if hist.is_raw() => {
                let lum: Vec<f32> = (0..256)
                    .map(|i| {
                        #[allow(clippy::cast_precision_loss)]
                        let v = 0.2126 * hist.red[i] as f32
                            + 0.7152 * hist.green[i] as f32
                            + 0.0722 * hist.blue[i] as f32;
                        v
                    })
                    .collect();
                #[allow(clippy::cast_precision_loss)]
                let f = |v: &Vec<u64>| v.iter().map(|&x| x as f32).collect::<Vec<f32>>();
                (
                    Some([lum, f(&hist.red), f(&hist.green), f(&hist.blue)]),
                    format!(
                        "RAW histogram · clipped R {:.1} % G {:.1} % B {:.1} %",
                        hist.clipped[0] * 100.0,
                        hist.clipped[1] * 100.0,
                        hist.clipped[2] * 100.0
                    ),
                )
            }
            other => {
                let screen = self.pipeline.get((photo.id, Level::Screen));
                let s = screen.as_ref().and_then(|d| d.histogram.clone()).map(|hh| {
                    #[allow(clippy::cast_precision_loss)]
                    let f = |v: &Vec<u32>| v.iter().map(|&x| x as f32).collect::<Vec<f32>>();
                    [f(&hh[0]), f(&hh[1]), f(&hh[2]), f(&hh[3])]
                });
                let why = match other {
                    _ if photo.kind == Kind::Jpeg => "JPEG histogram".to_owned(),
                    Some(Ok(hist)) => match &hist.source {
                        imai_raw::HistogramSource::EmbeddedJpeg { reason } => {
                            // The decoder's own words go to the log; the panel stays short.
                            let short = reason.split(" (").next().unwrap_or(reason);
                            format!("From the camera JPEG: {short}")
                        }
                        imai_raw::HistogramSource::Raw => String::new(),
                    },
                    Some(Err(e)) => format!("From the camera JPEG: {e}"),
                    None => "From the preview; RAW histogram loading…".to_owned(),
                };
                (s, why)
            }
        };
        if let Some(series) = series {
            let max = series[1..]
                .iter()
                .flat_map(|v| v[2..254].iter().copied())
                .fold(1.0f32, f32::max);
            let colours = [
                p.text2.gamma_multiply(0.5),
                Color32::from_rgb(220, 80, 80),
                Color32::from_rgb(90, 190, 110),
                Color32::from_rgb(90, 140, 230),
            ];
            for (k, v) in series.iter().enumerate() {
                #[allow(clippy::cast_precision_loss)]
                let pts: Vec<Pos2> = v
                    .iter()
                    .enumerate()
                    .map(|(i, &c)| {
                        Pos2::new(
                            rect.min.x + i as f32 / 255.0 * rect.width(),
                            rect.max.y - (c / max).min(1.0) * (rect.height() - 4.0),
                        )
                    })
                    .collect();
                if k == 0 {
                    let mut poly = pts.clone();
                    poly.push(rect.right_bottom());
                    poly.push(rect.left_bottom());
                    for w in pts.windows(2) {
                        painter.add(egui::Shape::convex_polygon(
                            vec![
                                w[0],
                                w[1],
                                Pos2::new(w[1].x, rect.max.y),
                                Pos2::new(w[0].x, rect.max.y),
                            ],
                            colours[0],
                            Stroke::NONE,
                        ));
                    }
                } else {
                    painter.add(egui::Shape::line(pts, Stroke::new(1.2, colours[k])));
                }
            }
        } else {
            painter.text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                "Loading…",
                egui::FontId::proportional(tokens::SIZE_SMALL),
                p.text2,
            );
        }
        ui.label(RichText::new(label).small().color(p.text2));
    }

    /// The Close-up panel: 100 % around the focus point, following the current photo.
    pub fn closeup_panel(&mut self, ui: &mut Ui) {
        let p = theme::current(ui.ctx());
        let side = 30.0 * UNIT;
        let (rect, _) = ui.allocate_exact_size(Vec2::splat(side), Sense::hover());
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, CornerRadius::same(tokens::RADIUS / 2), p.bg);
        let Some(photo) = self.current().cloned() else {
            return;
        };
        let full_tex = self.textures.get((photo.id, Level::Full));
        let tex = full_tex
            .clone()
            .or_else(|| self.textures.get((photo.id, Level::Screen)));
        let Some(tex) = tex else {
            painter.text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                "Loading…",
                egui::FontId::proportional(tokens::SIZE_SMALL),
                p.text2,
            );
            return;
        };
        let full = self.full_size().unwrap_or_else(|| tex.resolution_vec2());
        let center = self.focus_center().unwrap_or(full / 2.0);
        let ppp = ui.ctx().pixels_per_point();
        // 100 %: the crop is as many preview pixels as the panel has screen pixels.
        let crop = Vec2::splat(side * ppp).min(full);
        let min = (center - crop / 2.0).clamp(Vec2::ZERO, full - crop);
        let uv = Rect::from_min_max(
            Pos2::new(min.x / full.x, min.y / full.y),
            Pos2::new((min.x + crop.x) / full.x, (min.y + crop.y) / full.y),
        );
        painter.image(tex.id(), rect, uv, Color32::WHITE);
        let note = if full_tex.is_some() {
            if self.focus().is_some() {
                "100 % at the focus point"
            } else {
                "100 % at the centre (no focus point shown)"
            }
        } else {
            "Loading the full preview…"
        };
        ui.label(RichText::new(note).small().color(p.text2));
    }
}

/// Watches a card's folder once a second on a worker; sends `false` when it goes, `true` when
/// it is back. Stops when the viewer is dropped.
fn watch(root: PathBuf, ctx: egui::Context) -> Receiver<bool> {
    let (tx, rx) = mpsc::channel();
    std::thread::Builder::new()
        .name("imai-watch-card".into())
        .spawn(move || {
            let mut present = true;
            loop {
                std::thread::sleep(Duration::from_secs(1));
                let now = root.exists();
                if now != present {
                    present = now;
                    if tx.send(now).is_err() {
                        return;
                    }
                    ctx.request_repaint();
                } else if tx.send(now).is_err() {
                    // The viewer is gone.
                    return;
                }
            }
        })
        .map_err(|e| tracing::error!(op = "watch_card", error = %e, "card watcher not started"))
        .ok();
    rx
}

/// 0.0005 → "1/2000 s"; 2.0 → "2 s".
pub fn shutter_text(s: f64) -> String {
    if s >= 0.3 {
        format!("{} s", trim(s, 1))
    } else {
        format!("1/{} s", (1.0 / s).round())
    }
}

/// A number without trailing zeros, to `places` decimals.
fn trim(v: f64, places: usize) -> String {
    let s = format!("{v:.places$}");
    if s.contains('.') {
        s.trim_end_matches('0').trim_end_matches('.').to_owned()
    } else {
        s
    }
}

/// True if `path` looks like a folder Imai can open (exists and is a folder). Called on a
/// worker by the picker, never on the UI thread.
pub fn is_folder(path: &Path) -> bool {
    path.is_dir()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exposure_text() {
        assert_eq!(shutter_text(0.0005), "1/2000 s");
        assert_eq!(shutter_text(1.0 / 60.0), "1/60 s");
        assert_eq!(shutter_text(2.0), "2 s");
        assert_eq!(trim(6.3, 1), "6.3");
        assert_eq!(trim(8.0, 1), "8");
        assert_eq!(trim(600.0, 0), "600");
    }
}
