// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! Imai's own folder chooser: the same on Windows and Linux, keyboard-driven, and never on the
//! UI thread for disk access (folder listings and the list of cards come from a worker).

use std::path::{Path, PathBuf};
use std::sync::mpsc;

use imai_cull::{CullError, GuardedWriter};

/// What the chooser is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Purpose {
    /// Open a folder to cull.
    Open,
    /// Open a folder only to sort it by species.
    Sort,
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
            Self::Sort => "Sort a folder by species",
            Self::Save => "Save keepers to",
            Self::Home => "Where should your keepers go?",
            Self::Import(t) => t.title(),
            Self::Library => "Add a folder to the library",
        }
    }

    /// The confirm button.
    pub fn action(self) -> &'static str {
        match self {
            Self::Open => "Open",
            Self::Sort => "Sort this folder",
            Self::Save | Self::Home => "Save here",
            Self::Import(_) => "Use this folder",
            Self::Library => "Add",
        }
    }

    /// Folders can be made and renamed here: where photos go, never where they come from.
    pub fn arranges(self) -> bool {
        use crate::import::Target;
        match self {
            Self::Save
            | Self::Home
            | Self::Import(Target::Working | Target::Backup | Target::Keep) => true,
            Self::Open | Self::Sort | Self::Library | Self::Import(Target::Card) => false,
        }
    }
}

/// A folder being given a name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Naming {
    /// The folder that gets another name; `None`: a new one.
    pub folder: Option<String>,
    /// The name typed so far.
    pub text: String,
    /// The field has yet to take the keyboard.
    pub fresh: bool,
}

/// What a worker did to a folder: what it was, if it was renamed, and what it is now.
pub type Arranged = (Option<PathBuf>, PathBuf);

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
    /// Include subfolders (Open only).
    pub recursive: bool,
    /// Selected row in the subfolder list.
    pub selected: usize,
    /// The row was chosen by the user: the confirm button means that folder, not the one shown.
    pub picked: bool,
    /// A folder being made or renamed.
    pub naming: Option<Naming>,
    /// Why that did not work.
    pub refused: Option<String>,
    /// Folders gone through, to go back to.
    pub back: Vec<PathBuf>,
    /// To be selected once it is listed.
    find: Option<String>,
    /// It began at a folder chosen before.
    started: bool,
    arranging: Option<mpsc::Receiver<Result<Arranged, String>>>,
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
        let started = start.is_some();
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
            picked: false,
            naming: None,
            refused: None,
            back: Vec::new(),
            find: None,
            started,
            arranging: None,
            tx,
            rx,
            places_rx: Some(prx),
        };
        p.show(dir);
        p
    }

    /// Shows `dir`; Back returns to the one shown now.
    pub fn go(&mut self, dir: PathBuf) {
        if dir != self.dir {
            self.back.push(self.dir.clone());
        }
        self.show(dir);
    }

    /// The folder shown before.
    pub fn go_back(&mut self) {
        if let Some(dir) = self.back.pop() {
            self.show(dir);
        }
    }

    fn show(&mut self, dir: PathBuf) {
        self.typed = dir.to_string_lossy().into_owned();
        self.dir.clone_from(&dir);
        self.listing = None;
        self.selected = 0;
        self.picked = false;
        self.naming = None;
        self.refused = None;
        self.find = None;
        self.list_on_worker(dir);
    }

    /// Lists the folder shown again (something may have changed it), keeping the selection.
    pub fn refresh(&mut self) {
        if self.find.is_none() && self.picked {
            self.find = self.selected_name();
        }
        self.list_on_worker(self.dir.clone());
    }

    /// The selected subfolder's name.
    pub fn selected_name(&self) -> Option<String> {
        self.listing.as_ref()?.subdirs.get(self.selected).cloned()
    }

    /// The folder the confirm button means: the subfolder the user selected, or the one shown.
    pub fn chosen(&self) -> PathBuf {
        match self.selected_name() {
            Some(name) if self.picked => self.dir.join(name),
            _ => self.dir.clone(),
        }
    }

    /// Asks for the name of a new folder, or another for the selected one.
    pub fn ask_name(&mut self, new: bool) {
        self.refused = None;
        let folder = if new { None } else { self.selected_name() };
        if new || folder.is_some() {
            self.naming = Some(Naming {
                text: folder.clone().unwrap_or_default(),
                folder,
                fresh: true,
            });
        }
    }

    /// A folder is being made or renamed on a worker.
    pub fn is_arranging(&self) -> bool {
        self.arranging.is_some()
    }

    /// Makes or renames the folder as typed, on a worker. `reading` are the folders photos are
    /// read from, `in_use` those Imai writes to: those stay as they are.
    pub fn arrange(&mut self, reading: Vec<PathBuf>, in_use: Vec<PathBuf>) {
        let Some(n) = &self.naming else { return };
        let name = n.text.trim().to_owned();
        if self.is_arranging() || !self.purpose.arranges() {
            return;
        }
        if n.folder.as_ref() == Some(&name) {
            self.naming = None; // the same name
            return;
        }
        let (dir, old) = (self.dir.clone(), n.folder.clone());
        let cards: Vec<PathBuf> = self
            .places
            .iter()
            .filter(|p| p.removable)
            .map(|p| p.path.clone())
            .collect();
        let (tx, rx) = mpsc::channel();
        let started = std::thread::Builder::new()
            .name("imai-folder".into())
            .spawn(move || {
                let mut reading = reading;
                // A camera's card, whether or not it is open; not every external drive.
                reading.extend(cards.into_iter().filter(|c| c.join("DCIM").is_dir()));
                let r = match old {
                    None => GuardedWriter::new_folder(&dir, &name, &reading).map(|new| (None, new)),
                    Some(old) => {
                        let old = dir.join(old);
                        GuardedWriter::rename_folder(&old, &name, &reading, &in_use)
                            .map(|new| (Some(old), new))
                    }
                };
                let _ = tx.send(r.map_err(|e| in_words(&e, &name)));
            });
        match started {
            Ok(_) => self.arranging = Some(rx),
            Err(e) => self.refused = Some(format!("That could not be done: {e}")),
        }
    }

    /// Takes in what the worker did to a folder, if it is done.
    pub fn arranged(&mut self) -> Option<Arranged> {
        let r = match self.arranging.as_ref()?.try_recv() {
            Ok(r) => r,
            Err(mpsc::TryRecvError::Empty) => return None,
            Err(mpsc::TryRecvError::Disconnected) => Err("That could not be done.".to_owned()),
        };
        self.arranging = None;
        match r {
            Ok(done) => {
                self.naming = None;
                self.refused = None;
                self.find = done.1.file_name().map(|n| n.to_string_lossy().into_owned());
                self.refresh();
                Some(done)
            }
            Err(why) => {
                // The field takes the keyboard back, for another name.
                if let Some(n) = &mut self.naming {
                    n.fresh = true;
                }
                self.refused = Some(why);
                None
            }
        }
    }

    fn list_on_worker(&mut self, dir: PathBuf) {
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
                self.select_again();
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
            if self.purpose == Purpose::Import(crate::import::Target::Card)
                && !self.started
                && let Some(card) = self.places.iter().find(|p| p.removable)
            {
                let path = card.path.clone();
                self.go(path);
            }
        }
        changed
    }

    /// After a new listing: the folder to be found, or the row that is still there.
    fn select_again(&mut self) {
        let subdirs = self.listing.as_ref().map_or(&[][..], |l| &l.subdirs);
        if let Some(name) = self.find.take() {
            let at = subdirs.iter().position(|s| *s == name);
            self.picked = at.is_some();
            self.selected = at.unwrap_or(0);
        }
        if self.selected >= subdirs.len() {
            self.selected = 0;
            self.picked = false;
        }
    }

    /// Selects a row.
    pub fn select(&mut self, i: usize) {
        self.selected = i;
        self.picked = true;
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

/// Why a folder was not made or renamed, as the chooser says it.
fn in_words(e: &CullError, name: &str) -> String {
    match e {
        CullError::BadDestination(_) if name.is_empty() => "Type a name.".to_owned(),
        CullError::BadDestination(_) => "Windows does not allow that name. Leave out \\ / : * ? \" < > | and a dot or space at the \
             end."
            .to_owned(),
        CullError::Exists(_) => format!("There is a “{name}” here already."),
        CullError::ReadOnly(_) => {
            "Your photos are read from here. Imai changes nothing on a card or in the folder \
             you cull."
                .to_owned()
        }
        CullError::InUse(_) => {
            "This folder is in use for this cull. Rename it when the cull is done.".to_owned()
        }
        CullError::Io { source, .. } => format!("That could not be done: {source}"),
        other => other.log_text(),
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
        // Windows keeps these in OneDrive on many computers, instead of or beside the user's own.
        let cloud = std::env::var_os("OneDrive")
            .map(PathBuf::from)
            .filter(|p| cfg!(windows) && p.is_dir());
        for label in ["Pictures", "Desktop", "Documents", "Downloads"] {
            let clouds = cloud
                .as_ref()
                .map(|c| (c.join(label), format!("{label} (OneDrive)")));
            for (path, label) in [Some((h.join(label), label.to_owned())), clouds]
                .into_iter()
                .flatten()
            {
                if path.is_dir() {
                    v.push(Place {
                        label,
                        path,
                        removable: false,
                    });
                }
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
