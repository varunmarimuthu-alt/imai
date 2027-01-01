// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! Imai's own files: settings and session records. The one helper outside `GuardedWriter`
//! allowed to write (CLAUDE.md rule 2), reviewed and listed in SECURITY.md.
//!
//! - Writes only inside Imai's settings folder and its subfolders for each folder's records (`sessions`, `analysis`,
//!   `scorecards`, `names`, `learned`, `notes`), to file names it
//!   builds itself (plain ASCII, no separators).
//! - Each write goes to a temporary name in the same folder, is flushed with `fsync`, then
//!   renamed over the previous version of the same file. Replacing is allowed here, and only
//!   here, because these are Imai's own files, never photos.
//! - `imai.lock` and `sessions/session-<hash>.lock`, empty, keep two Imai windows apart.
//! - Writes run on a background thread ([`Store::save`] only queues), never the UI thread.
//!
//! Folders:
//! - Windows: `%APPDATA%\Imai`
//! - Linux: `$XDG_CONFIG_HOME/imai`, else `~/.config/imai`
//! - macOS (set aside): `~/Library/Application Support/Imai`

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};

/// Imai's settings folder, if one can be determined (absolute paths only, as for logs).
pub fn settings_dir() -> Option<PathBuf> {
    let abs = |v: Option<OsString>| v.map(PathBuf::from).filter(|p| p.is_absolute());
    #[cfg(windows)]
    {
        abs(std::env::var_os("APPDATA")).map(|p| p.join("Imai"))
    }
    #[cfg(target_os = "macos")]
    {
        abs(std::env::var_os("HOME")).map(|p| p.join("Library/Application Support/Imai"))
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        abs(std::env::var_os("XDG_CONFIG_HOME"))
            .map(|p| p.join("imai"))
            .or_else(|| abs(std::env::var_os("HOME")).map(|p| p.join(".config/imai")))
    }
    #[cfg(not(any(windows, unix)))]
    {
        let _ = abs;
        None
    }
}

/// Reads a file of a subfolder of the settings folder, on whichever thread calls it.
pub type Reader = Box<dyn Fn(&'static str, &str) -> Option<Vec<u8>> + Send>;

/// True if `name` is a file name this helper may write: ASCII letters, digits, `-`, `_` and one
/// extension, `.json` or `.bin`.
fn allowed_name(name: &str) -> bool {
    let stem = name.strip_suffix(".json");
    stem.or_else(|| name.strip_suffix(".bin"))
        .is_some_and(|stem| {
            !stem.is_empty()
                && stem
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        })
}

enum Msg {
    Write {
        sub: Option<&'static str>,
        name: String,
        bytes: Vec<u8>,
    },
    /// Take the folder whose session record is `name`, and let go of the one before.
    Claim {
        name: String,
        reply: mpsc::Sender<bool>,
    },
    Flush(mpsc::Sender<()>),
    Read {
        sub: Option<&'static str>,
        name: String,
        reply: mpsc::Sender<Option<Vec<u8>>>,
    },
}

/// Reads and writes Imai's own JSON files in one folder.
pub struct Store {
    dir: Option<PathBuf>,
    tx: Option<mpsc::Sender<Msg>>,
    thread: Option<std::thread::JoinHandle<()>>,
    /// Another Imai window keeps the settings.
    second: Arc<AtomicBool>,
}

/// A lock on `name` in `dir`, held while the file is open and let go by the system when Imai
/// ends, however it ends. `Err` if another window has it. A disk that knows no locks counts as
/// free.
fn lock(dir: &Path, name: &str) -> Result<Option<std::fs::File>, ()> {
    let open = || {
        std::fs::create_dir_all(dir)?;
        let mut o = std::fs::OpenOptions::new();
        o.create(true).truncate(false).write(true);
        o.open(dir.join(name))
    };
    let Ok(f) = open() else { return Ok(None) };
    match f.try_lock() {
        Ok(()) => Ok(Some(f)),
        Err(std::fs::TryLockError::WouldBlock) => Err(()),
        Err(std::fs::TryLockError::Error(_)) => Ok(None),
    }
}

/// A folder that was culled, and whether it is a card.
pub type Shoot = (PathBuf, bool);

/// Files of the whole app, not of one folder: only the first window writes them, or two would
/// take turns losing what the other has learned.
fn is_shared(sub: Option<&str>, name: &str) -> bool {
    sub.is_none_or(|s| s == "learned") || name == "history.json"
}

impl Store {
    /// A store in `dir` (`None`: nothing is read or written, as in tests that do not ask).
    pub fn new(dir: Option<PathBuf>) -> Self {
        let Some(root) = dir.clone() else {
            return Self {
                dir: None,
                tx: None,
                thread: None,
                second: Arc::default(),
            };
        };
        let (tx, rx) = mpsc::channel::<Msg>();
        let second = Arc::new(AtomicBool::new(false));
        let is_second = Arc::clone(&second);
        let thread = std::thread::Builder::new()
            .name("imai-store".into())
            .spawn(move || {
                // Files that are there but could not be read (locked, a failing disk).
                let mut unread = std::collections::HashSet::new();
                let mine = lock(&root, "imai.lock");
                is_second.store(mine.is_err(), Ordering::Relaxed);
                let mut folder = None;
                for msg in rx {
                    match msg {
                        Msg::Write { sub, name, .. } if unread.contains(&(sub, name.clone())) => {
                            tracing::error!(
                                op = "save_settings",
                                file = %name,
                                "not saved: what the file holds could not be read"
                            );
                        }
                        Msg::Write { sub, name, .. } if mine.is_err() && is_shared(sub, &name) => {
                            tracing::info!(
                                op = "save_settings",
                                file = %name,
                                "left to the other window"
                            );
                        }
                        Msg::Claim { name, reply } => {
                            if folder.as_ref().is_some_and(|(n, _)| *n == name) {
                                let _ = reply.send(true);
                                continue;
                            }
                            let stem = name.trim_end_matches(".json");
                            let got = lock(&root.join("sessions"), &format!("{stem}.lock"));
                            let taken = got.is_ok();
                            // Refused, the window goes on with the folder it has. The one
                            // before is let go of before the answer: another window may be
                            // waiting for it.
                            if let Ok(file) = got {
                                folder = Some((name, file));
                            }
                            let _ = reply.send(taken);
                        }
                        Msg::Write { sub, name, bytes } => {
                            let dir = sub.map_or_else(|| root.clone(), |s| root.join(s));
                            if let Err(e) = write_atomic(&dir, &name, &bytes) {
                                tracing::error!(
                                    op = "save_settings",
                                    file = %name,
                                    error = %e,
                                    "settings could not be saved"
                                );
                            }
                        }
                        Msg::Flush(done) => {
                            let _ = done.send(());
                        }
                        Msg::Read { sub, name, reply } => {
                            let read = load_from(Some(&root), sub, &name);
                            // Writing over it would lose what it holds.
                            if read.is_err() {
                                unread.insert((sub, name));
                            } else {
                                unread.remove(&(sub, name));
                            }
                            let _ = reply.send(read.unwrap_or_default());
                        }
                    }
                }
            })
            .map_err(
                |e| tracing::error!(op = "start_store", error = %e, "settings writer not started"),
            )
            .ok();
        Self {
            dir,
            tx: thread.as_ref().map(|_| tx),
            thread,
            second,
        }
    }

    /// Reads `name` (in `sub`, if given). Small files only; called before the window opens
    /// (settings). Session records are read with [`Store::read_later`].
    pub fn load(&self, sub: Option<&str>, name: &str) -> Option<Vec<u8>> {
        load_from(self.dir.as_deref(), sub, name).unwrap_or_default()
    }

    /// Reads `name` (in `sub`, if given) on the store's thread, after every write queued
    /// before it, so a record saved a moment ago is read back as saved. Returns at once; the
    /// answer arrives on the receiver (`None`: no such file, or no folder).
    pub fn read_later(
        &self,
        sub: Option<&'static str>,
        name: &str,
    ) -> mpsc::Receiver<Option<Vec<u8>>> {
        let (reply, rx) = mpsc::channel();
        let queued = self.tx.as_ref().is_some_and(|tx| {
            tx.send(Msg::Read {
                sub,
                name: name.to_owned(),
                reply: reply.clone(),
            })
            .is_ok()
        });
        if !queued {
            let _ = reply.send(None);
        }
        rx
    }

    /// Reads a file on another thread than the window's, waiting for the answer there.
    pub fn reader(&self) -> Reader {
        let dir = self.dir.clone();
        Box::new(move |sub, name| load_from(dir.as_deref(), Some(sub), name).unwrap_or_default())
    }

    /// The folder whose keepers are in `dir` (or in a folder `dir` is in), if Imai put them there
    /// and it still exists, and whether it is a card (as `is_card` tells). A card has to be the
    /// one they came from: others have the same drive letter. Looked up on a thread of its own; at
    /// most a few hundred records.
    pub fn shoot_of(
        &self,
        dir: PathBuf,
        is_card: fn(&Path) -> bool,
    ) -> mpsc::Receiver<Option<Shoot>> {
        /// Only what is needed of a cull.
        #[derive(serde::Deserialize)]
        struct Cull {
            output: Option<PathBuf>,
            #[serde(default)]
            marks: std::collections::BTreeMap<String, imai_cull::book::Entry>,
        }
        /// Only what is needed of a session record.
        #[derive(serde::Deserialize)]
        struct Where {
            root: PathBuf,
            #[serde(flatten)]
            last: Cull,
            #[serde(default)]
            earlier: Vec<Cull>,
        }
        let (reply, rx) = mpsc::channel();
        let records = self.dir.as_ref().map(|d| d.join("sessions"));
        let find = move || -> Option<Shoot> {
            let files = std::fs::read_dir(records?).ok()?.flatten();
            files
                .filter(|f| f.path().extension().is_some_and(|e| e == "json"))
                .filter_map(|f| {
                    let bytes = std::fs::read(f.path()).ok()?;
                    let w = serde_json::from_slice::<Where>(&bytes).ok()?;
                    let mut culls = std::iter::once(w.last).chain(w.earlier);
                    let cull =
                        culls.find(|c| c.output.as_ref().is_some_and(|o| dir.starts_with(o)))?;
                    Some((w.root, cull))
                })
                .filter(|(root, _)| root.is_dir())
                .find_map(|(root, cull)| {
                    let card = is_card(&root);
                    let here = |id: &String| root.join(imai_cull::book::rel_of(id)).is_file();
                    (!card || cull.marks.keys().any(here)).then_some((root, card))
                })
        };
        let spawned = std::thread::Builder::new()
            .name("imai-shoot".into())
            .spawn(move || {
                let _ = reply.send(find());
            });
        drop(spawned);
        rx
    }

    /// Whether another Imai window was open first and keeps the settings.
    pub fn is_second(&self) -> bool {
        self.second.load(Ordering::Relaxed)
    }

    /// Takes the folder whose session record is `name`, letting go of the one before. The
    /// answer is `false` if another window has it: then the one before is kept.
    pub fn claim(&self, name: &str) -> mpsc::Receiver<bool> {
        let (reply, rx) = mpsc::channel();
        let queued = allowed_name(name)
            && self.tx.as_ref().is_some_and(|tx| {
                tx.send(Msg::Claim {
                    name: name.to_owned(),
                    reply: reply.clone(),
                })
                .is_ok()
            });
        if !queued {
            let _ = reply.send(true);
        }
        rx
    }

    /// Queues `bytes` to be written to `name` (in `sub`, if given) on the store's thread.
    pub fn save(&self, sub: Option<&'static str>, name: &str, bytes: Vec<u8>) {
        if !allowed_name(name) || sub.is_some_and(|s| !allowed_name(&format!("{s}.json"))) {
            tracing::error!(op = "save_settings", file = %name, "refused: not an Imai file name");
            return;
        }
        if let Some(tx) = &self.tx {
            let _ = tx.send(Msg::Write {
                sub,
                name: name.to_owned(),
                bytes,
            });
        }
    }

    /// Waits until queued writes are done (on exit, and in tests).
    pub fn flush(&self) {
        if let Some(tx) = &self.tx {
            let (done, wait) = mpsc::channel();
            if tx.send(Msg::Flush(done)).is_ok() {
                let _ = wait.recv();
            }
        }
    }
}

impl Drop for Store {
    fn drop(&mut self) {
        self.tx = None;
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// Reads `name` (in `sub`, if given) from Imai's folder `dir`: read-only, Imai's own file
/// names only. `Ok(None)` if there is none.
fn load_from(
    dir: Option<&Path>,
    sub: Option<&str>,
    name: &str,
) -> std::io::Result<Option<Vec<u8>>> {
    let Some(dir) = dir else { return Ok(None) };
    if !allowed_name(name) || sub.is_some_and(|s| !allowed_name(&format!("{s}.json"))) {
        return Ok(None);
    }
    let path = sub.map_or_else(|| dir.join(name), |s| dir.join(s).join(name));
    match std::fs::read(path) {
        Ok(b) => Ok(Some(b)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => {
            tracing::error!(op = "read_settings", file = %name, error = %e, "not read");
            Err(e)
        }
    }
}

/// Writes `bytes` to `dir/name` through a flushed temporary file and a rename.
fn write_atomic(dir: &Path, name: &str, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write as _;
    std::fs::create_dir_all(dir)?;
    let tmp = dir.join(format!(".{name}.tmp-{}", std::process::id()));
    let result = (|| {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        drop(f);
        std::fs::rename(&tmp, dir.join(name))
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_only_imai_names_and_round_trips() {
        assert!(allowed_name("settings.json"));
        assert!(allowed_name("session-0a1b.json"));
        for bad in [
            "../x.json",
            "a/b.json",
            ".json",
            "x.txt",
            "x.json.json",
            "é.json",
        ] {
            assert!(!allowed_name(bad), "{bad}");
        }
        let dir = tempfile::tempdir().unwrap();
        let s = Store::new(Some(dir.path().to_path_buf()));
        s.save(None, "settings.json", b"{\"a\":1}".to_vec());
        s.save(Some("sessions"), "s1.json", b"{}".to_vec());
        s.save(None, "../escape.json", b"x".to_vec());
        s.flush();
        assert_eq!(s.load(None, "settings.json").unwrap(), b"{\"a\":1}");
        assert_eq!(s.load(Some("sessions"), "s1.json").unwrap(), b"{}");
        assert!(!dir.path().parent().unwrap().join("escape.json").exists());
        // A read queued after a write sees the write.
        s.save(Some("sessions"), "s2.json", b"[2]".to_vec());
        let r = s.read_later(Some("sessions"), "s2.json");
        assert_eq!(r.recv().unwrap().unwrap(), b"[2]");
        assert!(s.read_later(None, "../x.json").recv().unwrap().is_none());
        assert!(
            Store::new(None)
                .read_later(None, "settings.json")
                .recv()
                .unwrap()
                .is_none()
        );
        // What is there but cannot be read (here: a folder in its place) is never written over.
        std::fs::create_dir(dir.path().join("sessions/s3.json")).unwrap();
        let r = s.read_later(Some("sessions"), "s3.json");
        assert!(r.recv().unwrap().is_none());
        s.save(Some("sessions"), "s3.json", b"[3]".to_vec());
        s.flush();
        std::fs::remove_dir(dir.path().join("sessions/s3.json")).unwrap();
        s.save(Some("sessions"), "s3.json", b"[3]".to_vec());
        s.flush();
        assert!(!dir.path().join("sessions/s3.json").exists());
        // Replacing keeps one file and no temporary names.
        s.save(None, "settings.json", b"{\"a\":2}".to_vec());
        s.flush();
        let names: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        assert!(names.iter().all(|n| !n.contains(".tmp-")), "{names:?}");
        assert_eq!(s.load(None, "settings.json").unwrap(), b"{\"a\":2}");
    }

    #[test]
    fn two_windows_do_not_write_over_each_other() {
        let dir = tempfile::tempdir().unwrap();
        let open = || {
            let s = Store::new(Some(dir.path().to_path_buf()));
            s.flush();
            s
        };
        let (first, second) = (open(), open());
        assert!(!first.is_second() && second.is_second());
        for s in [&second, &first] {
            let who = if s.is_second() { "2" } else { "1" };
            s.save(None, "settings.json", who.into());
            s.save(Some("learned"), "learned.json", who.into());
            s.flush();
        }
        second.save(None, "settings.json", b"2".to_vec());
        second.save(Some("sessions"), "session-2.json", b"2".to_vec());
        second.flush();
        assert_eq!(first.load(None, "settings.json").unwrap(), b"1");
        assert_eq!(first.load(Some("learned"), "learned.json").unwrap(), b"1");
        // Each folder's own files are the window's that has it open.
        assert_eq!(
            first.load(Some("sessions"), "session-2.json").unwrap(),
            b"2"
        );
        let got = |s: &Store, n: &str| s.claim(n).recv().unwrap();
        assert!(got(&first, "session-a.json"));
        assert!(!got(&second, "session-a.json"));
        assert!(got(&second, "session-b.json"));
        assert!(got(&first, "session-a.json"), "its own again");
        assert!(!got(&first, "session-b.json"));
        assert!(
            !got(&second, "session-a.json"),
            "kept when another is refused"
        );
        assert!(got(&first, "session-c.json"));
        assert!(got(&second, "session-a.json"), "let go");
        // Closed, the next window is the first again.
        drop((first, second));
        assert!(!open().is_second());
    }
}
