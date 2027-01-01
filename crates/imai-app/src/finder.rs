// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! Searching the user's photo library in their own words ([`imai_id::search`]).
//!
//! The library is the folders the user adds; nothing else is looked at. Each photo is read once,
//! on a worker thread (`imai-library`) that waits while the user culls, and what is kept of it is
//! 512 small numbers, what the animal does, and its path within the folder
//! (`search/search-<hash>.bin` in Imai's settings folder). Photos are only read. A search asks
//! the same thread, so the window never waits.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use imai_id::image::Rgb;
use imai_id::search::{DIMS, Doing, SearchModel, likeness, packed};
use imai_raw::{RawFile, ReadMode, RgbImage};

use crate::library::{self, StandaloneJpegs};
use crate::naming::ModelsFrom;
use crate::storage::{Reader, Store};

const FOLDER: &str = "search";
const MAGIC: &[u8; 8] = b"IMAISRC1";
/// The most photos a search shows.
pub const MOST: usize = 60;
/// What a word of the search that is in a photo's folder or name counts for, beside what the
/// photo shows. Species folders make "kingfisher in flight" work.
const WORD: f32 = 0.10;

/// A photo in the library.
#[derive(Debug, Clone, PartialEq)]
struct Item {
    /// Its path within the folder, `/`-separated.
    rel: String,
    bytes: u64,
    /// What the animal does ([`Doing::bit`]).
    doing: u8,
    numbers: Vec<i8>,
}

/// A folder of the library.
#[derive(Debug, Clone, Default)]
struct Shelf {
    root: PathBuf,
    /// The model its numbers came from.
    model: String,
    items: Vec<Item>,
    /// Photos in the folder, once listed.
    all: Option<usize>,
    /// Why it could not be listed.
    problem: Option<String>,
    /// Not kept yet.
    dirty: bool,
}

impl Shelf {
    fn file(root: &Path) -> String {
        let h = xxhash_rust::xxh3::xxh3_64(root.to_string_lossy().as_bytes());
        format!("search-{h:016x}.bin")
    }

    fn to_bytes(&self) -> Vec<u8> {
        let mut out = MAGIC.to_vec();
        let text = |out: &mut Vec<u8>, s: &str| {
            out.extend(u32::try_from(s.len()).unwrap_or(0).to_le_bytes());
            out.extend(s.as_bytes());
        };
        text(&mut out, &self.root.to_string_lossy());
        text(&mut out, &self.model);
        for i in &self.items {
            text(&mut out, &i.rel);
            out.extend(i.bytes.to_le_bytes());
            out.push(i.doing);
            out.extend(i.numbers.iter().map(|v| v.cast_unsigned()));
        }
        out
    }

    /// `None` if it is damaged or belongs to another folder.
    fn from_bytes(root: &Path, bytes: &[u8]) -> Option<Self> {
        let mut rest = bytes.strip_prefix(MAGIC)?;
        let take = |rest: &mut &[u8], n: usize| -> Option<Vec<u8>> {
            let (a, b) = rest.split_at_checked(n)?;
            *rest = b;
            Some(a.to_vec())
        };
        let text = |rest: &mut &[u8]| -> Option<String> {
            let n = u32::from_le_bytes(take(rest, 4)?.try_into().ok()?);
            String::from_utf8(take(rest, usize::try_from(n).ok()?)?).ok()
        };
        if text(&mut rest)? != root.to_string_lossy() {
            return None;
        }
        let model = text(&mut rest)?;
        let mut items = Vec::new();
        while !rest.is_empty() {
            items.push(Item {
                rel: text(&mut rest)?,
                bytes: u64::from_le_bytes(take(&mut rest, 8)?.try_into().ok()?),
                doing: *take(&mut rest, 1)?.first()?,
                numbers: take(&mut rest, DIMS)?
                    .iter()
                    .map(|v| v.cast_signed())
                    .collect(),
            });
        }
        Some(Self {
            root: root.to_path_buf(),
            model,
            items,
            ..Self::default()
        })
    }
}

/// A photo found.
#[derive(Debug, Clone, PartialEq)]
pub struct Hit {
    /// The photo.
    pub path: PathBuf,
    /// Its path within its library folder, for the user.
    pub rel: String,
    /// What the animal does.
    pub doing: u8,
    /// How well it fits, to order by.
    pub score: f32,
}

/// What to look for.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Question {
    /// In the user's words; may be empty when `doing` is not.
    pub text: String,
    /// Only photos in which the animal does all of this ([`Doing::bit`]s).
    pub doing: u8,
}

enum Ask {
    Folders(Vec<PathBuf>),
    Find(Question),
}

enum Msg {
    /// The model is there, and tells these of [`Doing`].
    Ready(u8),
    Found(Question, Vec<Hit>),
    Problem(String),
    /// Something changed in the folders.
    Changed,
    /// A folder's record to keep.
    Keep(String, Vec<u8>),
}

struct Worker {
    ask: Sender<Ask>,
    rx: Receiver<Msg>,
    shared: Arc<Shared>,
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Relaxed);
    }
}

#[derive(Default)]
struct Shared {
    stop: AtomicBool,
    hold: AtomicBool,
    /// The window is open: its counts are kept up to date.
    watched: AtomicBool,
    shelves: Mutex<Vec<Shelf>>,
}

impl Shared {
    fn shelves(&self) -> std::sync::MutexGuard<'_, Vec<Shelf>> {
        self.shelves.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// How far a folder has been read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reading {
    /// The folder.
    pub root: PathBuf,
    /// Photos read.
    pub done: usize,
    /// Photos in it, once known.
    pub all: Option<usize>,
    /// Why it could not be read.
    pub problem: Option<String>,
}

/// The library, as the window sees it.
#[derive(Default)]
pub struct Search {
    worker: Option<Worker>,
    folders: Vec<PathBuf>,
    /// Why there is no searching, if there is none.
    pub problem: Option<String>,
    /// The answer to the last question.
    pub found: Option<(Question, Vec<Hit>)>,
    asked: Option<Question>,
    /// Which of [`Doing`] can be told, once the model is there.
    pub tells: Option<u8>,
    /// The found photos' pictures, once decoded.
    pub pictures: HashMap<PathBuf, Option<egui::TextureHandle>>,
    picture_rx: Option<Receiver<(PathBuf, Option<RgbImage>)>>,
}

impl Search {
    /// Makes the library these folders, and looks for photos that are new in them. Starts the
    /// worker with the first one.
    pub fn set_folders(
        &mut self,
        folders: &[PathBuf],
        models: &ModelsFrom,
        store: &Store,
        repaint: Arc<dyn Fn() + Send + Sync>,
    ) {
        for gone in self.folders.iter().filter(|f| !folders.contains(f)) {
            // Nothing is kept of a folder the user took out.
            store.save(Some(FOLDER), &Shelf::file(gone), Vec::new());
        }
        self.folders = folders.to_vec();
        if self.worker.is_none() && !folders.is_empty() {
            self.worker = start(models, store.reader(), repaint);
        }
        if let Some(w) = &self.worker {
            let _ = w.ask.send(Ask::Folders(folders.to_vec()));
        }
        // What was found may be in a folder taken out.
        self.asked = None;
        self.found = None;
    }

    /// Whether it was started, that is whether the user opened the search window.
    pub fn is_started(&self) -> bool {
        self.worker.is_some()
    }

    /// Keeps what was read since the last time (Imai is closing).
    pub fn finish(&mut self, store: &Store) {
        let Some(w) = self.worker.take() else { return };
        w.shared.stop.store(true, Ordering::Relaxed);
        for f in w.shared.shelves().iter_mut().filter(|f| f.dirty) {
            f.dirty = false;
            store.save(Some(FOLDER), &Shelf::file(&f.root), f.to_bytes());
        }
    }

    /// Whether the reading waits for the user's culling.
    pub fn is_held(&self) -> bool {
        self.worker
            .as_ref()
            .is_some_and(|w| w.shared.hold.load(Ordering::Relaxed))
    }

    /// Makes the reading wait while the user culls; `watched` while the window is open.
    pub fn hold(&self, on: bool, watched: bool) {
        if let Some(w) = &self.worker {
            w.shared.hold.store(on, Ordering::Relaxed);
            w.shared.watched.store(watched, Ordering::Relaxed);
        }
    }

    /// Looks for something; the answer comes to [`Search::found`].
    pub fn ask(&mut self, q: Question) {
        if q.text.trim().is_empty() && q.doing == 0 {
            self.found = None;
            self.asked = None;
            return;
        }
        if self.asked.as_ref() == Some(&q) {
            return;
        }
        self.asked = Some(q.clone());
        if let Some(w) = &self.worker {
            let _ = w.ask.send(Ask::Find(q));
        }
    }

    /// Whether an answer is on its way.
    pub fn is_looking(&self) -> bool {
        self.asked.is_some() && self.found.as_ref().map(|f| &f.0) != self.asked.as_ref()
    }

    /// How far each folder has been read.
    pub fn reading(&self) -> Vec<Reading> {
        let Some(w) = &self.worker else {
            return Vec::new();
        };
        w.shared
            .shelves()
            .iter()
            .map(|s| Reading {
                root: s.root.clone(),
                done: s.items.len(),
                all: s.all,
                problem: s.problem.clone(),
            })
            .collect()
    }

    /// Takes in what the worker has done, and keeps its records.
    pub fn poll(&mut self, ctx: &egui::Context, store: &Store) {
        self.take_pictures(ctx);
        let Some(w) = &self.worker else { return };
        loop {
            match w.rx.try_recv() {
                Ok(Msg::Found(q, hits)) => {
                    if self.asked.as_ref() == Some(&q) {
                        let wanted: Vec<PathBuf> = hits.iter().map(|h| h.path.clone()).collect();
                        self.pictures.retain(|p, _| wanted.contains(p));
                        let c = ctx.clone();
                        self.picture_rx = decode(
                            wanted
                                .into_iter()
                                .filter(|p| !self.pictures.contains_key(p))
                                .collect(),
                            move || c.request_repaint(),
                        );
                        self.found = Some((q, hits));
                    }
                }
                Ok(Msg::Problem(why)) => self.problem = Some(why),
                Ok(Msg::Ready(tells)) => self.tells = Some(tells),
                Ok(Msg::Changed) => {}
                Ok(Msg::Keep(name, bytes)) => store.save(Some(FOLDER), &name, bytes),
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => {
                    self.worker = None;
                    return;
                }
            }
        }
    }

    fn take_pictures(&mut self, ctx: &egui::Context) {
        let Some(rx) = &self.picture_rx else { return };
        loop {
            match rx.try_recv() {
                Ok((path, img)) => {
                    let t = img.map(|img| {
                        let size = [img.width as usize, img.height as usize];
                        ctx.load_texture(
                            "library-photo",
                            egui::ColorImage::from_rgb(size, &img.pixels),
                            egui::TextureOptions::LINEAR,
                        )
                    });
                    self.pictures.insert(path, t);
                }
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => {
                    self.picture_rx = None;
                    return;
                }
            }
        }
    }
}

/// The size found photos are shown at, at most.
const PICTURE: (u32, u32) = (320, 240);

/// Decodes pictures on a worker thread, until the answer is no longer wanted.
fn decode(
    paths: Vec<PathBuf>,
    repaint: impl Fn() + Send + 'static,
) -> Option<Receiver<(PathBuf, Option<RgbImage>)>> {
    let (tx, rx) = mpsc::channel();
    std::thread::Builder::new()
        .name("imai-library-pictures".into())
        .spawn(move || {
            for p in paths {
                let img = RawFile::open_with(&p, ReadMode::Copied)
                    .and_then(|f| f.decode_thumbnail(PICTURE))
                    .ok();
                if tx.send((p, img)).is_err() {
                    return;
                }
                repaint();
            }
        })
        .map_err(|e| tracing::error!(op = "library", error = %e, "pictures not decoded"))
        .ok()?;
    Some(rx)
}

fn start(
    models: &ModelsFrom,
    read: Reader,
    repaint: Arc<dyn Fn() + Send + Sync>,
) -> Option<Worker> {
    let (ask, asked) = mpsc::channel();
    let (tx, rx) = mpsc::channel();
    let shared = Arc::new(Shared::default());
    let (models, s) = (Arc::clone(&models.0), Arc::clone(&shared));
    std::thread::Builder::new()
        .name("imai-library".into())
        .spawn(move || {
            let mut model = match models.search(true) {
                Ok(m) => {
                    let _ = tx.send(Msg::Ready(m.tells()));
                    m
                }
                Err(e) => {
                    let _ = tx.send(Msg::Problem(e));
                    repaint();
                    return;
                }
            };
            work(&s, &mut model, &asked, &read, &|m| {
                if matches!(m, Msg::Changed) && !s.watched.load(Ordering::Relaxed) {
                    // Nobody looks: no frame is drawn for it.
                    return true;
                }
                let ok = tx.send(m).is_ok();
                repaint();
                ok
            });
        })
        .map_err(|e| tracing::error!(op = "library", error = %e, "worker not started"))
        .ok()?;
    Some(Worker { ask, rx, shared })
}

/// Photos read between two savings of a folder's record.
const SAVE_EVERY: usize = 500;

fn work(
    s: &Shared,
    model: &mut SearchModel,
    asked: &Receiver<Ask>,
    read: &Reader,
    tell: &dyn Fn(Msg) -> bool,
) {
    // Photos still to read, the last first.
    let mut todo: Vec<(PathBuf, library::Photo)> = Vec::new();
    let mut unlisted: Vec<PathBuf> = Vec::new();
    let mut unsaved = 0;
    while !s.stop.load(Ordering::Relaxed) {
        // Questions come before reading.
        let ask = if todo.is_empty() && unlisted.is_empty() {
            asked.recv_timeout(Duration::from_millis(200)).ok()
        } else {
            asked.try_recv().ok()
        };
        match ask {
            Some(Ask::Folders(folders)) => {
                shelve(s, model, &folders, read);
                todo.clear();
                unlisted = folders;
                if !tell(Msg::Changed) {
                    return;
                }
                continue;
            }
            Some(Ask::Find(q)) => {
                let hits = find(s, model, &q).unwrap_or_else(|e| {
                    tracing::error!(op = "search", error = %e, "the search failed");
                    Vec::new()
                });
                if !tell(Msg::Found(q, hits)) {
                    return;
                }
                continue;
            }
            None => {}
        }
        if s.hold.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(50));
            continue;
        }
        if !unlisted.is_empty() {
            let root = unlisted.remove(0);
            // The folder added first is read first.
            todo.splice(0..0, list(s, &root));
            if !tell(Msg::Changed) {
                return;
            }
            continue;
        }
        let Some((root, photo)) = todo.pop() else {
            continue;
        };
        let item =
            crate::logging::unharmed("library", &photo.path, || look(model, &photo)).flatten();
        let last = todo.last().is_none_or(|(r, _)| *r != root);
        let mut shelves = s.shelves();
        let Some(shelf) = shelves.iter_mut().find(|f| f.root == root) else {
            continue;
        };
        match item {
            Some(i) => {
                shelf.items.push(i);
                shelf.dirty = true;
                unsaved += 1;
            }
            // Not counted among those to read: it cannot be.
            None => shelf.all = shelf.all.map(|a| a.saturating_sub(1)),
        }
        if unsaved >= SAVE_EVERY || (last && unsaved > 0) {
            unsaved = 0;
            shelf.dirty = false;
            let (name, bytes) = (Shelf::file(&root), shelf.to_bytes());
            drop(shelves);
            if !tell(Msg::Keep(name, bytes)) {
                return;
            }
        } else {
            drop(shelves);
            if !tell(Msg::Changed) {
                return;
            }
        }
    }
}

/// Makes the shelves those of `folders`, with what is known of them.
fn shelve(s: &Shared, model: &SearchModel, folders: &[PathBuf], read: &Reader) {
    let mut before = std::mem::take(&mut *s.shelves());
    let mut now = Vec::new();
    for root in folders {
        let known = before
            .iter()
            .position(|f| f.root == *root)
            .map(|i| before.swap_remove(i))
            .or_else(|| Shelf::from_bytes(root, &read(FOLDER, &Shelf::file(root))?))
            .filter(|f| f.model == model.id);
        now.push(known.unwrap_or_else(|| Shelf {
            root: root.clone(),
            model: model.id.clone(),
            ..Shelf::default()
        }));
    }
    *s.shelves() = now;
}

/// Lists a folder: which photos are still to read, the last first.
fn list(s: &Shared, root: &Path) -> Vec<(PathBuf, library::Photo)> {
    // Not with the shelves locked: a slow drive must not hold up the window.
    let listed = library::list(root, true).map(|l| {
        let whole = l.unread.is_empty();
        (
            library::build(root, l.files, StandaloneJpegs::All).photos,
            whole,
        )
    });
    let mut shelves = s.shelves();
    let Some(shelf) = shelves.iter_mut().find(|f| f.root == root) else {
        return Vec::new();
    };
    let (photos, whole) = match listed {
        Ok(p) => p,
        // A drive that is not plugged in: what is known of it can still be found.
        Err(e) => {
            tracing::warn!(op = "library", error = %e, "a library folder is not there");
            shelf.problem = Some("not there now".into());
            return Vec::new();
        }
    };
    shelf.all = Some(photos.len());
    shelf.problem = None;
    let there: HashSet<(&str, u64)> = photos.iter().map(|p| (p.rel.as_str(), p.bytes)).collect();
    // Gone from the folder, gone from the library.
    let before = shelf.items.len();
    let mut known: HashSet<(String, u64)> = HashSet::new();
    shelf.items.retain(|i| {
        // Unless a part of it could not be read just now.
        (!whole || there.contains(&(i.rel.as_str(), i.bytes)))
            && known.insert((i.rel.clone(), i.bytes))
    });
    shelf.dirty |= shelf.items.len() != before;
    photos
        .into_iter()
        .filter(|p| !known.contains(&(p.rel.clone(), p.bytes)))
        .rev()
        .map(|p| (root.to_path_buf(), p))
        .collect()
}

fn look(model: &mut SearchModel, photo: &library::Photo) -> Option<Item> {
    let img = RawFile::open_with(&photo.path, ReadMode::Copied)
        .and_then(|f| f.decode_thumbnail((448, 448)))
        .map_err(|e| {
            tracing::warn!(op = "library", file = %photo.name, error = %e, "photo not read");
        })
        .ok()?;
    let img = Rgb {
        width: img.width as usize,
        height: img.height as usize,
        pixels: img.pixels,
    };
    let numbers = model
        .photo(&img)
        .map_err(|e| {
            tracing::warn!(op = "library", file = %photo.name, error = %e, "photo not understood");
        })
        .ok()?;
    Some(Item {
        rel: photo.rel.clone(),
        bytes: photo.bytes,
        doing: model.doing(&numbers),
        numbers: packed(&numbers),
    })
}

/// Words that say nothing about a photo's name.
const SMALL: [&str; 12] = [
    "a", "an", "the", "in", "on", "of", "with", "and", "its", "at", "two", "photo",
];

/// The words of a search that may be in a photo's name: small letters, without a plural "s".
fn names_in(text: &str) -> Vec<String> {
    text.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.chars().count() > 2 && !SMALL.contains(w))
        .map(|w| w.strip_suffix('s').filter(|w| w.len() > 3).unwrap_or(w))
        .map(str::to_owned)
        .collect()
}

/// How many of `words` begin a word of the photo's path: "fish" is not in "Kingfisher".
fn named(rel: &str, words: &[String]) -> usize {
    let rel = rel.to_lowercase();
    let has = |w: &&String| {
        rel.split(|c: char| !c.is_alphanumeric())
            .any(|r| r.starts_with(w.as_str()))
    };
    words.iter().filter(has).count()
}

fn find(s: &Shared, model: &mut SearchModel, q: &Question) -> Result<Vec<Hit>, imai_id::IdError> {
    let said = model.sentence(&q.text)?;
    let words = names_in(&q.text);
    let shelves = s.shelves();
    let mut hits: Vec<(f32, &Shelf, &Item)> = Vec::new();
    for shelf in shelves.iter() {
        for i in &shelf.items {
            if i.doing & q.doing != q.doing {
                continue;
            }
            let shown = said.as_ref().map_or(0.0, |v| likeness(&i.numbers, v));
            let named = named(&i.rel, &words);
            #[allow(clippy::cast_precision_loss)] // a few words
            hits.push((shown + WORD * named as f32, shelf, i));
        }
    }
    hits.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| a.2.rel.cmp(&b.2.rel)));
    hits.truncate(MOST);
    Ok(hits
        .into_iter()
        .map(|(score, shelf, i)| Hit {
            path: i.rel.split('/').fold(shelf.root.clone(), |p, n| p.join(n)),
            rel: i.rel.clone(),
            doing: i.doing,
            score,
        })
        .collect())
}

/// What an animal does, in words: "In flight, feeding".
pub fn doing_text(bits: u8) -> String {
    let all: Vec<&str> = Doing::ALL
        .into_iter()
        .filter(|d| bits & d.bit() != 0)
        .map(Doing::name)
        .collect();
    let mut text = all.join(", ").to_lowercase();
    if let Some(first) = text.get_mut(..1) {
        first.make_ascii_uppercase();
    }
    text
}

#[cfg(test)]
#[allow(clippy::unwrap_used)] // tests
mod tests {
    use super::*;

    #[test]
    fn a_folders_record_comes_back_whole_or_not_at_all() {
        let item = |rel: &str, v: i8| Item {
            rel: rel.into(),
            bytes: 77,
            doing: Doing::Flight.bit(),
            numbers: vec![v; DIMS],
        };
        let shelf = Shelf {
            root: PathBuf::from("/photos"),
            model: "m1".into(),
            items: vec![item("Birds/Indian Pitta/DSC_1.NEF", -127), item("ü.NEF", 5)],
            ..Shelf::default()
        };
        let bytes = shelf.to_bytes();
        let back = Shelf::from_bytes(Path::new("/photos"), &bytes).unwrap();
        assert_eq!((back.model, back.items), (shelf.model, shelf.items));
        assert!(Shelf::from_bytes(Path::new("/other"), &bytes).is_none());
        for cut in [0, 4, 20, bytes.len() - 1] {
            assert!(
                Shelf::from_bytes(Path::new("/photos"), &bytes[..cut]).is_none(),
                "{cut}"
            );
        }
    }

    #[test]
    fn names_are_picked_out_of_a_search() {
        assert_eq!(
            names_in("Two kingfishers in flight, with the fish"),
            ["kingfisher", "flight", "fish"]
        );
        assert_eq!(names_in("a bus"), ["bus"]);
        let of = |text| named("Birds/White-throated Kingfisher/DSC_1.NEF", &names_in(text));
        assert_eq!(of("kingfishers with white wings"), 2);
        assert_eq!(of("a bird with a fish"), 1, "the bird, not the fish");
    }

    #[test]
    fn what_it_does_reads_as_a_sentence() {
        let bits = Doing::Flight.bit() | Doing::Feeding.bit();
        assert_eq!(doing_text(bits), "In flight, feeding");
        assert_eq!(doing_text(0), "");
    }
}
