// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! Imai's own folder chooser: the same on Windows and Linux, keyboard-driven, and never on the
//! UI thread for disk access (folder listings and the list of cards come from a worker).

use std::path::{Path, PathBuf};
use std::sync::mpsc;

/// What the chooser is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Purpose {
    /// Open a folder to cull.
    Open,
    /// Open a card (removable volumes listed first).
    Card,
    /// Choose where every shoot's keepers go.
    Home,
    /// Choose where keepers are saved.
    Save,
    /// Choose a folder for the Import window.
    Import(crate::import::Target),
    /// Add a folder to the searchable library.
    Library,
}

impl Purpose {
    /// The window title.
    pub fn title(self) -> &'static str {
        match self {
            Self::Open => "Open folder",
            Self::Card => "Open card",
            Self::Save => "Save keepers to",
            Self::Home => "Where should your keepers go?",
            Self::Import(t) => t.title(),
            Self::Library => "Add a folder to the library",
        }
    }

    /// The confirm button.
    pub fn action(self) -> &'static str {
        match self {
            Self::Open | Self::Card => "Open",
            Self::Save | Self::Home => "Save here",
            Self::Import(_) => "Use this folder",
            Self::Library => "Add",
        }
    }
}

/// A place offered in the side list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    /// Shown name.
    pub label: String,
    /// Where it goes.
    pub path: PathBuf,
    /// A removable card or drive.
    pub removable: bool,
}

/// A finished listing from the worker.
#[derive(Debug)]
pub struct Listing {
    /// The folder listed.
    pub dir: PathBuf,
    /// Its subfolders, sorted naturally.
    pub subdirs: Vec<String>,
    /// How many photo files it holds directly (RAW or JPEG), for a hint.
    pub photos: usize,
    /// Why it could not be listed.
    pub error: Option<String>,
}

/// The chooser's state; drawn by the app.
pub struct Picker {
    /// What it is for.
    pub purpose: Purpose,
    /// The folder shown.
    pub dir: PathBuf,
    /// The text in the path field.
    pub typed: String,
    /// The current listing, once it arrives.
    pub listing: Option<Listing>,
    /// Places: home, cards and drives.
    pub places: Vec<Place>,
    /// Include subfolders (Open and Card only).
    pub recursive: bool,
    /// Selected row in the subfolder list.
    pub selected: usize,
    tx: mpsc::Sender<Listing>,
    rx: mpsc::Receiver<Listing>,
    places_rx: Option<mpsc::Receiver<Vec<Place>>>,
}

impl Picker {
    /// Opens the chooser at `start` (or the home folder).
    pub fn new(purpose: Purpose, start: Option<PathBuf>, recursive: bool) -> Self {
        let (tx, rx) = mpsc::channel();
        let (ptx, prx) = mpsc::channel();
        std::thread::Builder::new()
            .name("imai-places".into())
            .spawn(move || {
                let _ = ptx.send(places());
            })
            .map_err(|e| tracing::error!(op = "list_places", error = %e, "places not listed"))
            .ok();
        let dir = start
            .filter(|p| p.is_absolute())
            .or_else(home)
            .unwrap_or_else(|| PathBuf::from("/"));
        let mut p = Self {
            purpose,
            typed: dir.to_string_lossy().into_owned(),
            dir: dir.clone(),
            listing: None,
            places: Vec::new(),
            recursive,
            selected: 0,
            tx,
            rx,
            places_rx: Some(prx),
        };
        p.go(dir);
        p
    }

    /// Shows `dir`, listing it on a worker.
    pub fn go(&mut self, dir: PathBuf) {
        self.typed = dir.to_string_lossy().into_owned();
        self.dir.clone_from(&dir);
        self.listing = None;
        self.selected = 0;
        let tx = self.tx.clone();
        std::thread::Builder::new()
            .name("imai-list".into())
            .spawn(move || {
                let _ = tx.send(list(&dir));
            })
            .map_err(|e| tracing::error!(op = "list_folder", error = %e, "folder not listed"))
            .ok();
    }

    /// Collects worker results; returns true if something changed.
    pub fn poll(&mut self) -> bool {
        let mut changed = false;
        while let Ok(l) = self.rx.try_recv() {
            if l.dir == self.dir {
                self.listing = Some(l);
                changed = true;
            }
        }
        if let Some(rx) = &self.places_rx
            && let Ok(p) = rx.try_recv()
        {
            self.places = p;
            self.places_rx = None;
            changed = true;
            // Import card: go straight to the first card, if there is one.
            if matches!(
                self.purpose,
                Purpose::Card | Purpose::Import(crate::import::Target::Card)
            ) && let Some(card) = self.places.iter().find(|p| p.removable)
            {
                let path = card.path.clone();
                self.go(path);
            }
        }
        changed
    }

    /// Up one folder.
    pub fn up(&mut self) {
        if let Some(parent) = self.dir.parent().map(Path::to_path_buf) {
            self.go(parent);
        }
    }

    /// Into the selected subfolder.
    pub fn enter_selected(&mut self) {
        let next = self
            .listing
            .as_ref()
            .and_then(|l| l.subdirs.get(self.selected))
            .map(|s| self.dir.join(s));
        if let Some(n) = next {
            self.go(n);
        }
    }
}

fn home() -> Option<PathBuf> {
    let var = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    std::env::var_os(var)
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
}

/// Lists a folder's subfolders and counts its photos (worker thread).
pub fn list(dir: &Path) -> Listing {
    match std::fs::read_dir(dir) {
        Ok(read) => {
            let mut subdirs = Vec::new();
            let mut photos = 0;
            for e in read.flatten() {
                let name = e.file_name().to_string_lossy().into_owned();
                if name.starts_with('.') {
                    continue;
                }
                match e.file_type() {
                    Ok(t) if t.is_dir() => subdirs.push(name),
                    Ok(t) if t.is_file() => {
                        let ext = name.rsplit_once('.').map(|(_, x)| x.to_ascii_lowercase());
                        if ext.is_some_and(|x| {
                            imai_raw::RAW_EXTENSIONS.contains(&x.as_str())
                                || matches!(x.as_str(), "jpg" | "jpeg")
                        }) {
                            photos += 1;
                        }
                    }
                    _ => {}
                }
            }
            subdirs.sort_by(|a, b| crate::library::natural_cmp(a, b));
            Listing {
                dir: dir.to_path_buf(),
                subdirs,
                photos,
                error: None,
            }
        }
        Err(e) => Listing {
            dir: dir.to_path_buf(),
            subdirs: Vec::new(),
            photos: 0,
            error: Some(e.to_string()),
        },
    }
}

/// Home, then cards and drives (worker thread).
fn places() -> Vec<Place> {
    let mut v = Vec::new();
    if let Some(h) = home() {
        v.push(Place {
            label: "Home".into(),
            path: h.clone(),
            removable: false,
        });
        for (label, sub) in [("Pictures", "Pictures"), ("Desktop", "Desktop")] {
            let p = h.join(sub);
            if p.is_dir() {
                v.push(Place {
                    label: label.into(),
                    path: p,
                    removable: false,
                });
            }
        }
    }
    let disks = match sysinfo::Disks::new_with_refreshed_list() {
        Ok(d) => d,
        Err(e) => {
            tracing::warn!(op = "list_drives", error = %e, "drives could not be listed");
            return v;
        }
    };
    let mut drives: Vec<Place> = disks
        .iter()
        .filter(|d| {
            let m = d.mount_point().to_string_lossy();
            // Windows: every drive. Linux: drives and cards mounted for the user, not system
            // mounts.
            cfg!(windows)
                || d.is_removable()
                || ["/media/", "/run/media/", "/mnt/"]
                    .iter()
                    .any(|p| m.starts_with(p))
        })
        .map(|d| {
            let mount = d.mount_point().to_string_lossy().into_owned();
            let name = d.name().to_string_lossy().into_owned();
            let short = d
                .mount_point()
                .file_name()
                .map_or_else(|| mount.clone(), |n| n.to_string_lossy().into_owned());
            let label = if cfg!(windows) && !name.is_empty() {
                format!("{name} ({})", mount.trim_end_matches('\\'))
            } else {
                short
            };
            Place {
                label,
                path: d.mount_point().to_path_buf(),
                removable: d.is_removable() || imai_raw::media::is_removable(d.mount_point()),
            }
        })
        .collect();
    // Cards first.
    drives.sort_by_key(|p| !p.removable);
    drives.dedup_by(|a, b| a.path == b.path);
    v.extend(drives);
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_subfolders_and_counts_photos() {
        let dir = tempfile::tempdir().unwrap();
        for d in ["DCIM", "b", ".hidden"] {
            std::fs::create_dir(dir.path().join(d)).unwrap();
        }
        for f in ["a.NEF", "b.jpg", "c.txt"] {
            std::fs::write(dir.path().join(f), b"x").unwrap();
        }
        let l = list(dir.path());
        assert_eq!(l.subdirs, vec!["b", "DCIM"]);
        assert_eq!(l.photos, 2);
        assert!(list(&dir.path().join("missing")).error.is_some());
    }
}
