// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! The Imai window: menu bar (File, Options, Preferences, About), slim toolbar, the viewer
//! (loupe and filmstrip), the Info, Histogram and Close-up panels, Settings, the shortcuts
//! sheet, and saving keepers with its summary.
//!
//! The UI thread only reads state and paints: folders are listed, photos read and decoded,
//! keepers saved and settings written on worker threads (see `viewer`, `pipeline`, `session`,
//! `storage`).

mod about;
mod ai;
pub mod finish;
mod groups;
mod keys;
mod learning;
mod menus;
mod names;
mod notes;
mod passes;
mod progress;
mod quit;
mod saving;
mod score;
mod scorecard;
mod search;
mod settings;
mod status;
mod widgets;

use std::borrow::Cow;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use egui::epaint::{CornerRadius, Margin, Stroke};
use egui::load::Bytes;
use egui::{
    Align2, Button, Frame, Image, ImageSource, Key, KeyboardShortcut, Modifiers, RichText, Sense,
    Ui, Vec2,
};

use crate::picker::{Picker, Purpose};
use crate::session::{self, Summary};
use crate::settings::{Settings, ThemeSetting};
use crate::storage::Store;
use crate::theme::{self, UNIT, tokens};
use crate::viewer::{Opening, PANELS, Viewer};
use settings::{MOTIONS, THEMES};
use widgets::{
    apply, banner, close_button, floating, grid, keycap, panel_header, section, state_dot,
};
pub use widgets::{shortcut_text, window_id};

/// The right-hand panel's order, top to bottom: the animal's face first, then the histogram, then
/// the camera and lens settings.
const SIDE_ORDER: [&str; 3] = ["close-up", "histogram", "info"];

/// The right-hand panel's narrowest: room for the Info rows.
const SIDE_MIN: f32 = 30.0 * UNIT;
/// The filmstrip's lowest: thumbnails still recognisable.
const FILMSTRIP_MIN: f32 = 9.0 * UNIT;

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
    /// Ask how to cull with the first folder, if the settings do not say (not in most tests).
    pub ask_first: bool,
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
/// Field Notes.
const NOTES: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::T);
/// Search the library.
const SEARCH: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::J);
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
    ask_first: bool,
    /// A model being downloaded for Ollama.
    pull: Option<ai::Pull>,
    /// The Progress page is open, and what it was worked out from.
    progress_open: bool,
    progress: Option<(u64, crate::notes::progress::Progress)>,
    /// Searching the library, and its window.
    search: search::SearchWindow,
    /// The photo to go to in the folder that is being opened.
    go_to: Option<PathBuf>,
    /// What the culling log was last written from.
    logged: Option<[u64; 5]>,
    /// What was learned from confirmed names, for every folder.
    learning: crate::learning::Learning,
    learning_settings: learning::LearningSettings,
    /// The Notes page is open.
    notes_open: bool,
    /// Field Notes were shown for this folder once everything was decided or saved.
    notes_shown: bool,
    /// The end of the cull.
    finish: finish::Finish,
    /// Wakes the window from a worker.
    repaint: std::sync::Arc<dyn Fn() + Send + Sync>,
    /// When the last photo was decided.
    done_at: Option<Instant>,
    /// The Autopick window is open.
    autopick_open: bool,
    /// What the parts of the score weigh, and what that was worked out from.
    weights: [u32; 4],
    weights_from: Option<(bool, u64)>,
    autopick_plan: Option<score::Plan>,
    /// When the scores were last saved while they come in.
    scores_saved: Instant,
    /// What the scores were last asked for, so a folder that is done is not looked at again.
    scored: Option<[u64; 5]>,
    /// The user stopped the Field Notes' measuring.
    notes_stopped: bool,
    history: crate::notes::History,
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
            ask_first: options.ask_first,
            pull: None,
            learning,
            learning_settings: learning::LearningSettings::default(),
            notes_open: false,
            notes_shown: false,
            finish: finish::Finish::default(),
            repaint: repaint_fn(ctx),
            logged: None,
            progress_open: false,
            progress: None,
            search: search::SearchWindow::default(),
            go_to: None,
            done_at: None,
            autopick_open: false,
            weights: imai_vision::quality::WEIGHTS,
            weights_from: None,
            autopick_plan: None,
            scores_saved: Instant::now(),
            scored: None,
            notes_stopped: false,
            history: crate::notes::History::default(),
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
        self.go_to = None;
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
            v.notes.finish(Duration::ZERO);
            let root = v.lib.root.clone();
            v.notes.save(&root, &self.store);
        }
        self.keep_session();
        self.log_cull();
        self.logged = None;
        self.viewer = None;
        self.notes_open = false;
        self.notes_shown = false;
        self.finish = finish::Finish::default();
        self.done_at = None;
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
        let dir_name = dir.clone();
        self.opening = Some(Opening::start(
            dir,
            self.settings.recursive,
            self.settings.standalone_jpegs,
            saved,
            analysis,
            names,
            self.store.claim(&session::record_name(&dir_name)),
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
            v.by_group = self.settings.cull_by == Some(crate::settings::CullBy::Groups);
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
                self.output_wanted();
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

    /// Save keepers (Ctrl+S), as the menu and key do.
    pub fn save_now(&mut self) {
        self.start_save_dialog();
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

    /// A page or window that asks for the user's attention is open.
    fn is_page_open(&self) -> bool {
        self.notes_open
            || self.progress_open
            || self.autopick_open
            || self.summary.is_some()
            || self.scorecard.is_some()
            || self.names_window.is_some()
            || self.picker.is_some()
    }

    /// The question at the end of the cull is on screen.
    fn is_asking_to_sort(&self) -> bool {
        self.finish.step == Some(finish::Step::Ask) && !self.is_page_open()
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
}

impl eframe::App for ImaiApp {
    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.sync_fullscreen(&ctx);
        self.poll_work(&ctx);
        self.poll_finish(&ctx);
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
        self.poll_notes(&ctx);
        self.draw_notes(&ctx);
        self.draw_progress(&ctx);
        self.draw_search(&ctx);
        self.draw_finish(&ctx);
        self.draw_how_to_cull(&ctx);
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
            v.notes.finish(Duration::from_secs(10));
            let root = v.lib.root.clone();
            v.notes.save(&root, &self.store);
            if let Some((name, bytes)) = v.analysis_to_save(true) {
                self.store.save(Some("analysis"), &name, bytes);
            }
        }
        self.keep_session();
        self.log_cull();
        self.search.library.finish(&self.store);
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

/// The last instant of a minute, in seconds from its start (the time filter's end).
const MINUTE_END: f64 = 59.999;
