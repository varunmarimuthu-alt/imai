// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! The Close-up's pictures: the part of a photo the panel shows, cut out of the camera's full
//! preview on a worker, at the size of the panel. The full preview itself (up to 180 MB on the
//! graphics card) is neither turned upright, scaled nor sent there for it.
//!
//! Only the last request counts, and the last preview is kept, so looking elsewhere in the
//! same photo costs a few milliseconds.

use std::collections::{HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};

use imai_raw::{ReadMode, StoredPreview};

use crate::decoder::{CardBytes, FULL_PX, to_decoded};

/// What to cut out.
#[derive(Debug, Clone, PartialEq)]
pub struct Ask {
    /// The photo.
    pub id: usize,
    /// Its file.
    pub path: PathBuf,
    /// Left, top, right, bottom, as fractions of the upright photo.
    pub area: [f32; 4],
    /// Width and height on screen, in pixels.
    pub most: [u32; 2],
}

/// A part of a photo, ready to be shown.
#[derive(Debug, Clone)]
pub struct Part {
    /// What was asked for.
    pub ask: Ask,
    /// What it shows (whole pixels), as fractions of the upright photo.
    pub area: [f32; 4],
    /// The picture.
    pub image: Arc<egui::ColorImage>,
}

/// The last full preview decoded for the Close-up, also used when that photo is zoomed.
#[derive(Debug, Default)]
pub struct Held(Mutex<Option<(PathBuf, Arc<StoredPreview>)>>);

impl Held {
    fn lock(&self) -> MutexGuard<'_, Option<(PathBuf, Arc<StoredPreview>)>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The preview of `path`, if that is the one kept.
    pub fn of(&self, path: &std::path::Path) -> Option<Arc<StoredPreview>> {
        self.lock()
            .as_ref()
            .filter(|(p, _)| p == path)
            .map(|(_, s)| Arc::clone(s))
    }
}

#[derive(Default)]
struct State {
    next: Option<Ask>,
    /// Asked for all together ([`CloseUp::ask_all`]), the first first.
    later: VecDeque<Ask>,
    /// Those in `later` are for photos not shown yet: one at a time, so a worker is free for the
    /// photo the user turns to.
    ahead: bool,
    /// One of those is being made.
    making: bool,
    /// How long a part takes on this computer, in milliseconds.
    each: Option<f32>,
    /// Photos being decoded: another part of one waits for it rather than decoding it again.
    decoding: HashSet<usize>,
    done: Vec<Part>,
    /// Photos that cannot be decoded: not tried again until [`CloseUp::forget`].
    failed: HashSet<usize>,
    /// The photo asked for last.
    latest: Option<usize>,
    /// Goes up when everything is forgotten; what was begun before is dropped.
    round: u64,
    stop: bool,
}

struct Shared {
    state: Mutex<State>,
    wake: Condvar,
    held: Arc<Held>,
    bytes: Arc<CardBytes>,
    mode: ReadMode,
    repaint: Arc<dyn Fn() + Send + Sync>,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// The workers. Dropped, they end after what they are doing, without being waited for.
pub struct CloseUp(Arc<Shared>);

/// Two, so moving on does not wait for the photo left behind.
pub const WORKERS: usize = 2;

impl CloseUp {
    /// Starts them; `repaint` is called when a part is ready.
    pub fn start(
        bytes: Arc<CardBytes>,
        mode: ReadMode,
        repaint: Arc<dyn Fn() + Send + Sync>,
        workers: usize,
    ) -> Self {
        let shared = Arc::new(Shared {
            state: Mutex::default(),
            wake: Condvar::new(),
            held: Arc::default(),
            bytes,
            mode,
            repaint,
        });
        for n in 0..workers {
            let s = Arc::clone(&shared);
            if let Err(e) = std::thread::Builder::new()
                .name(format!("imai-closeup-{n}"))
                .spawn(move || work(&s))
            {
                tracing::error!(op = "start_worker", error = %e, "worker not started");
            }
        }
        Self(shared)
    }

    /// The preview kept, to share with the decoder.
    pub fn held(&self) -> Arc<Held> {
        Arc::clone(&self.0.held)
    }

    /// Asks for a part, instead of whatever was still waiting.
    pub fn ask(&self, ask: Ask) {
        let mut s = self.0.lock();
        if s.failed.contains(&ask.id) {
            return;
        }
        s.latest = Some(ask.id);
        s.next = Some(ask);
        drop(s);
        self.0.wake.notify_all();
    }

    /// Asks for these parts, of different photos, instead of those still waiting.
    pub fn ask_all(&self, asks: Vec<Ask>) {
        let mut s = self.0.lock();
        let failed = std::mem::take(&mut s.failed);
        s.later = asks
            .into_iter()
            .filter(|a| !failed.contains(&a.id))
            .collect();
        s.failed = failed;
        s.ahead = false;
        drop(s);
        self.0.wake.notify_all();
    }

    /// Asks for the parts of the photos that come next, the next one first, instead of those
    /// still waiting. What is shown now always goes before.
    pub fn ask_ahead(&self, asks: Vec<Ask>) {
        self.ask_all(asks);
        self.0.lock().ahead = true;
    }

    /// For how many photos to have the part ready before they are shown: a slower computer has
    /// to begin sooner.
    pub fn how_far_ahead(&self) -> usize {
        let each = self.0.lock().each.unwrap_or(0.0);
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // clamped
        let more = (each / 50.0).clamp(0.0, 8.0) as usize;
        3 + more
    }

    /// Lets go of a request nobody has begun: the user has moved on.
    pub fn never_mind(&self) {
        self.0.lock().next = None;
    }

    /// The parts that are ready.
    pub fn take(&self) -> Vec<Part> {
        std::mem::take(&mut self.0.lock().done)
    }

    /// Whether the photo's preview could not be decoded.
    pub fn has_failed(&self, id: usize) -> bool {
        self.0.lock().failed.contains(&id)
    }

    /// Forgets everything: the card was taken out or came back, or the photos changed.
    pub fn forget(&self) {
        let mut s = self.0.lock();
        s.next = None;
        s.later.clear();
        s.latest = None;
        s.done.clear();
        s.failed.clear();
        s.round += 1;
        drop(s);
        *self.0.held.lock() = None;
    }
}

impl Drop for CloseUp {
    fn drop(&mut self) {
        self.0.lock().stop = true;
        self.0.wake.notify_all();
    }
}

fn work(shared: &Shared) {
    loop {
        let (ask, round, early) = {
            let mut s = shared.lock();
            loop {
                if s.stop {
                    return;
                }
                if let Some(a) = s.next.take() {
                    if s.decoding.insert(a.id) {
                        break (a, s.round, false);
                    }
                    s.next = Some(a);
                }
                let free = s.later.iter().position(|a| !s.decoding.contains(&a.id));
                let free = free.filter(|_| !(s.ahead && s.making));
                if let Some(a) = free.and_then(|i| s.later.remove(i)) {
                    s.decoding.insert(a.id);
                    let early = s.ahead;
                    s.making |= early;
                    break (a, s.round, early);
                }
                s = shared.wake.wait(s).unwrap_or_else(PoisonError::into_inner);
            }
        };
        let path = ask.path.clone();
        let id = ask.id;
        let begun = std::time::Instant::now();
        let part = crate::logging::unharmed("close_up", &path, || {
            let whole = shared.held.of(&ask.path).map_or_else(
                || {
                    let file = shared.bytes.open(&ask.path, shared.mode).ok()?;
                    file.stored_preview().ok().map(Arc::new)
                },
                Some,
            )?;
            Some((cut(&whole, ask)?, whole))
        })
        .flatten();
        let mut s = shared.lock();
        s.decoding.remove(&id);
        if early {
            s.making = false;
            // Without what is cut out of a preview kept.
            let took = begun.elapsed().as_secs_f32() * 1000.0;
            s.each = Some(s.each.map_or(took, |e| e * 0.8 + took * 0.2));
        }
        if s.round == round {
            match part {
                Some((part, whole)) => {
                    // The other worker may be at a photo asked for later.
                    if s.latest == Some(id) {
                        *shared.held.lock() = Some((path, whole));
                    }
                    // Turned to while it was being made: there it is.
                    if s.next.as_ref() == Some(&part.ask) {
                        s.next = None;
                    }
                    s.done.push(part);
                }
                None => {
                    s.failed.insert(id);
                }
            }
        }
        drop(s);
        shared.wake.notify_all();
        (shared.repaint)();
    }
}

/// Cuts the part out.
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss
)] // pixels of a photo, clamped
fn cut(whole: &StoredPreview, ask: Ask) -> Option<Part> {
    let (w, h) = whole.size();
    // A hair of rounding must not add a row.
    let low = |v: f32, n: u32| ((v * n as f32 + 0.01).floor().max(0.0) as u32).min(n - 1);
    let high = |v: f32, n: u32| ((v * n as f32 - 0.01).ceil().max(0.0) as u32).min(n);
    if w == 0 || h == 0 {
        return None;
    }
    let min = (low(ask.area[0], w), low(ask.area[1], h));
    let max = (
        high(ask.area[2], w).max(min.0 + 1),
        high(ask.area[3], h).max(min.1 + 1),
    );
    // A few pixels more than there is room for are not worth softening the rest.
    let near = |have: u32, room: u32| have <= room.saturating_add(room / 50);
    let (have, room) = ((max.0 - min.0, max.1 - min.1), ask.most);
    let most = if near(have.0, room[0]) && near(have.1, room[1]) {
        have
    } else {
        (room[0].max(1), room[1].max(1))
    };
    let most = (most.0.min(FULL_PX), most.1.min(FULL_PX));
    let img = whole.part(min, max, most).ok()?;
    let area = [
        min.0 as f32 / w as f32,
        min.1 as f32 / h as f32,
        max.0 as f32 / w as f32,
        max.1 as f32 / h as f32,
    ];
    Some(Part {
        ask,
        area,
        image: to_decoded(&img, false).ok()?.image,
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used)] // tests
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    fn start() -> CloseUp {
        CloseUp::start(
            Arc::new(CardBytes::new(1 << 20)),
            ReadMode::Mapped,
            Arc::new(|| {}),
            WORKERS,
        )
    }

    fn ask(id: usize, path: &std::path::Path, area: [f32; 4]) -> Ask {
        Ask {
            id,
            path: path.to_path_buf(),
            area,
            most: [100, 100],
        }
    }

    fn wait(c: &CloseUp, what: impl Fn(&CloseUp) -> bool) {
        let t = Instant::now();
        while !what(c) {
            assert!(t.elapsed() < Duration::from_secs(30), "nothing came");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn only_the_part_asked_for_is_made_and_the_preview_is_kept() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("a.jpg");
        std::fs::write(&p, imai_raw::fixtures::jpeg(400, 200)).unwrap();
        let c = start();
        c.ask(ask(3, &p, [0.25, 0.0, 0.5, 0.5]));
        let mut got = Vec::new();
        let t = Instant::now();
        while got.is_empty() && t.elapsed() < Duration::from_secs(30) {
            got = c.take();
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(got[0].image.resolution(), [100, 100]);
        let off = got[0].area.iter().zip([0.25, 0.0, 0.5, 0.5]);
        assert!(off.into_iter().all(|(a, b)| (a - b).abs() < 1e-6));
        assert_eq!(c.held().of(&p).unwrap().size(), (400, 200));
        // Kept: another part comes even when the file has gone.
        std::fs::remove_file(&p).unwrap();
        c.ask(ask(3, &p, [0.0, 0.0, 1.0, 1.0]));
        wait(&c, |c| !c.0.lock().done.is_empty());
        assert_eq!(c.take()[0].image.resolution(), [100, 50]);
        c.forget();
        assert!(c.held().of(&p).is_none());
    }

    #[test]
    fn no_part_is_bigger_than_the_graphics_card_takes() {
        let img = imai_raw::RgbImage {
            width: 8256,
            height: 40,
            pixels: vec![7; 8256 * 40 * 3],
        };
        let whole = StoredPreview::new(img, imai_raw::model::Orientation::from_exif(1));
        let mut all = ask(1, std::path::Path::new("a"), [0.0, 0.0, 1.0, 1.0]);
        all.most = [8200, 40];
        assert_eq!(cut(&whole, all.clone()).unwrap().image.width(), 8192);
        // At 100 % a few pixels more than there is room for are kept as they are.
        all.area = [0.0, 0.0, 303.0 / 8256.0, 1.0];
        all.most = [300, 40];
        assert_eq!(cut(&whole, all).unwrap().image.resolution(), [303, 40]);
    }

    #[test]
    fn a_photo_that_cannot_be_read_is_not_tried_for_ever() {
        let c = start();
        let gone = std::path::Path::new("/nowhere/DSC_1.NEF");
        c.ask(ask(1, gone, [0.0, 0.0, 1.0, 1.0]));
        wait(&c, |c| c.has_failed(1));
        c.ask(ask(1, gone, [0.0, 0.0, 1.0, 1.0]));
        assert!(c.0.lock().next.is_none());
        c.forget();
        assert!(!c.has_failed(1));
    }
}
