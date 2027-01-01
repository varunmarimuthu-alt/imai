// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! What is in a folder: the photos to cull, in order, and the files skipped.
//!
//! - RAW files are photos. A JPEG with the same name as a RAW in the same folder is its hidden
//!   sidecar (copied with it, never shown on its own).
//! - Every other JPEG is a **standalone** photo, so pre-release capture bursts (which the camera
//!   saves as JPEG) are always there, in time order with the RAWs, with a JPEG badge and a
//!   Pre-capture badge when the file says so, if the setting [`StandaloneJpegs`] says so. It is
//!   off unless changed: Imai culls RAW files.
//! - Anything else (videos, sidecars, documents) is left out without a word. Only a photo or a
//!   folder that cannot be read is told of.
//!
//! Listing ([`scan`]) only reads folder entries; it runs on a worker thread, never the UI thread.
//! Metadata (capture time, pre-capture flag) is filled in afterwards by [`read_metadata`].

use std::cmp::Ordering;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// Which standalone JPEGs (JPEGs without a RAW of the same name) appear in the filmstrip.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum StandaloneJpegs {
    /// Every standalone JPEG.
    All,
    /// Only frames the camera marks as pre-release capture, which it saves as JPEG only: there
    /// is no RAW of them.
    #[default]
    PreCaptureOnly,
    /// None: a JPEG is never a photo of its own.
    Off,
    /// JPEGs are the photos, those beside a RAW too; RAW files are left out.
    Only,
}

impl StandaloneJpegs {
    /// The label in Settings.
    pub fn label(self) -> &'static str {
        match self {
            Self::All => "Always",
            Self::PreCaptureOnly => "Pre-capture only",
            Self::Off => "Never",
            Self::Only => "Only JPEGs",
        }
    }
}

/// RAW or standalone JPEG.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// A RAW file (its same-name JPEG, if any, is `sidecar`).
    Raw,
    /// A JPEG with no RAW of the same name.
    Jpeg,
}

/// What [`read_metadata`] learns about a photo.
#[derive(Debug, Clone, Default)]
pub struct PhotoMeta {
    /// Capture time as sortable nanoseconds since year 0 (local camera time), if recorded.
    pub captured_key: Option<i128>,
    /// The camera marked this frame as pre-release capture.
    pub pre_capture: bool,
    /// Everything imai-raw read, for the Info panel.
    pub inspection: Option<std::sync::Arc<imai_raw::Inspection>>,
    /// Why the file could not be read, if it could not.
    pub error: Option<String>,
}

/// One photo in the filmstrip.
#[derive(Debug, Clone)]
pub struct Photo {
    /// Stable within a library: the pipeline's cache key, unchanged by re-sorting.
    pub id: usize,
    /// The file shown and judged; for a RAW, the original that is saved.
    pub path: PathBuf,
    /// A RAW's same-name JPEG, saved with it.
    pub sidecar: Option<PathBuf>,
    /// A same-name XMP sidecar from another program, copied with it and merged.
    pub xmp: Option<PathBuf>,
    /// RAW or standalone JPEG.
    pub kind: Kind,
    /// File name, for display.
    pub name: String,
    /// Path relative to the opened folder, `/`-separated (the session record's key).
    pub rel: String,
    /// File size in bytes.
    pub bytes: u64,
    /// Filled in by [`read_metadata`].
    pub meta: Option<PhotoMeta>,
}

/// A photo or a folder that could not be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Skipped {
    /// Path relative to the opened folder.
    pub rel: String,
    /// Why, for the user.
    pub reason: String,
}

impl Skipped {
    /// The drive did not give it, rather than that nothing can be made of it.
    pub fn may_be_read_later(&self) -> bool {
        let words = [crate::decoder::CANNOT_READ, FOLDER_UNREAD];
        words.iter().any(|w| self.reason.starts_with(w))
    }
}

/// How the reason for a folder that could not be looked into begins.
const FOLDER_UNREAD: &str = "folder could not be read";

/// What a folder holds.
#[derive(Debug, Clone, Default)]
pub struct Listed {
    /// Every file.
    pub files: Vec<Entry>,
    /// Folders that could not be read (to the end): there may be photos in them, so the user
    /// has to know.
    pub unread: Vec<Skipped>,
}

/// The photos of a folder, in order, and the skipped files.
#[derive(Debug, Clone, Default)]
pub struct Library {
    /// The opened folder.
    pub root: PathBuf,
    /// In filmstrip order.
    pub photos: Vec<Photo>,
    /// Could not be read.
    pub skipped: Vec<Skipped>,
    /// Hidden standalone JPEGs, or RAW files (by the setting), kept so a setting change can bring them back.
    pub hidden: Vec<Photo>,
}

impl Library {
    /// Every photo's path by id (shown and hidden), for the decoder.
    pub fn paths_by_id(&self) -> Vec<std::path::PathBuf> {
        // Sized by the largest id, not the count: photos moved to `skipped` leave gaps.
        let len = self
            .photos
            .iter()
            .chain(&self.hidden)
            .map(|p| p.id + 1)
            .max()
            .unwrap_or(0);
        let mut v = vec![std::path::PathBuf::new(); len];
        for p in self.photos.iter().chain(&self.hidden) {
            if let Some(slot) = v.get_mut(p.id) {
                slot.clone_from(&p.path);
            }
        }
        v
    }
}

/// RAW extensions (lower case): imai-raw's list.
fn is_raw(ext: &str) -> bool {
    imai_raw::RAW_EXTENSIONS.contains(&ext)
}

fn is_jpeg(ext: &str) -> bool {
    matches!(ext, "jpg" | "jpeg" | "jpe")
}

/// Folders an operating system keeps on a drive for itself: not the user's, and often locked.
const SYSTEM_FOLDERS: [&str; 5] = [
    "System Volume Information",
    "$RECYCLE.BIN",
    ".Trashes",
    ".Spotlight-V100",
    ".fseventsd",
];

/// A directory entry as [`scan`] sees it (separated out so tests need no disk).
#[derive(Debug, Clone)]
pub struct Entry {
    /// Path relative to the root, as components.
    pub rel: Vec<String>,
    /// Size in bytes.
    pub bytes: u64,
}

/// Lists `root` (and its subfolders if `recursive`), never following links out of it. Reads
/// folder entries only.
///
/// # Errors
/// If `root` itself cannot be listed.
pub fn list(root: &Path, recursive: bool) -> std::io::Result<Listed> {
    let mut out = Vec::new();
    let mut unread = Vec::new();
    let mut cannot = |rel: &[String], e: &std::io::Error| {
        tracing::warn!(op = "list_folder", error = %e, "folder could not be read to the end");
        let rel = if rel.is_empty() {
            "this folder".to_owned()
        } else {
            rel.join("/")
        };
        unread.push(Skipped {
            rel,
            reason: format!("{FOLDER_UNREAD}: {e}"),
        });
    };
    let mut stack = vec![(root.to_path_buf(), Vec::<String>::new())];
    let mut first = true;
    while let Some((dir, prefix)) = stack.pop() {
        let read = match std::fs::read_dir(&dir) {
            Ok(r) => r,
            Err(e) if first => return Err(e),
            Err(e) => {
                cannot(&prefix, &e);
                continue;
            }
        };
        first = false;
        for e in read {
            let e = match e {
                Ok(e) => e,
                Err(e) => {
                    cannot(&prefix, &e);
                    break;
                }
            };
            let name = e.file_name().to_string_lossy().into_owned();
            let mut rel = prefix.clone();
            rel.push(name);
            let ft = match e.file_type() {
                Ok(ft) => ft,
                Err(e) => {
                    cannot(&rel, &e);
                    continue;
                }
            };
            if ft.is_dir() {
                let system = rel
                    .last()
                    .is_some_and(|n| SYSTEM_FOLDERS.iter().any(|s| s.eq_ignore_ascii_case(n)));
                if recursive && !system {
                    stack.push((e.path(), rel));
                }
            } else if ft.is_file() {
                let bytes = e.metadata().map_or(0, |m| m.len());
                out.push(Entry { rel, bytes });
            }
        }
    }
    Ok(Listed { files: out, unread })
}

/// Builds the library from folder entries: pairs RAW + JPEG, keeps standalone JPEGs, leaves out
/// the rest, and sorts naturally (time order comes later, with [`sort_by_time`]).
pub fn build(root: &Path, entries: Vec<Entry>, standalone: StandaloneJpegs) -> Library {
    use std::collections::HashMap;
    // (folder, lower-case stem) → index of the RAW, to pair JPEG sidecars.
    let mut raws: HashMap<(String, String), usize> = HashMap::new();
    let mut photos: Vec<Photo> = Vec::new();
    let mut jpegs: Vec<(Entry, String, String)> = Vec::new();
    let mut xmps: Vec<(Entry, String, String)> = Vec::new();
    for e in entries {
        let Some(name) = e.rel.last().cloned() else {
            continue;
        };
        // A Mac leaves "._DSC_1.NEF" beside "DSC_1.NEF" on a card: no photo.
        if name.starts_with("._") {
            continue;
        }
        let folder = e.rel[..e.rel.len() - 1].join("/");
        let (stem, ext) = match name.rsplit_once('.') {
            Some((s, x)) => (s.to_ascii_lowercase(), x.to_ascii_lowercase()),
            None => (name.to_ascii_lowercase(), String::new()),
        };
        let rel = e.rel.join("/");
        if is_raw(&ext) {
            raws.insert((folder, stem), photos.len());
            photos.push(Photo {
                id: 0,
                path: e.rel.iter().fold(root.to_path_buf(), |p, c| p.join(c)),
                sidecar: None,
                xmp: None,
                kind: Kind::Raw,
                name,
                rel,
                bytes: e.bytes,
                meta: None,
            });
        } else if is_jpeg(&ext) {
            jpegs.push((e, folder, stem));
        } else if ext == "xmp" {
            // `DSC_1.NEF.xmp` (digiKam, darktable) belongs to `DSC_1.NEF`, like `DSC_1.xmp`.
            let stem = match stem.rsplit_once('.') {
                Some((base, inner)) if is_raw(inner) || is_jpeg(inner) => base.to_owned(),
                _ => stem,
            };
            xmps.push((e, folder, stem));
        }
        // Anything else (videos, documents, Imai's own lists) is not a photo, and not mentioned.
    }
    let mut hidden = Vec::new();
    // XMP sidecars go with the RAW of the same name, or else a standalone JPEG's (below).
    let mut jpeg_xmps: HashMap<(String, String), PathBuf> = HashMap::new();
    for (e, folder, stem) in xmps {
        let path = e.rel.iter().fold(root.to_path_buf(), |p, c| p.join(c));
        match raws.get(&(folder.clone(), stem.clone())) {
            Some(&i) => photos[i].xmp = Some(path),
            None => {
                jpeg_xmps.insert((folder, stem), path);
            }
        }
    }
    for (e, folder, stem) in jpegs {
        let xmp = jpeg_xmps.remove(&(folder.clone(), stem.clone()));
        let path = e.rel.iter().fold(root.to_path_buf(), |p, c| p.join(c));
        if let Some(&i) = raws.get(&(folder, stem)) {
            photos[i].sidecar = Some(path.clone());
            if standalone != StandaloneJpegs::Only {
                continue;
            }
        }
        let photo = Photo {
            id: 0,
            path,
            sidecar: None,
            xmp,
            kind: Kind::Jpeg,
            name: e.rel.last().cloned().unwrap_or_default(),
            rel: e.rel.join("/"),
            bytes: e.bytes,
            meta: None,
        };
        if standalone == StandaloneJpegs::Off {
            hidden.push(photo);
        } else {
            // Pre-capture-only is decided once metadata is read (apply_standalone).
            photos.push(photo);
        }
    }
    if standalone == StandaloneJpegs::Only {
        let raw;
        (photos, raw) = photos.into_iter().partition(|p| p.kind == Kind::Jpeg);
        hidden = raw;
    }
    photos.sort_by(|a, b| natural_cmp(&a.rel, &b.rel));
    for (id, p) in photos.iter_mut().chain(hidden.iter_mut()).enumerate() {
        p.id = id;
    }
    Library {
        root: root.to_path_buf(),
        photos,
        skipped: Vec::new(),
        hidden,
    }
}

/// Fills in metadata for one photo (on a worker thread).
pub fn read_metadata(path: &Path, mode: imai_raw::ReadMode) -> PhotoMeta {
    metadata_of(imai_raw::RawFile::open_with(path, mode).as_ref())
}

/// Metadata from an opened file (or why it could not be opened).
pub fn metadata_of(opened: Result<&imai_raw::RawFile, &imai_raw::RawError>) -> PhotoMeta {
    match opened {
        Ok(f) => {
            let i = f.inspection().clone();
            PhotoMeta {
                captured_key: i.metadata.captured.as_ref().map(capture_key),
                pre_capture: i.metadata.burst.pre_release_capture == Some(true),
                inspection: Some(std::sync::Arc::new(i)),
                error: None,
            }
        }
        Err(e) => PhotoMeta {
            error: Some(crate::decoder::describe(e)),
            ..PhotoMeta::default()
        },
    }
}

/// Capture time as one sortable number (local camera time; nanoseconds from 0000-01-01).
pub fn capture_key(t: &imai_raw::CaptureTime) -> i128 {
    let days = i128::from(t.year) * 372 + i128::from(t.month) * 31 + i128::from(t.day);
    let secs = days * 86_400
        + i128::from(t.hour) * 3600
        + i128::from(t.minute) * 60
        + i128::from(t.second);
    secs * 1_000_000_000 + i128::from(t.nanos)
}

impl Library {
    /// Moves photos whose metadata could not be read to `skipped`, applies the standalone-JPEG
    /// setting, and sorts by capture time (natural name order for ties and photos without a
    /// time). Call when metadata is complete.
    pub fn finish(&mut self, standalone: StandaloneJpegs) {
        let mut kept = Vec::with_capacity(self.photos.len());
        for p in std::mem::take(&mut self.photos) {
            if let Some(err) = p.meta.as_ref().and_then(|m| m.error.clone()) {
                tracing::warn!(op = "read_photo", file = %p.name, error = %err, "photo skipped");
                self.skipped.push(Skipped {
                    rel: p.rel.clone(),
                    reason: err,
                });
            } else {
                kept.push(p);
            }
        }
        self.photos = kept;
        self.apply_standalone(standalone);
        sort_by_time(&mut self.photos);
        self.skipped.sort_by(|a, b| natural_cmp(&a.rel, &b.rel));
    }

    /// Shows or hides standalone JPEGs by the setting, keeping the hidden ones.
    pub fn apply_standalone(&mut self, standalone: StandaloneJpegs) {
        let mut all: Vec<Photo> = std::mem::take(&mut self.photos);
        all.append(&mut self.hidden);
        for p in all {
            let show = match (p.kind, standalone) {
                (Kind::Raw, StandaloneJpegs::Only) | (Kind::Jpeg, StandaloneJpegs::Off) => false,
                (Kind::Raw, _) | (Kind::Jpeg, StandaloneJpegs::All | StandaloneJpegs::Only) => true,
                (Kind::Jpeg, StandaloneJpegs::PreCaptureOnly) => {
                    p.meta.as_ref().is_some_and(|m| m.pre_capture)
                }
            };
            if show {
                self.photos.push(p);
            } else {
                self.hidden.push(p);
            }
        }
        sort_by_time(&mut self.photos);
    }
}

/// Capture time first, then natural name order; photos without a capture time come after
/// those with one, in natural name order.
///
/// This must be a total order: mixing "by time" and "by name" pairwise (as a first version
/// did) is not transitive when some photos have no time, and the standard sort may then panic
/// or scramble the filmstrip.
pub fn sort_by_time(photos: &mut [Photo]) {
    photos.sort_by(|a, b| {
        let ka = a.meta.as_ref().and_then(|m| m.captured_key);
        let kb = b.meta.as_ref().and_then(|m| m.captured_key);
        let by_time = match (ka, kb) {
            (Some(x), Some(y)) => x.cmp(&y),
            (Some(_), None) => Ordering::Less,
            (None, Some(_)) => Ordering::Greater,
            (None, None) => Ordering::Equal,
        };
        by_time.then_with(|| natural_cmp(&a.rel, &b.rel))
    });
}

/// Natural order: digit runs compare by value, so `DSC_9.NEF` < `DSC_10.NEF`; otherwise
/// case-insensitive.
// Two strings, two cursors, two characters: short names read best here.
#[allow(clippy::many_single_char_names)]
pub fn natural_cmp(a: &str, b: &str) -> Ordering {
    let (mut x, mut y) = (a.chars().peekable(), b.chars().peekable());
    loop {
        match (x.peek().copied(), y.peek().copied()) {
            (None, None) => return a.cmp(b),
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(c), Some(d)) if c.is_ascii_digit() && d.is_ascii_digit() => {
                let take = |it: &mut std::iter::Peekable<std::str::Chars<'_>>| {
                    let mut s = String::new();
                    while let Some(&c) = it.peek() {
                        if !c.is_ascii_digit() {
                            break;
                        }
                        s.push(c);
                        it.next();
                    }
                    s
                };
                let (m, n) = (take(&mut x), take(&mut y));
                let (mt, nt) = (m.trim_start_matches('0'), n.trim_start_matches('0'));
                let o = mt.len().cmp(&nt.len()).then_with(|| mt.cmp(nt));
                if o != Ordering::Equal {
                    return o;
                }
            }
            (Some(c), Some(d)) => {
                let o = c.to_lowercase().cmp(d.to_lowercase());
                if o != Ordering::Equal {
                    return o;
                }
                x.next();
                y.next();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn e(rel: &str) -> Entry {
        Entry {
            rel: rel.split('/').map(str::to_owned).collect(),
            bytes: 10,
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_folder_that_cannot_be_read_is_told_not_left_out() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = tempfile::tempdir().unwrap();
        let shut = dir.path().join("101NCZ_8");
        std::fs::create_dir(&shut).unwrap();
        std::fs::write(dir.path().join("DSC_1.NEF"), b"x").unwrap();
        let set = |mode| {
            std::fs::set_permissions(&shut, std::fs::Permissions::from_mode(mode)).unwrap();
        };
        set(0o000);
        // The system administrator can read everything: nothing to see then.
        let can = std::fs::read_dir(&shut).is_ok();
        let l = list(dir.path(), true).unwrap();
        set(0o755);
        assert_eq!(l.files.len(), 1);
        if !can {
            assert_eq!(l.unread.len(), 1);
            assert_eq!(l.unread[0].rel, "101NCZ_8");
        }
        assert_eq!(list(dir.path(), true).unwrap().unread.len(), 0);
    }

    #[test]
    fn natural_order() {
        let mut v = vec![
            "DSC_10.NEF",
            "dsc_9.nef",
            "DSC_9a.NEF",
            "DSC_009.NEF",
            "a/b.NEF",
        ];
        v.sort_by(|a, b| natural_cmp(a, b));
        assert_eq!(
            v,
            vec![
                "a/b.NEF",
                "DSC_009.NEF",
                "dsc_9.nef",
                "DSC_9a.NEF",
                "DSC_10.NEF"
            ]
        );
    }

    #[test]
    fn raw_jpeg_pairs_hide_the_jpeg_and_standalone_jpegs_show() {
        let lib = build(
            Path::new("/card"),
            vec![
                e("DSC_0002.NEF"),
                e("DSC_0002.JPG"),
                e("DSC_0001.nef"),
                e("PRE_0001.JPG"),
                e("clip.MOV"),
                e("DSC_0002.xmp"),
                e(".DS_Store"),
                e("._DSC_0002.NEF"),
                e("._PRE_0001.JPG"),
                e("sub/DSC_0002.JPG"),
            ],
            StandaloneJpegs::All,
        );
        let names: Vec<&str> = lib.photos.iter().map(|p| p.rel.as_str()).collect();
        assert_eq!(
            names,
            vec![
                "DSC_0001.nef",
                "DSC_0002.NEF",
                "PRE_0001.JPG",
                "sub/DSC_0002.JPG"
            ]
        );
        assert_eq!(
            lib.photos[1].sidecar.as_deref(),
            Some(Path::new("/card/DSC_0002.JPG"))
        );
        assert_eq!(lib.photos[2].kind, Kind::Jpeg);
        assert_eq!(lib.skipped, vec![], "a video is not mentioned");
    }

    #[test]
    fn with_only_jpegs_those_beside_a_raw_are_photos_and_raws_are_left_out() {
        let files = vec![e("B.NEF"), e("B.JPG"), e("A.JPG"), e("C.NEF"), e("B.xmp")];
        let only = StandaloneJpegs::Only;
        let mut lib = build(Path::new("/c"), files, only);
        for round in 0..2 {
            let names: Vec<&str> = lib.photos.iter().map(|p| p.name.as_str()).collect();
            assert_eq!(names, ["A.JPG", "B.JPG"], "{round}");
            assert!(
                lib.photos
                    .iter()
                    .all(|p| p.sidecar.is_none() && p.xmp.is_none())
            );
            assert_eq!(lib.hidden.len(), 2);
            let mut ids: Vec<usize> = lib.photos.iter().chain(&lib.hidden).map(|p| p.id).collect();
            ids.sort_unstable();
            assert_eq!(ids, [0, 1, 2, 3]);
            lib.finish(only);
        }
    }

    #[test]
    fn standalone_setting_and_time_order() {
        let mut lib = build(
            Path::new("/c"),
            vec![e("B.NEF"), e("A.JPG"), e("C.JPG")],
            StandaloneJpegs::PreCaptureOnly,
        );
        // Times: C (pre-capture) first, then B, then A (not pre-capture).
        for p in &mut lib.photos {
            let (t, pre) = match p.name.as_str() {
                "C.JPG" => (1, true),
                "B.NEF" => (2, false),
                _ => (3, false),
            };
            p.meta = Some(PhotoMeta {
                captured_key: Some(t),
                pre_capture: pre,
                ..PhotoMeta::default()
            });
        }
        lib.finish(StandaloneJpegs::PreCaptureOnly);
        let names: Vec<&str> = lib.photos.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, vec!["C.JPG", "B.NEF"]);
        lib.apply_standalone(StandaloneJpegs::All);
        let names: Vec<&str> = lib.photos.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, vec!["C.JPG", "B.NEF", "A.JPG"]);
        lib.apply_standalone(StandaloneJpegs::Off);
        assert_eq!(lib.photos.len(), 1);
    }

    #[test]
    fn photos_without_a_time_sort_consistently_after_those_with_one() {
        // Regression: the old comparison (time if both have one, else name) was not a total
        // order: A(t=1, "z") < C(t=2, "a") by time, C < B(no time, "m") by name, B < A by name.
        let mut lib = build(
            Path::new("/c"),
            vec![e("z.NEF"), e("m.NEF"), e("a.NEF"), e("b.NEF")],
            StandaloneJpegs::All,
        );
        for p in &mut lib.photos {
            let t = match p.name.as_str() {
                "z.NEF" => Some(1),
                "a.NEF" => Some(2),
                _ => None,
            };
            p.meta = Some(PhotoMeta {
                captured_key: t,
                ..PhotoMeta::default()
            });
        }
        lib.finish(StandaloneJpegs::All);
        let names: Vec<&str> = lib.photos.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, vec!["z.NEF", "a.NEF", "b.NEF", "m.NEF"]);
        // Many mixed photos: sorting never panics and the result is ordered pairwise.
        let mut photos: Vec<Photo> = (0..500u32)
            .map(|i| {
                let mut p = lib.photos[0].clone();
                p.rel = format!("F{}.NEF", (i * 7919) % 503);
                p.meta = Some(PhotoMeta {
                    captured_key: (i % 3 != 0).then_some(i128::from((i * 104_729) % 97)),
                    ..PhotoMeta::default()
                });
                p
            })
            .collect();
        sort_by_time(&mut photos);
        let key = |p: &Photo| p.meta.as_ref().and_then(|m| m.captured_key);
        for w in photos.windows(2) {
            match (key(&w[0]), key(&w[1])) {
                (Some(x), Some(y)) => assert!(x <= y),
                (None, Some(_)) => panic!("untimed before timed"),
                _ => {}
            }
        }
    }

    #[test]
    fn ids_stay_mapped_to_paths_after_unreadable_photos_are_skipped() {
        let mut lib = build(
            Path::new("/c"),
            vec![e("A.NEF"), e("B.NEF"), e("C.NEF")],
            StandaloneJpegs::All,
        );
        lib.photos[0].meta = Some(PhotoMeta {
            error: Some("bad".into()),
            ..PhotoMeta::default()
        });
        lib.finish(StandaloneJpegs::All);
        let paths = lib.paths_by_id();
        for p in &lib.photos {
            assert_eq!(paths[p.id], p.path, "{}", p.name);
        }
    }

    #[test]
    fn natural_order_is_a_total_order() {
        // The standard sort may panic on a comparison that is not transitive.
        let alphabet = [
            "0", "00", "1", "01", "9", "10", "a", "A", "b", "_", ".", "é",
        ];
        let mut words = Vec::new();
        for x in alphabet {
            for y in alphabet {
                for z in ["", "1", "a", "01"] {
                    words.push(format!("{x}{y}{z}"));
                }
            }
        }
        for a in &words {
            assert_eq!(natural_cmp(a, a), Ordering::Equal);
            for b in &words {
                assert_eq!(natural_cmp(a, b), natural_cmp(b, a).reverse(), "{a} {b}");
            }
        }
        let mut sorted = words.clone();
        sorted.sort_by(|a, b| natural_cmp(a, b));
        for (i, a) in sorted.iter().enumerate() {
            for b in &sorted[i..] {
                assert_ne!(natural_cmp(a, b), Ordering::Greater, "{a} {b}");
            }
        }
    }

    #[test]
    fn unreadable_photos_are_skipped_with_the_reason() {
        let mut lib = build(
            Path::new("/c"),
            vec![e("A.NEF"), e("B.NEF")],
            StandaloneJpegs::All,
        );
        lib.photos[0].meta = Some(PhotoMeta {
            error: Some("not a supported RAW or JPEG file".into()),
            ..PhotoMeta::default()
        });
        lib.finish(StandaloneJpegs::All);
        assert_eq!(lib.photos.len(), 1);
        assert_eq!(lib.skipped[0].rel, "A.NEF");
    }
}
