// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! The Imai window: menu bar (File, Options, Preferences, About), slim toolbar, the viewer
//! (loupe and filmstrip), the Info, Histogram and Close-up panels, Settings, the shortcuts
//! sheet, and saving keepers with its summary.
//!
//! The UI thread only reads state and paints: folders are listed, photos read and decoded,
//! keepers saved and settings written on worker threads (see `viewer`, `pipeline`, `session`,
//! `storage`).

mod ai;
mod coach;
mod learning;
mod names;
mod quit;
mod score;

use std::borrow::Cow;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use egui::epaint::{CornerRadius, Margin, Stroke};
use egui::load::Bytes;
use egui::{
    Align, Align2, Button, Color32, Frame, Image, ImageSource, Key, KeyboardShortcut, Layout,
    Modifiers, RichText, Sense, Ui, Vec2,
};

use crate::library::StandaloneJpegs;
use crate::licences;
use crate::picker::{Picker, Purpose};
use crate::session::{self, Decision, Filter, Label, SaveMode, Summary};
use crate::settings::{PanelState, Settings, ThemeSetting};
use crate::storage::Store;
use crate::theme::{self, UNIT, tokens};
use crate::viewer::{Opening, PANELS, Viewer};

/// The right-hand panel's order, top to bottom: the histogram first, then the camera and lens
/// settings, then the close-up.
const SIDE_ORDER: [&str; 3] = ["histogram", "info", "close-up"];

/// The right-hand panel's narrowest: room for the Info rows.
const SIDE_MIN: f32 = 30.0 * UNIT;
/// The filmstrip's lowest: thumbnails still recognisable.
const FILMSTRIP_MIN: f32 = 9.0 * UNIT;
use imai_cull::book::Edit;

/// Options decided before the window opens.
#[derive(Debug, Clone, Default)]
pub struct AppOptions {
    /// The OS asks for reduced motion.
    pub reduced_motion: bool,
    /// Imai's settings folder (`None`: settings are neither read nor saved, as in most tests).
    pub settings_dir: Option<PathBuf>,
    /// Memory available when Imai started, in bytes, to size the image cache (`0`: unknown).
    pub available_memory: u64,
    /// A folder to open at once (tests, and `imai <folder>`).
    pub open: Option<PathBuf>,
    /// Where the species models come from (tests use pretend ones).
    pub models: crate::naming::ModelsFrom,
    /// Where the user's AI keys are kept (tests use a pretend store).
    pub keys: crate::ai::KeysFrom,
}

/// Whether animations play.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MotionPref {
    /// Follow the operating system's setting.
    System,
    /// Always reduce motion.
    Reduce,
    /// Always animate.
    Full,
}

const OPEN: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::O);
const IMPORT: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::I);
const SAVE: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::S);
const UNDO: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::Z);
const REDO: KeyboardShortcut =
    KeyboardShortcut::new(Modifiers::COMMAND.plus(Modifiers::SHIFT), Key::Z);
const REDO_Y: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::Y);
const QUIT: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::Q);
const PREFERENCES: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::Comma);
const ZOOM_IN: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::Plus);
const ZOOM_IN_EQ: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::Equals);
const ZOOM_OUT: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::Minus);
const ZOOM_FIT: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::Num0);
const ZOOM_100: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::Num1);
const ZOOM_200: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::Num2);
const ZOOM_50: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::Num3);
const FIRST_PASS: KeyboardShortcut =
    KeyboardShortcut::new(Modifiers::COMMAND.plus(Modifiers::SHIFT), Key::A);
const LAST_PASS: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::L);
/// Autopick, when it is turned on in Settings.
const AUTOPICK: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::K);
/// The coach.
const COACH: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::T);
/// Name the picks.
const NAMES: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::N);
const FILTERS: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::F);
const CHANGE_OUTPUT: KeyboardShortcut =
    KeyboardShortcut::new(Modifiers::COMMAND.plus(Modifiers::SHIFT), Key::O);
const SHOW_OUTPUT: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::E);
const CLEAR_FILTERS: KeyboardShortcut =
    KeyboardShortcut::new(Modifiers::COMMAND.plus(Modifiers::SHIFT), Key::F);
const HELP: KeyboardShortcut = KeyboardShortcut::new(Modifiers::NONE, Key::F1);
const FULLSCREEN: KeyboardShortcut = KeyboardShortcut::new(Modifiers::NONE, Key::F11);

/// The text of the empty state's title, also used by tests.
pub const EMPTY_TITLE: &str = "Open a folder or card";

/// The card banner's text (addendum B.7), also used by tests.
pub const CARD_BANNER: &str = "This card is not backed up. Imai copies only your keepers.";

/// A toolbar icon: the brand SVG with `currentColor` made white, so egui can tint it.
fn icon(uri: &'static str, svg: &'static str) -> ImageSource<'static> {
    let white: Arc<[u8]> = svg.replace("currentColor", "#FFFFFF").into_bytes().into();
    ImageSource::Bytes {
        uri: Cow::Borrowed(uri),
        bytes: Bytes::Shared(white),
    }
}

macro_rules! brand_icon {
    ($name:literal) => {
        icon(
            concat!("bytes://icons/", $name, ".svg"),
            include_str!(concat!("../../../assets/brand/icons/", $name, ".svg")),
        )
    };
}

struct Icons {
    folder: ImageSource<'static>,
    import: ImageSource<'static>,
    pick: ImageSource<'static>,
    reject: ImageSource<'static>,
    unmark: ImageSource<'static>,
    undo: ImageSource<'static>,
    zoom: ImageSource<'static>,
    info: ImageSource<'static>,
    histogram: ImageSource<'static>,
    closeup: ImageSource<'static>,
    settings: ImageSource<'static>,
    names: ImageSource<'static>,
}

impl Icons {
    fn load() -> Self {
        Self {
            folder: brand_icon!("folder"),
            import: brand_icon!("import"),
            pick: brand_icon!("pick"),
            reject: brand_icon!("reject"),
            unmark: brand_icon!("unmark"),
            undo: brand_icon!("undo"),
            zoom: brand_icon!("search"),
            info: brand_icon!("info"),
            histogram: brand_icon!("histogram"),
            closeup: brand_icon!("close-up"),
            settings: brand_icon!("settings"),
            names: brand_icon!("identify"),
        }
    }

    fn panel(&self, name: &str) -> ImageSource<'static> {
        match name {
            "histogram" => self.histogram.clone(),
            "close-up" => self.closeup.clone(),
            _ => self.info.clone(),
        }
    }
}

/// Window titles used in more than one place.
const SETTINGS_TITLE: &str = "Settings";
const ABOUT_TITLE: &str = "About Imai";

/// The app state.
// Each flag is an independent view toggle shown in the Options menu.
#[allow(clippy::struct_excessive_bools)]
pub struct ImaiApp {
    icons: Icons,
    motion_pref: MotionPref,
    os_reduced_motion: bool,
    show_cheatsheet: bool,
    show_toolbar: bool,
    show_status_bar: bool,
    show_settings: bool,
    show_about: bool,
    show_licences: bool,
    show_skipped: bool,
    skipped_shown_for: Option<PathBuf>,
    fullscreen: bool,
    status: String,
    /// Saved settings (theme, cache, panels…).
    pub settings: Settings,
    settings_saved: Settings,
    store: Store,
    available_memory: u64,
    /// The open folder, once listed.
    pub viewer: Option<Viewer>,
    opening: Option<Opening>,
    picker: Option<Picker>,
    summary: Option<Summary>,
    /// The last pass's review, when open.
    last_pass: Option<crate::viewer::passes::Review>,
    /// The filters window (Ctrl+F).
    show_filters: bool,
    /// The session scorecard window, when open: the scorecard, the marks generation it was
    /// built from, and the breakdown chosen.
    scorecard: Option<(imai_cull::scorecard::Scorecard, u64, usize)>,
    /// The right-hand panel's place in the last frame.
    side_rect: Option<egui::Rect>,
    /// The output dialog was offered for this folder (it is not offered again on every mark).
    output_offered: bool,
    /// The Import window.
    import: Option<crate::import::ImportWindow>,
    /// Show the full status history.
    show_status_log: bool,
    banner_dismissed: bool,
    last_session_save: Instant,
    last_names_save: Instant,
    /// The Names window, when open.
    names_window: Option<names::NamesWindow>,
    models: crate::naming::ModelsFrom,
    keys: crate::ai::KeysFrom,
    /// The second opinion's part of Settings.
    ai_settings: ai::AiSettings,
    /// What was learned from confirmed names, for every folder.
    learning: crate::learning::Learning,
    learning_settings: learning::LearningSettings,
    /// The Coach page is open.
    coach_open: bool,
    /// The Autopick window is open.
    autopick_open: bool,
    autopick_plan: Option<score::Plan>,
    /// When the scores were last saved while they come in.
    scores_saved: Instant,
    /// What the scores were last asked for, so a folder that is done is not looked at again.
    scored: Option<[u64; 4]>,
    /// The user stopped the coach's measuring.
    coach_stopped: bool,
    history: crate::coach::History,
    /// Quit is asking first (see `quit.rs`).
    asking_to_quit: bool,
    /// The user has answered: let the window close.
    quit_agreed: bool,
}

impl ImaiApp {
    /// Builds the app: installs the theme and the SVG loader, and reads the settings (a small
    /// file, before the first frame).
    pub fn new(ctx: &egui::Context, options: AppOptions) -> Self {
        theme::install(ctx, options.reduced_motion);
        // Ctrl + plus, minus and 0 zoom the photo (handled in `handle_shortcuts`). egui would
        // otherwise scale the whole interface with them whenever no photo is open or a text
        // field has the keyboard.
        ctx.options_mut(|o| o.zoom_with_keyboard = false);
        egui_extras::install_image_loaders(ctx);
        let store = Store::new(options.settings_dir.clone());
        let settings = store
            .load(None, crate::settings::FILE)
            .map(|b| Settings::from_json(&b))
            .unwrap_or_default();
        ctx.set_theme(settings.theme.pref());
        let learning = crate::learning::Learning::new(&store);
        let mut app = Self {
            icons: Icons::load(),
            motion_pref: MotionPref::System,
            os_reduced_motion: options.reduced_motion,
            show_cheatsheet: false,
            show_toolbar: true,
            show_status_bar: true,
            show_settings: false,
            show_about: false,
            show_licences: false,
            show_skipped: false,
            skipped_shown_for: None,
            fullscreen: false,
            status: "No folder open".to_owned(),
            settings_saved: settings.clone(),
            settings,
            store,
            available_memory: options.available_memory,
            viewer: None,
            opening: None,
            picker: None,
            summary: None,
            last_pass: None,
            show_filters: false,
            scorecard: None,
            side_rect: None,
            output_offered: false,
            import: None,
            show_status_log: false,
            banner_dismissed: false,
            last_session_save: Instant::now(),
            last_names_save: Instant::now(),
            names_window: None,
            models: options.models,
            keys: options.keys,
            ai_settings: ai::AiSettings::default(),
            learning,
            learning_settings: learning::LearningSettings::default(),
            coach_open: false,
            autopick_open: false,
            autopick_plan: None,
            scores_saved: Instant::now(),
            scored: None,
            coach_stopped: false,
            history: crate::coach::History::default(),
            asking_to_quit: false,
            quit_agreed: false,
        };
        if let Some(dir) = options.open {
            app.open_path(dir);
        }
        app
    }

    /// Whether motion is currently reduced, from the preference and the OS setting.
    pub fn reduced_motion(&self) -> bool {
        match self.motion_pref {
            MotionPref::System => self.os_reduced_motion,
            MotionPref::Reduce => true,
            MotionPref::Full => false,
        }
    }

    /// Opens `dir` (listing on a worker; the viewer appears when it is done).
    pub fn open_path(&mut self, dir: PathBuf) {
        // A batch save in progress belongs to the open folder: wait for it.
        if self.is_saving() {
            tracing::warn!(op = "open_folder", "refused: keepers are being saved");
            "Wait for the save to finish before opening another folder."
                .clone_into(&mut self.status);
            return;
        }
        tracing::info!(op = "open_folder", "opening a folder");
        self.save_session(true);
        // Dropping the viewer hands its writer to a closing thread, which finishes what was
        // sent without holding up the window.
        if let Some(v) = &mut self.viewer
            && let Some((name, bytes)) = v.analysis_to_save(true)
        {
            self.store.save(Some("analysis"), &name, bytes);
        }
        if let Some(v) = &mut self.viewer {
            // What was measured so far; the photo in hand is not waited for.
            v.coach.finish(Duration::ZERO);
            let root = v.lib.root.clone();
            v.coach.save(&root, &self.store);
        }
        self.viewer = None;
        self.coach_open = false;
        self.autopick_open = false;
        self.scored = None;
        self.names_window = None;
        self.summary = None;
        self.scorecard = None;
        self.output_offered = false;
        self.banner_dismissed = false;
        self.status = format!("Opening {}…", dir.display());
        self.settings.last_input = Some(dir.to_string_lossy().into_owned());
        // Queued after the record write above, so it reads what was just saved; the worker
        // waits for it, never the UI thread.
        let saved = self
            .store
            .read_later(Some("sessions"), &session::record_name(&dir));
        let analysis = self.store.read_later(
            Some("analysis"),
            &crate::analysis::Analysis::cache_name(&dir),
        );
        let names = self
            .store
            .read_later(Some("names"), &crate::naming::Names::record_name(&dir));
        self.opening = Some(Opening::start(
            dir,
            self.settings.recursive,
            self.settings.standalone_jpegs,
            saved,
            analysis,
            names,
        ));
    }

    /// True while a folder is being listed.
    pub fn is_opening(&self) -> bool {
        self.opening.is_some()
    }

    fn poll_work(&mut self, ctx: &egui::Context) {
        if let Some(op) = &self.opening
            && let Some(result) = op.poll()
        {
            let root = op.root.clone();
            self.opening = None;
            match result {
                Ok(opened) => {
                    let mut viewer = Viewer::new(
                        ctx,
                        opened,
                        self.settings.cache_bytes(self.available_memory),
                        usize::from(self.settings.read_ahead),
                        self.settings.standalone_jpegs,
                        (self.settings.save_mode, self.settings.copy_rejects),
                    );
                    viewer.cull.sidecars = self.settings.sidecars();
                    self.status = if viewer.is_empty() && viewer.ready {
                        "No photos in this folder.".to_owned()
                    } else {
                        String::new()
                    };
                    self.viewer = Some(viewer);
                    self.resume_output(ctx);
                }
                Err(e) => {
                    self.status = format!("{} could not be opened: {e}", root.display());
                }
            }
        }
        let (closeup, histogram) = (
            self.panel_visible("close-up"),
            self.panel_visible("histogram"),
        );
        if let Some(v) = &mut self.viewer {
            v.burst_gap = self.settings.burst_gap.clamp(
                *imai_vision::bursts::BURST_GAP_RANGE.start(),
                *imai_vision::bursts::BURST_GAP_RANGE.end(),
            );
            v.analysis.suggest = self.settings.first_pass;
            v.peaking_colour = self.settings.peaking_colour.rgb();
            v.peaking_threshold = self.settings.peaking_sensitivity.threshold();
            let soft_last = self.settings.first_pass && self.settings.first_pass_rejects;
            if v.soft_last != soft_last {
                v.soft_last = soft_last;
                v.reorder();
            }
            v.update(ctx, closeup, histogram);
            if let Some((name, bytes)) = v.analysis_to_save(false) {
                self.store.save(Some("analysis"), &name, bytes);
            }
            if v.ready
                && !v.lib.skipped.is_empty()
                && self.skipped_shown_for.as_ref() != Some(&v.lib.root)
            {
                self.skipped_shown_for = Some(v.lib.root.clone());
                self.show_skipped = true;
            }
        }
        if let Some(v) = &mut self.viewer {
            v.names.poll();
            // The photo list is only needed when an output folder has just opened.
            let all = if v.cull.is_attaching() {
                v.all_photos()
            } else {
                Vec::new()
            };
            v.cull.poll(&all);
            if let Some(s) = v.cull.summary.take() {
                self.summary = Some(s);
            }
            // The first mark without an output folder asks for one, once per folder.
            if v.cull.asks_for_output() && !self.output_offered && self.picker.is_none() {
                self.output_offered = true;
                self.choose(Purpose::Save);
            }
        }
        if let Some(p) = &mut self.picker
            && p.poll()
        {
            ctx.request_repaint();
        }
        if let Some(w) = &mut self.import {
            w.poll();
        }
        if self.is_saving()
            || self
                .import
                .as_ref()
                .is_some_and(crate::import::ImportWindow::running)
        {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
    }

    /// Reopens the folder's output session, if it had one and the folder is there.
    fn resume_output(&mut self, ctx: &egui::Context) {
        let Some(v) = &mut self.viewer else { return };
        let Some(out) = v.cull.pointer.output.clone().map(PathBuf::from) else {
            return;
        };
        // Checked on the opening thread: a drive not plugged in leaves the marks kept, to be
        // sent when it is back or another folder is chosen.
        let root = v.lib.root.clone();
        let repaint = repaint_fn(ctx);
        if v.cull.attach(&root, &out, true, repaint).is_ok() {
            self.output_offered = true;
        }
    }

    fn panel_visible(&self, name: &str) -> bool {
        self.viewer.is_some() && self.settings.panel(name).open
    }

    /// Learns from the names confirmed or taken back since the last frame, if that is on.
    fn hear_names(&mut self) {
        self.learning.poll(&self.store);
        let Some(v) = &mut self.viewer else { return };
        for h in v.names.take_heard() {
            if !self.settings.learn {
                continue;
            }
            if let crate::learning::Heard::Confirmed(r) = &h {
                v.names.liken(r);
            }
            self.learning.hear(h);
        }
    }

    /// Writes the session record if it changed (throttled unless `now`), on the store's thread.
    fn save_session(&mut self, now: bool) {
        self.hear_names();
        self.learning.save(&self.store, now);
        let Some(v) = &mut self.viewer else { return };
        let due = now || self.last_names_save.elapsed() > Duration::from_secs(2);
        if v.names.dirty && due {
            self.store.save(
                Some("names"),
                &crate::naming::Names::record_name(&v.lib.root),
                v.names.json(),
            );
            v.names.dirty = false;
            self.last_names_save = Instant::now();
        }
        if v.cull.dirty && (now || self.last_session_save.elapsed() > Duration::from_millis(500)) {
            self.store.save(
                Some("sessions"),
                &session::record_name(&v.lib.root),
                v.cull.pointer_json(),
            );
            v.cull.dirty = false;
            self.last_session_save = Instant::now();
        }
    }

    /// Writes the settings if they changed and no drag is in progress, on the store's thread.
    fn save_settings(&mut self, ctx: &egui::Context) {
        let dragging = ctx.input(|i| i.pointer.any_down());
        if self.settings != self.settings_saved && !dragging {
            self.store
                .save(None, crate::settings::FILE, self.settings.to_json());
            self.settings_saved = self.settings.clone();
        }
    }

    /// Takes the full-screen state from the window, so the Options tick and F11 stay right
    /// when the window system leaves full screen by itself (a window-manager key, Escape on
    /// some desktops, or the window being restored).
    fn sync_fullscreen(&mut self, ctx: &egui::Context) {
        if let Some(full) = ctx.input(|i| i.viewport().fullscreen) {
            self.fullscreen = full;
        }
    }

    #[allow(clippy::too_many_lines)] // one flat list of shortcuts reads best
    fn handle_shortcuts(&mut self, ctx: &egui::Context) {
        // Hold Space to peek at 100 % at the focus point; let go (or anything taking the
        // keyboard: a menu, a text field, the chooser) ends the peek.
        let space = ctx.input(|i| i.key_down(Key::Space));
        if let Some(v) = &mut self.viewer {
            v.peeking = false;
        }
        // An open menu or a text field takes the keyboard first.
        if egui::Popup::is_any_open(ctx) {
            return;
        }
        let typing = ctx.egui_wants_keyboard_input();
        // Ctrl+Shift+O before Ctrl+O: the shorter shortcut also matches with Shift held.
        let [change_output, show_output] =
            ctx.input_mut(|i| [CHANGE_OUTPUT, SHOW_OUTPUT].map(|s| i.consume_shortcut(&s)));
        if change_output && self.viewer.is_some() {
            self.choose(Purpose::Save);
        }
        if show_output {
            self.show_output();
        }
        let [open, import, save, quit, prefs, help, full] = ctx.input_mut(|i| {
            [OPEN, IMPORT, SAVE, QUIT, PREFERENCES, HELP, FULLSCREEN]
                .map(|s| i.consume_shortcut(&s))
        });
        if open {
            self.choose(Purpose::Open);
        }
        if import {
            self.open_import();
        }
        if save {
            self.start_save_dialog();
        }
        if quit {
            Self::quit(ctx);
        }
        if prefs {
            self.show_settings = true;
        }
        if help {
            self.show_cheatsheet = !self.show_cheatsheet;
        }
        if full {
            self.toggle_fullscreen(ctx);
        }
        if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
            if self.asking_to_quit {
                self.asking_to_quit = false;
            } else if self.picker.is_some() {
                self.picker = None;
            } else if self.show_cheatsheet {
                self.show_cheatsheet = false;
            } else if self.show_licences {
                self.show_licences = false;
            } else if self.show_about {
                self.show_about = false;
            } else if self.show_settings {
                self.show_settings = false;
            } else if self.show_skipped {
                self.show_skipped = false;
            } else if self.summary.is_some() {
                self.close_summary();
            } else if self.scorecard.is_some() {
                self.scorecard = None;
            } else if self.coach_open {
                self.coach_open = false;
            } else if self.autopick_open {
                self.autopick_open = false;
            } else if self.names_window.is_some() {
                self.names_window = None;
            } else if self.last_pass.is_some() {
                self.close_last_pass();
            } else if self.show_filters {
                self.show_filters = false;
            } else if let Some(v) = &mut self.viewer {
                if v.view != crate::viewer::views::View::Single && v.zoom.scale.is_none() {
                    v.view = crate::viewer::views::View::Single;
                } else {
                    v.fit();
                }
            }
        }
        if typing || self.picker.is_some() {
            return;
        }
        if ctx.input_mut(|i| {
            i.consume_key(Modifiers::NONE, Key::Questionmark)
                || i.consume_key(Modifiers::SHIFT, Key::Questionmark)
                || i.consume_key(Modifiers::SHIFT, Key::Slash)
        }) {
            self.show_cheatsheet = !self.show_cheatsheet;
        }
        // Panels: I Info, Shift+H Histogram, / Close-up (Imai 1's keys).
        for (mods, key, name) in [
            (Modifiers::NONE, Key::I, "info"),
            (Modifiers::SHIFT, Key::H, "histogram"),
            (Modifiers::NONE, Key::Slash, "close-up"),
        ] {
            if ctx.input_mut(|i| i.consume_key(mods, key)) {
                self.toggle_panel(name);
            }
        }
        if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::S)) {
            self.settings.show_filmstrip = !self.settings.show_filmstrip;
        }
        // Clear before open: Ctrl+Shift+F also matches Ctrl+F when Shift is ignored.
        let [first, last, clear, filters] = ctx.input_mut(|i| {
            [FIRST_PASS, LAST_PASS, CLEAR_FILTERS, FILTERS].map(|s| i.consume_shortcut(&s))
        });
        if clear {
            if let Some(v) = &mut self.viewer {
                v.set_facets(crate::viewer::passes::Facets::default());
                v.set_filter(Filter::All);
            }
        } else if filters {
            self.show_filters = !self.show_filters;
        }
        if first {
            self.apply_first_pass();
        }
        if ctx.input_mut(|i| i.consume_shortcut(&COACH)) && self.viewer.is_some() {
            if self.coach_open {
                self.coach_open = false;
            } else {
                self.open_coach();
            }
        }
        if ctx.input_mut(|i| i.consume_shortcut(&AUTOPICK)) {
            if self.autopick_open {
                self.autopick_open = false;
            } else {
                self.open_autopick();
            }
        }
        if ctx.input_mut(|i| i.consume_shortcut(&NAMES)) && self.viewer.is_some() {
            if self.names_window.is_some() {
                self.names_window = None;
            } else {
                self.open_names(ctx);
            }
        }
        if last {
            self.open_last_pass();
        }
        // These pages cover the photo: nobody decides about one they cannot see.
        if self.coach_open || self.autopick_open || self.summary.is_some() {
            return;
        }
        self.names_keys(ctx);
        let advance = self.settings.auto_advance;
        let Some(v) = &mut self.viewer else { return };
        let k = |key: Key| ctx.input_mut(|i| i.consume_key(Modifiers::NONE, key));
        // Space: the next photo, as in Imai 1; held, a peek at 100 % when that is chosen in
        // Settings. Backspace: the photo before.
        let space_next = !self.settings.space_peek && k(Key::Space);
        if k(Key::ArrowRight) || k(Key::ArrowDown) || space_next {
            v.next();
        }
        if k(Key::ArrowLeft) || k(Key::ArrowUp) || k(Key::Backspace) {
            v.prev();
        }
        if k(Key::Home) {
            v.go_end(false);
        }
        if k(Key::End) {
            v.go_end(true);
        }
        // Shift+C pins this frame in Compare; Shift+P / Shift+X decide the pinned frame.
        // First: a plain key also matches with Shift held.
        let shift = |key: Key| ctx.input_mut(|i| i.consume_key(Modifiers::SHIFT, key));
        if shift(Key::C) {
            v.toggle_compare(true);
        }
        if shift(Key::P) {
            v.decide_pinned(Decision::Pick);
        }
        if shift(Key::X) {
            v.decide_pinned(Decision::Reject);
        }
        if k(Key::P) {
            v.decide(Some(Decision::Pick), advance);
        }
        if k(Key::X) || k(Key::Delete) {
            v.decide(Some(Decision::Reject), advance);
        }
        if k(Key::U) {
            v.decide(None, false);
        }
        // Moments: J the suggested frame, K keep this and reject the rest, C compare, V
        // survey, B the burst.
        if k(Key::J) {
            v.jump_suggested();
        }
        if k(Key::K) {
            v.keep_current();
        }
        if k(Key::C) {
            v.toggle_compare(false);
        }
        if k(Key::V) {
            v.toggle_survey();
        }
        if k(Key::B) {
            v.toggle_burst_view();
        }
        if k(Key::N) {
            v.next_undecided();
        }
        if k(Key::R) {
            v.toggle_raw_render(ctx);
        }
        // 1–5 stars, 0 clears; 6–9 labels (the same key again clears it).
        for (key, n) in [
            (Key::Num0, 0u8),
            (Key::Num1, 1),
            (Key::Num2, 2),
            (Key::Num3, 3),
            (Key::Num4, 4),
            (Key::Num5, 5),
        ] {
            if k(key) {
                v.mark(Edit::Rate(n), false);
            }
        }
        for (key, n) in [
            (Key::Num6, 6u8),
            (Key::Num7, 7),
            (Key::Num8, 8),
            (Key::Num9, 9),
        ] {
            if k(key) {
                let l = session::label_for_key(n);
                let now = v.current().map(|ph| v.cull.marks(ph).label);
                let edit = Edit::Label(if now == Some(l) { None } else { l });
                v.mark(edit, false);
            }
        }
        if k(Key::Z) {
            v.toggle_zoom();
        }
        // A the focus point, F fit, E peaking, H clipping, L keep zoom across photos.
        if k(Key::A) {
            v.show_focus = !v.show_focus;
        }
        if k(Key::F) {
            v.fit();
        }
        if k(Key::E) {
            v.peaking = !v.peaking;
        }
        if k(Key::H) {
            v.clipping = !v.clipping;
        }
        if k(Key::L) {
            v.zoom_lock = !v.zoom_lock;
            v.note = Some(if v.zoom_lock {
                "Zoom kept when moving between photos".to_owned()
            } else {
                "Each photo opens at fit".to_owned()
            });
        }
        let [z1, z2, z3] =
            ctx.input_mut(|i| [ZOOM_100, ZOOM_200, ZOOM_50].map(|s| i.consume_shortcut(&s)));
        if z1 {
            v.zoom_to(1.0);
        }
        if z2 {
            v.zoom_to(2.0);
        }
        if z3 {
            v.zoom_to(0.5);
        }
        // Redo first: Ctrl+Shift+Z also matches Ctrl+Z when Shift is ignored.
        let [redo, redo_y, undo, zin, zin2, zout, zfit] = ctx.input_mut(|i| {
            [REDO, REDO_Y, UNDO, ZOOM_IN, ZOOM_IN_EQ, ZOOM_OUT, ZOOM_FIT]
                .map(|s| i.consume_shortcut(&s))
        });
        if redo || redo_y {
            v.redo();
        } else if undo {
            v.undo();
        }
        if zin || zin2 {
            v.zoom_step(true);
        }
        if zout {
            v.zoom_step(false);
        }
        if zfit {
            v.fit();
        }
        v.peeking = space && self.settings.space_peek;
    }

    fn toggle_panel(&mut self, name: &str) {
        let mut s = self.settings.panel(name);
        s.open = !s.open;
        self.settings.panels.insert(name.to_owned(), s);
    }

    fn quit(ctx: &egui::Context) {
        tracing::info!("quit requested");
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }

    fn toggle_fullscreen(&mut self, ctx: &egui::Context) {
        self.fullscreen = !self.fullscreen;
        ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(self.fullscreen));
    }

    fn set_theme(&mut self, ctx: &egui::Context, pref: ThemeSetting) {
        self.settings.theme = pref;
        ctx.set_theme(pref.pref());
    }

    fn set_motion(&mut self, ctx: &egui::Context, pref: MotionPref) {
        self.motion_pref = pref;
        theme::install(ctx, self.reduced_motion());
    }

    fn choose(&mut self, purpose: Purpose) {
        let start = match purpose {
            Purpose::Save => self.settings.last_output.clone(),
            Purpose::Open | Purpose::Card => self.settings.last_input.clone(),
            Purpose::Import(t) => self
                .import
                .as_ref()
                .and_then(|w| w.start_for(t))
                .map(|p| p.to_string_lossy().into_owned()),
        }
        .map(PathBuf::from);
        self.picker = Some(Picker::new(purpose, start, self.settings.recursive));
    }

    /// Save keepers (Ctrl+S), as the menu and key do.
    pub fn save_now(&mut self) {
        self.start_save_dialog();
    }

    /// Ctrl+S: choose an output folder if there is none; otherwise make it match the marks now
    /// (batch mode's save, and a catch-up in live mode).
    fn start_save_dialog(&mut self) {
        let Some(v) = &mut self.viewer else {
            "Open a folder first.".clone_into(&mut self.status);
            return;
        };
        if self.summary.is_some() || v.cull.save_progress().is_some() {
            return;
        }
        if v.cull.output().is_none() {
            self.choose(Purpose::Save);
            return;
        }
        let all = v.all_photos();
        let card = v.removable;
        tracing::info!(op = "save_keepers", "saving to the output folder");
        v.cull.save_all(&all, card);
    }

    /// Opens `output` as the folder's output: its session is resumed, and every mark made so
    /// far is copied there (in live mode).
    pub fn start_save(&mut self, ctx: &egui::Context, output: &Path) {
        // The output chooser, if open, has been answered.
        if self
            .picker
            .as_ref()
            .is_some_and(|p| p.purpose == Purpose::Save)
        {
            self.picker = None;
        }
        let repaint = repaint_fn(ctx);
        let Some(v) = &mut self.viewer else { return };
        let root = v.lib.root.clone();
        match v.cull.attach(&root, output, false, repaint) {
            Ok(()) => {
                self.settings.last_output = Some(output.to_string_lossy().into_owned());
                // The status bar names the output folder from now on.
                self.status.clear();
                self.save_session(true);
            }
            Err(e) => {
                self.status = format!("{} cannot be used: {e}", output.display());
            }
        }
    }

    /// True while a batch save runs.
    pub fn is_saving(&self) -> bool {
        self.viewer
            .as_ref()
            .is_some_and(|v| v.cull.save_progress().is_some())
    }

    /// What the folder chooser is open for, if it is open.
    pub fn picker_purpose(&self) -> Option<Purpose> {
        self.picker.as_ref().map(|p| p.purpose)
    }

    /// The last batch save's summary.
    pub fn summary(&self) -> Option<&Summary> {
        self.summary.as_ref()
    }

    /// The menu bar: File, Options, Preferences, About.
    fn menu_bar(&mut self, ui: &mut Ui) {
        let p = theme::current(ui.ctx());
        let frame = Frame::new()
            .fill(p.surface)
            .inner_margin(Margin::symmetric(grid(1), 0));
        egui::Panel::top("menu-bar")
            .frame(frame)
            .exact_size(4.0 * UNIT)
            .show_separator_line(false)
            .show(ui, |ui| {
                // egui's menu bar is only one row tall; centre it in the 32-pt bar.
                ui.add_space(
                    ((ui.available_height() - ui.spacing().interact_size.y) / 2.0).max(0.0),
                );
                egui::MenuBar::new().ui(ui, |ui| {
                    let mark = if ui.visuals().dark_mode {
                        egui::include_image!("../../../assets/brand/logo/mark-dark-ui.svg")
                    } else {
                        egui::include_image!("../../../assets/brand/logo/mark-light-ui.svg")
                    };
                    ui.add(Image::new(mark).fit_to_exact_size(Vec2::splat(2.5 * UNIT)));
                    ui.add_space(UNIT / 2.0);
                    let ctx = ui.ctx().clone();
                    ui.menu_button("File", |ui| self.file_menu(ui, &ctx));
                    ui.menu_button("Options", |ui| self.options_menu(ui, &ctx));
                    ui.menu_button("Preferences", |ui| self.preferences_menu(ui, &ctx));
                    ui.menu_button("About", |ui| self.about_menu(ui));
                });
            });
    }

    #[allow(clippy::too_many_lines)] // one entry after another
    fn file_menu(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        if ui
            .add(menu_item(ctx, "Open folder…", Some(&OPEN)))
            .clicked()
        {
            self.choose(Purpose::Open);
        }
        if ui.add(menu_item(ctx, "Open card…", None)).clicked() {
            self.choose(Purpose::Card);
        }
        if ui
            .add(menu_item(ctx, "Import card…", Some(&IMPORT)))
            .clicked()
        {
            self.open_import();
        }
        ui.separator();
        let has = self.viewer.is_some();
        if ui
            .add_enabled(has, menu_item(ctx, "Output folder…", Some(&CHANGE_OUTPUT)))
            .clicked()
        {
            self.choose(Purpose::Save);
        }
        let has_output = self
            .viewer
            .as_ref()
            .is_some_and(|v| v.cull.output().is_some());
        if ui
            .add_enabled(
                has_output,
                menu_item(ctx, "Show output folder", Some(&SHOW_OUTPUT)),
            )
            .clicked()
        {
            self.show_output();
        }
        if ui
            .add_enabled(has, menu_item(ctx, "Save keepers…", Some(&SAVE)))
            .clicked()
        {
            self.start_save_dialog();
        }
        if ui
            .add_enabled(has, menu_item(ctx, "Coach…", Some(&COACH)))
            .clicked()
        {
            self.open_coach();
        }
        if ui
            .add_enabled(has, Button::new("Session scorecard"))
            .clicked()
        {
            self.open_scorecard();
        }
        ui.separator();
        if ui
            .add_enabled(has, menu_item(ctx, "Filters…", Some(&FILTERS)))
            .clicked()
        {
            self.show_filters = true;
        }
        if ui
            .add_enabled(
                has,
                menu_item(ctx, "Confirm suggested rejects", Some(&FIRST_PASS)),
            )
            .clicked()
        {
            self.apply_first_pass();
        }
        // Only there once it is turned on in Settings: the user decides.
        if self.settings.autopick
            && ui
                .add_enabled(has, menu_item(ctx, "Autopick…", Some(&AUTOPICK)))
                .clicked()
        {
            self.open_autopick();
        }
        if ui
            .add_enabled(has, menu_item(ctx, "Last pass…", Some(&LAST_PASS)))
            .clicked()
        {
            self.open_last_pass();
        }
        if ui
            .add_enabled(has, menu_item(ctx, "Name picks…", Some(&NAMES)))
            .clicked()
        {
            self.open_names(ctx);
        }
        let skipped = self.viewer.as_ref().map_or(0, |v| v.lib.skipped.len());
        if ui
            .add_enabled(
                skipped > 0,
                Button::new(format!("Skipped files ({skipped})")),
            )
            .clicked()
        {
            self.show_skipped = true;
        }
        ui.separator();
        if ui.add(menu_item(ctx, "Quit", Some(&QUIT))).clicked() {
            Self::quit(ctx);
        }
    }

    fn options_menu(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        for (name, title) in PANELS {
            let key = match name {
                "info" => "I",
                "histogram" => "Shift+H",
                _ => "/",
            };
            let mut open = self.settings.panel(name).open;
            if ui
                .checkbox(&mut open, format!("{title} panel  ({key})"))
                .changed()
            {
                self.toggle_panel(name);
            }
        }
        if let Some(v) = &mut self.viewer {
            ui.checkbox(&mut v.show_focus, "Focus point  (A)");
        }
        ui.separator();
        ui.checkbox(&mut self.show_toolbar, "Toolbar");
        ui.checkbox(&mut self.show_status_bar, "Status bar");
        ui.separator();
        let mut full = self.fullscreen;
        if ui.checkbox(&mut full, "Full screen  (F11)").changed() {
            self.toggle_fullscreen(ctx);
        }
    }

    fn preferences_menu(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        ui.label(
            RichText::new("Theme")
                .small()
                .color(theme::current(ctx).text2),
        );
        for (pref, label) in THEMES {
            if ui.radio(self.settings.theme == pref, label).clicked() {
                self.set_theme(ctx, pref);
            }
        }
        ui.separator();
        ui.label(
            RichText::new("Motion")
                .small()
                .color(theme::current(ctx).text2),
        );
        for (pref, label) in MOTIONS {
            if ui.radio(self.motion_pref == pref, label).clicked() {
                self.set_motion(ctx, pref);
            }
        }
        ui.separator();
        if ui
            .add(menu_item(ctx, "Settings…", Some(&PREFERENCES)))
            .clicked()
        {
            self.show_settings = true;
        }
    }

    fn about_menu(&mut self, ui: &mut Ui) {
        if ui.button("About Imai").clicked() {
            self.show_about = true;
        }
        if ui
            .add(Button::new("Keyboard shortcuts").shortcut_text("?"))
            .clicked()
        {
            self.show_cheatsheet = true;
        }
        if ui.button("Licences and credits").clicked() {
            self.show_licences = true;
        }
    }

    /// The slim toolbar: open, import | pick, reject, unmark, undo | zoom | panels, settings.
    #[allow(clippy::too_many_lines)] // one row of buttons, left to right
    fn toolbar(&mut self, ui: &mut Ui) {
        let p = theme::current(ui.ctx());
        let frame = Frame::new()
            .fill(p.surface)
            .inner_margin(Margin::symmetric(grid(2), grid(1) / 2));
        let has = self.viewer.as_ref().is_some_and(|v| !v.is_empty());
        let advance = self.settings.auto_advance;
        egui::Panel::top("toolbar")
            .frame(frame)
            .exact_size(5.0 * UNIT)
            .show(ui, |ui| {
                ui.horizontal_centered(|ui| {
                    let ctx = ui.ctx().clone();
                    let tip =
                        |s: &str, k: &KeyboardShortcut| format!("{s} ({})", shortcut_text(&ctx, k));
                    if Self::icon_button(
                        ui,
                        &self.icons.folder,
                        &tip("Open folder", &OPEN),
                        true,
                        false,
                    )
                    .clicked()
                    {
                        self.choose(Purpose::Open);
                    }
                    if Self::icon_button(
                        ui,
                        &self.icons.import,
                        &tip("Import from a card", &IMPORT),
                        true,
                        self.import.is_some(),
                    )
                    .clicked()
                    {
                        self.open_import();
                    }
                    ui.separator();
                    let decision = self
                        .viewer
                        .as_ref()
                        .and_then(|v| v.current().and_then(|ph| v.cull.decision(ph)));
                    let mut act: Option<Option<Decision>> = None;
                    if Self::icon_button(
                        ui,
                        &self.icons.pick,
                        "Pick (P)",
                        has,
                        decision == Some(Decision::Pick),
                    )
                    .clicked()
                    {
                        act = Some(Some(Decision::Pick));
                    }
                    if Self::icon_button(
                        ui,
                        &self.icons.reject,
                        "Reject (X)",
                        has,
                        decision == Some(Decision::Reject),
                    )
                    .clicked()
                    {
                        act = Some(Some(Decision::Reject));
                    }
                    if Self::icon_button(ui, &self.icons.unmark, "Clear decision (U)", has, false)
                        .clicked()
                    {
                        act = Some(None);
                    }
                    let undo =
                        Self::icon_button(ui, &self.icons.undo, &tip("Undo", &UNDO), has, false)
                            .clicked();
                    ui.separator();
                    let zoomed = self.viewer.as_ref().is_some_and(|v| v.zoom.scale.is_some());
                    let zoom =
                        Self::icon_button(ui, &self.icons.zoom, "Zoom to 100 % (Z)", has, zoomed)
                            .clicked();
                    let naming = self.names_window.is_some();
                    let names = tip("Name the picks", &NAMES);
                    if Self::icon_button(ui, &self.icons.names, &names, has, naming).clicked() {
                        if naming {
                            self.names_window = None;
                        } else {
                            self.open_names(&ctx);
                        }
                    }
                    if let Some(v) = &mut self.viewer {
                        if let Some(d) = act {
                            v.decide(d, advance);
                        }
                        if undo {
                            v.undo();
                        }
                        if zoom {
                            v.toggle_zoom();
                        }
                        ui.separator();
                        Self::marks_row(ui, v, &p);
                        ui.separator();
                        // The panel and settings buttons on the right need about 26 units.
                        let room = ui.available_width() - 26.0 * UNIT;
                        Self::filter_row(ui, v, &p, room);
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if Self::icon_button(
                            ui,
                            &self.icons.settings,
                            &tip("Settings", &PREFERENCES),
                            true,
                            false,
                        )
                        .clicked()
                        {
                            self.show_settings = true;
                        }
                        ui.separator();
                        for (name, title) in PANELS.iter().rev() {
                            let key = match *name {
                                "info" => "I",
                                "histogram" => "Shift+H",
                                _ => "/",
                            };
                            let on = self.settings.panel(name).open;
                            let src = self.icons.panel(name);
                            if Self::icon_button(ui, &src, &format!("{title} ({key})"), true, on)
                                .clicked()
                            {
                                self.toggle_panel(name);
                            }
                        }
                    });
                });
            });
    }

    /// The current photo's stars (click to set, click the same star to clear) and labels.
    fn marks_row(ui: &mut Ui, viewer: &mut Viewer, palette: &theme::Palette) {
        let Some(marks) = viewer.current().map(|ph| viewer.cull.marks(ph)) else {
            return;
        };
        let mut edit = None;
        for n in 1..=5u8 {
            let lit = marks.rating >= n;
            let star = RichText::new(if lit { "★" } else { "☆" })
                .size(tokens::SIZE_TITLE)
                .color(if lit { tokens::SUGGEST } else { palette.text2 });
            let star_resp = ui
                .add(
                    egui::Label::new(star)
                        .sense(egui::Sense::click())
                        .selectable(false),
                )
                .on_hover_text(format!("{} ({n})", session::stars(n)));
            star_resp.widget_info(|| {
                egui::WidgetInfo::labeled(
                    egui::Role::Button,
                    true,
                    format!("{n} {}", if n == 1 { "star" } else { "stars" }),
                )
            });
            if star_resp.clicked() {
                edit = Some(Edit::Rate(if marks.rating == n { 0 } else { n }));
            }
        }
        ui.add_space(UNIT / 2.0);
        for l in [Label::Red, Label::Yellow, Label::Green, Label::Blue] {
            let (rect, resp) =
                ui.allocate_exact_size(Vec2::splat(2.0 * UNIT), egui::Sense::click());
            let colour = theme::label_colour(l);
            let on = marks.label == Some(l);
            let painter = ui.painter();
            if on {
                painter.circle_filled(rect.center(), 7.0, colour);
                painter.circle_stroke(rect.center(), 8.5, Stroke::new(1.5, palette.text));
            } else {
                painter.circle_stroke(rect.center(), 6.0, Stroke::new(2.0, colour));
            }
            let key = session::label_key(l).unwrap_or_default();
            resp.widget_info(|| {
                egui::WidgetInfo::selected(
                    egui::Role::CheckBox,
                    true,
                    on,
                    format!("{} label", l.as_str()),
                )
            });
            if resp
                .on_hover_text(format!("{} label ({key})", l.as_str()))
                .clicked()
            {
                edit = Some(Edit::Label(if on { None } else { Some(l) }));
            }
        }
        if let Some(e) = edit {
            viewer.mark(e, false);
        }
    }

    /// Filter chips with counts, and a menu for stars and labels.
    fn filter_row(ui: &mut Ui, v: &mut Viewer, p: &theme::Palette, room: f32) {
        let c = v.counts();
        let mut set = None;
        // Too narrow for the chips: one menu button naming the filter and its count.
        if room < 60.0 * UNIT {
            let label = RichText::new(format!(
                "{} {}…",
                v.filter.name(),
                session::thousands(c.shown)
            ))
            .small()
            .color(if v.filter == Filter::All {
                p.text
            } else {
                p.accent
            });
            ui.menu_button(label, |ui| {
                for (f, n) in [
                    (Filter::All, Some(c.total)),
                    (Filter::Unmarked, Some(c.unmarked)),
                    (Filter::Picks, Some(c.picks)),
                    (Filter::Rejects, Some(c.rejects)),
                ]
                .into_iter()
                .chain((1..=5u8).map(|n| (Filter::RatingAtLeast(n), None)))
                .chain(Label::ALL.into_iter().map(|l| (Filter::Label(l), None)))
                {
                    let text = match n {
                        Some(n) => format!("{} {}", f.name(), session::thousands(n)),
                        None => f.name(),
                    };
                    if ui.selectable_label(v.filter == f, text).clicked() {
                        set = Some(f);
                        ui.close();
                    }
                }
            });
            if let Some(f) = set {
                v.set_filter(f);
            }
            return;
        }
        for (f, n) in [
            (Filter::All, c.total),
            (Filter::Unmarked, c.unmarked),
            (Filter::Picks, c.picks),
            (Filter::Rejects, c.rejects),
        ] {
            let on = v.filter == f;
            let text = RichText::new(format!("{} {}", f.name(), session::thousands(n)))
                .small()
                .color(if on { p.accent } else { p.text });
            if ui
                .add(
                    Button::new(text)
                        .selected(on)
                        .min_size(Vec2::new(0.0, 3.0 * UNIT)),
                )
                .on_hover_text(format!("Show {}", f.name().to_lowercase()))
                .clicked()
            {
                set = Some(f);
            }
        }
        let more = matches!(v.filter, Filter::RatingAtLeast(_) | Filter::Label(_));
        let title = if more {
            format!("{} {}", v.filter.name(), session::thousands(c.shown))
        } else {
            "Stars or label".to_owned()
        };
        // A menu button: its text is its accessible name.
        let label =
            RichText::new(format!("{title}…"))
                .small()
                .color(if more { p.accent } else { p.text });
        ui.menu_button(label, |ui| {
            for n in 1..=5u8 {
                let f = Filter::RatingAtLeast(n);
                if ui.selectable_label(v.filter == f, f.name()).clicked() {
                    set = Some(f);
                    ui.close();
                }
            }
            ui.separator();
            for l in Label::ALL {
                let f = Filter::Label(l);
                if ui.selectable_label(v.filter == f, f.name()).clicked() {
                    set = Some(f);
                    ui.close();
                }
            }
        });
        if let Some(f) = set {
            v.set_filter(f);
        }
    }

    /// A 32 × 32 icon button. Disabled buttons explain that a folder is needed; `on` shows a
    /// toggled or active state.
    fn icon_button(
        ui: &mut Ui,
        src: &ImageSource<'static>,
        tip: &str,
        enabled: bool,
        on: bool,
    ) -> egui::Response {
        let p = theme::current(ui.ctx());
        let tint = if !enabled {
            p.text2.gamma_multiply(0.6)
        } else if on {
            p.accent
        } else {
            p.text
        };
        let img = Image::new(src.clone())
            .fit_to_exact_size(Vec2::splat(2.5 * UNIT))
            .tint(tint);
        let button = Button::image(img)
            .frame(enabled)
            .min_size(Vec2::splat(4.0 * UNIT));
        let button = if enabled && !on {
            button.fill(Color32::TRANSPARENT).stroke(Stroke::NONE)
        } else if on {
            button
                .fill(p.accent.gamma_multiply(0.15))
                .stroke(Stroke::NONE)
        } else {
            button
        };
        ui.add_enabled(enabled, button)
            .on_hover_text(tip)
            .on_disabled_hover_text(format!("{tip}: open a folder first"))
    }

    fn status_text(&self) -> String {
        let mut parts = Vec::new();
        if let Some(v) = &self.viewer {
            if !v.is_empty() {
                parts.push(format!("Photo {} of {}", v.cur + 1, v.len()));
            }
            if let Some((d, t)) = v.cull.save_progress() {
                parts.push(format!("saving {} of {t} photos", d.min(t)));
            } else if let Some(out) = v.cull.output() {
                let mode = match v.cull.mode {
                    // Writes still queued on the writer thread (a slow drive) show here.
                    SaveMode::Live if v.cull.pending() > 0 => "copying…",
                    SaveMode::Live => "copying as you cull",
                    SaveMode::Batch => "copies on Save",
                };
                parts.push(format!(
                    "to {} ({mode})",
                    out.file_name().map_or_else(
                        || out.display().to_string(),
                        |n| n.to_string_lossy().into_owned()
                    )
                ));
            }
            if !v.lib.skipped.is_empty() {
                parts.push(format!("{} skipped", v.lib.skipped.len()));
            }
            if !v.ready {
                let (d, t) = v.meta_progress();
                parts.push(format!("reading {d} of {t}"));
            }
            if v.card_gone {
                parts.push(crate::decoder::CARD_REMOVED.to_owned());
            }
            if let Some(n) = &v.note {
                parts.push(n.clone());
            }
        }
        if !self.status.is_empty() {
            parts.push(self.status.clone());
        }
        if parts.is_empty() {
            "No folder open".to_owned()
        } else {
            parts.join("  ·  ")
        }
    }

    fn status_bar(&mut self, ui: &mut Ui) {
        let p = theme::current(ui.ctx());
        let frame = Frame::new()
            .fill(p.surface)
            .inner_margin(Margin::symmetric(grid(2), 0));
        let text = self.status_text();
        // The last write: every copy, removal and XMP is reported here; failures in red.
        let last = self
            .viewer
            .as_ref()
            .and_then(|v| v.cull.last_status().cloned());
        let mut open_log = false;
        egui::Panel::bottom("status-bar")
            .frame(frame)
            .exact_size(4.0 * UNIT)
            .show(ui, |ui| {
                ui.horizontal_centered(|ui| {
                    ui.label(RichText::new(text).small().color(p.text2));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.label(
                            RichText::new(concat!("Imai ", env!("CARGO_PKG_VERSION")))
                                .small()
                                .color(p.text2),
                        );
                        if let Some(l) = last {
                            ui.separator();
                            let colour = if l.failure { tokens::REJECT } else { p.text2 };
                            let r = ui
                                .add(
                                    egui::Label::new(RichText::new(&l.text).small().color(colour))
                                        .truncate()
                                        .sense(egui::Sense::click())
                                        .selectable(false),
                                )
                                .on_hover_text("Every write this session (click)");
                            open_log = r.clicked();
                        }
                    });
                });
            });
        if open_log {
            self.show_status_log = true;
        }
    }

    /// Every write reported this session, newest first.
    fn status_log_window(&mut self, ctx: &egui::Context) {
        if !self.show_status_log {
            return;
        }
        let Some(v) = &self.viewer else { return };
        let p = theme::current(ctx);
        let lines: Vec<session::StatusLine> = v.cull.status.iter().rev().cloned().collect();
        let icon = self.icons.info.clone();
        let anchor = (Align2::RIGHT_BOTTOM, Vec2::new(-2.0 * UNIT, -8.0 * UNIT));
        let open = floating(ctx, "Writes this session", &icon, anchor, |ui| {
            ui.set_max_width(60.0 * UNIT);
            if lines.is_empty() {
                ui.label(RichText::new("Nothing written yet.").color(p.text2));
            }
            egui::ScrollArea::vertical()
                .max_height(320.0)
                .show(ui, |ui| {
                    for l in &lines {
                        let c = if l.failure { tokens::REJECT } else { p.text };
                        ui.label(RichText::new(&l.text).small().color(c));
                    }
                });
        });
        if !open {
            self.show_status_log = false;
        }
    }

    fn filmstrip(&mut self, ui: &mut Ui) {
        let p = theme::current(ui.ctx());
        let reduced = self.reduced_motion();
        let Some(v) = &mut self.viewer else { return };
        // Resized by dragging its top edge (a thin line shows on hover); thumbnails scale with
        // its height, which is remembered.
        let max = (ui.ctx().content_rect().height() * 0.4).max(FILMSTRIP_MIN);
        let shown = egui::Panel::bottom("filmstrip")
            .frame(Frame::new().fill(p.surface))
            .resizable(true)
            .default_size(self.settings.filmstrip_height.clamp(FILMSTRIP_MIN, max))
            .size_range(FILMSTRIP_MIN..=max)
            .show(ui, |ui| {
                if let Some(i) = v.filmstrip(ui, reduced) {
                    v.go(i);
                }
            });
        let h = shown.response.rect.height().round();
        if (h - self.settings.filmstrip_height).abs() >= 1.0 {
            self.settings.filmstrip_height = h;
        }
    }

    /// Banners above the loupe: the card is not backed up, the card was removed, a save that
    /// can be resumed.
    fn banners(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        let p = theme::current(ctx);
        let Some(v) = &self.viewer else { return };
        let card_gone = v.card_gone;
        let removable = v.removable;
        if card_gone {
            banner(ui, &p, tokens::REJECT, crate::decoder::CARD_REMOVED, None);
        }
        if removable
            && !self.banner_dismissed
            && !card_gone
            && banner(ui, &p, p.text2, CARD_BANNER, Some("Dismiss"))
        {
            self.banner_dismissed = true;
        }
        // Failures stay until dismissed: nothing fails silently.
        let failures = v.cull.failures.len();
        if failures > 0 {
            let last = v.cull.failures.last().cloned().unwrap_or_default();
            let text = if failures == 1 {
                last
            } else {
                format!("{failures} writes failed. Latest: {last}")
            };
            if banner(ui, &p, tokens::REJECT, &text, Some("Dismiss"))
                && let Some(v) = &mut self.viewer
            {
                v.cull.failures.clear();
            }
        }
        let Some(v) = &self.viewer else { return };
        let marked = !v.cull.book.entries().is_empty();
        if v.cull.output().is_none() && marked && self.picker.is_none() {
            let text = match &v.cull.output_error {
                Some(e) => format!("Marks are kept but not copied: {e}."),
                None => "Marks are kept but not copied yet: choose where to save them.".to_owned(),
            };
            if banner(ui, &p, tokens::SUGGEST, &text, Some("Choose output folder")) {
                self.choose(Purpose::Save);
            }
        }
        let Some(v) = &self.viewer else { return };
        if let Some((d, t)) = v.cull.save_progress() {
            let text = format!("Saving {} of {t} photos…", d.min(t));
            if banner(ui, &p, p.text2, &text, Some("Stop"))
                && let Some(v) = &self.viewer
            {
                v.cull.stop_save();
            }
        }
        let _ = ctx;
    }

    fn central(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        let p = theme::current(ctx);
        if self.viewer.is_none() {
            if let Some(op) = &self.opening {
                let root = op.root.display().to_string();
                egui::CentralPanel::default()
                    .frame(Frame::new().fill(p.bg))
                    .show(ui, |ui| {
                        ui.centered_and_justified(|ui| {
                            ui.label(RichText::new(format!("Opening {root}…")).color(p.text2));
                        });
                    });
                return;
            }
            self.empty_state(ui);
            return;
        }
        egui::CentralPanel::default()
            .frame(Frame::new().fill(p.bg))
            .show(ui, |ui| {
                self.banners(ui, ctx);
                if let Some(v) = &mut self.viewer {
                    if v.is_empty() {
                        ui.centered_and_justified(|ui| {
                            let msg = if v.ready {
                                "No photos in this folder."
                            } else {
                                "Reading…"
                            };
                            ui.label(RichText::new(msg).color(p.text2));
                        });
                    } else {
                        v.loupe(ui);
                    }
                }
            });
    }

    fn empty_state(&mut self, ui: &mut Ui) {
        let p = theme::current(ui.ctx());
        egui::CentralPanel::default()
            .frame(Frame::new().fill(p.bg))
            .show(ui, |ui| {
                let column = 52.0 * UNIT;
                let height = 34.0 * UNIT;
                let avail = ui.available_rect_before_wrap();
                let rect = egui::Rect::from_center_size(avail.center(), Vec2::new(column, height));
                ui.scope_builder(egui::UiBuilder::new().max_rect(rect), |ui| {
                    ui.vertical_centered(|ui| {
                        // A fixed 64-pt tile holding the folder icon.
                        let (tile, _) =
                            ui.allocate_exact_size(Vec2::splat(8.0 * UNIT), Sense::hover());
                        ui.painter().rect(
                            tile,
                            CornerRadius::same(2 * tokens::RADIUS),
                            p.surface,
                            Stroke::new(tokens::HAIRLINE, p.border),
                            egui::StrokeKind::Inside,
                        );
                        Image::new(self.icons.folder.clone())
                            .tint(p.accent)
                            .paint_at(
                                ui,
                                egui::Rect::from_center_size(
                                    tile.center(),
                                    Vec2::splat(4.0 * UNIT),
                                ),
                            );
                        ui.add_space(2.0 * UNIT);
                        ui.label(theme::title(EMPTY_TITLE));
                        ui.add_space(UNIT);
                        ui.label(
                            RichText::new(
                                "Imai only reads your photos. Picks are copied to a folder you \
                                 choose and checked against the original; the originals are \
                                 never changed.",
                            )
                            .color(p.text2),
                        );
                        ui.add_space(3.0 * UNIT);
                        ui.horizontal(|ui| {
                            // Centre the two buttons.
                            let w = 2.0 * 22.0 * UNIT + UNIT;
                            ui.add_space(((ui.available_width() - w) / 2.0).max(0.0));
                            let primary = Button::new(
                                RichText::new("Open folder…").color(theme::on_accent(&p)),
                            )
                            .shortcut_text(
                                RichText::new(shortcut_text(ui.ctx(), &OPEN))
                                    .small()
                                    .color(theme::on_accent(&p)),
                            )
                            .fill(p.accent)
                            .stroke(Stroke::NONE)
                            .min_size(Vec2::new(22.0 * UNIT, 5.0 * UNIT));
                            if ui.add(primary).clicked() {
                                self.choose(Purpose::Open);
                            }
                            let secondary = Button::new("Import card…")
                                .shortcut_text(
                                    RichText::new(shortcut_text(ui.ctx(), &IMPORT))
                                        .small()
                                        .color(p.text2),
                                )
                                .min_size(Vec2::new(22.0 * UNIT, 5.0 * UNIT));
                            if ui.add(secondary).clicked() {
                                self.open_import();
                            }
                        });
                        ui.add_space(2.0 * UNIT);
                        ui.label(
                            RichText::new("Press ? for keyboard shortcuts.")
                                .small()
                                .color(p.text2),
                        );
                    });
                });
            });
    }

    /// Draws one panel's contents.
    fn panel_body(&mut self, ui: &mut Ui, name: &str) {
        let p = theme::current(ui.ctx());
        let Some(v) = &mut self.viewer else { return };
        match name {
            "info" => {
                egui::Grid::new("info-grid")
                    .num_columns(2)
                    .spacing(Vec2::new(2.0 * UNIT, UNIT / 4.0))
                    .min_row_height(2.0 * UNIT)
                    .show(ui, |ui| {
                        for (k, val) in v.info_rows() {
                            ui.label(RichText::new(k).small().color(p.text2));
                            ui.label(RichText::new(val).small());
                            ui.end_row();
                        }
                    });
            }
            "histogram" => v.histogram_panel(ui),
            _ => v.closeup_panel(ui),
        }
    }

    /// The Histogram, Info and Close-up panels, stacked in a panel at the right edge, beside
    /// the photo rather than over it. Each can be collapsed to its header or closed (the
    /// toolbar buttons bring it back); the choices are saved.
    fn panels(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        if self.viewer.is_none() {
            return;
        }
        let p = theme::current(ctx);
        let open: Vec<(&str, &str)> = SIDE_ORDER
            .iter()
            .filter_map(|n| PANELS.iter().copied().find(|(name, _)| name == n))
            .filter(|(n, _)| self.settings.panel(n).open)
            .collect();
        if open.is_empty() {
            self.side_rect = None;
            return;
        }
        // Resized by dragging its left edge (a thin line shows on hover); the histogram and
        // close-up fit its width, which is remembered.
        let max = (ctx.content_rect().width() * 0.5).max(SIDE_MIN);
        let shown = egui::Panel::right("side")
            .frame(
                Frame::new()
                    .fill(p.surface)
                    .inner_margin(Margin::same(grid(1))),
            )
            .resizable(true)
            .default_size(self.settings.side_width.clamp(SIDE_MIN, max))
            .size_range(SIDE_MIN..=max)
            .show(ui, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| {
                    for (name, title) in open {
                        let mut state = self.settings.panel(name);
                        let icon = self.icons.panel(name);
                        let action = panel_header(ui, &p, title, &icon, state);
                        apply(&mut state, action);
                        if !state.collapsed && state.open {
                            self.panel_body(ui, name);
                        }
                        ui.add_space(UNIT);
                        ui.separator();
                        self.settings.panels.insert(name.to_owned(), state);
                    }
                });
            });
        self.side_rect = Some(shown.response.rect);
        let w = shown.response.rect.width().round();
        if (w - self.settings.side_width).abs() >= 1.0 {
            self.settings.side_width = w;
        }
    }

    /// Where the right-hand panel is on screen, if shown (tests).
    pub fn side_panel_rect(&self) -> Option<egui::Rect> {
        self.side_rect
    }

    /// The shortcuts sheet: every key in one overlay (? or F1).
    fn cheatsheet(&mut self, ctx: &egui::Context) {
        let p = theme::current(ctx);
        let rows: Vec<(String, &str)> = vec![
            ("← →".into(), "Previous / next photo"),
            ("Home  End".into(), "First / last photo"),
            ("N".into(), "Next undecided photo"),
            ("P  X  U".into(), "Pick, reject, clear"),
            ("1 – 5  0".into(), "Stars; 0 clears"),
            ("6  7  8  9".into(), "Red, yellow, green, blue label"),
            (shortcut_text(ctx, &UNDO), "Undo"),
            (shortcut_text(ctx, &REDO), "Redo"),
            ("J".into(), "Jump to the moment's best frame in focus"),
            ("K".into(), "Keep this frame, reject the rest of the moment"),
            ("C".into(), "Compare, the best frame in focus pinned"),
            ("Shift+C".into(), "Compare with this frame pinned"),
            ("Shift+P  Shift+X".into(), "Pick or reject the pinned frame"),
            ("V".into(), "Survey the whole moment"),
            ("B".into(), "The whole burst, moment by moment"),
            ("Z".into(), "Fit ↔ 100 % at the focus point"),
            ("Space  Backspace".into(), "Next / previous photo"),
            (
                "Space (hold)".into(),
                "Peek at 100 % (when chosen in Settings)",
            ),
            ("Delete".into(), "Reject, like X"),
            ("F".into(), "Fit"),
            (
                format!(
                    "{}  {}  {}",
                    shortcut_text(ctx, &ZOOM_100),
                    shortcut_text(ctx, &ZOOM_200),
                    shortcut_text(ctx, &ZOOM_50)
                ),
                "100 %, 200 %, 50 %",
            ),
            ("L".into(), "Keep the zoom between photos"),
            ("Double-click".into(), "Fit ↔ 100 % at the cursor"),
            ("A".into(), "Show or hide the focus point"),
            ("E".into(), "Focus peaking"),
            ("H".into(), "Clipping view"),
            ("I  Shift+H  /".into(), "Info, Histogram, Close-up panels"),
            ("S".into(), "Show or hide the filmstrip"),
            ("R".into(), "Render this frame from the raw data"),
            (shortcut_text(ctx, &FILTERS), "Filters"),
            (shortcut_text(ctx, &CLEAR_FILTERS), "Clear filters"),
            (shortcut_text(ctx, &FIRST_PASS), "Confirm suggested rejects"),
            (
                shortcut_text(ctx, &AUTOPICK),
                "Autopick, if turned on in Settings",
            ),
            (shortcut_text(ctx, &LAST_PASS), "Last pass"),
            (shortcut_text(ctx, &NAMES), "Name the picks"),
            (shortcut_text(ctx, &COACH), "Coach"),
            (shortcut_text(ctx, &OPEN), "Open folder"),
            (
                shortcut_text(ctx, &CHANGE_OUTPUT),
                "Change the output folder",
            ),
            (shortcut_text(ctx, &SHOW_OUTPUT), "Show the output folder"),
            (shortcut_text(ctx, &IMPORT), "Import from a card"),
            (shortcut_text(ctx, &SAVE), "Save keepers"),
            (shortcut_text(ctx, &PREFERENCES), "Settings"),
            ("F11".into(), "Full screen"),
            ("?  F1".into(), "Show or hide this sheet"),
            ("Esc".into(), "Close the front window, or fit"),
        ];
        let icon = self.icons.info.clone();
        let anchor = (Align2::CENTER_CENTER, Vec2::ZERO);
        self.show_cheatsheet = floating(ctx, "Keyboard shortcuts", &icon, anchor, |ui| {
            let half = rows.len().div_ceil(2);
            ui.horizontal_top(|ui| {
                for (c, chunk) in rows.chunks(half).enumerate() {
                    egui::Grid::new(("cheatsheet", c))
                        .num_columns(2)
                        .spacing(Vec2::new(2.0 * UNIT, UNIT / 2.0))
                        .show(ui, |ui| {
                            for (key, action) in chunk {
                                keycap(ui, key, &p);
                                ui.label(*action);
                                ui.end_row();
                            }
                        });
                    ui.add_space(2.0 * UNIT);
                }
            });
            ui.add_space(UNIT);
            ui.horizontal(|ui| {
                state_dot(ui, Some(tokens::PICK));
                ui.label(RichText::new("Pick").small().color(p.text2));
                state_dot(ui, Some(tokens::REJECT));
                ui.label(RichText::new("Reject").small().color(p.text2));
                state_dot(ui, Some(tokens::SUGGEST));
                ui.label(RichText::new("Pre-capture frame").small().color(p.text2));
            });
        });
    }

    #[allow(clippy::too_many_lines)] // one form
    fn settings_window(&mut self, ctx: &egui::Context) {
        let p = theme::current(ctx);
        let anchor = self.beside(ctx, SETTINGS_TITLE);
        let icon = self.icons.settings.clone();
        let mut s = self.settings.clone();
        let mut motion = self.motion_pref;
        let mut reset_panels = false;
        let used = self.viewer.as_ref().map(|_| ());
        self.show_settings = floating(ctx, SETTINGS_TITLE, &icon, anchor, |ui| {
            // Taller than a small window: the sections scroll.
            let max_h = (ui.ctx().content_rect().height() - 14.0 * UNIT).max(20.0 * UNIT);
            egui::ScrollArea::vertical()
                .max_height(max_h)
                .show(ui, |ui| {
                    section(ui, &p, "Appearance");
                    egui::Grid::new("settings-appearance")
                        .num_columns(2)
                        .spacing(Vec2::new(3.0 * UNIT, UNIT))
                        .show(ui, |ui| {
                            ui.label("Theme");
                            ui.horizontal(|ui| {
                                for (pref, label) in THEMES {
                                    ui.selectable_value(&mut s.theme, pref, label);
                                }
                            });
                            ui.end_row();
                            ui.label("Motion");
                            ui.horizontal(|ui| {
                                for (pref, label) in MOTIONS {
                                    ui.selectable_value(&mut motion, pref, label);
                                }
                            });
                            ui.end_row();
                        });
                    section(ui, &p, "Photos");
                    egui::Grid::new("settings-photos")
                        .num_columns(2)
                        .spacing(Vec2::new(3.0 * UNIT, UNIT))
                        .show(ui, |ui| {
                            ui.label("Standalone JPEGs");
                            ui.horizontal(|ui| {
                                for v in [
                                    StandaloneJpegs::All,
                                    StandaloneJpegs::PreCaptureOnly,
                                    StandaloneJpegs::Off,
                                ] {
                                    ui.selectable_value(&mut s.standalone_jpegs, v, v.label());
                                }
                            });
                            ui.end_row();
                            ui.label("");
                            ui.checkbox(
                                &mut s.recursive,
                                "Include subfolders when opening a folder",
                            );
                            ui.end_row();
                            ui.label("");
                            ui.checkbox(
                                &mut s.auto_advance,
                                "Move to the next photo after a decision",
                            );
                            ui.end_row();
                        });
                    section(ui, &p, "Saving");
                    egui::Grid::new("settings-saving")
                        .num_columns(2)
                        .spacing(Vec2::new(3.0 * UNIT, UNIT))
                        .show(ui, |ui| {
                            ui.label("Copy keepers");
                            ui.horizontal(|ui| {
                                ui.selectable_value(&mut s.save_mode, SaveMode::Live, "As I cull")
                                    .on_hover_text(
                                        "Each pick is copied and verified as soon as you press P",
                                    );
                                ui.selectable_value(
                                    &mut s.save_mode,
                                    SaveMode::Batch,
                                    "When I save",
                                )
                                .on_hover_text(
                                    "Marks are recorded; copies are made with Save keepers",
                                );
                            });
                            ui.end_row();
                            ui.label("");
                            ui.checkbox(
                                &mut s.copy_rejects,
                                "Copy rejects too, into a Rejects folder",
                            );
                            ui.end_row();
                        });
                    ui.label(
                RichText::new(
                    "Picks go to Picks/ in the output folder, with XMP sidecars holding the \
                     rating and label. Changing a decision moves Imai's copy; the card is never \
                     changed.",
                )
                .small()
                .color(p.text2),
            );
                    section(ui, &p, "Image editors");
                    ui.label(
                RichText::new(
                    "Which editors do you open the picks in? Sidecars are written so each reads \
                     the stars and labels.",
                )
                .small()
                .color(p.text2),
            );
                    egui::Grid::new("settings-editors")
                        .num_columns(2)
                        .spacing(Vec2::new(3.0 * UNIT, UNIT / 2.0))
                        .show(ui, |ui| {
                            for (i, e) in crate::settings::Editor::ALL.into_iter().enumerate() {
                                let mut on = s.editors.contains(&e);
                                if ui.checkbox(&mut on, e.name()).changed() {
                                    if on {
                                        s.editors.push(e);
                                    } else {
                                        s.editors.retain(|x| *x != e);
                                    }
                                }
                                if i % 2 == 1 {
                                    ui.end_row();
                                }
                            }
                        });
                    let sc = s.sidecars();
                    let mut names = Vec::new();
                    if sc.stem {
                        names.push("DSC_0001.xmp");
                    }
                    if sc.with_extension {
                        names.push("DSC_0001.NEF.xmp");
                    }
                    ui.label(
                        RichText::new(format!("Writes {}", names.join(" and ")))
                            .small()
                            .color(p.text2),
                    );
                    self.ai_settings.ui(ui, &mut s.ai, &self.keys);
                    self.learning_settings
                        .ui(ui, &mut s.learn, &mut self.learning);
                    section(ui, &p, "Bursts and suggestions");
                    ui.horizontal(|ui| {
                        ui.label("Frames up to");
                        ui.add(
                            egui::DragValue::new(&mut s.burst_gap)
                                .range(imai_vision::bursts::BURST_GAP_RANGE)
                                .speed(0.05)
                                .fixed_decimals(2)
                                .suffix(" s"),
                        );
                        ui.label("apart are one burst");
                    });
                    ui.label(
                RichText::new(
                    "A burst splits into moments where you paused or the focus point jumped \
                     across the frame.",
                )
                .small()
                .color(p.text2),
            );
                    ui.checkbox(
                        &mut s.space_peek,
                        "Hold Space to peek at 100 % (Space is then not “next photo”)",
                    );
                    ui.checkbox(
                        &mut s.first_pass,
                        "First pass: mark each moment's best frame in focus, and soft frames",
                    );
                    ui.add_enabled(
                        s.first_pass,
                        egui::Checkbox::new(
                            &mut s.first_pass_rejects,
                            "Put soft frames at the end of the filmstrip as suggested rejects",
                        ),
                    );
                    ui.label(
                RichText::new(
                    "Suggested rejects are not copied until you confirm them (Ctrl+Shift+A).",
                )
                .small()
                .color(p.text2),
            );
                    score::settings(ui, &p, &mut s);
                    section(ui, &p, "Focus peaking");
                    ui.horizontal(|ui| {
                        egui::ComboBox::from_label("Colour")
                            .selected_text(s.peaking_colour.name())
                            .show_ui(ui, |ui| {
                                for c in crate::settings::PeakingColour::ALL {
                                    ui.selectable_value(&mut s.peaking_colour, c, c.name());
                                }
                            });
                        egui::ComboBox::from_label("Sensitivity")
                            .selected_text(s.peaking_sensitivity.name())
                            .show_ui(ui, |ui| {
                                for c in imai_vision::overlay::Sensitivity::ALL {
                                    ui.selectable_value(&mut s.peaking_sensitivity, c, c.name());
                                }
                            });
                    });
                    section(ui, &p, "Speed and memory");
                    egui::Grid::new("settings-cache")
                        .num_columns(2)
                        .spacing(Vec2::new(3.0 * UNIT, UNIT))
                        .show(ui, |ui| {
                            let cache_label = ui.label("Image cache");
                            ui.horizontal(|ui| {
                                let mut auto = s.cache_mb == 0;
                                if ui.checkbox(&mut auto, "Automatic").changed() {
                                    s.cache_mb = if auto { 0 } else { 1024 };
                                }
                                if !auto {
                                    ui.add(
                                        egui::Slider::new(
                                            &mut s.cache_mb,
                                            crate::settings::CACHE_MB.0
                                                ..=crate::settings::CACHE_MB.1,
                                        )
                                        .suffix(" MB")
                                        .logarithmic(true),
                                    )
                                    .labelled_by(cache_label.id);
                                }
                            });
                            ui.end_row();
                            let ahead_label = ui.label("Read ahead");
                            ui.add(
                                egui::Slider::new(
                                    &mut s.read_ahead,
                                    crate::settings::READ_AHEAD.0..=crate::settings::READ_AHEAD.1,
                                )
                                .suffix(" photos"),
                            )
                            .labelled_by(ahead_label.id);
                            ui.end_row();
                        });
                    if used.is_some() || s.cache_mb == 0 {
                        let mb = s.cache_bytes(self.available_memory) >> 20;
                        ui.label(
                    RichText::new(format!(
                        "{mb} MB in use for decoded photos at most. Read ahead decodes the next \
                         photos (and keeps the previous one) so moving on is instant."
                    ))
                    .small()
                    .color(p.text2),
                );
                    }
                    section(ui, &p, "Panels");
                    ui.label(
                RichText::new(
                    "Histogram, Info and Close-up sit in the right-hand panel, beside the photo.",
                )
                .small()
                .color(p.text2),
            );
                    if ui.button("Show all panels").clicked() {
                        reset_panels = true;
                    }
                    ui.add_space(UNIT);
                    ui.label(
                        RichText::new("Settings are saved as you change them.")
                            .small()
                            .color(p.text2),
                    );
                });
        });
        if !self.show_settings {
            // A key typed and not saved is not kept.
            self.ai_settings = ai::AiSettings::default();
            self.learning_settings = learning::LearningSettings::default();
        }
        if reset_panels {
            s.panels.clear();
        }
        if s.theme != self.settings.theme {
            self.set_theme(ctx, s.theme);
        }
        if motion != self.motion_pref {
            self.set_motion(ctx, motion);
        }
        if let Some(v) = &mut self.viewer {
            // Also while photos are still being read: the setting is applied again, with
            // the pre-capture flags, once they all are.
            if s.standalone_jpegs != self.settings.standalone_jpegs {
                v.set_standalone(s.standalone_jpegs);
            }
            if s.cache_mb != self.settings.cache_mb {
                v.set_cache_bytes(s.cache_bytes(self.available_memory));
            }
            v.read_ahead = usize::from(s.read_ahead);
            if s.save_mode != self.settings.save_mode
                || s.copy_rejects != self.settings.copy_rejects
            {
                let all = v.all_photos();
                v.cull.set_mode(s.save_mode, s.copy_rejects, &all);
            }
            if s.editors != self.settings.editors {
                let all = v.all_photos();
                v.cull.set_sidecars(s.sidecars(), &all);
            }
        }
        self.settings = s;
    }

    /// Imai's folder chooser.
    #[allow(clippy::too_many_lines)] // one window's layout, top to bottom
    fn picker_window(&mut self, ctx: &egui::Context) {
        let p = theme::current(ctx);
        let Some(picker) = &mut self.picker else {
            return;
        };
        let mut open = true;
        let mut chosen: Option<(PathBuf, bool)> = None;
        egui::Window::new(picker.purpose.title())
            .id(egui::Id::unique("picker"))
            .title_bar(false)
            .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
            .resizable(false)
            .collapsible(false)
            .fixed_size(Vec2::new(72.0 * UNIT, 54.0 * UNIT))
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(picker.purpose.title())
                            .font(theme::semibold(tokens::SIZE_BODY)),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if close_button(ui, &p).on_hover_text("Close (Esc)").clicked() {
                            open = false;
                        }
                    });
                });
                ui.separator();
                ui.horizontal(|ui| {
                    if ui
                        .button("Up")
                        .on_hover_text("Parent folder (Backspace)")
                        .clicked()
                    {
                        picker.up();
                    }
                    let field = ui.add(
                        egui::TextEdit::singleline(&mut picker.typed)
                            .desired_width(f32::INFINITY)
                            .hint_text("Type a folder path and press Enter"),
                    );
                    if field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                        let path = PathBuf::from(picker.typed.trim());
                        picker.go(path);
                    }
                });
                ui.add_space(UNIT / 2.0);
                ui.horizontal_top(|ui| {
                    // Places.
                    ui.vertical(|ui| {
                        ui.set_width(20.0 * UNIT);
                        ui.label(RichText::new("Places").small().color(p.text2));
                        let places = picker.places.clone();
                        for place in places {
                            let label = if place.removable {
                                format!("Card: {}", place.label)
                            } else {
                                place.label.clone()
                            };
                            let item = egui::Button::selectable(picker.dir == place.path, label)
                                .truncate();
                            if ui
                                .add(item)
                                .on_hover_text(place.path.display().to_string())
                                .clicked()
                            {
                                picker.go(place.path);
                            }
                        }
                    });
                    ui.separator();
                    // Subfolders.
                    ui.vertical(|ui| {
                        let (subdirs, photos, error) = picker.listing.as_ref().map_or_else(
                            || (Vec::new(), 0, None),
                            |l| (l.subdirs.clone(), l.photos, l.error.clone()),
                        );
                        if let Some(e) = error {
                            ui.label(RichText::new(e).color(tokens::REJECT));
                        } else if picker.listing.is_none() {
                            ui.label(RichText::new("Listing…").color(p.text2));
                        }
                        egui::ScrollArea::vertical()
                            .max_height(34.0 * UNIT)
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                for (i, d) in subdirs.iter().enumerate() {
                                    let r = ui.selectable_label(picker.selected == i, d);
                                    if r.clicked() {
                                        picker.selected = i;
                                    }
                                    if r.double_clicked() {
                                        picker.selected = i;
                                        picker.enter_selected();
                                    }
                                }
                            });
                        ui.label(
                            RichText::new(format!(
                                "{photos} {} directly in this folder",
                                if photos == 1 { "photo" } else { "photos" }
                            ))
                            .small()
                            .color(p.text2),
                        );
                    });
                });
                ui.separator();
                ui.horizontal(|ui| {
                    if picker.purpose != Purpose::Save {
                        ui.checkbox(&mut picker.recursive, "Include subfolders");
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let go = Button::new(
                            RichText::new(picker.purpose.action()).color(theme::on_accent(&p)),
                        )
                        .fill(p.accent)
                        .stroke(Stroke::NONE);
                        if ui.add(go).clicked() {
                            chosen = Some((picker.dir.clone(), picker.recursive));
                        }
                        if ui.button("Cancel").clicked() {
                            open = false;
                        }
                    });
                });
                // Keyboard: arrows move, Enter opens the selected folder, Backspace goes up.
                if !ui.ctx().egui_wants_keyboard_input() {
                    let n = picker.listing.as_ref().map_or(0, |l| l.subdirs.len());
                    ui.input_mut(|i| {
                        if i.consume_key(Modifiers::NONE, Key::ArrowDown) && n > 0 {
                            picker.selected = (picker.selected + 1).min(n - 1);
                        }
                        if i.consume_key(Modifiers::NONE, Key::ArrowUp) {
                            picker.selected = picker.selected.saturating_sub(1);
                        }
                        if i.consume_key(Modifiers::NONE, Key::Backspace) {
                            picker.up();
                        }
                        if i.consume_key(Modifiers::NONE, Key::Enter) && n > 0 {
                            picker.enter_selected();
                        }
                        if i.consume_key(Modifiers::COMMAND, Key::Enter) {
                            chosen = Some((picker.dir.clone(), picker.recursive));
                        }
                    });
                }
            });
        let purpose = picker.purpose;
        if !open {
            self.picker = None;
        }
        if let Some((dir, recursive)) = chosen {
            self.picker = None;
            match purpose {
                Purpose::Open | Purpose::Card => {
                    self.settings.recursive = recursive;
                    self.open_path(dir);
                }
                Purpose::Save => self.start_save(ctx, &dir),
                Purpose::Import(target) => {
                    if let Some(w) = &mut self.import {
                        w.set_folder(target, dir);
                    }
                }
            }
        }
    }

    /// The save summary (addendum B.8): what is safe and what is only on the card.
    fn summary_window(&mut self, ctx: &egui::Context) {
        let p = theme::current(ctx);
        let Some(summary) = self.summary.clone() else {
            return;
        };
        let icon = self.icons.pick.clone();
        let anchor = (Align2::CENTER_CENTER, Vec2::ZERO);
        let open = floating(ctx, "Saved", &icon, anchor, |ui| {
            ui.set_max_width(56.0 * UNIT);
            ui.label(summary.headline());
            if summary.removed > 0 || summary.xmp > 0 {
                ui.label(
                    RichText::new(format!(
                        "{} XMP {} written; {} earlier {} removed (photos moved or unmarked).",
                        summary.xmp,
                        if summary.xmp == 1 {
                            "sidecar"
                        } else {
                            "sidecars"
                        },
                        summary.removed,
                        if summary.removed == 1 {
                            "copy"
                        } else {
                            "copies"
                        },
                    ))
                    .small()
                    .color(p.text2),
                );
            }
            if !summary.cache_verified.is_empty() {
                section(ui, &p, "Verified from the cache, not the drive");
                for f in &summary.cache_verified {
                    ui.label(RichText::new(f).small());
                }
            }
            if !summary.failed.is_empty() {
                section(ui, &p, "Not saved");
                for (f, why) in &summary.failed {
                    ui.label(
                        RichText::new(format!("{f}: {why}"))
                            .small()
                            .color(tokens::REJECT),
                    );
                }
            }
            if !summary.left.is_empty() {
                section(ui, &p, "Left as they were");
                for (f, why) in &summary.left {
                    ui.label(RichText::new(format!("{f}: {why}")).small());
                }
            }
            ui.add_space(UNIT);
            ui.label(
                RichText::new(
                    "Each copy was read back and compared with the original before it was \
                     named. The list is in imai-checksums.csv in the output folder.",
                )
                .small()
                .color(p.text2),
            );
        });
        if !open {
            self.close_summary();
        }
    }

    /// Ctrl+E: opens the output folder in the system's file manager (on a worker: starting a
    /// program can take a moment).
    fn show_output(&mut self) {
        let Some(dir) = self
            .viewer
            .as_ref()
            .and_then(|v| v.cull.output())
            .map(Path::to_path_buf)
        else {
            "Choose an output folder first.".clone_into(&mut self.status);
            return;
        };
        let _ = std::thread::Builder::new()
            .name("imai-show-output".into())
            .spawn(move || {
                #[cfg(target_os = "windows")]
                let program = "explorer";
                #[cfg(target_os = "macos")]
                let program = "open";
                #[cfg(not(any(target_os = "windows", target_os = "macos")))]
                let program = "xdg-open";
                // Waited for on this thread, so no finished process is left behind.
                match std::process::Command::new(program).arg(&dir).spawn() {
                    Ok(mut child) => {
                        let _ = child.wait();
                    }
                    Err(e) => {
                        tracing::warn!(op = "show_output", error = %e, "file manager not started");
                    }
                }
            });
    }

    /// Ctrl+Shift+A: applies the first pass's soft-frame rejects (see `passes`).
    fn apply_first_pass(&mut self) {
        if let Some(v) = &mut self.viewer {
            v.apply_first_pass();
        }
    }

    /// Ctrl+L: the last pass.
    fn open_last_pass(&mut self) {
        if let Some(v) = &mut self.viewer {
            self.last_pass = Some(v.last_pass());
        }
    }

    /// The last pass's review (Ctrl+L): each flagged pick with its warnings, and how many
    /// photos are undecided; click one to go there.
    fn last_pass_window(&mut self, ctx: &egui::Context) {
        let Some(mut review) = self.last_pass.take() else {
            return;
        };
        // Made before the photos were re-sorted: its indexes name other photos now.
        if self
            .viewer
            .as_ref()
            .is_none_or(|v| v.sort_generation != review.sort_generation)
        {
            self.close_last_pass();
            return;
        }
        let p = theme::current(ctx);
        let mut go = None;
        let mut picks_last = review.picks_last;
        let icon = self.icons.info.clone();
        let anchor = (Align2::RIGHT_TOP, Vec2::new(-2.0 * UNIT, 8.0 * UNIT));
        let open = floating(ctx, "Last pass", &icon, anchor, |ui| {
            ui.set_width(56.0 * UNIT);
            if review.items.is_empty() && review.undecided.is_empty() {
                ui.label(
                    "Nothing to look at again: every pick checks out and nothing is undecided.",
                );
                return;
            }
            let summary: Vec<String> = review
                .counts
                .iter()
                .map(|(k, n)| format!("{n} {k}"))
                .collect();
            ui.label(RichText::new(summary.join("  ·  ")).small().color(p.text2));
            if !review.undecided.is_empty() {
                let n = review.undecided.len();
                let text = format!(
                    "{n} photo{} still undecided: go to the first",
                    if n == 1 { "" } else { "s" }
                );
                if ui.link(text).clicked() {
                    go = review.undecided.first().copied();
                }
            }
            if !review.items.is_empty() {
                ui.checkbox(
                    &mut picks_last,
                    "Show flagged picks at the end of the filmstrip",
                );
                ui.add_space(UNIT / 2.0);
                let row_h = ui.text_style_height(&egui::TextStyle::Body) + UNIT / 2.0;
                egui::ScrollArea::vertical()
                    .max_height(40.0 * UNIT)
                    .show_rows(ui, row_h, review.items.len(), |ui, rows| {
                        for (i, name, words) in &review.items[rows] {
                            ui.horizontal(|ui| {
                                if ui.link(name).clicked() {
                                    go = Some(*i);
                                }
                                ui.label(RichText::new(words.join("; ")).small().color(p.text2));
                            });
                        }
                    });
            }
            ui.label(
                RichText::new("Suggestions only: nothing changes until you decide.")
                    .small()
                    .color(p.text2),
            );
        });
        if let Some(v) = &mut self.viewer {
            if picks_last != review.picks_last {
                review.picks_last = picks_last;
                v.set_flagged_last(&review, picks_last);
                v.reorder();
            }
            if let Some(i) = go {
                v.go(i);
            }
        }
        if open {
            self.last_pass = Some(review);
        } else {
            self.close_last_pass();
        }
    }

    /// Closes the last pass's review and puts flagged picks back in place.
    fn close_last_pass(&mut self) {
        self.last_pass = None;
        if let Some(v) = &mut self.viewer
            && !v.flagged_last.is_empty()
        {
            v.flagged_last.clear();
            v.reorder();
        }
    }

    /// Filters by ISO, lens and capture time (Ctrl+F), with the decision filter.
    #[allow(clippy::too_many_lines, clippy::many_single_char_names)] // one window, top to bottom
    fn filters_window(&mut self, ctx: &egui::Context) {
        let Some(v) = &mut self.viewer else {
            self.show_filters = false;
            return;
        };
        let p = theme::current(ctx);
        let mut f = v.facets.clone();
        let ((iso_range, time_range), lenses) = v.facet_ranges();
        let icon = self.icons.info.clone();
        let anchor = (Align2::CENTER_TOP, Vec2::new(0.0, 8.0 * UNIT));
        let mut clear = false;
        let open = floating(ctx, "Filters", &icon, anchor, |ui| {
            ui.set_width(48.0 * UNIT);
            egui::Grid::new("filters")
                .num_columns(2)
                .spacing(Vec2::new(2.0 * UNIT, UNIT))
                .show(ui, |ui| {
                    ui.label("ISO");
                    ui.horizontal(|ui| {
                        if let Some((lo, hi)) = iso_range {
                            let mut on = f.iso.is_some();
                            ui.checkbox(&mut on, "");
                            let (mut a, mut b) = f.iso.unwrap_or((lo, hi));
                            ui.add_enabled(
                                on,
                                egui::DragValue::new(&mut a).range(lo..=hi).speed(50),
                            );
                            ui.label("to");
                            ui.add_enabled(
                                on,
                                egui::DragValue::new(&mut b).range(lo..=hi).speed(50),
                            );
                            f.iso = on.then_some((a.min(b), a.max(b)));
                        } else {
                            ui.label(RichText::new("not recorded").color(p.text2));
                        }
                    });
                    ui.end_row();
                    ui.label("Lens");
                    egui::ComboBox::from_id_salt("filter-lens")
                        .selected_text(f.lens.clone().unwrap_or_else(|| "Any lens".to_owned()))
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut f.lens, None, "Any lens");
                            for l in &lenses {
                                ui.selectable_value(&mut f.lens, Some(l.clone()), l);
                            }
                        })
                        .response
                        .widget_info(|| {
                            egui::WidgetInfo::labeled(egui::Role::ComboBox, true, "Lens")
                        });
                    ui.end_row();
                    ui.label("Captured");
                    ui.horizontal(|ui| {
                        if let Some((t0, t1)) = time_range.filter(|(a, b)| b > a) {
                            let mut on = f.time.is_some();
                            ui.checkbox(&mut on, "");
                            let (a, b) = f.time.unwrap_or((t0, t1));
                            // Whole minutes from the first capture: the start of minute `ma`
                            // to the end of minute `mb`. Stored as times and read back by
                            // rounding, so the values hold still from frame to frame.
                            let span = ((t1 - t0) / 60.0).floor();
                            let (mut ma, mut mb) = (
                                ((a - t0) / 60.0).round().clamp(0.0, span),
                                ((b - t0 - MINUTE_END) / 60.0).round().clamp(0.0, span),
                            );
                            ui.add_enabled(
                                on,
                                egui::DragValue::new(&mut ma)
                                    .range(0.0..=span)
                                    .custom_formatter(|m, _| clock(t0 + m * 60.0)),
                            );
                            ui.label("to");
                            ui.add_enabled(
                                on,
                                egui::DragValue::new(&mut mb)
                                    .range(0.0..=span)
                                    .custom_formatter(|m, _| clock(t0 + m * 60.0)),
                            );
                            f.time = on.then(|| {
                                let (x, y) = (ma.min(mb), ma.max(mb));
                                (t0 + x * 60.0, t0 + y * 60.0 + MINUTE_END)
                            });
                        } else {
                            ui.label(RichText::new("one moment only").color(p.text2));
                        }
                    });
                    ui.end_row();
                });
            ui.add_space(UNIT / 2.0);
            ui.horizontal(|ui| {
                clear = ui.button("Clear filters").clicked();
                ui.label(
                    RichText::new(shortcut_text(ui.ctx(), &CLEAR_FILTERS))
                        .small()
                        .color(p.text2),
                );
            });
        });
        if clear {
            f = crate::viewer::passes::Facets::default();
        }
        if f != v.facets {
            v.set_facets(f);
        }
        if !open {
            self.show_filters = false;
        }
    }

    /// Closing the Saved summary of a save that ran to the end shows the session scorecard:
    /// culling is done.
    fn close_summary(&mut self) {
        let finished = self.summary.take().is_some_and(|s| !s.stopped && !s.sorted);
        if finished {
            self.open_coach();
        }
    }

    /// Opens (or refreshes) the session scorecard and keeps a copy in Imai's data folder.
    pub fn open_scorecard(&mut self) {
        let Some(v) = &self.viewer else { return };
        let card = v.scorecard();
        let by = self.scorecard.as_ref().map_or(3, |s| s.2); // shutter speed first
        self.store.save(
            Some("scorecards"),
            &session::record_name(&v.lib.root).replace("session-", "scorecard-"),
            card.to_json(),
        );
        self.scorecard = Some((card, v.cull.generation, by));
    }

    /// The session scorecard (File → Session scorecard; shown after a save).
    #[allow(clippy::too_many_lines, clippy::many_single_char_names)] // one window, top to bottom
    fn scorecard_window(&mut self, ctx: &egui::Context) {
        // Follow marks changed while it is open.
        if let (Some(v), Some((_, generation, _))) = (&self.viewer, &self.scorecard)
            && v.cull.generation != *generation
        {
            self.open_scorecard();
        }
        let Some((card, _, mut by)) = self.scorecard.clone() else {
            return;
        };
        let p = theme::current(ctx);
        let can_export = self
            .viewer
            .as_ref()
            .is_some_and(|v| v.cull.output().is_some());
        let mut export = false;
        let icon = self.icons.info.clone();
        let anchor = (Align2::CENTER_CENTER, Vec2::ZERO);
        let open = floating(ctx, "Session scorecard", &icon, anchor, |ui| {
            ui.set_width(64.0 * UNIT);
            let t = &card.totals;
            let mut line = vec![
                count(t.photos, "photo", "photos"),
                count(t.bursts, "burst", "bursts"),
                format!("{} kept", session::thousands(t.counts.kept)),
                format!("{} rejected", session::thousands(t.counts.rejected)),
                format!("{} unmarked", session::thousands(t.counts.unmarked)),
            ];
            if let Some(r) = t.keeper_rate {
                line.push(format!("{r:.0} % kept"));
            }
            if t.skipped > 0 {
                line.push(format!("{} skipped", session::thousands(t.skipped)));
            }
            if let Some(span) = t.span_s.filter(|s| *s >= 1.0) {
                line.push(format!("shot over {}", span_text(span)));
            }
            ui.label(line.join("  ·  "));

            section(ui, &p, "Findings");
            if card.findings.is_empty() {
                ui.label(
                    RichText::new(format!(
                        "None yet: findings need at least {} picked or rejected photos, and {} in a group.",
                        imai_cull::scorecard::MIN_SESSION,
                        imai_cull::scorecard::MIN_GROUP
                    ))
                    .small()
                    .color(p.text2),
                );
            }
            for f in &card.findings {
                ui.label(RichText::new(format!("•  {f}")).small());
            }

            section(ui, &p, "Kept and rejected by");
            let names: Vec<&str> = card.breakdowns.iter().map(|b| b.by.as_str()).collect();
            by = by.min(names.len().saturating_sub(1));
            egui::ComboBox::from_id_salt("scorecard-by")
                .selected_text(names.get(by).copied().unwrap_or(""))
                .show_ui(ui, |ui| {
                    for (i, n) in names.iter().enumerate() {
                        ui.selectable_value(&mut by, i, *n);
                    }
                })
                .response
                .widget_info(|| {
                    egui::WidgetInfo::labeled(egui::Role::ComboBox, true, "Kept and rejected by")
                });
            ui.add_space(UNIT / 2.0);
            let rows = card
                .breakdowns
                .get(by)
                .map(|b| b.rows.clone())
                .unwrap_or_default();
            if rows.is_empty() {
                ui.label(
                    RichText::new("Not recorded in these photos.")
                        .small()
                        .color(p.text2),
                );
            }
            egui::ScrollArea::vertical()
                .max_height(32.0 * UNIT)
                .show(ui, |ui| {
                    egui::Grid::new("scorecard-rows")
                        .num_columns(3)
                        .spacing([2.0 * UNIT, UNIT])
                        .show(ui, |ui| {
                            for r in &rows {
                                let c = &r.counts;
                                ui.label(RichText::new(&r.group).small());
                                // Kept (green) and rejected (red) as one bar.
                                let (rect, _) = ui.allocate_exact_size(
                                    Vec2::new(20.0 * UNIT, 1.5 * UNIT),
                                    Sense::hover(),
                                );
                                let painter = ui.painter();
                                painter.rect_filled(rect, CornerRadius::same(2), p.surface);
                                let d = c.decided();
                                if d > 0 {
                                    #[allow(clippy::cast_precision_loss)] // counts
                                    let kept_w = rect.width() * c.kept as f32 / d as f32;
                                    let (k, r_) = rect.split_left_right_at_x(rect.min.x + kept_w);
                                    painter.rect_filled(k, CornerRadius::same(2), tokens::PICK);
                                    painter.rect_filled(r_, CornerRadius::same(2), tokens::REJECT);
                                }
                                let rate = c
                                    .keeper_rate()
                                    .map_or_else(String::new, |r| format!(" ({r:.0} %)"));
                                let unmarked = if c.unmarked > 0 {
                                    format!(" · {} unmarked", c.unmarked)
                                } else {
                                    String::new()
                                };
                                let text = format!("{} of {} kept{rate}{unmarked}", c.kept, d);
                                ui.label(RichText::new(text).small().color(p.text2));
                                ui.end_row();
                            }
                        });
                });
            ui.add_space(UNIT);
            ui.horizontal(|ui| {
                export = ui
                    .add_enabled(can_export, Button::new("Save as CSV and JSON"))
                    .on_hover_text("Saved at the top of the output folder")
                    .on_disabled_hover_text("Choose an output folder first")
                    .clicked();
                ui.label(
                    RichText::new("A copy is kept with Imai's settings.")
                        .small()
                        .color(p.text2),
                );
            });
        });
        if let Some(s) = &mut self.scorecard {
            s.2 = by;
        }
        if export && let Some(v) = &mut self.viewer {
            v.cull.export(vec![
                ("imai-scorecard.csv".to_owned(), card.to_csv().into_bytes()),
                ("imai-scorecard.json".to_owned(), card.to_json()),
            ]);
        }
        if !open {
            self.scorecard = None;
        }
    }

    /// The skipped-files pop-up.
    fn skipped_window(&mut self, ctx: &egui::Context) {
        let p = theme::current(ctx);
        let Some(v) = &self.viewer else { return };
        let skipped = v.lib.skipped.clone();
        let icon = self.icons.info.clone();
        let anchor = (Align2::CENTER_CENTER, Vec2::ZERO);
        let n = skipped.len();
        let title = format!(
            "{} {} skipped",
            session::thousands(n),
            if n == 1 { "file was" } else { "files were" }
        );
        self.show_skipped = floating(ctx, &title, &icon, anchor, |ui| {
            ui.label(
                RichText::new("These are not photos Imai can show, or could not be read. They are left as they are.")
                    .color(p.text2),
            );
            ui.add_space(UNIT / 2.0);
            let row = ui.text_style_height(&egui::TextStyle::Small);
            egui::ScrollArea::vertical()
                .max_height(30.0 * UNIT)
                .show_rows(ui, row, skipped.len(), |ui, range| {
                    for s in &skipped[range] {
                        ui.label(RichText::new(format!("{}: {}", s.rel, s.reason)).small());
                    }
                });
        });
    }

    /// Where Settings and About open: in the middle, or side by side when both are open, so
    /// neither covers the other. Too narrow a window for that: one a step below the other.
    fn beside(&self, ctx: &egui::Context, title: &str) -> (Align2, Vec2) {
        let middle = Align2::CENTER_CENTER;
        if !(self.show_settings && self.show_about) {
            return (middle, Vec2::ZERO);
        }
        // Last frame's widths; before its first frame a window has the default one.
        let width = |t: &str| {
            ctx.memory(|m| m.area_rect(window_id(t)))
                .map_or(38.0 * UNIT, |r| r.width())
        };
        let (settings, about) = (width(SETTINGS_TITLE), width(ABOUT_TITLE));
        let is_about = title == ABOUT_TITLE;
        if settings + about + 6.0 * UNIT > ctx.content_rect().width() {
            let step = if is_about { 3.0 * UNIT } else { 0.0 };
            return (middle, Vec2::splat(step));
        }
        let x = if is_about {
            settings / 2.0 + UNIT
        } else {
            -(about / 2.0 + UNIT)
        };
        (middle, Vec2::new(x, 0.0))
    }

    fn about_window(&mut self, ctx: &egui::Context) {
        let p = theme::current(ctx);
        let mut open_licences = false;
        let anchor = self.beside(ctx, ABOUT_TITLE);
        let icon = self.icons.info.clone();
        self.show_about = floating(ctx, ABOUT_TITLE, &icon, anchor, |ui| {
            ui.vertical_centered(|ui| {
                let logo = if ui.visuals().dark_mode {
                    egui::include_image!("../../../assets/brand/logo/mark-dark-ui.svg")
                } else {
                    egui::include_image!("../../../assets/brand/logo/mark-light-ui.svg")
                };
                ui.add(Image::new(logo).fit_to_exact_size(Vec2::splat(6.0 * UNIT)));
                ui.label(theme::title("Imai"));
                ui.label(
                    RichText::new(concat!("Version ", env!("CARGO_PKG_VERSION"))).color(p.text2),
                );
                ui.label(RichText::new("Cull RAW in the blink of an eye").color(p.text2));
            });
            section(ui, &p, "Licence");
            ui.label(
                "Imai is free software under the GNU General Public License, version 3 or \
                 later. It comes with no warranty.",
            );
            section(ui, &p, "Credits");
            credits_grid(ui, &p);
            ui.add_space(UNIT);
            if ui.button("Licences and credits…").clicked() {
                open_licences = true;
            }
        });
        if open_licences {
            self.show_licences = true;
        }
    }

    /// Imai's licence, the credits, and the full licence text of every Rust library in the
    /// build (THIRD-PARTY-NOTICES.txt, generated by cargo-about and compiled in).
    fn licences_window(&mut self, ctx: &egui::Context) {
        let p = theme::current(ctx);
        // Offset from About so both stay visible when open together.
        let anchor = (Align2::CENTER_CENTER, Vec2::splat(3.0 * UNIT));
        let icon = self.icons.info.clone();
        self.show_licences = floating(ctx, "Licences and credits", &icon, anchor, |ui| {
            section(ui, &p, "Imai");
            ui.label(
                "Imai is free software: you can share and change it under the GNU General \
                 Public License, version 3 or later. It comes with no warranty.",
            );
            section(ui, &p, "Credits");
            credits_grid(ui, &p);
            section(ui, &p, "Open-source libraries");
            ui.label(
                RichText::new(format!(
                    "Imai is built with {} open-source Rust libraries. Their licences, \
                     with the libraries each covers:",
                    licences::library_count()
                ))
                .color(p.text2),
            );
            ui.add_space(UNIT / 2.0);
            let lines = licences::lines();
            let row = ui.text_style_height(&egui::TextStyle::Small);
            // Licence texts are laid out for 80 columns: give them room.
            ui.set_min_width(64.0 * UNIT);
            Frame::new()
                .fill(p.bg)
                .stroke(Stroke::new(tokens::HAIRLINE, p.border))
                .corner_radius(CornerRadius::same(tokens::RADIUS / 2))
                .inner_margin(Margin::same(grid(1)))
                .show(ui, |ui| {
                    egui::ScrollArea::both()
                        .id_salt("notices")
                        .min_scrolled_height(36.0 * UNIT)
                        .max_height(36.0 * UNIT)
                        .auto_shrink([false, false])
                        // Only the visible rows are laid out: the file is a few thousand lines.
                        .show_rows(ui, row, lines.len(), |ui, range| {
                            for line in &lines[range] {
                                ui.add(
                                    egui::Label::new(RichText::new(*line).small())
                                        .wrap_mode(egui::TextWrapMode::Extend),
                                );
                            }
                        });
                });
        });
    }
}

const THEMES: [(ThemeSetting, &str); 3] = [
    (ThemeSetting::System, "Follow system"),
    (ThemeSetting::Dark, "Dark"),
    (ThemeSetting::Light, "Light"),
];

const MOTIONS: [(MotionPref, &str); 3] = [
    (MotionPref::System, "Follow system"),
    (MotionPref::Reduce, "Reduce"),
    (MotionPref::Full, "Full"),
];

const CREDITS: &[(&str, &str)] = &[
    ("Inter typeface", "SIL Open Font License 1.1"),
    ("egui and eframe", "MIT or Apache-2.0"),
    ("Rust standard library", "MIT or Apache-2.0"),
];

fn credits_grid(ui: &mut Ui, p: &theme::Palette) {
    egui::Grid::new(ui.scope_id().with("credits"))
        .num_columns(2)
        .spacing(Vec2::new(3.0 * UNIT, UNIT / 2.0))
        .show(ui, |ui| {
            for (what, licence) in CREDITS {
                ui.label(*what);
                ui.label(RichText::new(*licence).color(p.text2));
                ui.end_row();
            }
        });
}

/// A shortcut as text, spelled out ("Ctrl+O", "Cmd+O" on macOS) so it never depends on symbol
/// glyphs the bundled font may lack.
pub fn shortcut_text(ctx: &egui::Context, s: &KeyboardShortcut) -> String {
    let mac = ctx.os() == egui::os::OperatingSystem::Mac;
    s.format(&egui::ModifierNames::NAMES, mac)
        .replace("Comma", ",")
}

/// A menu entry with its keyboard shortcut shown on the right.
fn menu_item<'a>(
    ctx: &egui::Context,
    label: &'a str,
    shortcut: Option<&KeyboardShortcut>,
) -> Button<'a> {
    let b = Button::new(label);
    match shortcut {
        Some(s) => b.shortcut_text(shortcut_text(ctx, s)),
        None => b,
    }
}

/// A small section heading inside a floating window.
fn section(ui: &mut Ui, p: &theme::Palette, title: &str) {
    ui.add_space(UNIT);
    ui.label(
        RichText::new(title)
            .font(theme::semibold(tokens::SIZE_SMALL))
            .color(p.text2),
    );
    ui.add_space(UNIT / 2.0);
}

/// A floating window's id, from its title.
pub fn window_id(title: &str) -> egui::Id {
    egui::Id::unique(("imai-window", title))
}

/// A floating window with a flat header (icon, title, close button) instead of egui's filled
/// title bar. Returns whether it should stay open.
fn floating(
    ctx: &egui::Context,
    title: &str,
    icon: &ImageSource<'static>,
    anchor: (Align2, Vec2),
    body: impl FnOnce(&mut Ui),
) -> bool {
    let p = theme::current(ctx);
    let mut open = true;
    egui::Window::new(title)
        .id(window_id(title))
        .title_bar(false)
        .anchor(anchor.0, anchor.1)
        .resizable(false)
        .collapsible(false)
        .default_width(36.0 * UNIT)
        .show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.add(
                    Image::new(icon.clone())
                        .fit_to_exact_size(Vec2::splat(2.0 * UNIT))
                        .tint(p.text2),
                );
                // Not selectable: dragging the title moves the window.
                ui.add(
                    egui::Label::new(RichText::new(title).font(theme::semibold(tokens::SIZE_BODY)))
                        .selectable(false),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if close_button(ui, &p).on_hover_text("Close").clicked() {
                        open = false;
                    }
                });
            });
            ui.separator();
            body(ui);
        });
    open
}

/// A 24-pt close button with a painted ×, so it needs no font glyph.
fn close_button(ui: &mut Ui, p: &theme::Palette) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(3.0 * UNIT), Sense::click());
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "Close"));
    if response.hovered() {
        ui.painter()
            .rect_filled(rect, CornerRadius::same(tokens::RADIUS / 2), p.border);
    }
    let r = egui::Rect::from_center_size(rect.center(), Vec2::splat(UNIT));
    let stroke = Stroke::new(1.5, if response.hovered() { p.text } else { p.text2 });
    ui.painter()
        .line_segment([r.left_top(), r.right_bottom()], stroke);
    ui.painter()
        .line_segment([r.right_top(), r.left_bottom()], stroke);
    response
}

/// A key drawn as a small rounded cap.
fn keycap(ui: &mut Ui, key: &str, p: &theme::Palette) {
    Frame::new()
        .fill(p.bg)
        .stroke(Stroke::new(tokens::HAIRLINE, p.border))
        .corner_radius(CornerRadius::same(tokens::RADIUS / 2))
        .inner_margin(Margin::symmetric(grid(1), 2))
        .show(ui, |ui| {
            ui.label(
                RichText::new(key)
                    .font(theme::semibold(tokens::SIZE_SMALL))
                    .color(p.text),
            );
        });
}

/// A 8-pt coloured dot for decision states, or an empty cell.
fn state_dot(ui: &mut Ui, colour: Option<Color32>) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(UNIT), Sense::hover());
    if let Some(c) = colour {
        ui.painter().circle_filled(rect.center(), UNIT / 2.0, c);
    }
}

/// `n` grid units as an `i8` margin.
fn grid(n: i8) -> i8 {
    // UNIT is 8; margins here are at most a few units.
    #[allow(clippy::cast_possible_truncation)]
    let unit = UNIT as i8;
    n.saturating_mul(unit)
}

/// A one-line banner with an optional button; returns true when the button is clicked.
fn banner(
    ui: &mut Ui,
    p: &theme::Palette,
    colour: Color32,
    text: &str,
    button: Option<&str>,
) -> bool {
    let mut clicked = false;
    Frame::new()
        .fill(p.surface)
        .stroke(Stroke::new(tokens::HAIRLINE, colour.gamma_multiply(0.6)))
        .corner_radius(CornerRadius::same(tokens::RADIUS))
        .inner_margin(Margin::symmetric(grid(2), grid(1)))
        .outer_margin(Margin::symmetric(grid(1), grid(1) / 2))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                state_dot(ui, Some(colour));
                ui.label(text);
                if let Some(b) = button {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.button(b).clicked() {
                            clicked = true;
                        }
                    });
                }
            });
        });
    clicked
}

/// What a panel header's buttons asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PanelAction {
    None,
    Close,
    ToggleCollapse,
}

fn apply(state: &mut PanelState, action: PanelAction) {
    match action {
        PanelAction::None => {}
        PanelAction::Close => state.open = false,
        PanelAction::ToggleCollapse => state.collapsed = !state.collapsed,
    }
}

/// A panel header: icon, title, and collapse and close buttons (painted, so no glyphs).
fn panel_header(
    ui: &mut Ui,
    p: &theme::Palette,
    title: &str,
    icon: &ImageSource<'static>,
    state: PanelState,
) -> PanelAction {
    let mut action = PanelAction::None;
    ui.horizontal(|ui| {
        ui.add(
            Image::new(icon.clone())
                .fit_to_exact_size(Vec2::splat(2.0 * UNIT))
                .tint(p.text2),
        );
        ui.add(
            egui::Label::new(RichText::new(title).font(theme::semibold(tokens::SIZE_BODY)))
                .selectable(false),
        );
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if close_button(ui, p).on_hover_text("Close").clicked() {
                action = PanelAction::Close;
            }
            let fold_tip = if state.collapsed {
                "Expand"
            } else {
                "Collapse"
            };
            let g = if state.collapsed {
                Glyph::Expand
            } else {
                Glyph::Collapse
            };
            if glyph_button(ui, p, g, fold_tip).clicked() {
                action = PanelAction::ToggleCollapse;
            }
        });
    });
    if !state.collapsed {
        ui.separator();
    }
    action
}

#[derive(Debug, Clone, Copy)]
enum Glyph {
    Collapse,
    Expand,
}

/// A 24-pt button with a painted glyph, labelled for screen readers.
fn glyph_button(ui: &mut Ui, p: &theme::Palette, g: Glyph, label: &str) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(3.0 * UNIT), Sense::click());
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label));
    if response.hovered() {
        ui.painter()
            .rect_filled(rect, CornerRadius::same(tokens::RADIUS / 2), p.border);
    }
    let r = egui::Rect::from_center_size(rect.center(), Vec2::splat(UNIT));
    let stroke = Stroke::new(1.5, if response.hovered() { p.text } else { p.text2 });
    let painter = ui.painter();
    match g {
        Glyph::Collapse => {
            painter.line_segment([r.left_center(), r.right_center()], stroke);
        }
        Glyph::Expand => {
            painter.line_segment([r.left_center(), r.right_center()], stroke);
            painter.line_segment([r.center_top(), r.center_bottom()], stroke);
        }
    }
    response
}

impl eframe::App for ImaiApp {
    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.sync_fullscreen(&ctx);
        self.poll_work(&ctx);
        self.guard_close(&ctx);
        self.handle_shortcuts(&ctx);
        self.menu_bar(ui);
        if self.show_toolbar {
            self.toolbar(ui);
        }
        if self.show_status_bar {
            self.status_bar(ui);
        }
        // The right-hand panel first, so the filmstrip spans only the photo's column and its
        // centre (the shown photo's thumbnail) sits under the photo's centre.
        self.panels(ui, &ctx);
        if self.viewer.is_some() && self.settings.show_filmstrip {
            self.filmstrip(ui);
        }
        self.central(ui, &ctx);
        if self.show_cheatsheet {
            self.cheatsheet(&ctx);
        }
        if self.show_settings {
            self.settings_window(&ctx);
        }
        if self.show_about {
            self.about_window(&ctx);
        }
        if self.show_licences {
            self.licences_window(&ctx);
        }
        if self.show_skipped {
            self.skipped_window(&ctx);
        }
        if self.summary.is_some() {
            self.summary_window(&ctx);
        } else if self.scorecard.is_some() {
            self.scorecard_window(&ctx);
        }
        if self.last_pass.is_some() {
            self.last_pass_window(&ctx);
        }
        self.draw_names_window(&ctx);
        self.poll_coach(&ctx);
        self.draw_coach(&ctx);
        self.poll_scores(&ctx);
        self.draw_autopick(&ctx);
        if self.show_filters {
            self.filters_window(&ctx);
        }
        if self.show_status_log {
            self.status_log_window(&ctx);
        }
        self.draw_import_window(&ctx);
        if self.picker.is_some() {
            self.picker_window(&ctx);
        }
        if self.asking_to_quit {
            self.quit_window(&ctx);
        }
        self.save_session(false);
        self.save_settings(&ctx);
    }

    fn on_exit(&mut self) {
        self.finish();
    }
}

impl ImaiApp {
    /// Saves the session record and settings and waits for the writes (on exit, and tests).
    pub fn finish(&mut self) {
        // Everything sent to the output folder's writer is finished before Imai closes.
        if let Some(v) = &mut self.viewer {
            v.cull.finish();
            v.names.finish(Duration::from_secs(10));
            v.coach.finish(Duration::from_secs(10));
            let root = v.lib.root.clone();
            v.coach.save(&root, &self.store);
            if let Some((name, bytes)) = v.analysis_to_save(true) {
                self.store.save(Some("analysis"), &name, bytes);
            }
        }
        if let Some(w) = &mut self.import {
            w.finish();
        }
        self.save_session(true);
        if self.settings != self.settings_saved {
            self.store
                .save(None, crate::settings::FILE, self.settings.to_json());
            self.settings_saved = self.settings.clone();
        }
        self.store.flush();
    }
}

impl ImaiApp {
    /// Waits until the output folder's writer has handled every mark sent so far (tests).
    pub fn wait_writes(&mut self, timeout: Duration) {
        if let Some(v) = &mut self.viewer {
            let all = v.all_photos();
            v.cull.wait_idle_for(&all, timeout);
            if let Some(s) = v.cull.summary.take() {
                self.summary = Some(s);
            }
        }
    }

    /// The Import window, if open.
    pub fn import_window(&mut self) -> Option<&mut crate::import::ImportWindow> {
        self.import.as_mut()
    }

    /// Shows or hides the list of writes.
    pub fn show_writes(&mut self) {
        self.show_status_log = !self.show_status_log;
    }

    /// Opens the Import window.
    pub fn open_import(&mut self) {
        if self.import.is_none() {
            let card = self
                .viewer
                .as_ref()
                .filter(|v| v.removable)
                .map(|v| v.lib.root.clone());
            self.import = Some(crate::import::ImportWindow::new(&self.settings, card));
        }
    }

    fn draw_import_window(&mut self, ctx: &egui::Context) {
        let Some(w) = &mut self.import else { return };
        let icon = self.icons.import.clone();
        let anchor = (Align2::CENTER_TOP, Vec2::new(0.0, 10.0 * UNIT));
        let mut pick = None;
        let mut open_after = None;
        let open = floating(ctx, "Import from a card", &icon, anchor, |ui| {
            let out = w.ui(ui, ctx);
            pick = out.pick;
            open_after = out.open;
        });
        if let Some(w) = &self.import {
            w.remember(&mut self.settings);
        }
        if let Some(target) = pick {
            self.picker = Some(Picker::new(
                Purpose::Import(target),
                self.import.as_ref().and_then(|w| w.start_for(target)),
                false,
            ));
        }
        if let Some(dir) = open_after {
            self.import = None;
            self.open_path(dir);
            return;
        }
        if !open
            && !self
                .import
                .as_ref()
                .is_some_and(crate::import::ImportWindow::running)
        {
            self.import = None;
        }
    }
}

/// A repaint callback for worker threads.
fn repaint_fn(ctx: &egui::Context) -> Arc<dyn Fn() + Send + Sync> {
    let c = ctx.clone();
    Arc::new(move || c.request_repaint())
}

/// 8,040 s → "2 h 14 min"; 95 s → "1 min 35 s".
fn span_text(s: f64) -> String {
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // a session's length
    let s = s.max(0.0).round() as u64;
    match (s / 3600, (s % 3600) / 60, s % 60) {
        (0, 0, sec) => format!("{sec} s"),
        (0, m, sec) => format!("{m} min {sec} s"),
        (h, m, _) => format!("{h} h {m} min"),
    }
}

/// "1 photo", "1,388 photos".
fn count(n: usize, one: &str, many: &str) -> String {
    format!(
        "{} {}",
        session::thousands(n),
        if n == 1 { one } else { many }
    )
}

/// The last instant of a minute, in seconds from its start (the time filter's end).
const MINUTE_END: f64 = 59.999;

/// Seconds (as `captured_seconds`) as "14:06".
fn clock(t: f64) -> String {
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // a time of day
    let s = t.max(0.0) as u64 % 86_400;
    format!("{:02}:{:02}", s / 3600, (s % 3600) / 60)
}
