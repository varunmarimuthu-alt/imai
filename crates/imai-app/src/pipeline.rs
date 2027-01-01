// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! The image pipeline: decodes thumbnails, screen previews and full-size previews on a pool of
//! worker threads, most urgent first, and keeps the results in memory-bounded caches.
//!
//! - **Levels:** [`Level::Thumb`] for the filmstrip, [`Level::Screen`] for the loupe at fit,
//!   [`Level::Full`] for 100 % and 200 %.
//! - **Priorities:** each frame the UI states what it wants ([`Pipeline::want`]), in order of
//!   urgency: the current photo's screen preview, then the read-ahead (next 3, previous 1), then
//!   visible thumbnails. Workers always take the most urgent queued job.
//! - **Cancellation:** anything no longer wanted is dropped from the queue, and a job already
//!   running is told to stop (decoders check [`Cancel::is_cancelled`] between steps).
//! - **Caches:** one least-recently-used cache per level, each with a byte budget taken from the
//!   total cache size (see [`budgets`]). Results never block the UI: they wait in the cache until
//!   the UI collects them with [`Pipeline::get`].
//!
//! The decoder is a trait so tests can drive the pipeline with fake decoders.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};

/// How big a decode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Level {
    /// Filmstrip thumbnail.
    Thumb,
    /// The loupe at fit.
    Screen,
    /// The full embedded preview, for 100 % and 200 %.
    Full,
}

impl Level {
    /// All levels.
    pub const ALL: [Level; 3] = [Level::Thumb, Level::Screen, Level::Full];

    fn index(self) -> usize {
        match self {
            Level::Thumb => 0,
            Level::Screen => 1,
            Level::Full => 2,
        }
    }
}

/// A decoded image, ready for upload: egui's own image type, built on the worker, so the UI
/// thread hands it to the GPU without converting or copying a pixel (a full preview is up to
/// 180 MB), plus what the panels need.
#[derive(Debug, Clone)]
pub struct Decoded {
    /// Width and height in pixels.
    pub size: [usize; 2],
    /// The pixels, sRGB with opaque alpha.
    pub image: Arc<egui::ColorImage>,
    /// Luminance and RGB histograms (256 bins each), computed on the worker for screen images.
    pub histogram: Option<Arc<[Vec<u32>; 4]>>,
}

impl Decoded {
    /// Bytes this image holds in the cache.
    pub fn bytes(&self) -> usize {
        self.image.as_raw().len()
    }
}

/// Tells a running decode to stop early.
#[derive(Debug, Clone, Default)]
pub struct Cancel(Arc<AtomicBool>);

impl Cancel {
    /// True once the result is no longer wanted.
    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }

    fn cancel(&self) {
        self.0.store(true, Ordering::Relaxed);
    }

    /// The same job's token.
    fn same(&self, other: &Cancel) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

/// Decodes photo `id` at a level. Implemented by the real decoder (imai-raw) and by test fakes.
pub trait Decode: Send + Sync + 'static {
    /// Decodes, checking `cancel` between steps.
    ///
    /// # Errors
    /// A message for the user and the error log.
    fn decode(&self, id: usize, level: Level, cancel: &Cancel) -> Result<Decoded, String>;
}

/// A cache key.
pub type Key = (usize, Level);

/// Cache budgets per level from the total, in bytes: thumbnails 15 %, screen 55 %, full 30 %.
pub fn budgets(total: usize) -> [usize; 3] {
    [total / 100 * 15, total / 100 * 55, total / 100 * 30]
}

/// The default total cache size: a quarter of the memory available now, between 256 MB and
/// 4 GB. Asked once, before the window opens.
pub fn default_cache_bytes(available: u64) -> usize {
    let quarter = usize::try_from(available / 4).unwrap_or(usize::MAX);
    quarter.clamp(256 << 20, 4 << 30)
}

/// A least-recently-used cache with a byte budget.
#[derive(Debug, Default)]
struct Lru {
    budget: usize,
    used: usize,
    tick: u64,
    items: HashMap<usize, (Arc<Decoded>, u64)>,
}

impl Lru {
    fn get(&mut self, id: usize) -> Option<Arc<Decoded>> {
        self.tick += 1;
        let t = self.tick;
        self.items.get_mut(&id).map(|(d, used)| {
            *used = t;
            Arc::clone(d)
        })
    }

    fn contains(&self, id: usize) -> bool {
        self.items.contains_key(&id)
    }

    /// Inserts, then evicts the least recently used until within budget, never evicting the
    /// ids in `keep` (what the UI wants right now).
    fn insert(&mut self, id: usize, d: Arc<Decoded>, keep: &[usize]) {
        self.tick += 1;
        let size = d.bytes();
        if let Some((old, _)) = self.items.insert(id, (d, self.tick)) {
            self.used -= old.bytes();
        }
        self.used += size;
        while self.used > self.budget {
            let victim = self
                .items
                .iter()
                .filter(|(k, _)| !keep.contains(k))
                .min_by_key(|(_, (_, t))| *t)
                .map(|(k, _)| *k);
            let Some(v) = victim else { break };
            if let Some((old, _)) = self.items.remove(&v) {
                self.used -= old.bytes();
            }
        }
    }

    fn clear(&mut self) {
        self.items.clear();
        self.used = 0;
    }
}

#[derive(Debug)]
struct Job {
    key: Key,
    /// Lower is more urgent.
    priority: u32,
    cancel: Cancel,
}

#[derive(Default)]
struct State {
    queue: Vec<Job>,
    running: HashMap<Key, Cancel>,
    /// Workers on a full preview, cancelled ones included.
    full: usize,
    wanted: Vec<Key>,
    caches: [Lru; 3],
    failed: HashMap<Key, String>,
    shutdown: bool,
    /// Bumped on every change the UI should see.
    generation: u64,
}

struct Shared {
    state: Mutex<State>,
    wake: Condvar,
    decoded: AtomicU64,
    /// How many workers may be on full previews at once: they are slow and cannot be stopped in
    /// the middle, so one worker is always left for the next photo.
    most_full: usize,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        // A worker that panicked mid-decode poisons nothing we cannot use: the state is only
        // queues and caches, always left consistent between statements.
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

/// The worker pool and its caches.
pub struct Pipeline {
    shared: Arc<Shared>,
    workers: Vec<std::thread::JoinHandle<()>>,
}

impl Pipeline {
    /// Starts `threads` workers decoding with `decoder`, with `cache_bytes` of cache in total.
    /// `on_ready` is called (on a worker) after each finished decode, e.g. to repaint the UI.
    pub fn new(
        decoder: &Arc<dyn Decode>,
        threads: usize,
        cache_bytes: usize,
        on_ready: &Arc<dyn Fn() + Send + Sync>,
    ) -> Self {
        let mut state = State::default();
        for (c, b) in state.caches.iter_mut().zip(budgets(cache_bytes)) {
            c.budget = b;
        }
        let shared = Arc::new(Shared {
            state: Mutex::new(state),
            wake: Condvar::new(),
            decoded: AtomicU64::new(0),
            most_full: threads.saturating_sub(1).max(1),
        });
        let workers = (0..threads.max(1))
            .filter_map(|n| {
                let shared = Arc::clone(&shared);
                let decoder = Arc::clone(decoder);
                let on_ready = Arc::clone(on_ready);
                std::thread::Builder::new()
                    .name(format!("imai-decode-{n}"))
                    .spawn(move || worker(&shared, decoder.as_ref(), on_ready.as_ref()))
                    .map_err(
                        |e| tracing::error!(op = "start_worker", error = %e, "worker not started"),
                    )
                    .ok()
            })
            .collect();
        Self { shared, workers }
    }

    /// States what the UI wants, most urgent first. Queued jobs no longer wanted are dropped,
    /// running ones are cancelled, and anything wanted but neither cached nor queued is queued.
    pub fn want(&self, wanted: &[Key]) {
        let mut s = self.shared.lock();
        if s.wanted == wanted {
            return;
        }
        s.wanted = wanted.to_vec();
        s.queue.retain(|j| wanted.contains(&j.key));
        for (key, cancel) in &s.running {
            if !wanted.contains(key) {
                cancel.cancel();
            }
        }
        for (prio, &key) in (0u32..).zip(wanted) {
            let cached = s.caches[key.1.index()].contains(key.0);
            let failed = s.failed.contains_key(&key);
            // A running job that was cancelled (the user moved away and came back before it
            // stopped) will throw its result away: queue a fresh one, or the photo would wait
            // for a result that never comes.
            let running = s.running.get(&key).is_some_and(|c| !c.is_cancelled());
            if cached || failed || running {
                continue;
            }
            if let Some(j) = s.queue.iter_mut().find(|j| j.key == key) {
                j.priority = prio;
            } else {
                s.queue.push(Job {
                    key,
                    priority: prio,
                    cancel: Cancel::default(),
                });
            }
        }
        // Re-rank queued jobs by their place in the new list.
        for j in &mut s.queue {
            if let Some(p) = wanted.iter().position(|k| *k == j.key) {
                j.priority = u32::try_from(p).unwrap_or(u32::MAX);
            }
        }
        drop(s);
        self.shared.wake.notify_all();
    }

    /// A cached result, marking it recently used.
    pub fn get(&self, key: Key) -> Option<Arc<Decoded>> {
        self.shared.lock().caches[key.1.index()].get(key.0)
    }

    /// The error for a key that failed to decode, if any.
    pub fn error(&self, key: Key) -> Option<String> {
        self.shared.lock().failed.get(&key).cloned()
    }

    /// Changes the total cache size; shrinking evicts at once.
    pub fn set_cache_bytes(&self, total: usize) {
        let mut s = self.shared.lock();
        let keep: Vec<Key> = s.wanted.clone();
        for (i, (c, b)) in s.caches.iter_mut().zip(budgets(total)).enumerate() {
            c.budget = b;
            let ids: Vec<usize> = keep
                .iter()
                .filter(|k| k.1.index() == i)
                .map(|k| k.0)
                .collect();
            // Re-inserting nothing: evict by inserting a zero-size marker is not needed; a
            // shrink is applied on the next insert, so evict here directly.
            while c.used > c.budget {
                let victim = c
                    .items
                    .iter()
                    .filter(|(k, _)| !ids.contains(k))
                    .min_by_key(|(_, (_, t))| *t)
                    .map(|(k, _)| *k);
                let Some(v) = victim else { break };
                if let Some((old, _)) = c.items.remove(&v) {
                    c.used -= old.bytes();
                }
            }
        }
    }

    /// Forgets everything (a new folder, or the card came back): queue, caches and failures.
    pub fn reset(&self) {
        let mut s = self.shared.lock();
        for (_, c) in s.running.drain() {
            c.cancel();
        }
        s.queue.clear();
        s.wanted.clear();
        s.failed.clear();
        for c in &mut s.caches {
            c.clear();
        }
        s.generation += 1;
    }

    /// Forgets failures only, so they are tried again (the card came back).
    pub fn retry_failed(&self) {
        let mut s = self.shared.lock();
        s.failed.clear();
        s.wanted.clear();
    }

    /// Whether a photo could not be had for this reason.
    pub fn failed_for(&self, why: &str) -> bool {
        self.shared.lock().failed.values().any(|e| e == why)
    }

    /// Bytes used per level, for Settings.
    pub fn cache_used(&self) -> [usize; 3] {
        let s = self.shared.lock();
        [s.caches[0].used, s.caches[1].used, s.caches[2].used]
    }

    /// How many decodes have finished, for tests.
    pub fn decoded(&self) -> u64 {
        self.shared.decoded.load(Ordering::Relaxed)
    }

    /// Jobs queued or running, for tests and the status bar.
    pub fn busy(&self) -> usize {
        let s = self.shared.lock();
        s.queue.len() + s.running.len()
    }

    /// Bumped whenever a result lands or the pipeline is reset.
    pub fn generation(&self) -> u64 {
        self.shared.lock().generation
    }

    /// Whether anything of this level is queued or running.
    pub fn is_busy_with(&self, level: Level) -> bool {
        let s = self.shared.lock();
        let running = |(k, c): (&Key, &Cancel)| k.1 == level && !c.is_cancelled();
        s.queue.iter().any(|j| j.key.1 == level) || s.running.iter().any(running)
    }
}

impl Drop for Pipeline {
    /// Tells the workers to stop and lets them go without waiting: the pipeline is dropped on
    /// the UI thread (a new folder is opened), and a decode reading a whole RAW from a slow
    /// card must not freeze the window. Each worker ends after its current decode, whose
    /// result is discarded.
    fn drop(&mut self) {
        {
            let mut s = self.shared.lock();
            s.shutdown = true;
            s.queue.clear();
            for c in s.running.values() {
                c.cancel();
            }
        }
        self.shared.wake.notify_all();
        self.workers.clear();
    }
}

fn worker(shared: &Shared, decoder: &dyn Decode, on_ready: &(dyn Fn() + Send + Sync)) {
    loop {
        let job = {
            let mut s = shared.lock();
            loop {
                if s.shutdown {
                    return;
                }
                if let Some(i) = s
                    .queue
                    .iter()
                    .enumerate()
                    .filter(|(_, j)| j.key.1 != Level::Full || s.full < shared.most_full)
                    .min_by_key(|(_, j)| j.priority)
                    .map(|(i, _)| i)
                {
                    let job = s.queue.swap_remove(i);
                    s.full += usize::from(job.key.1 == Level::Full);
                    // Replaces a cancelled run of the same key, whose result is discarded.
                    s.running.insert(job.key, job.cancel.clone());
                    break job;
                }
                s = shared
                    .wake
                    .wait(s)
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
            }
        };
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            decoder.decode(job.key.0, job.key.1, &job.cancel)
        }))
        .unwrap_or_else(|_| Err("the decoder stopped unexpectedly".to_owned()));
        let mut s = shared.lock();
        s.full -= usize::from(job.key.1 == Level::Full);
        // Only forget our own entry: a fresh job for the same key may be running by now.
        if s.running.get(&job.key).is_some_and(|c| c.same(&job.cancel)) {
            s.running.remove(&job.key);
        }
        if job.cancel.is_cancelled() {
            continue;
        }
        match result {
            Ok(d) => {
                let keep: Vec<usize> = s
                    .wanted
                    .iter()
                    .filter(|k| k.1 == job.key.1)
                    .map(|k| k.0)
                    .collect();
                s.caches[job.key.1.index()].insert(job.key.0, Arc::new(d), &keep);
            }
            Err(e) => {
                s.failed.insert(job.key, e);
            }
        }
        s.generation += 1;
        drop(s);
        shared.decoded.fetch_add(1, Ordering::Relaxed);
        on_ready();
    }
}

/// What the UI wants for the current photo `cur`: its screen preview, its thumbnail,
/// read-ahead of `ahead` next and 1 previous screen previews *among the photos shown* (`order`,
/// ascending: the filter's), the full preview if zoomed, then the `visible` thumbnails (photos
/// in the filmstrip's cells), nearest first.
pub fn wanted_for(
    cur: usize,
    order: &[usize],
    ahead: usize,
    full: bool,
    visible: &[usize],
) -> Vec<Key> {
    let mut w = Vec::new();
    if full {
        w.push((cur, Level::Full));
    }
    w.push((cur, Level::Screen));
    w.push((cur, Level::Thumb));
    // The order is the filmstrip's, which may put some photos at the end: go by place.
    let at = position_in(order, cur);
    let pos = if order.get(at) == Some(&cur) {
        at + 1
    } else {
        at
    };
    for &i in order[pos.min(order.len())..].iter().take(ahead) {
        w.push((i, Level::Screen));
    }
    if at > 0 {
        w.push((order[at - 1], Level::Screen));
    }
    let mut thumbs: Vec<usize> = visible.iter().copied().filter(|&i| i != cur).collect();
    thumbs.sort_by_key(|&i| i.abs_diff(cur));
    w.extend(thumbs.into_iter().map(|i| (i, Level::Thumb)));
    w
}

/// Where `cur` is in the filmstrip's order, or, when it is filtered out, where it would be:
/// before the first photo after it.
pub fn position_in(order: &[usize], cur: usize) -> usize {
    order
        .iter()
        .position(|&i| i == cur)
        .or_else(|| order.iter().position(|&i| i > cur))
        .unwrap_or(order.len())
}

/// Luminance (Rec. 709) and R, G, B histograms of RGBA pixels, 256 bins each.
#[allow(clippy::many_single_char_names)] // h, r, g, b, y: the usual colour names
pub fn histograms(rgba: &[u8]) -> [Vec<u32>; 4] {
    let mut h = [
        vec![0u32; 256],
        vec![0u32; 256],
        vec![0u32; 256],
        vec![0u32; 256],
    ];
    for px in rgba.as_chunks::<4>().0 {
        let (r, g, b) = (u32::from(px[0]), u32::from(px[1]), u32::from(px[2]));
        // Integer Rec. 709 weights (×1024): 218, 732, 74.
        let y = ((218 * r + 732 * g + 74 * b) >> 10).min(255);
        h[0][y as usize] += 1;
        h[1][px[0] as usize] += 1;
        h[2][px[1] as usize] += 1;
        h[3][px[2] as usize] += 1;
    }
    h
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;
    use std::time::{Duration, Instant};

    /// A fake decoder: records the order of decodes, sleeps `delay`, and makes images of
    /// `side × side` pixels. Stops early when cancelled.
    struct Fake {
        order: Mutex<Vec<Key>>,
        delay: Duration,
        side: usize,
        cancelled: AtomicUsize,
        gate: Mutex<bool>,
        open: Condvar,
    }

    impl Fake {
        fn new(delay_ms: u64, side: usize) -> Arc<Self> {
            Arc::new(Self {
                order: Mutex::new(Vec::new()),
                delay: Duration::from_millis(delay_ms),
                side,
                cancelled: AtomicUsize::new(0),
                gate: Mutex::new(true),
                open: Condvar::new(),
            })
        }
    }

    impl Decode for Fake {
        fn decode(&self, id: usize, level: Level, cancel: &Cancel) -> Result<Decoded, String> {
            let mut g = self.gate.lock().unwrap();
            while !*g {
                g = self.open.wait(g).unwrap();
            }
            drop(g);
            self.order.lock().unwrap().push((id, level));
            let steps = 10;
            for _ in 0..steps {
                if cancel.is_cancelled() {
                    self.cancelled.fetch_add(1, Ordering::SeqCst);
                    return Err("cancelled".into());
                }
                std::thread::sleep(self.delay / steps);
            }
            if id == 999 {
                return Err("bad file".into());
            }
            Ok(Decoded {
                size: [self.side, self.side],
                image: Arc::new(egui::ColorImage::new(
                    [self.side, self.side],
                    vec![egui::Color32::GRAY; self.side * self.side],
                )),
                histogram: None,
            })
        }
    }

    fn wait_until(mut f: impl FnMut() -> bool) {
        let t = Instant::now();
        while !f() {
            assert!(t.elapsed() < Duration::from_secs(10), "timed out");
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    fn pipeline(fake: &Arc<Fake>, threads: usize, cache: usize) -> Pipeline {
        let decoder: Arc<dyn Decode> = Arc::clone(fake) as Arc<dyn Decode>;
        let ready: Arc<dyn Fn() + Send + Sync> = Arc::new(|| {});
        Pipeline::new(&decoder, threads, cache, &ready)
    }

    #[test]
    fn most_urgent_first() {
        let fake = Fake::new(1, 4);
        *fake.gate.lock().unwrap() = false; // hold the worker until everything is queued
        let p = pipeline(&fake, 1, 1 << 20);
        let all: Vec<usize> = (0..100).collect();
        let wanted = wanted_for(5, &all, 3, false, &all[..10]);
        p.want(&wanted);
        *fake.gate.lock().unwrap() = true;
        fake.open.notify_all();
        wait_until(|| p.busy() == 0);
        let order = fake.order.lock().unwrap().clone();
        assert_eq!(order, wanted, "decoded in the order wanted");
        assert_eq!(
            &order[..6],
            &[
                (5, Level::Screen),
                (5, Level::Thumb),
                (6, Level::Screen),
                (7, Level::Screen),
                (8, Level::Screen),
                (4, Level::Screen)
            ]
        );
    }

    #[test]
    fn full_previews_leave_a_worker_for_the_next_photo() {
        let fake = Fake::new(1, 4);
        *fake.gate.lock().unwrap() = false;
        let p = pipeline(&fake, 2, 1 << 20);
        p.want(&[(1, Level::Full), (2, Level::Full), (3, Level::Screen)]);
        // Both workers are held in their first job: only one of them on a full preview.
        wait_until(|| p.shared.lock().running.len() == 2);
        *fake.gate.lock().unwrap() = true;
        fake.open.notify_all();
        wait_until(|| p.get((2, Level::Full)).is_some());
        let last = fake.order.lock().unwrap().last().copied();
        assert_eq!(last, Some((2, Level::Full)));
    }

    #[test]
    fn moving_on_cancels_and_drops_what_is_no_longer_wanted() {
        let fake = Fake::new(200, 4);
        let p = pipeline(&fake, 1, 1 << 20);
        p.want(&[(1, Level::Screen), (2, Level::Screen), (3, Level::Screen)]);
        wait_until(|| fake.order.lock().unwrap().len() == 1); // 1 is running
        // The user moves far away: 1 is cancelled, 2 and 3 never start.
        p.want(&[(50, Level::Screen)]);
        wait_until(|| p.get((50, Level::Screen)).is_some());
        assert_eq!(fake.cancelled.load(Ordering::SeqCst), 1);
        let order = fake.order.lock().unwrap().clone();
        assert_eq!(order, vec![(1, Level::Screen), (50, Level::Screen)]);
        assert!(
            p.get((1, Level::Screen)).is_none(),
            "cancelled work is not cached"
        );
    }

    #[test]
    fn coming_back_before_a_cancelled_decode_stops_decodes_it_again() {
        // Regression: the user moves away (the running decode is cancelled) and back before it
        // has stopped. The cancelled run's result is thrown away, so a fresh job must be queued
        // or the photo would show "Loading…" for ever (the wanted list no longer changes).
        let fake = Fake::new(200, 4);
        let p = pipeline(&fake, 1, 1 << 20);
        p.want(&[(1, Level::Screen)]);
        wait_until(|| fake.order.lock().unwrap().len() == 1); // 1 is running
        p.want(&[(50, Level::Screen)]);
        p.want(&[(1, Level::Screen)]);
        wait_until(|| p.get((1, Level::Screen)).is_some());
        assert_eq!(fake.cancelled.load(Ordering::SeqCst), 1);
        wait_until(|| p.busy() == 0);
        assert!(p.get((50, Level::Screen)).is_none(), "50 was never decoded");
    }

    #[test]
    fn dropping_the_pipeline_does_not_wait_for_a_running_decode() {
        // Regression: opening another folder drops the pipeline on the UI thread; it used to
        // join the workers, freezing the window until a slow decode (a RAW read from a card)
        // finished.
        let fake = Fake::new(0, 4);
        *fake.gate.lock().unwrap() = false; // the decode blocks, deaf to cancellation
        let p = pipeline(&fake, 1, 1 << 20);
        p.want(&[(1, Level::Screen)]);
        wait_until(|| p.busy() == 1 && p.shared.lock().queue.is_empty());
        let t = Instant::now();
        drop(p);
        assert!(
            t.elapsed() < Duration::from_millis(100),
            "{:?}",
            t.elapsed()
        );
        *fake.gate.lock().unwrap() = true;
        fake.open.notify_all();
    }

    #[test]
    fn caches_evict_least_recently_used_within_budget() {
        // Screen budget: 55 % of 1000 × 64 B (8 × 8 RGBA = 256 B each) holds 2 images.
        let fake = Fake::new(0, 8);
        let p = pipeline(&fake, 1, 1000);
        for id in 0..2 {
            p.want(&[(id, Level::Screen)]);
            wait_until(|| p.get((id, Level::Screen)).is_some());
        }
        let _ = p.get((0, Level::Screen)); // 0 is now more recent than 1
        p.want(&[(2, Level::Screen)]);
        wait_until(|| p.get((2, Level::Screen)).is_some());
        assert!(p.get((0, Level::Screen)).is_some(), "recently used kept");
        assert!(
            p.get((1, Level::Screen)).is_none(),
            "least recently used evicted"
        );
        assert!(p.cache_used()[1] <= budgets(1000)[1]);
        // Shrinking the cache evicts at once, sparing what is wanted.
        p.set_cache_bytes(500);
        assert!(p.get((2, Level::Screen)).is_some());
        assert!(p.cache_used()[1] <= budgets(500)[1].max(256));
    }

    #[test]
    fn failures_are_remembered_and_not_retried_until_asked() {
        let fake = Fake::new(0, 4);
        let p = pipeline(&fake, 2, 1 << 20);
        p.want(&[(999, Level::Screen)]);
        wait_until(|| p.error((999, Level::Screen)).is_some());
        p.want(&[]);
        p.want(&[(999, Level::Screen)]);
        std::thread::sleep(Duration::from_millis(20));
        assert_eq!(fake.order.lock().unwrap().len(), 1, "not retried");
        p.retry_failed();
        p.want(&[(999, Level::Screen)]);
        wait_until(|| fake.order.lock().unwrap().len() == 2);
    }

    #[test]
    fn read_ahead_makes_the_next_photo_instant() {
        let fake = Fake::new(5, 16);
        let p = pipeline(&fake, 3, 1 << 24);
        let all: Vec<usize> = (0..50).collect();
        p.want(&wanted_for(0, &all, 3, false, &[]));
        wait_until(|| p.busy() == 0);
        // Moving to the next photo: its screen preview is already cached.
        let t = Instant::now();
        assert!(p.get((1, Level::Screen)).is_some());
        assert!(t.elapsed() < Duration::from_millis(50));
    }

    #[test]
    fn histograms_count_every_pixel() {
        let h = histograms(&[255, 0, 0, 255, 0, 0, 0, 255]);
        assert_eq!(h[1][255], 1);
        assert_eq!(h[0][0], 1);
        assert_eq!(h[0].iter().sum::<u32>(), 2);
    }

    #[test]
    fn default_cache_size_is_bounded() {
        assert_eq!(default_cache_bytes(0), 256 << 20);
        assert_eq!(default_cache_bytes(64 << 30), 4 << 30);
        assert_eq!(default_cache_bytes(8 << 30), 2 << 30);
    }

    #[test]
    fn read_ahead_follows_the_filter() {
        // Shown: photos 0, 40, 41, 299 (a Picks filter, say); current 40.
        let order = [0usize, 40, 41, 299];
        let w = wanted_for(40, &order, 3, false, &order);
        let screens: Vec<usize> = w
            .iter()
            .filter(|(_, l)| *l == Level::Screen)
            .map(|(i, _)| *i)
            .collect();
        assert_eq!(screens, vec![40, 41, 299, 0]);
        let thumbs = w.iter().filter(|(_, l)| *l == Level::Thumb).count();
        assert_eq!(thumbs, 4, "only shown photos get thumbnails");
    }
}
