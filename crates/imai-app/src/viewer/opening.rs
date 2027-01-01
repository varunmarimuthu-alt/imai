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
    /// It is a card the user wants to cull from.
    pub from_card: bool,
}

/// What to do about a camera's card.
#[derive(Clone, Copy)]
pub enum Card {
    /// If the folder is on one, as this tells, the user is asked first.
    Ask(fn(&Path) -> bool),
    /// It is one, and the user wants to cull from it.
    Agreed,
}

/// Why a folder was not opened.
#[derive(Debug, PartialEq, Eq)]
pub enum NotOpened {
    /// It is on a camera's card: the user is told first what culling from one means.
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
/// them by day or by card: then those are the photos meant, whatever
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
        card: Card,
    ) -> Self {
        let (tx, rx) = mpsc::channel();
        let r = root.clone();
        std::thread::Builder::new()
            .name("imai-open".into())
            .spawn(move || {
                let agreed = matches!(card, Card::Agreed);
                if matches!(card, Card::Ask(is_card) if is_card(&r)) {
                    let _ = tx.send(Err(NotOpened::Card));
                    return;
                }
                // Some readers say they are fixed drives, but the card can be taken out of them.
                let removable = agreed || imai_raw::media::is_removable(&r);
                // Two windows on one folder would write over each other's marks.
                if !free.recv().unwrap_or(true) {
                    let e = "it is open in another Imai window".to_owned();
                    let _ = tx.send(Err(NotOpened::Failed(e)));
                    return;
                }
                let result = read_folder(&r, recursive, standalone)
                    .map(|(lib, went_deeper)| {
                        let saved = saved.recv().ok().flatten();
                        let mut pointer = Pointer::parse(&r, saved.as_deref());
                        let names = names.recv().ok().flatten();
                        let mut names = crate::naming::Names::new(&r, names.as_deref());
                        if removable {
                            let all = lib.photos.iter().chain(&lib.hidden);
                            let ids = all.map(crate::session::photo_id).collect();
                            if pointer.for_card(&ids, |id| is_there(&r, id)) {
                                tracing::info!(op = "open_folder", "another card than the last time");
                                names.another_card();
                            }
                        }
                        Opened {
                            lib,
                            went_deeper,
                            removable,
                            pointer,
                            analysis: analysis.recv().ok().flatten(),
                            names,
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
        let from_card = matches!(card, Card::Agreed);
        Self {
            rx,
            root,
            from_card,
        }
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

/// Whether the photo filed under `id` is in `root`, as it was.
fn is_there(root: &Path, id: &str) -> bool {
    let file = root.join(imai_cull::book::rel_of(id));
    std::fs::metadata(file).is_ok_and(|m| m.is_file() && id.ends_with(&format!("|{}", m.len())))
}

/// Watches a card's folder once a second on a worker; sends `false` when it goes, `true` when
/// it is back: this card, with one of `photos` on it, not another one in its place. Stops when the
/// viewer is dropped.
pub(super) fn watch(root: PathBuf, photos: Vec<String>, ctx: egui::Context) -> Receiver<bool> {
    let (tx, rx) = mpsc::channel();
    std::thread::Builder::new()
        .name("imai-watch-card".into())
        .spawn(move || {
            let mut present = true;
            loop {
                std::thread::sleep(Duration::from_secs(1));
                let mut now = root.exists();
                if now && !present {
                    now = photos.is_empty() || photos.iter().any(|id| is_there(&root, id));
                }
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
