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
mod ahead;
mod ai;
mod chooser;
pub mod finish;
mod groups;
mod key;
mod keys;
mod layout;
mod learning;
mod menus;
mod mouse;
mod names;
mod notes;
mod passes;
mod progress;
mod quit;
mod review;
mod saving;
mod score;
mod scorecard;
mod search;
mod settings;
mod shortcuts;
pub mod sorting;
mod splash;
mod start;
mod status;
pub mod updates;
mod widgets;

use std::borrow::Cow;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use egui::epaint::{CornerRadius, Stroke};
use egui::load::Bytes;
use egui::{
    Button, Frame, Image, ImageSource, Key, KeyboardShortcut, Modifiers, RichText, Sense, Ui, Vec2,
};

use crate::library::StandaloneJpegs;
use crate::picker::{Picker, Purpose};
use crate::session::{self, Summary};
use crate::settings::{Files, Settings, ThemeSetting};
use crate::storage::Store;
use crate::theme::{self, UNIT, tokens};
use crate::viewer::{NotOpened, Opening, PANELS, Viewer};
use settings::{MOTIONS, THEMES};
use splash::Splash;
pub(crate) use widgets::go_button;
use widgets::{apply, banner, dialog, floating, grid, keycap, panel_header, section, state_dot};
pub use widgets::{shortcut_text, window_id};

/// Options decided before the window opens.
#[allow(clippy::struct_excessive_bools)] // independent switches, most of them for tests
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
    /// Where a newer Imai is looked for (tests: nowhere, or a pretend list).
    pub updates: updates::UpdatesFrom,
    /// Show the keys at the start and ask what is asked there, unless the settings say otherwise
    /// (not in most tests).
    pub ask_first: bool,
    /// Greet with the splash while Imai starts (not in most tests).
    pub splash: bool,
    /// JPEGs without a RAW are photos too, whatever the settings say (tests cull made-up ones).
    pub jpeg_photos: bool,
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
const GO_BACK: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::Backspace);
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
const SORT: KeyboardShortcut =
    KeyboardShortcut::new(Modifiers::COMMAND.plus(Modifiers::SHIFT), Key::N);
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
    mouse: ImageSource<'static>,
    circles: ImageSource<'static>,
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
            mouse: brand_icon!("mouse"),
            circles: brand_icon!("face-circles"),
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
const ABOUT_TITLE: &str = "About Imai";

/// The app state.
// Each flag is an independent view toggle shown in the Options menu.
#[allow(clippy::struct_excessive_bools)]
pub struct ImaiApp {
    icons: Icons,
    motion_pref: MotionPref,
    os_reduced_motion: bool,
    show_cheatsheet: bool,
    /// The window for the key of an AI, before anything else.
    ask_key: key::AskForKey,
    /// The windows after it.
    start: start::Start,
    /// Faces looked for while a card is copied.
    ahead: ahead::Ahead,
    /// Looking for a newer Imai.
    updates: updates::Updates,
    /// The last frame showed how far the reading is, and no photo.
    reading_shown: bool,
    /// The splash, until this long after the first frame.
    splash: Option<Splash>,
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
    /// Tells of cards put in.
    cards: std::sync::mpsc::Receiver<Option<PathBuf>>,
    /// The camera's card that is in now.
    card: Option<PathBuf>,
    /// The card was just put in: offer to import it, when nothing else is going on.
    card_new: bool,
    /// Whether a folder is on a camera's card (tests put in their own answer).
    pub is_card: fn(&std::path::Path) -> bool,
    /// Lets the photo on screen be read before what is imported.
    pace: Arc<crate::pace::Pace>,
    /// The settings as they were when Settings was opened, to go back to.
    settings_before: Option<(Settings, MotionPref)>,
    /// "Save settings" was pressed: asks whether to go back to the photos.
    settings_ask: bool,
    /// "Show all panels" was pressed in Settings.
    panels_shown: bool,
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
    /// The same for the second AI.
    ai_backup_settings: ai::AiSettings,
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
    /// What the user keeps and rejects, learned from every decision.
    tastes: crate::taste::Tastes,
    /// The faces the user showed.
    shown: crate::shown::ShownFaces,
    /// What the decisions were last learned from, and when.
    heard_decisions: ([u64; 5], Instant),
    /// The photo under the mouse button now held, if a click on it may decide it.
    mouse: mouse::Mouse,
    /// How the Info text fits.
    fit: layout::Fit,
    /// The Notes page is open.
    notes_open: bool,
    /// The species page, while it is open.
    review: Option<review::Review>,
    /// A folder chosen only to be sorted.
    to_sort: sorting::ToSort,
    /// Which place the text typed for sorting means.
    place_look: sorting::PlaceLook,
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
    /// When the models were last loaded to look at photos.
    measured_last: Option<Instant>,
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
    #[allow(clippy::too_many_lines)] // a list of what it begins with
    pub fn new(ctx: &egui::Context, options: AppOptions) -> Self {
        theme::install(ctx, options.reduced_motion);
        // Ctrl + plus, minus and 0 zoom the photo (handled in `handle_shortcuts`). egui would
        // otherwise scale the whole interface with them whenever no photo is open or a text
        // field has the keyboard.
        ctx.options_mut(|o| o.zoom_with_keyboard = false);
        egui_extras::install_image_loaders(ctx);
        let store = Store::new(options.settings_dir.clone());
        let mut settings = store
            .load(None, crate::settings::FILE)
            .map(|b| Settings::from_json(&b))
            .unwrap_or_default();
        if options.jpeg_photos {
            settings.standalone_jpegs = StandaloneJpegs::All;
        }
        ctx.set_theme(settings.theme.pref());
        let learning = crate::learning::Learning::new(&store);
        let tastes = crate::taste::Tastes::new(&store);
        let shown = crate::shown::ShownFaces::new(&store);
        let mut app = Self {
            icons: Icons::load(),
            motion_pref: MotionPref::System,
            os_reduced_motion: options.reduced_motion,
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
            reading_shown: false,
            splash: options.splash.then(Splash::default),
            show_cheatsheet: options.ask_first && settings.keys_at_start,
            ask_key: key::AskForKey::No,
            start: start::Start::default(),
            ahead: ahead::Ahead::default(),
            updates: updates::Updates::new(options.updates),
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
            cards: crate::cards::watch(ctx.clone()),
            card: None,
            card_new: false,
            is_card: imai_raw::media::is_camera_card,
            pace: Arc::default(),
            settings_before: None,
            settings_ask: false,
            panels_shown: false,
            show_status_log: false,
            banner_dismissed: false,
            last_session_save: Instant::now(),
            last_names_save: Instant::now(),
            names_window: None,
            models: options.models,
            keys: options.keys,
            ai_settings: ai::AiSettings::default(),
            ai_backup_settings: ai::AiSettings::default(),
            learning,
            learning_settings: learning::LearningSettings::default(),
            tastes,
            shown,
            heard_decisions: ([0; 5], Instant::now()),
            mouse: mouse::Mouse::default(),
            fit: layout::Fit::default(),
            notes_open: false,
            review: None,
            to_sort: sorting::ToSort::default(),
            place_look: sorting::PlaceLook::default(),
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
            measured_last: None,
            scored: None,
            notes_stopped: false,
            history: crate::notes::History::default(),
            asking_to_quit: false,
            quit_agreed: false,
        };
        if options.ask_first {
            app.look_for_key();
            app.start.basics = !app.settings.basics_seen;
            if app.settings.burst_view.is_none() || app.settings.suggest_keepers.is_none() {
                app.open_burst_choice();
            }
        }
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
        let is_card = self.is_card;
        self.open_folder(dir, is_card);
    }

    /// Opens a camera's card itself, as the user asked: it is only read, as every folder is.
    pub fn open_from_card(&mut self, dir: PathBuf) {
        tracing::info!(op = "open_folder", "a card, without a copy");
        self.open_folder(dir, |_| false);
    }

    fn open_folder(&mut self, dir: PathBuf, is_card: fn(&std::path::Path) -> bool) {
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
        self.review = None;
        self.to_sort.opening = false;
        self.summary = None;
        self.scorecard = None;
        self.output_offered = false;
        self.show_settings = false;
        self.banner_dismissed = false;
        self.status = format!("Opening {}…", dir.display());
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
            is_card,
        ));
    }

    /// True while a folder is being listed.
    pub fn is_opening(&self) -> bool {
        self.opening.is_some()
    }

    /// Takes in the folder being opened, once it is listed.
    fn poll_opening(&mut self, ctx: &egui::Context) {
        if let Some(op) = &self.opening
            && let Some(result) = op.poll()
        {
            let root = op.root.clone();
            self.opening = None;
            match result {
                Ok(opened) => {
                    self.settings.last_input = Some(root.to_string_lossy().into_owned());
                    let went_deeper = opened.went_deeper;
                    let mut viewer = Viewer::new(
                        ctx,
                        opened,
                        self.settings.cache_bytes(self.available_memory),
                        usize::from(self.settings.read_ahead),
                        self.settings.standalone_jpegs,
                        (self.settings.save_mode, self.settings.copy_rejects),
                    );
                    viewer.cull.sidecars = self.settings.sidecars();
                    viewer.cull.copy_jpegs = self.settings.copy_jpegs;
                    if went_deeper {
                        viewer.note = Some("Photos taken from the folders inside".to_owned());
                    }
                    self.status = if viewer.is_empty() && viewer.ready {
                        if self.settings.files() == Files::Jpeg {
                            "No JPEGs in this folder.".to_owned()
                        } else {
                            "No RAW files in this folder.".to_owned()
                        }
                    } else {
                        String::new()
                    };
                    self.viewer = Some(viewer);
                    self.resume_output(ctx);
                }
                Err(NotOpened::Card) => {
                    "This is a card: back it up or import it first, or cull from it as it is."
                        .clone_into(&mut self.status);
                    self.open_import_from(Some(root));
                }
                Err(NotOpened::Failed(e)) => {
                    self.status = format!("{} could not be opened: {e}", root.display());
                }
            }
        }
    }

    fn poll_work(&mut self, ctx: &egui::Context) {
        self.poll_opening(ctx);
        // Before, now and next are in the place of the panels.
        let neighbours = self.viewer.as_mut().is_some_and(Viewer::neighbours_on);
        let (closeup, histogram) = (
            neighbours || self.panel_visible("close-up"),
            !neighbours && self.panel_visible("histogram"),
        );
        let asks = self.at_start_window();
        if let Some(v) = &mut self.viewer {
            v.mouse_culls = self.settings.mouse_cull;
            v.circles = self.settings.face_circles;
            // A view that opens by itself waits for the windows of the start.
            if !asks {
                v.set_burst_view(self.settings.burst_view.unwrap_or_default());
            }
            v.can_be_shown = self.settings.score && v.notes.no_finder.is_none();
            v.suggests = self.settings.suggest_keepers == Some(true) && v.can_be_shown && !asks;
            let learned = self.tastes.keeper().filter(|_| self.settings.learn_culling);
            v.usual = learned.and_then(|k| k.usual);
            v.keeper = learned
                .copied()
                .filter(imai_vision::keeper::Keeper::is_ready);
            v.by_group = self.settings.cull_by == Some(crate::settings::CullBy::Groups);
            v.burst_gap = self.settings.burst_gap.clamp(
                *imai_vision::bursts::BURST_GAP_RANGE.start(),
                *imai_vision::bursts::BURST_GAP_RANGE.end(),
            );
            v.analysis.suggest = self.settings.first_pass;
            v.analysis.by_face = v.notes.no_finder.is_none();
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
            // One box after the other: not before those of the start are answered.
            if v.ready
                && !asks
                && !v.lib.skipped.is_empty()
                && self.skipped_shown_for.as_ref() != Some(&v.lib.root)
            {
                self.skipped_shown_for = Some(v.lib.root.clone());
                self.show_skipped = true;
            }
        }
        if let Some(v) = &mut self.viewer {
            v.names.poll();
            // The photo list is only needed when an output folder has just opened. Then not before
            // the photos are read: when they were taken tells whose marks and copies are whose.
            let attaching = v.cull.is_attaching();
            let all = if attaching && v.ready {
                v.all_photos()
            } else {
                Vec::new()
            };
            if !attaching || v.ready {
                v.cull.poll(&all);
            }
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
        self.poll_import();
        self.poll_ahead(ctx);
        self.poll_cards();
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

    /// Takes in the faces the user showed and what was learned from them.
    fn hear_faces(&mut self) {
        self.shown.poll(&self.store);
        let Some(v) = &mut self.viewer else { return };
        for h in v.notes.faces.drain(..) {
            self.shown.hear(h);
        }
    }

    /// The faces the user showed (tests).
    pub fn shown_faces(&self) -> &crate::shown::ShownFaces {
        &self.shown
    }

    /// Learns from the user's picks and rejects, if that is on: while they cull, in a moment
    /// of rest, and when the folder closes.
    fn hear_decisions(&mut self, now: bool) {
        let repaint = Arc::clone(&self.repaint);
        self.tastes.poll(&self.store, move || repaint());
        let Some(v) = &self.viewer else { return };
        let key = v.scored_key();
        let resting = v.looked_at_for() > Duration::from_millis(500);
        let due = resting && self.heard_decisions.1.elapsed() > Duration::from_secs(5);
        if !self.settings.learn_culling
            || !v.ready
            || !v.notes.is_ready()
            || !self.tastes.is_read()
            || key == self.heard_decisions.0
            || !(now || due)
        {
            return;
        }
        self.heard_decisions = (key, Instant::now());
        let decisions = v.decisions();
        // A folder opened again whose measurements are not there yet teaches nothing new.
        if !decisions.is_empty() || v.decided().1 == 0 {
            self.tastes.hear(&v.shoot_key(), decisions);
        }
    }

    /// Autopick goes by this, once it has learned enough.
    fn taste(&self) -> Option<imai_vision::taste::Taste> {
        self.tastes
            .taste()
            .copied()
            .filter(|t| self.settings.autopick_mine && t.is_ready())
    }

    /// What was learned from the user's decisions (tests).
    pub fn tastes(&self) -> &crate::taste::Tastes {
        &self.tastes
    }

    /// Writes the session record if it changed (throttled unless `now`), on the store's thread.
    fn save_session(&mut self, now: bool) {
        self.hear_names();
        self.hear_decisions(now);
        self.hear_faces();
        self.shown.save(&self.store, now);
        self.tastes.save(&self.store, now);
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

    /// Everything beside and around the photo, open, unfolded and at its usual size.
    fn show_all_panels(&mut self) {
        self.settings.show_all_panels();
        self.show_toolbar = true;
        self.show_status_bar = true;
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
            || self.review.is_some()
            || self.picker.is_some()
            || self.show_settings
    }

    /// The question whether to sort, or what comes next in sorting, is on screen.
    fn is_asking_to_sort(&self) -> bool {
        use finish::Step;
        matches!(self.finish.step, Some(Step::Ask | Step::Sorted)) && !self.is_page_open()
    }

    /// The folder's photos are being read: they are shown when that is done, in their order.
    fn is_reading(&self) -> bool {
        self.viewer.as_ref().is_some_and(|v| !v.ready)
    }

    /// How far the reading of the folder is.
    fn reading_page(&mut self, ui: &mut Ui) {
        let p = theme::current(ui.ctx());
        let (done, all) = self.viewer.as_ref().map_or((0, 0), Viewer::meta_progress);
        egui::CentralPanel::default()
            .frame(Frame::new().fill(p.bg))
            .show(ui, |ui| {
                self.reading_shown = true;
                ui.vertical_centered(|ui| {
                    ui.add_space(ui.available_height() * 0.4);
                    ui.label(theme::title("Reading your photos"));
                    ui.add_space(UNIT);
                    #[allow(clippy::cast_precision_loss)] // a bar
                    let part = done as f32 / all.max(1) as f32;
                    ui.add(egui::ProgressBar::new(part).desired_width(40.0 * UNIT));
                    ui.label(
                        RichText::new(format!(
                            "{} of {}",
                            session::thousands(done),
                            session::thousands(all)
                        ))
                        .color(p.text2),
                    );
                });
            });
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
                let mut another = false;
                let mut change = None;
                if let Some(v) = &mut self.viewer {
                    if v.is_empty() {
                        ui.vertical_centered(|ui| {
                            ui.add_space(ui.available_height() * 0.4);
                            let jpegs = self.settings.files() == Files::Jpeg;
                            let (want, have) = if jpegs {
                                ("JPEGs", "RAW files")
                            } else {
                                ("RAW files", "JPEGs without a RAW file")
                            };
                            let others = session::thousands(v.lib.hidden.len());
                            ui.label(theme::title(format!("No {want} in this folder")));
                            let more = !v.lib.hidden.is_empty();
                            ui.label(
                                RichText::new(if more {
                                    format!("It holds {others} {have}.")
                                } else {
                                    "Imai looked in the folders inside it too.".to_owned()
                                })
                                .color(p.text2),
                            );
                            ui.add_space(UNIT);
                            if more && ui.add(go_button(&p, &format!("Cull the {have}"))).clicked()
                            {
                                change = Some(if jpegs { Files::Raw } else { Files::Jpeg });
                            }
                            another = ui.button("Choose another folder…").clicked();
                        });
                    } else {
                        v.loupe(ui);
                        v.draw_flash(ui);
                    }
                }
                self.mouse_cull(ctx);
                if let Some(files) = change {
                    let mut s = self.settings.clone();
                    s.set_files(files);
                    self.apply_settings(ctx, s, self.motion_pref);
                }
                if another {
                    self.choose(Purpose::Open);
                }
            });
    }

    fn empty_state(&mut self, ui: &mut Ui) {
        let p = theme::current(ui.ctx());
        egui::CentralPanel::default()
            .frame(Frame::new().fill(p.bg))
            .show(ui, |ui| {
                let column = 92.0 * UNIT;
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
                            // Centre the four buttons.
                            let w = 4.0 * 21.0 * UNIT + 3.0 * ui.spacing().item_spacing.x;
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
                            .min_size(Vec2::new(21.0 * UNIT, 5.0 * UNIT));
                            if ui.add(primary).clicked() {
                                self.choose(Purpose::Open);
                            }
                            let secondary = Button::new("Import card…")
                                .shortcut_text(
                                    RichText::new(shortcut_text(ui.ctx(), &IMPORT))
                                        .small()
                                        .color(p.text2),
                                )
                                .min_size(Vec2::new(21.0 * UNIT, 5.0 * UNIT));
                            if ui.add(secondary).clicked() {
                                self.open_import();
                            }
                            let backup = Button::new("Back up…")
                                .min_size(Vec2::new(21.0 * UNIT, 5.0 * UNIT));
                            let backup = ui.add(backup).on_hover_text(
                                "A card, a folder or a drive, as it is, each copy checked. Not for culling.",
                            );
                            if backup.clicked() {
                                self.open_backup();
                            }
                            let third = Button::new("Sort a folder…")
                                .min_size(Vec2::new(21.0 * UNIT, 5.0 * UNIT));
                            let third = ui.add(third).on_hover_text(
                                "By species, without culling it. Sorting that was left goes on.",
                            );
                            if third.clicked() {
                                self.choose(Purpose::Sort);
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

    /// Where the right-hand panel is on screen, if shown (tests).
    pub fn side_panel_rect(&self) -> Option<egui::Rect> {
        self.side_rect
    }
}

impl eframe::App for ImaiApp {
    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let begun = Instant::now();
        let ctx = ui.ctx().clone();
        self.sync_fullscreen(&ctx);
        self.poll_work(&ctx);
        self.poll_to_sort(&ctx);
        self.poll_finish(&ctx);
        self.poll_updates();
        self.guard_close(&ctx);
        self.handle_shortcuts(&ctx);
        self.menu_bar(ui);
        let whole_page = self.show_settings || self.is_reading() || self.review.is_some();
        if self.show_toolbar && !whole_page {
            self.toolbar(ui);
        }
        if self.show_status_bar {
            self.status_bar(ui);
        }
        if self.show_settings {
            // A page of its own, over the whole window.
            self.settings_page(ui, &ctx);
        } else {
            if self.settings_before.is_some() {
                self.leave_settings();
            }
            if self.is_reading() {
                self.reading_page(ui);
            } else if self.review.is_some() {
                self.review_page(ui);
            } else {
                // The right-hand panel first, so the filmstrip spans only the photo's column and
                // its centre (the shown photo's thumbnail) sits under the photo's centre.
                self.panels(ui, &ctx);
                if self.viewer.is_some() && self.settings.show_filmstrip {
                    self.filmstrip(ui);
                }
                self.central(ui, &ctx);
            }
        }
        self.draw_start(&ctx);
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
        // Settings are a page of their own: what is open waits behind them.
        if self.last_pass.is_some() && !self.show_settings {
            self.last_pass_window(&ctx);
        }
        self.draw_names_window(&ctx);
        self.poll_notes(&ctx);
        self.draw_notes(&ctx);
        self.draw_progress(&ctx);
        self.draw_search(&ctx);
        self.draw_sorting(&ctx);
        self.draw_passed_over(&ctx);
        self.poll_scores(&ctx);
        self.draw_autopick(&ctx);
        if self.show_filters && !self.show_settings {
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
        self.draw_splash(&ctx);
        self.save_session(false);
        self.save_settings(&ctx);
        if let Some(v) = &mut self.viewer {
            v.drew(begun.elapsed());
        }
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
        self.finish_ahead();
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

    /// Takes in how far the import is.
    fn poll_import(&mut self) {
        self.pace
            .set(self.viewer.as_ref().is_some_and(Viewer::is_decoding));
        if let Some(w) = &mut self.import
            && w.poll()
            && self.viewer.is_none()
        {
            // On to the culling; while another folder is culled, the status bar tells instead.
            w.hidden = false;
        }
    }

    /// A card put in is offered for import, unless the user is busy: then the status bar says it.
    fn poll_cards(&mut self) {
        while let Ok(card) = self.cards.try_recv() {
            self.card_found(card);
        }
        if self.card_new
            && self.import.is_none()
            && self.viewer.is_none()
            && self.opening.is_none()
            && !self.is_page_open()
            && !self.at_start_window()
        {
            self.show_import();
        }
    }

    /// A card was put in, or taken out.
    pub fn card_found(&mut self, card: Option<PathBuf>) {
        self.card_new = card.is_some();
        self.card = card;
    }

    /// Opens the Import window.
    pub fn open_import(&mut self) {
        self.show_import();
        if let Some(w) = self.import.as_mut().filter(|w| !w.running()) {
            w.only = false;
        }
    }

    /// Opens it as it was last.
    fn show_import(&mut self) {
        self.open_import_from(self.card.clone());
    }

    /// Opens it for only backing up a card.
    pub fn open_backup(&mut self) {
        self.show_import();
        if let Some(w) = self.import.as_mut().filter(|w| !w.running()) {
            w.again();
            w.only = true;
        }
    }

    /// Opens the Import window for this card.
    fn open_import_from(&mut self, card: Option<PathBuf>) {
        self.card_new = false;
        if let Some(w) = &mut self.import {
            w.hidden = false;
            if !w.running() && card.is_some() {
                if w.card != card {
                    w.again();
                }
                w.card = card;
            }
        } else {
            self.import = Some(crate::import::ImportWindow::new(
                &self.settings,
                card,
                Arc::clone(&self.pace),
            ));
        }
    }

    fn draw_import_window(&mut self, ctx: &egui::Context) {
        let looked = self.looked_ahead();
        let Some(w) = self.import.as_mut().filter(|w| !w.hidden) else {
            return;
        };
        w.looked = looked;
        let icon = self.icons.import.clone();
        let mut pick = None;
        let mut open_after = None;
        let mut choose = None;
        let (mut sort, mut show, mut from_card, mut close) = (None, None, None, false);
        let open = dialog(ctx, "Import or back up", &icon, |ui| {
            let out = w.ui(ui, ctx);
            pick = out.pick;
            open_after = out.open;
            choose = out.choose;
            (sort, show, from_card) = (out.sort, out.show, out.from_card);
            close = out.close;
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
        if let Some(dir) = from_card {
            self.import = None;
            self.open_from_card(dir);
            return;
        }
        if let Some(dir) = sort {
            self.import = None;
            self.sort_folder(dir);
            return;
        }
        if let Some(dir) = show {
            saving::show_folder(dir);
        }
        if let Some(dir) = choose {
            self.import = None;
            self.picker = Some(Picker::new(
                Purpose::Open,
                Some(dir),
                self.settings.recursive,
            ));
            return;
        }
        if (!open || close)
            && let Some(w) = &mut self.import
        {
            if w.running() {
                // It goes on; the status bar brings the window back.
                w.hidden = true;
            } else {
                self.import = None;
            }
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
