// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! Opening a folder: listing and card detection on a worker, and watching a card while it is open.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::Duration;

use crate::library::{self, Library, StandaloneJpegs};
use crate::session::Pointer;

/// A folder being opened: listing and card detection on a worker.
pub struct Opening {
    rx: Receiver<Result<Opened, NotOpened>>,
    /// The folder.
    pub root: PathBuf,
}

/// Why a folder was not opened.
#[derive(Debug, PartialEq, Eq)]
pub enum NotOpened {
    /// It is on a camera's card: that is copied to the computer first, never culled itself.
    Card,
    /// It could not be read, in words.
    Failed(String),
}

/// The result of listing a folder.
pub struct Opened {
    /// The photos, naturally sorted, without metadata yet.
    pub lib: Library,
    /// The folder held no photos itself, so those in its subfolders were taken.
    pub went_deeper: bool,
    /// On removable media.
    pub removable: bool,
    /// The folder's record (marks and output folder from an earlier run), read on the worker.
    pub pointer: Pointer,
    /// The folder's saved measurements (sharpness and clipping), if any.
    pub analysis: Option<Vec<u8>>,
    /// The names given to the folder's picks, if any.
    pub names: crate::naming::Names,
}

/// The photos in `root`. A folder with none of its own, but with subfolders, is one that files
/// them by day or by card (Imai's own import does): then those are the photos meant, whatever
/// `recursive` says. The second value tells that this happened.
fn read_folder(
    root: &Path,
    recursive: bool,
    standalone: StandaloneJpegs,
) -> std::io::Result<(Library, bool)> {
    let read = |deep: bool| {
        library::list(root, deep).map(|listed| {
            let mut lib = library::build(root, listed.files, standalone);
            lib.skipped.extend(listed.unread);
            lib
        })
    };
    let lib = read(recursive)?;
    let raw_only = standalone == StandaloneJpegs::Off;
    if recursive || !lib.photos.is_empty() || !(raw_only || lib.hidden.is_empty()) {
        return Ok((lib, false));
    }
    let deep = read(true)?;
    let found = !deep.photos.is_empty() || !deep.hidden.is_empty();
    Ok(if found { (deep, true) } else { (lib, false) })
}

impl Opening {
    /// Lists `root` on a worker thread, which also takes its record from `saved`
    /// (a [`crate::storage::Store::read_later`] answer) and parses it.
    #[allow(clippy::too_many_arguments)] // most are answers the worker waits for
    pub fn start(
        root: PathBuf,
        recursive: bool,
        standalone: StandaloneJpegs,
        saved: Receiver<Option<Vec<u8>>>,
        analysis: Receiver<Option<Vec<u8>>>,
        names: Receiver<Option<Vec<u8>>>,
        free: Receiver<bool>,
        is_card: fn(&Path) -> bool,
    ) -> Self {
        let (tx, rx) = mpsc::channel();
        let r = root.clone();
        std::thread::Builder::new()
            .name("imai-open".into())
            .spawn(move || {
                if is_card(&r) {
                    let _ = tx.send(Err(NotOpened::Card));
                    return;
                }
                let removable = imai_raw::media::is_removable(&r);
                // Two windows on one folder would write over each other's marks.
                if !free.recv().unwrap_or(true) {
                    let e = "it is open in another Imai window".to_owned();
                    let _ = tx.send(Err(NotOpened::Failed(e)));
                    return;
                }
                let result = read_folder(&r, recursive, standalone)
                    .map(|(lib, went_deeper)| {
                        let saved = saved.recv().ok().flatten();
                        Opened {
                            lib,
                            went_deeper,
                            removable,
                            pointer: Pointer::parse(&r, saved.as_deref()),
                            analysis: analysis.recv().ok().flatten(),
                            names: crate::naming::Names::new(
                                &r,
                                names.recv().ok().flatten().as_deref(),
                            ),
                        }
                    })
                    .map_err(|e| {
                        tracing::error!(op = "open_folder", error = %e, "folder could not be listed");
                        NotOpened::Failed(e.to_string())
                    });
                let _ = tx.send(result);
            })
            .map_err(|e| tracing::error!(op = "open_folder", error = %e, "worker not started"))
            .ok();
        Self { rx, root }
    }

    /// The listing, once done.
    pub fn poll(&self) -> Option<Result<Opened, NotOpened>> {
        match self.rx.try_recv() {
            Ok(r) => Some(r),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(Err(NotOpened::Failed(
                "reading it stopped unexpectedly".to_owned(),
            ))),
        }
    }
}

/// Watches a card's folder once a second on a worker; sends `false` when it goes, `true` when
/// it is back. Stops when the viewer is dropped.
pub(super) fn watch(root: PathBuf, ctx: egui::Context) -> Receiver<bool> {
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
