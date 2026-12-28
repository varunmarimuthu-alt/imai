// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! The Import window: copy a card's photos to a working folder (and a backup), renamed and
//! filed by date, verified, with progress and speed. The work is [`imai_cull::import`] on a
//! worker thread; the window only reads its progress.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};

use egui::{Button, ProgressBar, RichText, Ui};
use imai_cull::import::{
    ImportFile, ImportPlan, ImportProgress, ImportReport, check_template, render,
};

use crate::library::Skipped;
use crate::settings::Settings;
use crate::theme::{self, UNIT, tokens};

/// Which folder the chooser is picking for the Import window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    /// The card to import from.
    Card,
    /// The working folder.
    Working,
    /// The backup folder.
    Backup,
}

impl Target {
    /// The chooser's title.
    pub fn title(self) -> &'static str {
        match self {
            Self::Card => "Import from",
            Self::Working => "Import to",
            Self::Backup => "Back up to",
        }
    }
}

enum Msg {
    Progress(ImportProgress),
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
}

/// The Import window's state.
pub struct ImportWindow {
    /// The card.
    pub card: Option<PathBuf>,
    /// The working folder.
    pub working: Option<PathBuf>,
    /// The backup folder.
    pub backup: Option<PathBuf>,
    /// Make a backup.
    pub backup_on: bool,
    /// Renaming template.
    pub template: String,
    /// File into date folders.
    pub date_folders: bool,
    state: State,
}

impl ImportWindow {
    /// The window, filled from the settings; `card` is the open folder if it is a card.
    pub fn new(s: &Settings, card: Option<PathBuf>) -> Self {
        Self {
            card,
            working: s.import_working.clone().map(PathBuf::from),
            backup: s.import_backup.clone().map(PathBuf::from),
            backup_on: s.import_backup_on,
            template: s.import_template.clone(),
            date_folders: s.import_date_folders,
            state: State::Ready,
        }
    }

    /// Keeps the choices in the settings.
    pub fn remember(&self, s: &mut Settings) {
        let text = |p: &Option<PathBuf>| p.as_ref().map(|p| p.to_string_lossy().into_owned());
        s.import_working = text(&self.working);
        s.import_backup = text(&self.backup);
        s.import_backup_on = self.backup_on;
        s.import_template.clone_from(&self.template);
        s.import_date_folders = self.date_folders;
    }

    /// Where the chooser starts for a target.
    pub fn start_for(&self, t: Target) -> Option<PathBuf> {
        match t {
            Target::Card => self.card.clone(),
            Target::Working => self.working.clone(),
            Target::Backup => self.backup.clone(),
        }
    }

    /// Sets a folder chosen in the chooser.
    pub fn set_folder(&mut self, t: Target, dir: PathBuf) {
        match t {
            Target::Card => self.card = Some(dir),
            Target::Working => self.working = Some(dir),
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
                if let Msg::Done(r) = m {
                    self.state = State::Done(r);
                    return;
                }
            }
        }
    }

    /// Takes in progress from the worker.
    pub fn poll(&mut self) {
        let State::Running { rx, progress, .. } = &mut self.state else {
            return;
        };
        let mut done = None;
        loop {
            match rx.try_recv() {
                Ok(Msg::Progress(p)) => *progress = p,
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
            self.state = State::Done(r);
        }
    }

    /// Why the import cannot start yet, if it cannot.
    pub fn problem(&self) -> Option<String> {
        if self.card.is_none() {
            return Some("Choose the card to import from.".into());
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
    pub fn start(&mut self, ctx: &egui::Context) {
        if self.problem().is_some() || self.running() {
            return;
        }
        let (Some(card), Some(working)) = (self.card.clone(), self.working.clone()) else {
            return;
        };
        let plan = ImportPlan {
            card,
            working,
            backup: if self.backup_on {
                self.backup.clone()
            } else {
                None
            },
            template: self.template.clone(),
            date_folders: self.date_folders,
        };
        let (tx, rx) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let s = Arc::clone(&stop);
        let c = ctx.clone();
        let spawned = std::thread::Builder::new()
            .name("imai-import".into())
            .spawn(move || {
                let (files, unread) = match card_files(&plan.card) {
                    Ok(f) => f,
                    Err(e) => {
                        let _ = tx.send(Msg::Done(Err(e)));
                        c.request_repaint();
                        return;
                    }
                };
                let ptx = tx.clone();
                let pc = c.clone();
                let r = imai_cull::import::import(
                    &plan,
                    &files,
                    &capture_date,
                    &mut |p| {
                        let _ = ptx.send(Msg::Progress(p));
                        pc.request_repaint();
                    },
                    &s,
                )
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

    /// Draws the window's body.
    #[allow(clippy::too_many_lines)] // one window, top to bottom
    pub fn ui(&mut self, ui: &mut Ui, ctx: &egui::Context) -> UiOut {
        let p = theme::current(ctx);
        let mut out = UiOut::default();
        ui.set_width(52.0 * UNIT);
        let running = self.running();
        ui.add_enabled_ui(!running, |ui| {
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
                            out.pick = Some(t);
                        }
                        ui.end_row();
                    }
                    ui.checkbox(&mut self.backup_on, "Backup");
                    ui.add_enabled_ui(self.backup_on, |ui| {
                        if folder_button(ui, self.backup.as_deref(), "Choose…").clicked() {
                            out.pick = Some(Target::Backup);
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
        });
        ui.add_space(UNIT);
        match &self.state {
            State::Ready => {
                let problem = self.problem();
                ui.horizontal(|ui| {
                    let go = ui.add_enabled(problem.is_none(), Button::new("Import"));
                    if go.clicked() {
                        self.start(ctx);
                    }
                    if let Some(why) = &problem {
                        ui.label(RichText::new(why).small().color(p.text2));
                    }
                });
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
                        "{} of {} files · {:.1} MB/s · every copy read back and checked",
                        progress.files_done,
                        progress.files_total,
                        progress.bytes_per_sec / 1_000_000.0
                    ))
                    .small(),
                );
                ui.label(
                    RichText::new("Don't pull the card out while it is being read.")
                        .small()
                        .color(tokens::SUGGEST),
                );
                if ui.button("Stop after this file").clicked() {
                    stop.store(true, Ordering::Relaxed);
                }
            }
            State::Done(r) => {
                match r {
                    Ok(r) => {
                        let (text, colour) = verify_line(r);
                        ui.label(RichText::new(text).color(colour));
                        for (f, why) in &r.failed {
                            ui.label(
                                RichText::new(format!("{f}: {why}"))
                                    .small()
                                    .color(tokens::REJECT),
                            );
                        }
                    }
                    Err(e) => {
                        ui.label(
                            RichText::new(format!("The import could not start: {e}"))
                                .color(tokens::REJECT),
                        );
                    }
                }
                ui.horizontal(|ui| {
                    if let Some(w) = &self.working
                        && ui.button("Cull the imported photos").clicked()
                    {
                        out.open = Some(w.clone());
                    }
                    if ui.button("Import again").clicked() {
                        self.state = State::Ready;
                    }
                });
            }
        }
        out
    }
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
        format!(" {} already imported, skipped.", r.skipped)
    } else {
        String::new()
    };
    if r.all_verified() {
        (
            format!(
                "Verified: {} {} copied and checked{backup}.{skipped}",
                r.imported,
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
                "{} could not be imported; {} copied and checked{backup}.{skipped}",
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

/// Photos and sidecars on the card (RAW, JPEG, XMP), in every folder, and the folders that
/// could not be read.
///
/// # Errors
/// If the card cannot be read (pulled out, no permission): said, never taken as empty.
pub fn card_files(card: &Path) -> Result<(Vec<ImportFile>, Vec<Skipped>), String> {
    let listed =
        crate::library::list(card, true).map_err(|e| format!("the card could not be read: {e}"))?;
    let files = listed
        .files
        .into_iter()
        .filter(|e| {
            let ext = e
                .rel
                .last()
                .and_then(|n| n.rsplit_once('.'))
                .map(|(_, x)| x.to_ascii_lowercase())
                .unwrap_or_default();
            !e.rel.last().is_some_and(|n| n.starts_with('.'))
                && (imai_raw::RAW_EXTENSIONS.contains(&ext.as_str())
                    || matches!(ext.as_str(), "jpg" | "jpeg" | "jpe" | "xmp"))
        })
        .map(|e| ImportFile {
            path: e.rel.iter().fold(card.to_path_buf(), |p, c| p.join(c)),
            bytes: e.bytes,
        })
        .collect();
    Ok((files, listed.unread))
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
        assert!(verify_line(&r).0.starts_with("1 could not be imported"));
        assert_eq!(r.failed[0].0, "DCIM/101NCZ_8");
    }

    #[test]
    fn an_import_that_ended_by_itself_is_not_waited_for() {
        let mut w = ImportWindow::new(&Settings::default(), None);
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
