// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! The Import window, for two things: backing a card up as it is ([`imai_cull::backup`]), which
//! has nothing to do with culling; and copying its photos to a working folder (and a backup),
//! renamed and filed by date ([`imai_cull::import`]), to cull them. Verified, with progress and
//! speed, on a worker thread; the window only reads its progress.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::Duration;

use egui::{Button, ProgressBar, RichText, Ui};
use imai_cull::backup::{BackupPlan, back_up};
use imai_cull::import::{
    FileKind, ImportFile, ImportPlan, ImportProgress, ImportReport, check_template, import_paced,
    render,
};

use crate::app::go_button;
use crate::library::Skipped;
use crate::pace::Pace;
use crate::session::thousands;
use crate::settings::Settings;
use crate::theme::{self, UNIT, tokens};

/// How long the import waits for the photo on screen, before each megabyte.
const IMPORT_WAITS: Duration = Duration::from_millis(400);

/// Which folder the chooser is picking for the Import window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    /// The card to import from.
    Card,
    /// The working folder.
    Working,
    /// The backup folder.
    Backup,
    /// Where a card is backed up as it is.
    Keep,
}

impl Target {
    /// The chooser's title.
    pub fn title(self) -> &'static str {
        match self {
            Self::Card => "Copy from",
            Self::Working => "Import to",
            Self::Backup | Self::Keep => "Back up to",
        }
    }
}

/// A photo that is on the computer now, and what finding its animal needs to know.
#[derive(Debug, Clone)]
pub struct Arrived {
    /// Where.
    pub path: PathBuf,
    /// Its size.
    pub bytes: u64,
    /// The camera's focus point, as fractions of the frame.
    pub focus: Option<(f64, f64)>,
}

enum Msg {
    Arrived(Arrived),
    Progress(ImportProgress),
    Links(usize),
    Done(Result<ImportReport, String>),
}

enum State {
    Ready,
    Running {
        rx: Receiver<Msg>,
        stop: Arc<AtomicBool>,
        progress: ImportProgress,
    },
    Done(Result<ImportReport, String>),
}

/// What the window asks the app to do.
#[derive(Debug, Default)]
pub struct UiOut {
    /// Open the chooser for this folder.
    pub pick: Option<Target>,
    /// Open this folder to cull.
    pub open: Option<PathBuf>,
    /// Choose the folder to cull, starting at this one.
    pub choose: Option<PathBuf>,
    /// Sort this folder by species, without culling.
    pub sort: Option<PathBuf>,
    /// Show this folder.
    pub show: Option<PathBuf>,
    /// Cull this card itself, without a copy.
    pub from_card: Option<PathBuf>,
    /// Close the window.
    pub close: bool,
}

/// The Import window's state.
#[allow(clippy::struct_excessive_bools)] // the window's own switches
pub struct ImportWindow {
    /// The card.
    pub card: Option<PathBuf>,
    /// The working folder.
    pub working: Option<PathBuf>,
    /// The backup folder.
    pub backup: Option<PathBuf>,
    /// Make a backup.
    pub backup_on: bool,
    /// Only back the card up, as it is.
    pub only: bool,
    /// Where to.
    pub keep: Option<PathBuf>,
    /// Photos that have come since the app last asked.
    arrived: Vec<Arrived>,
    /// Photos whose faces were looked for already, and all that have come.
    pub looked: (usize, usize),
    /// What the import under way, or the last one, was.
    was_only: bool,
    /// It was a camera's card.
    of_card: bool,
    /// Links in it that were not followed.
    links: usize,
    /// And where its copies go: the form may say something else since.
    went: Option<PathBuf>,
    /// Renaming template.
    pub template: String,
    /// File into date folders.
    pub date_folders: bool,
    state: State,
    /// Out of the way while the import goes on; the status bar shows how far it is.
    pub hidden: bool,
    /// Lets the photo on screen be read first.
    pace: Arc<Pace>,
}

impl ImportWindow {
    /// The window, filled from the settings; `card` is the open folder if it is a card.
    pub fn new(s: &Settings, card: Option<PathBuf>, pace: Arc<Pace>) -> Self {
        Self {
            card,
            working: s.import_working.clone().map(PathBuf::from),
            backup: s.import_backup.clone().map(PathBuf::from),
            backup_on: s.import_backup_on,
            only: s.import_only_back_up,
            keep: s.card_backups.clone().map(PathBuf::from),
            arrived: Vec::new(),
            looked: (0, 0),
            was_only: false,
            of_card: true,
            links: 0,
            went: None,
            template: s.import_template.clone(),
            date_folders: s.import_date_folders,
            state: State::Ready,
            hidden: false,
            pace,
        }
    }

    /// How far the import is, or how it went, in a few words; and whether something failed.
    pub fn in_short(&self) -> Option<(String, bool)> {
        match &self.state {
            State::Ready => None,
            State::Running { progress, .. } => Some((
                if progress.files_total == 0 {
                    format!("{}…", self.doing())
                } else {
                    format!(
                        "{} {} of {}",
                        self.doing(),
                        thousands(progress.files_done),
                        thousands(progress.files_total)
                    )
                },
                false,
            )),
            State::Done(Ok(r)) if r.all_verified() => Some((
                format!(
                    "{} done: {} copied and checked",
                    if self.was_only { "Backup" } else { "Import" },
                    thousands(r.imported)
                ),
                false,
            )),
            State::Done(_) if self.was_only => Some(("Backup not complete".to_owned(), true)),
            State::Done(_) => Some(("Import not complete".to_owned(), true)),
        }
    }

    /// Where the copies under way go, or the last ones went.
    pub fn went(&self) -> Option<&PathBuf> {
        self.went.as_ref()
    }

    /// The copying under way, or the last one, is only a backup.
    pub fn was_only(&self) -> bool {
        self.was_only
    }

    fn doing(&self) -> &'static str {
        if self.was_only {
            "Backing up"
        } else {
            "Importing"
        }
    }

    /// The photos that have come since this was last asked.
    pub fn take_arrived(&mut self) -> Vec<Arrived> {
        std::mem::take(&mut self.arrived)
    }

    /// Back to the questions, if an import has ended: for another card.
    pub fn again(&mut self) {
        if matches!(self.state, State::Done(_)) {
            self.state = State::Ready;
        }
    }

    /// Keeps the choices in the settings.
    pub fn remember(&self, s: &mut Settings) {
        let text = |p: &Option<PathBuf>| p.as_ref().map(|p| p.to_string_lossy().into_owned());
        s.import_working = text(&self.working);
        s.import_backup = text(&self.backup);
        s.import_backup_on = self.backup_on;
        s.import_only_back_up = self.only;
        s.card_backups = text(&self.keep);
        s.import_template.clone_from(&self.template);
        s.import_date_folders = self.date_folders;
    }

    /// Where the chooser starts for a target.
    pub fn start_for(&self, t: Target) -> Option<PathBuf> {
        match t {
            Target::Card => self.card.clone(),
            Target::Working => self.working.clone(),
            Target::Backup => self.backup.clone(),
            Target::Keep => self.keep.clone(),
        }
    }

    /// Sets a folder chosen in the chooser.
    pub fn set_folder(&mut self, t: Target, dir: PathBuf) {
        match t {
            Target::Card => self.card = Some(dir),
            Target::Working => self.working = Some(dir),
            Target::Keep => self.keep = Some(dir),
            Target::Backup => {
                self.backup = Some(dir);
                self.backup_on = true;
            }
        }
    }

    /// An import is running.
    pub fn running(&self) -> bool {
        matches!(self.state, State::Running { .. })
    }

    /// The finished import's report, if any.
    pub fn report(&self) -> Option<&Result<ImportReport, String>> {
        match &self.state {
            State::Done(r) => Some(r),
            _ => None,
        }
    }

    /// Asks a running import to stop after the current file.
    pub fn stop(&self) {
        if let State::Running { stop, .. } = &self.state {
            stop.store(true, Ordering::Relaxed);
        }
    }

    /// Stops a running import and waits for the file in hand, so closing Imai never leaves a
    /// half-written copy behind.
    pub fn finish(&mut self) {
        self.stop();
        if let State::Running { rx, .. } = &self.state {
            while let Ok(m) = rx.recv() {
                match m {
                    Msg::Done(r) => {
                        self.state = State::Done(r);
                        return;
                    }
                    Msg::Arrived(a) => self.arrived.push(a),
                    Msg::Links(n) => self.links = n,
                    Msg::Progress(_) => {}
                }
            }
        }
    }

    /// The folder to cull after the import: the one all its photos are in, or the working folder
    /// if they are in several.
    pub fn imported_folder(&self) -> Option<PathBuf> {
        let working = self.went.clone()?;
        let Some(Ok(r)) = self.report() else {
            return Some(working);
        };
        let mut folders = r.photo_folders.iter();
        Some(match (folders.next(), folders.next()) {
            (Some(one), None) => one
                .split('/')
                .filter(|c| !c.is_empty())
                .fold(working, |p, c| p.join(c)),
            _ => working,
        })
    }

    /// Takes in progress from the worker. True when the import has just ended.
    pub fn poll(&mut self) -> bool {
        let State::Running { rx, progress, .. } = &mut self.state else {
            return false;
        };
        let mut done = None;
        loop {
            match rx.try_recv() {
                Ok(Msg::Progress(p)) => *progress = p,
                Ok(Msg::Arrived(a)) => self.arrived.push(a),
                Ok(Msg::Links(n)) => self.links = n,
                Ok(Msg::Done(r)) => {
                    done = Some(r);
                    break;
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    done = Some(Err(
                        "it stopped unexpectedly. What was copied is kept; import again for the rest"
                            .to_owned(),
                    ));
                    break;
                }
            }
        }
        if let Some(r) = done {
            // Good news waits in the status bar; anything else is shown.
            self.hidden &= r.as_ref().is_ok_and(ImportReport::all_verified);
            self.state = State::Done(r);
            return true;
        }
        false
    }

    /// Why the import cannot start yet, if it cannot.
    pub fn problem(&self) -> Option<String> {
        if self.card.is_none() {
            return Some(if self.only {
                "Choose what to back up: a card, a folder or a drive.".into()
            } else {
                "Choose the card to import from.".into()
            });
        }
        if self.only {
            let none = self.keep.is_none();
            return none.then(|| "Choose where the backup goes.".into());
        }
        if self.working.is_none() {
            return Some("Choose where the photos go.".into());
        }
        if self.backup_on && self.backup.is_none() {
            return Some("Choose the backup folder, or turn the backup off.".into());
        }
        check_template(&self.template).err().map(|e| e.to_string())
    }

    /// Starts the import on a worker thread.
    #[allow(clippy::too_many_lines)] // what to do, then the worker that does it
    pub fn start(&mut self, ctx: &egui::Context) {
        if self.problem().is_some() || self.running() {
            return;
        }
        let Some(card) = self.card.clone() else {
            return;
        };
        let plan = if self.only {
            let Some(into) = self.keep.clone() else {
                return;
            };
            let name = own_name(&card);
            Plan::Only(BackupPlan {
                card,
                into,
                name,
                free: imai_cull::space::free,
            })
        } else {
            let Some(working) = self.working.clone() else {
                return;
            };
            Plan::Import(ImportPlan {
                card,
                working,
                backup: if self.backup_on {
                    self.backup.clone()
                } else {
                    None
                },
                template: self.template.clone(),
                date_folders: self.date_folders,
                free: imai_cull::space::free,
            })
        };
        self.was_only = self.only;
        // Only a card's photos are about to be culled; a backup of anything else is just that.
        self.of_card = !matches!(&plan, Plan::Only(p) if p.name.is_some());
        let of_card = self.of_card;
        self.links = 0;
        self.went = Some(match &plan {
            Plan::Only(p) => p.into.clone(),
            Plan::Import(p) => p.working.clone(),
        });
        let (tx, rx) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let s = Arc::clone(&stop);
        let c = ctx.clone();
        let pace = Arc::clone(&self.pace);
        let spawned = std::thread::Builder::new()
            .name("imai-import".into())
            .spawn(move || {
                let Found {
                    files,
                    unread,
                    links,
                } = match card_files(plan.card()) {
                    Ok(f) => f,
                    Err(e) => {
                        let _ = tx.send(Msg::Done(Err(e)));
                        c.request_repaint();
                        return;
                    }
                };
                let ptx = tx.clone();
                let pc = c.clone();
                let progress = &mut |p| {
                    let _ = ptx.send(Msg::Progress(p));
                    pc.request_repaint();
                };
                let atx = tx.clone();
                let arrived = &mut |p: &Path| {
                    if let Some(a) = of_card.then(|| look_at(p)).flatten() {
                        let _ = atx.send(Msg::Arrived(a));
                    }
                };
                let wanted = Arc::clone(&s);
                let pace: imai_cull::writer::Pace = Arc::new(move || {
                    pace.wait(IMPORT_WAITS);
                    !wanted.load(Ordering::Relaxed)
                });
                if links > 0 {
                    let _ = tx.send(Msg::Links(links));
                }
                let date = &capture_date;
                let r = match &plan {
                    Plan::Only(p) => back_up(p, &files, date, progress, arrived, &s, Some(pace)),
                    Plan::Import(p) => {
                        import_paced(p, &files, date, progress, arrived, &s, Some(pace))
                    }
                }
                .map(|r| with_unread(r, unread));
                let _ = tx.send(Msg::Done(r));
                c.request_repaint();
            });
        match spawned {
            Ok(_) => {
                self.state = State::Running {
                    rx,
                    stop,
                    progress: ImportProgress::default(),
                };
            }
            Err(e) => {
                self.state = State::Done(Err(format!("the import could not start: {e}")));
            }
        }
    }

    /// From where to where a card is backed up. The folder to choose, if one was clicked.
    fn backup_form(&self, ui: &mut Ui) -> Option<Target> {
        let mut pick = None;
        egui::Grid::new("backup-form")
            .num_columns(2)
            .spacing([UNIT, UNIT])
            .show(ui, |ui| {
                for (label, t, path) in [
                    ("Back up", Target::Card, &self.card),
                    ("To", Target::Keep, &self.keep),
                ] {
                    ui.label(label);
                    if folder_button(ui, path.as_deref(), "Choose…").clicked() {
                        pick = Some(t);
                    }
                    ui.end_row();
                }
            });
        pick
    }

    /// What an import to cull needs to know. The folder to choose, if one was clicked.
    fn import_form(&mut self, ui: &mut Ui) -> Option<Target> {
        let p = theme::current(ui.ctx());
        let mut pick = None;
        egui::Grid::new("import-form")
            .num_columns(2)
            .spacing([UNIT, UNIT])
            .show(ui, |ui| {
                for (label, t, path) in [
                    ("From", Target::Card, &self.card),
                    ("To", Target::Working, &self.working),
                ] {
                    ui.label(label);
                    if folder_button(ui, path.as_deref(), "Choose…").clicked() {
                        pick = Some(t);
                    }
                    ui.end_row();
                }
                ui.checkbox(&mut self.backup_on, "Backup");
                ui.add_enabled_ui(self.backup_on, |ui| {
                    if folder_button(ui, self.backup.as_deref(), "Choose…").clicked() {
                        pick = Some(Target::Backup);
                    }
                });
                ui.end_row();
                ui.label("Names");
                ui.add(
                    egui::TextEdit::singleline(&mut self.template)
                        .desired_width(28.0 * UNIT)
                        .hint_text(imai_cull::import::DEFAULT_TEMPLATE),
                )
                .on_hover_text("{date}, {seq} and {name}; the extension is kept");
                ui.end_row();
                ui.label("");
                ui.checkbox(&mut self.date_folders, "A folder for each day");
                ui.end_row();
            });
        let example = format!(
            "{}{}.NEF",
            if self.date_folders { "2026-12-01/" } else { "" },
            render(&self.template, "2026-12-01", 1, "DSC_0001")
        );
        ui.label(
            RichText::new(format!("For example: {example}"))
                .small()
                .color(p.text2),
        );
        pick
    }

    /// Draws the window's body.
    #[allow(clippy::too_many_lines)] // one window, top to bottom
    pub fn ui(&mut self, ui: &mut Ui, ctx: &egui::Context) -> UiOut {
        let p = theme::current(ctx);
        let mut out = UiOut::default();
        let mut hide = false;
        let running = self.running();
        let asks = !matches!(self.state, State::Done(_));
        ui.add_enabled_ui(!running && asks, |ui| {
            ui.horizontal(|ui| {
                ui.selectable_value(&mut self.only, true, "Only back up");
                ui.selectable_value(&mut self.only, false, "Import to cull");
            });
            ui.label(
                RichText::new(if self.only {
                    "A card, a folder or a drive, with its own names and folders. It starts only \
                     if everything fits. Done again, only what is new is copied."
                } else {
                    "Photos renamed and filed by day, videos into a Videos folder, and anything \
                     else into Others. Then you cull the copies."
                })
                .small()
                .color(p.text2),
            );
            ui.add_space(UNIT);
            out.pick = if self.only {
                self.backup_form(ui)
            } else {
                self.import_form(ui)
            };
        });
        ui.add_space(UNIT);
        match &self.state {
            State::Ready => {
                let problem = self.problem();
                ui.horizontal(|ui| {
                    let words = if self.only { "Back up" } else { "Import" };
                    let go = ui.add_enabled(problem.is_none(), go_button(&p, words));
                    if go.clicked() {
                        self.start(ctx);
                    }
                    if let Some(why) = &problem {
                        ui.label(RichText::new(why).small().color(p.text2));
                    }
                });
                if let Some(card) = self.card.as_ref().filter(|c| is_card(c)) {
                    ui.add_space(3.0 * UNIT);
                    ui.horizontal(|ui| {
                        if ui.button("Cull from the card, without a copy").clicked() {
                            out.from_card = Some(card.clone());
                        }
                        ui.label(
                            RichText::new("Nothing is backed up then. The card is only read.")
                                .small()
                                .color(p.text2),
                        );
                    });
                }
            }
            State::Running { progress, stop, .. } => {
                #[allow(clippy::cast_precision_loss)] // a fraction for display
                let frac = if progress.bytes_total > 0 {
                    progress.bytes_done as f32 / progress.bytes_total as f32
                } else {
                    0.0
                };
                ui.add(ProgressBar::new(frac).show_percentage());
                ui.label(
                    RichText::new(format!(
                        "{} of {} files · {:.1} MB/s",
                        progress.files_done,
                        progress.files_total,
                        progress.bytes_per_sec / 1_000_000.0
                    ))
                    .small(),
                );
                if self.looked.0 > 0 {
                    ui.label(
                        RichText::new(format!(
                            "Ready to cull: faces found in {} of {} photos",
                            thousands(self.looked.0),
                            thousands(self.looked.1)
                        ))
                        .small()
                        .color(p.text2),
                    );
                }
                ui.label(
                    RichText::new(if self.of_card {
                        "Don't pull the card out while it is being read."
                    } else {
                        "Don't pull a drive out while it is being read."
                    })
                    .small()
                    .color(tokens::SUGGEST),
                );
                ui.label(
                    RichText::new(
                        "Each copy is read back and compared. When it says Verified, every file \
                         is safe.",
                    )
                    .small()
                    .color(p.text2),
                );
                ui.horizontal(|ui| {
                    if ui.button("Hide").clicked() {
                        hide = true;
                    }
                    if ui.button("Stop").clicked() {
                        stop.store(true, Ordering::Relaxed);
                    }
                });
            }
            State::Done(r) => {
                match r {
                    Ok(r) => {
                        let (text, colour) = verify_line(r);
                        ui.label(RichText::new(text).color(colour));
                        if self.links > 0 {
                            let n = thousands(self.links);
                            let text = format!("Links to other places are not copied: {n}.");
                            ui.label(RichText::new(text).small().color(p.text2));
                        }
                        for (f, why) in r.failed.iter().take(SHOWN) {
                            ui.label(
                                RichText::new(format!("{f}: {why}"))
                                    .small()
                                    .color(tokens::REJECT),
                            );
                        }
                        if r.failed.len() > SHOWN {
                            let n = thousands(r.failed.len() - SHOWN);
                            ui.label(
                                RichText::new(format!("And {n} more."))
                                    .small()
                                    .color(tokens::REJECT),
                            );
                        }
                    }
                    Err(e) => {
                        ui.label(
                            RichText::new(if self.was_only {
                                format!("No backup was made: {e}.")
                            } else {
                                format!("The import could not start: {e}.")
                            })
                            .color(tokens::REJECT),
                        );
                    }
                }
                ui.add_space(UNIT);
                let photos = r.as_ref().is_ok_and(|r| !r.photo_folders.is_empty());
                // Culling is offered once everything is safe, and not before.
                let safe = r.as_ref().is_ok_and(ImportReport::all_verified);
                let offers = photos && safe && self.of_card;
                let folder = self.imported_folder().filter(|_| r.is_ok());
                if let Some(f) = &folder {
                    ui.label(if photos {
                        "Your photos are here:"
                    } else {
                        "The files are here:"
                    });
                    ui.add(
                        egui::Label::new(RichText::new(f.display().to_string()).strong())
                            .truncate(),
                    )
                    .on_hover_text(f.display().to_string());
                    ui.add_space(UNIT);
                }
                if offers {
                    ui.label("Everything is safe. Do you want to cull them now?");
                } else if !safe {
                    ui.label("Not everything is copied yet. Done again, it goes on from here.");
                }
                ui.horizontal_wrapped(|ui| {
                    if let Some(f) = folder {
                        if offers {
                            if ui.add(go_button(&p, "Start culling")).clicked() {
                                out.open = Some(f.clone());
                            }
                            if ui
                                .button("Sort by species")
                                .on_hover_text("Without culling")
                                .clicked()
                            {
                                out.sort = Some(f.clone());
                            }
                            if ui.button("Choose another folder…").clicked() {
                                out.choose = Some(f.clone());
                            }
                        }
                        if ui.button("Show the folder").clicked() {
                            out.show = Some(f);
                        }
                    }
                    if ui.button("Not now").clicked() {
                        out.close = true;
                    }
                    let again = if !safe {
                        "Try again"
                    } else if self.was_only {
                        "Back up another"
                    } else {
                        "Import again"
                    };
                    if ui.button(again).clicked() {
                        self.state = State::Ready;
                    }
                });
            }
        }
        self.hidden |= hide;
        out
    }
}

/// So many files that could not be copied are named.
const SHOWN: usize = 8;

/// What the worker does.
enum Plan {
    Only(BackupPlan),
    Import(ImportPlan),
}

impl Plan {
    fn card(&self) -> &Path {
        match self {
            Self::Only(p) => &p.card,
            Self::Import(p) => &p.card,
        }
    }
}

/// What a photo just copied says about itself. An XMP is none.
fn look_at(path: &Path) -> Option<Arrived> {
    let ext = path.extension()?.to_string_lossy().to_lowercase();
    if ext == "xmp" {
        return None;
    }
    let f = imai_raw::RawFile::open(path).ok()?;
    let focus = f.metadata().focus.as_ref().map(|f| (f.x, f.y));
    Some(Arrived {
        path: path.to_path_buf(),
        bytes: std::fs::metadata(path).ok()?.len(),
        focus,
    })
}

/// An import that could not look into every folder is not complete, whatever it copied: nobody
/// may empty the card on its word.
fn with_unread(mut r: ImportReport, unread: Vec<Skipped>) -> ImportReport {
    r.failed
        .extend(unread.into_iter().map(|s| (s.rel, s.reason)));
    r
}

/// The verify result, for the window and tests.
pub fn verify_line(r: &ImportReport) -> (String, egui::Color32) {
    let backup = if r.backed_up > 0 {
        format!(", and {} backed up", r.backed_up)
    } else {
        String::new()
    };
    let skipped = if r.skipped > 0 {
        format!(" {} there already, skipped.", thousands(r.skipped))
    } else {
        String::new()
    };
    let mut kinds = Vec::new();
    for (n, one, many) in [
        (r.videos, "video", "videos"),
        (r.others, "other file", "other files"),
    ] {
        if n > 0 {
            kinds.push(format!(
                "{} {}",
                thousands(n),
                if n == 1 { one } else { many }
            ));
        }
    }
    let kinds = if kinds.is_empty() {
        String::new()
    } else {
        format!(", {} among them", kinds.join(" and "))
    };
    if r.all_verified() {
        (
            format!(
                "Verified: {} {} copied and checked{kinds}{backup}.{skipped}",
                thousands(r.imported),
                if r.imported == 1 { "file" } else { "files" }
            ),
            tokens::PICK,
        )
    } else if r.stopped {
        (
            format!(
                "Stopped: {} copied and checked so far{backup}.{skipped}",
                r.imported
            ),
            tokens::SUGGEST,
        )
    } else {
        (
            format!(
                "{} could not be copied; {} copied and checked{backup}.{skipped}",
                r.failed.len(),
                r.imported
            ),
            tokens::REJECT,
        )
    }
}

fn folder_button(ui: &mut Ui, path: Option<&Path>, empty: &str) -> egui::Response {
    let text = path.map_or_else(|| empty.to_owned(), |p| p.display().to_string());
    ui.add(Button::new(RichText::new(text).small()).truncate())
}

/// A camera's card, by what is on it: also one in a drive that says it is a fixed one.
fn is_card(dir: &Path) -> bool {
    let named = dir.file_name().is_some_and(|n| n == "DCIM");
    named || dir.join("DCIM").is_dir() || imai_raw::media::is_camera_card(dir)
}

/// What the backup of a folder or a drive is called; `None` for a card.
fn own_name(dir: &Path) -> Option<String> {
    if is_card(dir) {
        return None;
    }
    let name = dir.file_name().map(|n| n.to_string_lossy().into_owned());
    // `D:\` has no name but its letter.
    let letter = || {
        let all = dir.to_string_lossy();
        let c = all.chars().find(char::is_ascii_alphanumeric);
        c.map_or_else(|| "Drive".to_owned(), |c| format!("Drive {c}"))
    };
    Some(name.unwrap_or_else(letter))
}

/// Files Windows keeps at the top of its own drive, always in use.
const SYSTEM_FILES: [&str; 4] = [
    "pagefile.sys",
    "swapfile.sys",
    "hiberfil.sys",
    "DumpStack.log.tmp",
];

/// What is there to copy.
#[derive(Debug, Default)]
pub struct Found {
    /// The files.
    pub files: Vec<ImportFile>,
    /// Folders that could not be read.
    pub unread: Vec<Skipped>,
    /// Links to other places: they are not followed.
    pub links: usize,
}

/// Everything in `dir`, in every folder, by kind. Left out: what a computer keeps on a drive for
/// itself (the bin, its index). On a card that is every name starting with a dot; in a folder of
/// the user's such a file may be theirs.
///
/// # Errors
/// If it cannot be read (pulled out, no permission): said, never taken as empty.
pub fn card_files(dir: &Path) -> Result<Found, String> {
    let listed =
        crate::library::list(dir, true).map_err(|e| format!("it could not be read: {e}"))?;
    let card = is_card(dir);
    let is_junk = |rel: &[String]| match rel {
        [one] if SYSTEM_FILES.iter().any(|s| s.eq_ignore_ascii_case(one)) => true,
        _ if card => rel.iter().any(|n| n.starts_with('.')),
        _ => rel.last().is_some_and(|n| n == ".DS_Store"),
    };
    let files = listed
        .files
        .into_iter()
        .filter(|e| !is_junk(&e.rel))
        .map(|e| ImportFile {
            kind: e.rel.last().map_or(FileKind::Other, |n| kind_of(n)),
            path: e.rel.iter().fold(dir.to_path_buf(), |p, c| p.join(c)),
            bytes: e.bytes,
        })
        .collect();
    Ok(Found {
        files,
        unread: listed.unread,
        links: listed.links,
    })
}

/// What a file on a card is, by its extension.
fn kind_of(name: &str) -> FileKind {
    let ext = name
        .rsplit_once('.')
        .map(|(_, x)| x.to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        e if imai_raw::RAW_EXTENSIONS.contains(&e) => FileKind::Photo,
        "jpg" | "jpeg" | "jpe" | "xmp" => FileKind::Photo,
        "mov" | "mp4" | "m4v" | "mts" | "m2ts" | "avi" | "mkv" | "mxf" | "3gp" | "nev" | "r3d"
        | "braw" | "crm" => FileKind::Video,
        _ => FileKind::Other,
    }
}

/// A photo's capture date (`YYYY-MM-DD`), read into memory as on a card.
fn capture_date(p: &Path) -> Option<String> {
    let f = imai_raw::RawFile::open_with(p, imai_raw::ReadMode::Copied).ok()?;
    let t = f.inspection().metadata.captured.as_ref()?;
    Some(format!("{:04}-{:02}-{:02}", t.year, t.month, t.day))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)] // tests
mod tests {
    use super::*;

    #[test]
    fn a_card_that_could_not_be_read_to_the_end_is_never_called_verified() {
        let r = ImportReport {
            imported: 812,
            ..ImportReport::default()
        };
        assert!(verify_line(&r).0.starts_with("Verified"));
        let missing = Skipped {
            rel: "DCIM/101NCZ_8".into(),
            reason: "folder could not be read: damaged".into(),
        };
        let r = with_unread(r, vec![missing]);
        assert!(!r.all_verified());
        assert!(verify_line(&r).0.starts_with("1 could not be copied"));
        assert_eq!(r.failed[0].0, "DCIM/101NCZ_8");
    }

    #[test]
    fn an_import_that_ended_by_itself_is_not_waited_for() {
        let mut w = ImportWindow::new(&Settings::default(), None, Arc::default());
        let (tx, rx) = mpsc::channel();
        w.state = State::Running {
            rx,
            stop: Arc::default(),
            progress: ImportProgress::default(),
        };
        w.poll();
        assert!(w.running());
        drop(tx);
        w.poll();
        assert!(!w.running() && w.report().unwrap().is_err());
    }
}
