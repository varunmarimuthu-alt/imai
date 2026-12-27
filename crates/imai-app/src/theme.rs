// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! The Imai design system.
//!
//! - Inter (SIL OFL 1.1, bundled; licence in assets/fonts/inter/OFL.txt) at 11, 13 and 15 pt.
//! - Graphite dark and light themes with one muted-blue accent, colours from
//!   assets/brand/tokens.json (turned into [`tokens`] by build.rs).
//! - An 8-pt spacing grid, 8-px corners, hairline borders.
//! - A soft shadow on floating windows and popups only; panels sit flat.
//! - Motion of 120 ms, or none when the OS asks for reduced motion.

use std::sync::Arc;

use egui::epaint::{CornerRadius, Margin, Shadow, Stroke};
use egui::{
    Color32, FontData, FontDefinitions, FontFamily, FontId, RichText, Style, TextStyle, Theme,
    Vec2, Visuals,
};

/// One theme's colours.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Palette {
    /// Window background.
    pub bg: Color32,
    /// Panels and cards.
    pub surface: Color32,
    /// Buttons and floating windows (dark theme).
    pub raised: Color32,
    /// Hairline borders.
    pub border: Color32,
    /// Main text.
    pub text: Color32,
    /// Secondary text.
    pub text2: Color32,
    /// The single accent.
    pub accent: Color32,
}

/// Design tokens generated from assets/brand/tokens.json.
#[allow(missing_docs)]
pub mod tokens {
    use super::Palette;
    use egui::Color32;
    include!(concat!(env!("OUT_DIR"), "/tokens.rs"));
}

/// Spacing unit: every gap and padding is a multiple of this.
pub const UNIT: f32 = tokens::SPACING;

/// Font family name for the semibold weight.
const SEMIBOLD: &str = "Inter SemiBold";

static INTER_REGULAR: &[u8] = include_bytes!("../../../assets/fonts/inter/Inter-Regular.ttf");
static INTER_SEMIBOLD: &[u8] = include_bytes!("../../../assets/fonts/inter/Inter-SemiBold.ttf");

/// The palette for a theme.
pub fn palette(theme: Theme) -> Palette {
    match theme {
        Theme::Dark => tokens::DARK,
        Theme::Light => tokens::LIGHT,
    }
}

/// A colour label's swatch. Muted to sit with the graphite themes; the same in both, as the
/// labels mean the same in every app that reads the XMP.
pub fn label_colour(l: imai_cull::xmp::Label) -> Color32 {
    use imai_cull::xmp::Label;
    match l {
        Label::Red => Color32::from_rgb(0xD0, 0x5A, 0x52),
        Label::Yellow => Color32::from_rgb(0xD9, 0xB0, 0x3F),
        Label::Green => Color32::from_rgb(0x55, 0xA8, 0x6E),
        Label::Blue => Color32::from_rgb(0x56, 0x8B, 0xD6),
        Label::Purple => Color32::from_rgb(0x9A, 0x72, 0xC9),
    }
}

/// The palette currently in use.
pub fn current(ctx: &egui::Context) -> Palette {
    palette(ctx.theme())
}

/// Installs fonts and both themes on `ctx`. With `reduced_motion`, animations are off.
pub fn install(ctx: &egui::Context, reduced_motion: bool) {
    ctx.set_fonts(fonts());
    for theme in [Theme::Dark, Theme::Light] {
        ctx.set_style_of(theme, style(theme, reduced_motion));
    }
}

fn fonts() -> FontDefinitions {
    // egui's own fonts are not bundled (one is under the Ubuntu Font Licence, which is not
    // GPL-compatible), so Inter covers every family. Characters Inter lacks draw as a box.
    let mut fonts = FontDefinitions::empty();
    fonts.font_data.insert(
        "Inter".into(),
        Arc::new(FontData::from_static(INTER_REGULAR)),
    );
    fonts.font_data.insert(
        SEMIBOLD.into(),
        Arc::new(FontData::from_static(INTER_SEMIBOLD)),
    );
    fonts
        .families
        .insert(FontFamily::Proportional, vec!["Inter".to_owned()]);
    fonts
        .families
        .insert(FontFamily::Monospace, vec!["Inter".to_owned()]);
    fonts.families.insert(
        FontFamily::Name(SEMIBOLD.into()),
        vec![SEMIBOLD.to_owned(), "Inter".to_owned()],
    );
    fonts
}

/// The semibold font at `size`.
pub fn semibold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(SEMIBOLD.into()))
}

/// A title: 15 pt semibold.
pub fn title(text: impl Into<String>) -> RichText {
    RichText::new(text).font(semibold(tokens::SIZE_TITLE))
}

/// Mixes `a` towards `b` by `t` (0..=1), in sRGB, for hover and press shades.
fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    let l = |x: u8, y: u8| {
        let v = f32::from(x) + (f32::from(y) - f32::from(x)) * t;
        // Clamped to 0..=255 first, so the cast cannot truncate.
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let v = v.round().clamp(0.0, 255.0) as u8;
        v
    };
    Color32::from_rgb(l(a.r(), b.r()), l(a.g(), b.g()), l(a.b(), b.b()))
}

/// Text colour that reads on top of the accent.
pub fn on_accent(p: &Palette) -> Color32 {
    let lum = 0.2126 * f32::from(p.accent.r())
        + 0.7152 * f32::from(p.accent.g())
        + 0.0722 * f32::from(p.accent.b());
    // The darkest and lightest token colours, so no colour is hard-coded here.
    if lum > 140.0 {
        tokens::DARK.bg
    } else {
        tokens::LIGHT.surface
    }
}

/// Fill for floating windows: lifted in the dark theme, white in the light one.
pub fn floating_fill(theme: Theme) -> Color32 {
    let p = palette(theme);
    match theme {
        Theme::Dark => p.raised,
        Theme::Light => p.surface,
    }
}

/// The full egui style for one theme.
#[allow(clippy::many_single_char_names)] // p, r, v, w, s: palette, radius, visuals, widgets, style
pub fn style(theme: Theme, reduced_motion: bool) -> Style {
    let p = palette(theme);
    let dark = theme == Theme::Dark;
    let r = CornerRadius::same(tokens::RADIUS);
    let hairline = |c| Stroke::new(tokens::HAIRLINE, c);

    let mut v = if dark {
        Visuals::dark()
    } else {
        Visuals::light()
    };
    v.dark_mode = dark;
    v.override_text_color = None;
    v.weak_text_color = Some(p.text2);
    v.hyperlink_color = p.accent;
    v.panel_fill = p.bg;
    v.faint_bg_color = p.surface;
    v.extreme_bg_color = p.bg;
    v.text_edit_bg_color = Some(p.bg);
    v.warn_fg_color = tokens::SUGGEST;
    v.error_fg_color = tokens::REJECT;
    v.window_fill = floating_fill(theme);
    v.window_stroke = hairline(p.border);
    v.window_corner_radius = r;
    v.menu_corner_radius = r;
    v.window_highlight_topmost = false;
    // Soft shadow, floating windows and popups only (panels never draw one).
    let shadow_alpha = if dark { 72 } else { 26 };
    v.window_shadow = Shadow {
        offset: [0, 4],
        blur: 16,
        spread: 0,
        color: Color32::from_black_alpha(shadow_alpha),
    };
    v.popup_shadow = Shadow {
        offset: [0, 2],
        blur: 8,
        spread: 0,
        color: Color32::from_black_alpha(shadow_alpha),
    };
    v.selection.bg_fill = p.accent.gamma_multiply(if dark { 0.45 } else { 0.3 });
    v.selection.stroke = Stroke::new(1.0, p.text);

    let rest = if dark {
        p.raised
    } else {
        mix(p.raised, p.surface, 0.3)
    };
    let w = &mut v.widgets;
    w.noninteractive.bg_fill = p.surface;
    w.noninteractive.weak_bg_fill = p.surface;
    w.noninteractive.bg_stroke = hairline(p.border);
    w.noninteractive.fg_stroke = Stroke::new(1.0, p.text);
    w.noninteractive.corner_radius = r;
    w.inactive.bg_fill = rest;
    w.inactive.weak_bg_fill = rest;
    w.inactive.bg_stroke = hairline(p.border);
    w.inactive.fg_stroke = Stroke::new(1.0, p.text);
    w.inactive.corner_radius = r;
    w.hovered.bg_fill = mix(rest, p.text, 0.07);
    w.hovered.weak_bg_fill = mix(rest, p.text, 0.07);
    w.hovered.bg_stroke = hairline(mix(p.border, p.text2, 0.5));
    w.hovered.fg_stroke = Stroke::new(1.0, p.text);
    w.hovered.corner_radius = r;
    w.hovered.expansion = 0.0;
    w.active.bg_fill = mix(rest, p.text, 0.13);
    w.active.weak_bg_fill = mix(rest, p.text, 0.13);
    w.active.bg_stroke = hairline(p.accent);
    w.active.fg_stroke = Stroke::new(1.0, p.text);
    w.active.corner_radius = r;
    w.active.expansion = 0.0;
    w.open = w.hovered;

    let mut s = Style {
        visuals: v,
        ..Style::default()
    };
    s.text_styles = [
        (TextStyle::Small, FontId::proportional(tokens::SIZE_SMALL)),
        (TextStyle::Body, FontId::proportional(tokens::SIZE_BODY)),
        (TextStyle::Button, FontId::proportional(tokens::SIZE_BODY)),
        (TextStyle::Heading, semibold(tokens::SIZE_TITLE)),
        (TextStyle::Monospace, FontId::monospace(tokens::SIZE_BODY)),
    ]
    .into();

    let sp = &mut s.spacing;
    sp.item_spacing = Vec2::splat(UNIT);
    sp.button_padding = Vec2::new(2.0 * UNIT, UNIT);
    sp.window_margin = Margin::same(grid_i8(2));
    sp.menu_margin = Margin::same(grid_i8(1));
    sp.indent = 2.0 * UNIT;
    sp.icon_spacing = UNIT;
    sp.interact_size = Vec2::new(4.0 * UNIT, 3.0 * UNIT);

    if reduced_motion {
        s.animation_time = 0.0;
        s.scroll_animation = egui::style::ScrollAnimation::none();
    } else {
        #[allow(clippy::cast_precision_loss)] // a few hundred milliseconds
        let secs = tokens::MOTION_FAST_MS as f32 / 1000.0;
        s.animation_time = secs;
    }
    s
}

/// `n` grid units as an `i8` margin.
fn grid_i8(n: u8) -> i8 {
    // tokens::SPACING is a small whole number (8); clamp keeps the cast in range.
    #[allow(clippy::cast_possible_truncation)]
    let v = (f32::from(n) * UNIT).clamp(0.0, 127.0) as i8;
    v
}

/// `text` laid out in `width`: as large as small text gets, and smaller (down to [`TINY`]) while
/// it takes more than `lines` lines. For [`egui::Label::new`], which then does not do it again.
pub fn fitted(
    ui: &egui::Ui,
    text: &str,
    width: f32,
    lines: usize,
    colour: Color32,
) -> std::sync::Arc<egui::Galley> {
    ui.ctx().fonts_mut(|f| {
        let mut size = tokens::SIZE_SMALL;
        loop {
            let g = f.layout(text.to_owned(), FontId::proportional(size), colour, width);
            if size <= TINY || g.rows.len() <= lines {
                return g;
            }
            size -= 0.5;
        }
    })
}

/// The smallest text, where there is no room for more.
const TINY: f32 = 8.0;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_match_brand_file() {
        // Spot-check against assets/brand/tokens.json so a broken build.rs is caught.
        assert_eq!(tokens::DARK.bg, Color32::from_rgb(0x17, 0x18, 0x1A));
        assert_eq!(tokens::LIGHT.accent, Color32::from_rgb(0x3B, 0x6B, 0xC2));
        assert_eq!(tokens::RADIUS, 8);
        assert!((tokens::SIZE_BODY - 13.0).abs() < f32::EPSILON);
    }

    #[test]
    fn spacing_is_on_the_8pt_grid() {
        for theme in [Theme::Dark, Theme::Light] {
            let s = style(theme, false);
            for v in [
                s.spacing.item_spacing.x,
                s.spacing.item_spacing.y,
                s.spacing.button_padding.x,
                s.spacing.button_padding.y,
                s.spacing.indent,
            ] {
                assert!((v % UNIT).abs() < f32::EPSILON, "{v} is off the grid");
            }
            assert_eq!(s.visuals.window_corner_radius, CornerRadius::same(8));
        }
    }

    #[test]
    fn reduced_motion_disables_animation() {
        assert!(style(Theme::Dark, true).animation_time.abs() < f32::EPSILON);
        assert!(style(Theme::Dark, false).animation_time > 0.0);
    }

    #[test]
    fn accent_text_is_readable() {
        assert_eq!(on_accent(&tokens::LIGHT), tokens::LIGHT.surface);
        assert_eq!(on_accent(&tokens::DARK), tokens::DARK.bg);
    }
}
