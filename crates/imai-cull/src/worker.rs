// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! The one writer thread for an output folder. The UI sends it marks; it keeps the ledger,
//! copies and removes files, writes XMP sidecars and the session file, and reports every write
//! back. Commands are handled in order, one at a time, so two writes never race.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::Duration;

use crate::book::Marks;
use crate::ledger::{Event, Ledger, SessionDoc, SessionSettings, Source};
use crate::writer::GuardedWriter;

/// When copies are made.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum SaveMode {
    /// Each decision is copied as it is made (the default).
    #[default]
    Live,
    /// Decisions are only recorded; copies are made when the user chooses Save.
    Batch,
}

/// A command for the writer thread.
#[derive(Debug)]
pub enum Command {
    /// New marks for these photos. Copied now in [`SaveMode::Live`]; recorded only in
    /// [`SaveMode::Batch`].
    Marks(Vec<(Source, Marks)>),
    /// Make the output match the marks for all these photos now (the Save command, and any
    /// photo whose marks changed while in batch mode).
    SaveAll(Vec<Source>),
    /// Change the mode and settings.
    Settings(SaveMode, SessionSettings),
    /// Write these new files at the top of the output folder (the scorecard's CSV and JSON),
    /// each under the first free name: an existing file is never replaced.
    Export(Vec<(String, Vec<u8>)>),
}

/// Why the writer could not start: one text for the user (which may name the folders), one for
/// the log (file and folder names only, never full paths).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StartError {
    /// For the user.
    pub user: String,
    /// For the log.
    pub log: String,
}

impl std::fmt::Display for StartError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.user)
    }
}

/// What the thread reports.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Report {
    /// Something was written, found, removed or failed.
    Event(Event),
    /// A [`Command::SaveAll`] ended: every photo done, or stopped part-way.
    SaveDone {
        /// Stopped before the end.
        stopped: bool,
    },
    /// A command finished; the output matches the marks sent so far (in live mode).
    Idle,
}

/// Progress of the current command, for a progress bar.
#[derive(Debug, Default)]
pub struct Progress {
    /// Photos done.
    pub done: AtomicUsize,
    /// Photos in the current command.
    pub total: AtomicUsize,
    /// Set to stop a [`Command::SaveAll`] after the current photo.
    pub stop: AtomicBool,
}

/// The writer thread's handle. Dropping it lets the thread finish what was sent, then exit.
pub struct CullWorker {
    tx: Option<Sender<Command>>,
    rx: Receiver<Report>,
    /// Progress of the current command.
    pub progress: Arc<Progress>,
    output: PathBuf,
    join: Option<std::thread::JoinHandle<()>>,
}

impl CullWorker {
    /// Opens the output folder's session and starts its writer thread.
    ///
    /// Returns the handle and the session as it was on disk (for the UI's marks book).
    ///
    /// # Errors
    /// If the writer refuses the folders, or the session file is newer or damaged.
    pub fn start(
        input: &Path,
        output: &Path,
        mode: SaveMode,
        settings: SessionSettings,
        repaint: Arc<dyn Fn() + Send + Sync>,
    ) -> Result<(Self, SessionDoc), StartError> {
        let writer = GuardedWriter::new(input, output).map_err(|e| StartError {
            user: e.to_string(),
            log: e.log_text(),
        })?;
        let mut ledger = Ledger::open(writer.output_root(), settings).map_err(|e| StartError {
            user: e.to_string(),
            log: e.to_string(),
        })?;
        ledger.set_settings(settings);
        let doc = ledger.doc().clone();
        let (tx, crx) = mpsc::channel::<Command>();
        let (rtx, rx) = mpsc::channel::<Report>();
        let progress = Arc::new(Progress::default());
        let p = Arc::clone(&progress);
        let join = std::thread::Builder::new()
            .name("imai-cull-writer".into())
            .spawn(move || run(&writer, ledger, mode, &crx, &rtx, &p, &*repaint))
            .map_err(|e| StartError {
                user: e.to_string(),
                log: e.to_string(),
            })?;
        Ok((
            Self {
                tx: Some(tx),
                rx,
                progress,
                output: output.to_path_buf(),
                join: Some(join),
            },
            doc,
        ))
    }

    /// The output folder, as chosen.
    pub fn output(&self) -> &Path {
        &self.output
    }

    /// Sends a command. Returns `false` if the thread has stopped.
    pub fn send(&self, c: Command) -> bool {
        self.tx.as_ref().is_some_and(|tx| tx.send(c).is_ok())
    }

    /// Reports received so far.
    pub fn poll(&self) -> Vec<Report> {
        self.rx.try_iter().collect()
    }

    /// Waits until the thread has handled every command sent so far, collecting its reports.
    /// For tests and for closing.
    pub fn finish(mut self) -> Vec<Report> {
        drop(self.tx.take());
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
        self.rx.try_iter().collect()
    }

    /// Waits up to `timeout` for the next `Idle`, collecting reports on the way.
    pub fn wait_idle(&self, timeout: Duration) -> Vec<Report> {
        let mut out = Vec::new();
        let end = std::time::Instant::now() + timeout;
        while let Some(left) = end.checked_duration_since(std::time::Instant::now()) {
            match self.rx.recv_timeout(left) {
                Ok(Report::Idle) => {
                    out.push(Report::Idle);
                    break;
                }
                Ok(r) => out.push(r),
                Err(_) => break,
            }
        }
        out
    }
}

impl Drop for CullWorker {
    fn drop(&mut self) {
        drop(self.tx.take());
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
    }
}

fn run(
    w: &GuardedWriter,
    mut ledger: Ledger,
    mut mode: SaveMode,
    rx: &Receiver<Command>,
    tx: &Sender<Report>,
    progress: &Progress,
    repaint: &(dyn Fn() + Send + Sync),
) {
    let send = |e: Event| {
        let _ = tx.send(Report::Event(e));
    };
    // Leftovers of a crash or a pulled drive, from an earlier run.
    let cleaned = w.clean_stale_temps(Duration::from_mins(10));
    if cleaned > 0 {
        tracing::info!(op = "cull_start", cleaned, "removed stale temporary files");
    }
    for e in ledger.retry_orphans(w) {
        send(e);
    }
    while let Ok(cmd) = rx.recv() {
        let mut changed = false;
        match cmd {
            Command::Marks(items) => {
                progress.total.store(items.len(), Ordering::Relaxed);
                progress.done.store(0, Ordering::Relaxed);
                for (src, marks) in &items {
                    ledger.set_marks(src, *marks);
                    changed = true;
                    if mode == SaveMode::Live {
                        for e in ledger.reconcile(w, src) {
                            send(e);
                        }
                    }
                    progress.done.fetch_add(1, Ordering::Relaxed);
                }
            }
            Command::SaveAll(sources) => {
                // `stop` is cleared by the sender before it queues the save, so a Stop pressed
                // while this waited behind other commands still counts.
                progress.total.store(sources.len(), Ordering::Relaxed);
                progress.done.store(0, Ordering::Relaxed);
                for e in ledger.retry_orphans(w) {
                    send(e);
                }
                let mut stopped = false;
                let mut last_save = std::time::Instant::now();
                for (n, src) in sources.iter().enumerate() {
                    if progress.stop.load(Ordering::Relaxed) {
                        stopped = true;
                        break;
                    }
                    for e in ledger.reconcile(w, src) {
                        send(e);
                    }
                    changed = true;
                    progress.done.fetch_add(1, Ordering::Relaxed);
                    // A long save keeps the session on disk as it goes, so a crash or power
                    // cut forgets no copy already made.
                    if (n + 1) % 25 == 0 || last_save.elapsed() > Duration::from_secs(5) {
                        save_session(w, &mut ledger, &send);
                        last_save = std::time::Instant::now();
                    }
                    repaint();
                }
                if changed {
                    save_session(w, &mut ledger, &send);
                    changed = false;
                }
                let _ = tx.send(Report::SaveDone { stopped });
            }
            Command::Export(files) => {
                for (name, bytes) in files {
                    let result = w
                        .next_free(Path::new(&name))
                        .and_then(|dest| w.write_bytes(&dest, &bytes).map(|_| dest));
                    send(match result {
                        Ok(dest) => Event::Exported {
                            dest: dest.to_string_lossy().into_owned(),
                        },
                        Err(e) => Event::Failed {
                            what: name.clone(),
                            error: e.to_string(),
                        },
                    });
                }
            }
            Command::Settings(m, s) => {
                mode = m;
                if ledger.doc().settings != s {
                    ledger.set_settings(s);
                    changed = true;
                }
            }
        }
        if changed {
            save_session(w, &mut ledger, &send);
        }
        let _ = tx.send(Report::Idle);
        repaint();
    }
}

fn save_session(w: &GuardedWriter, ledger: &mut Ledger, send: &dyn Fn(Event)) {
    match ledger.save(w) {
        Ok(()) => send(Event::SessionSaved),
        Err(e) => {
            tracing::error!(op = "cull_session", error = %e.log_text());
            send(Event::Failed {
                what: crate::ledger::SESSION_FILE.to_owned(),
                error: e.log_text(),
            });
        }
    }
}
