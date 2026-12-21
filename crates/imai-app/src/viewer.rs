// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! The viewer: an opened folder's photos, the loupe, the filmstrip, the Info, Histogram and
//! Close-up panels, and the work behind them (metadata, decoding, RAW histograms, watching a
//! card), all on worker threads. The UI thread only reads results and paints.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

use egui::epaint::{CornerRadius, Stroke};
use egui::{Color32, Pos2, Rect, RichText, Sense, TextureHandle, TextureOptions, Ui, Vec2};
use imai_raw::ReadMode;

use crate::decoder::{CARD_REMOVED, CardBytes, RawDecoder};
use crate::library::{self, Kind, Library, PhotoMeta, StandaloneJpegs};
use crate::pipeline::{self, Decode, Key, Level, Pipeline};
use crate::session::{self, Cull, Decision, Filter, Pointer};
use crate::theme::{self, UNIT, tokens};
use imai_cull::book::Edit;

/// A folder being opened: listing and card detection on a worker.
pub struct Opening {
    rx: Receiver<Result<Opened, String>>,
    /// The folder.
    pub root: PathBuf,
}

/// The result of listing a folder.
pub struct Opened {
    /// The photos, naturally sorted, without metadata yet.
    pub lib: Library,
    /// On removable media.
    pub removable: bool,
    /// The folder's record (marks and output folder from an earlier run), read on the worker.
    pub pointer: Pointer,
}

impl Opening {
    /// Lists `root` on a worker thread, which also takes its record from `saved`
    /// (a [`crate::storage::Store::read_later`] answer) and parses it.
    pub fn start(
        root: PathBuf,
        recursive: bool,
        standalone: StandaloneJpegs,
        saved: Receiver<Option<Vec<u8>>>,
    ) -> Self {
        let (tx, rx) = mpsc::channel();
        let r = root.clone();
        std::thread::Builder::new()
            .name("imai-open".into())
            .spawn(move || {
                let removable = imai_raw::media::is_removable(&r);
                let result = library::list(&r, recursive)
                    .map(|entries| {
                        let saved = saved.recv().ok().flatten();
                        Opened {
                            lib: library::build(&r, entries, standalone),
                            removable,
                            pointer: Pointer::parse(&r, saved.as_deref()),
                        }
                    })
                    .map_err(|e| {
                        tracing::error!(op = "open_folder", error = %e, "folder could not be listed");
                        e.to_string()
                    });
                let _ = tx.send(result);
            })
            .map_err(|e| tracing::error!(op = "open_folder", error = %e, "worker not started"))
            .ok();
        Self { rx, root }
    }

    /// The listing, once done.
    pub fn poll(&self) -> Option<Result<Opened, String>> {
        self.rx.try_recv().ok()
    }
}

/// Fit, or a zoom factor (1 = 100 %: one preview pixel per screen pixel) about a centre.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Zoom {
    /// `None` is fit.
    pub scale: Option<f32>,
    /// Centre of the view in image pixels (full-preview coordinates).
    pub center: Vec2,
}

impl Default for Zoom {
    fn default() -> Self {
        Self {
            scale: None,
            center: Vec2::ZERO,
        }
    }
}

/// Uploaded textures, least recently used dropped first.
#[derive(Default)]
struct Textures {
    map: HashMap<Key, (TextureHandle, u64)>,
    tick: u64,
    counts: [usize; 3],
}

fn level_index(l: Level) -> usize {
    match l {
        Level::Thumb => 0,
        Level::Screen => 1,
        Level::Full => 2,
    }
}

impl Textures {
    fn get(&mut self, key: Key) -> Option<TextureHandle> {
        self.tick += 1;
        let t = self.tick;
        self.map.get_mut(&key).map(|(h, used)| {
            *used = t;
            h.clone()
        })
    }

    fn insert(&mut self, key: Key, h: TextureHandle) {
        self.tick += 1;
        if self.map.insert(key, (h, self.tick)).is_none() {
            self.counts[level_index(key.1)] += 1;
        }
        // Kept on the GPU: plenty of thumbnails, a few screen previews, two full ones. Only
        // the inserted level is checked, and only when over its limit.
        let max = match key.1 {
            Level::Thumb => 800,
            Level::Screen => 8,
            Level::Full => 2,
        };
        while self.counts[level_index(key.1)] > max {
            let oldest = self
                .map
                .iter()
                .filter(|(k, _)| k.1 == key.1 && **k != key)
                .min_by_key(|(_, (_, t))| *t)
                .map(|(k, _)| *k);
            let Some(k) = oldest else { break };
            self.map.remove(&k);
            self.counts[level_index(key.1)] -= 1;
        }
    }

    fn clear(&mut self) {
        self.map.clear();
        self.counts = [0; 3];
    }
}

enum MetaMsg {
    One(usize, PhotoMeta),
    Done,
}

/// How long a photo is shown before the Close-up decodes its full preview.
pub const CLOSEUP_DWELL: Duration = Duration::from_millis(250);

/// RAW histograms kept in memory before the oldest are forgotten.
const RAW_HISTOGRAMS_KEPT: usize = 256;

/// The panels, by settings name.
pub const PANELS: [(&str, &str); 3] = [
    ("info", "Info"),
    ("histogram", "Histogram"),
    ("close-up", "Close-up"),
];

/// An opened folder in the viewer.
// Independent view and progress flags, each shown or tested on its own.
#[allow(clippy::struct_excessive_bools)]
pub struct Viewer {
    /// The photos.
    pub lib: Library,
    /// Index into `lib.photos`.
    pub cur: usize,
    /// On removable media.
    pub removable: bool,
    /// Copied into memory (card) or mapped (fixed disk).
    pub mode: ReadMode,
    /// Marks, undo, and the output folder's writer.
    pub cull: Cull,
    /// Which photos the filmstrip shows.
    pub filter: Filter,
    /// Indices into `lib.photos` that the filter shows, ascending.
    order: Vec<usize>,
    /// What `order` was computed from: (marks generation, filter, photo count).
    order_key: Option<(u64, Filter, usize)>,
    /// Where the photo was drawn in the last frame.
    loupe_area: Option<Rect>,
    /// Toolbar counts and what they were computed from.
    counts: (Option<(u64, Filter, usize, bool)>, session::Counts),
    /// Loupe zoom.
    pub zoom: Zoom,
    /// Space held: 100 % at the focus point.
    pub peeking: bool,
    /// A one-line note for the status bar, cleared when the photo changes.
    pub note: Option<String>,
    /// Compare view (V): the current photo's burst side by side.
    pub compare: bool,
    /// Where each compare tile was drawn in the last frame, with its photo (tests).
    compare_tiles: Vec<(usize, Rect)>,
    /// Show the focus box on the loupe.
    pub show_focus: bool,
    /// Metadata read for every photo, and the library sorted by time.
    pub ready: bool,
    /// Metadata read so far.
    pub meta_done: usize,
    /// The card's folder has gone (pulled out).
    pub card_gone: bool,
    /// Read-ahead depth.
    pub read_ahead: usize,
    /// Card files read once and shared by metadata, previews and the histogram.
    pub card_bytes: Arc<CardBytes>,
    /// Sharpness scores by photo id (`None`: could not be measured).
    pub sharp: HashMap<usize, Option<u8>>,
    /// Each shown photo's burst number (by index in `lib.photos`), once metadata is read.
    bursts: Vec<Option<usize>>,
    /// Each burst's sharpest frame (index in `lib.photos`) and whether every frame is scored.
    burst_best: HashMap<usize, (usize, bool)>,
    /// What `bursts` was computed from: (photo count, all metadata read).
    bursts_key: Option<(usize, bool)>,
    /// What the scorer was last asked for: (current photo, photo count, metadata read, scored).
    score_plan: Option<(usize, usize, bool, usize)>,
    scorer: crate::sharpness::Scorer,
    paths: Arc<RwLock<Vec<PathBuf>>>,
    pipeline: Pipeline,
    textures: Textures,
    meta_rx: Receiver<MetaMsg>,
    meta_total: usize,
    raw_hist: HashMap<usize, Result<imai_raw::Histogram, String>>,
    raw_rx: Option<Receiver<(usize, Result<imai_raw::Histogram, String>)>>,
    cur_since: Instant,
    watch_rx: Option<Receiver<bool>>,
    strip_offset: f32,
    /// The filmstrip and the shown photo's cell in the last frame (tests).
    strip_area: Option<(Rect, Option<Rect>)>,
    visible: Vec<usize>,
    /// Image rect on screen last frame, for zoom-at-cursor.
    image_rect: Option<Rect>,
    /// When Ctrl + wheel last stepped the zoom.
    last_wheel_zoom: Option<Instant>,
    standalone: StandaloneJpegs,
}

impl Viewer {
    /// A viewer for a listed folder. Starts reading metadata and, for a card, watching for its
    /// removal.
    #[allow(clippy::too_many_lines)] // the workers it starts, one after another
    pub fn new(
        ctx: &egui::Context,
        opened: Opened,
        cache_bytes: usize,
        read_ahead: usize,
        standalone: StandaloneJpegs,
        cull: (session::SaveMode, bool),
    ) -> Self {
        let Opened {
            lib,
            removable,
            pointer,
        } = opened;
        let cull = Cull::new(pointer, cull.0, cull.1);
        let mode = if removable {
            ReadMode::Copied
        } else {
            ReadMode::Mapped
        };
        let paths = Arc::new(RwLock::new(lib.paths_by_id()));
        // A quarter of the image cache, at least enough for a few large RAWs.
        let card_bytes = Arc::new(CardBytes::new((cache_bytes / 4).max(512 << 20)));
        let scorer = {
            let c = ctx.clone();
            crate::sharpness::Scorer::start(
                Arc::clone(&card_bytes),
                mode,
                Arc::new(move || c.request_repaint()),
            )
        };
        let decoder: Arc<dyn Decode> = Arc::new(RawDecoder::new(
            Arc::clone(&paths),
            lib.root.clone(),
            mode,
            Arc::clone(&card_bytes),
        ));
        let repaint_ctx = ctx.clone();
        let on_ready: Arc<dyn Fn() + Send + Sync> = Arc::new(move || repaint_ctx.request_repaint());
        let threads = std::thread::available_parallelism()
            .map_or(2, std::num::NonZero::get)
            .saturating_sub(1)
            .clamp(2, 6);
        let pipeline = Pipeline::new(&decoder, threads, cache_bytes, &on_ready);

        // Metadata for every photo, shown and hidden, on a few workers.
        let (tx, meta_rx) = mpsc::channel();
        let work: Arc<Vec<(usize, PathBuf)>> = Arc::new(
            lib.photos
                .iter()
                .chain(&lib.hidden)
                .map(|p| (p.id, p.path.clone()))
                .collect(),
        );
        let meta_total = work.len();
        let next = Arc::new(AtomicUsize::new(0));
        let workers = threads.min(4);
        let left = Arc::new(AtomicUsize::new(workers));
        for n in 0..workers {
            let (work, next, tx, left, ctx, bytes) = (
                Arc::clone(&work),
                Arc::clone(&next),
                tx.clone(),
                Arc::clone(&left),
                ctx.clone(),
                Arc::clone(&card_bytes),
            );
            std::thread::Builder::new()
                .name(format!("imai-meta-{n}"))
                .spawn(move || {
                    loop {
                        let i = next.fetch_add(1, Ordering::Relaxed);
                        let Some((id, path)) = work.get(i) else { break };
                        let meta = library::metadata_of(bytes.open(path, mode));
                        if tx.send(MetaMsg::One(*id, meta)).is_err() {
                            return;
                        }
                        if i % 64 == 0 {
                            ctx.request_repaint();
                        }
                    }
                    if left.fetch_sub(1, Ordering::SeqCst) == 1 {
                        let _ = tx.send(MetaMsg::Done);
                        ctx.request_repaint();
                    }
                })
                .map_err(
                    |e| tracing::error!(op = "read_metadata", error = %e, "worker not started"),
                )
                .ok();
        }

        let watch_rx = removable.then(|| watch(lib.root.clone(), ctx.clone()));
        tracing::info!(
            photos = lib.photos.len(),
            hidden = lib.hidden.len(),
            skipped = lib.skipped.len(),
            removable,
            "folder opened"
        );
        Self {
            lib,
            cur: 0,
            removable,
            mode,
            cull,
            filter: Filter::All,
            order: Vec::new(),
            order_key: None,
            counts: (None, session::Counts::default()),
            loupe_area: None,
            zoom: Zoom::default(),
            peeking: false,
            show_focus: true,
            ready: meta_total == 0,
            meta_done: 0,
            card_gone: false,
            read_ahead,
            card_bytes,
            sharp: HashMap::new(),
            bursts: Vec::new(),
            note: None,
            compare: false,
            compare_tiles: Vec::new(),
            burst_best: HashMap::new(),
            bursts_key: None,
            score_plan: None,
            scorer,
            paths,
            pipeline,
            textures: Textures::default(),
            meta_rx,
            meta_total,
            raw_hist: HashMap::new(),
            raw_rx: None,
            cur_since: Instant::now(),
            watch_rx,
            strip_offset: 0.0,
            strip_area: None,
            visible: Vec::new(),
            image_rect: None,
            last_wheel_zoom: None,
            standalone,
        }
    }

    /// The current photo.
    pub fn current(&self) -> Option<&library::Photo> {
        self.lib.photos.get(self.cur)
    }

    /// Photos in the filmstrip.
    pub fn len(&self) -> usize {
        self.lib.photos.len()
    }

    /// No photos.
    pub fn is_empty(&self) -> bool {
        self.lib.photos.is_empty()
    }

    /// Metadata progress (done, total).
    pub fn meta_progress(&self) -> (usize, usize) {
        (self.meta_done, self.meta_total)
    }

    /// Decodes queued or running, for the status bar and tests.
    pub fn busy(&self) -> usize {
        self.pipeline.busy()
    }

    /// Whether the current photo's screen preview is on the GPU (shown sharp at fit).
    pub fn current_screen_ready(&mut self) -> bool {
        self.current()
            .map(|p| p.id)
            .is_some_and(|id| self.textures.get((id, Level::Screen)).is_some())
    }

    /// Goes to photo index `i` (clamped).
    pub fn go(&mut self, i: usize) {
        if self.lib.photos.is_empty() {
            return;
        }
        let i = i.min(self.lib.photos.len() - 1);
        if i != self.cur {
            self.cur = i;
            self.cur_since = Instant::now();
            self.note = None;
            if self.zoom.scale.is_some() {
                // Keep the zoom level, re-centred on the new photo's focus point.
                self.zoom.center = self.focus_center().unwrap_or(Vec2::ZERO);
            }
        }
    }

    /// The photos the filter shows (indices into `lib.photos`, ascending). Recomputed only
    /// when marks, the filter or the photos change.
    pub fn order(&mut self) -> &[usize] {
        let k = (self.cull.generation, self.filter, self.lib.photos.len());
        if self.order_key != Some(k) || !self.ready_order() {
            let f = self.filter;
            self.order = (0..self.lib.photos.len())
                .filter(|&i| f.matches(self.cull.marks(&self.lib.photos[i])))
                .collect();
            self.order_key = Some(k);
        }
        &self.order
    }

    // The library is re-sorted when metadata completes; `order` must follow it.
    fn ready_order(&self) -> bool {
        self.order.last().is_none_or(|&i| i < self.lib.photos.len())
    }

    /// Where the photo was drawn in the last frame (tests).
    pub fn loupe_rect(&self) -> Option<Rect> {
        self.loupe_area
    }

    /// The filmstrip, and the shown photo's cell in it, in the last frame (tests).
    pub fn strip_rects(&self) -> Option<(Rect, Option<Rect>)> {
        self.strip_area
    }

    /// Counts for the toolbar, recomputed only when marks, the filter or the photos change.
    pub fn counts(&mut self) -> session::Counts {
        let k = (
            self.cull.generation,
            self.filter,
            self.lib.photos.len(),
            self.ready,
        );
        if self.counts.0 != Some(k) {
            self.counts = (Some(k), self.cull.counts(&self.lib.photos, self.filter));
        }
        self.counts.1
    }

    /// Forgets the filtered order (the photos were re-sorted or changed).
    pub fn reorder(&mut self) {
        self.order_key = None;
    }

    /// Sets the filter, staying on the current photo if it is shown, else the next shown one.
    pub fn set_filter(&mut self, f: Filter) {
        self.filter = f;
        let cur = self.cur;
        let order = self.order().to_vec();
        if !order.contains(&cur)
            && let Some(&i) = order.iter().find(|&&i| i > cur).or(order.last())
        {
            self.go(i);
        }
    }

    /// Next photo the filter shows.
    pub fn next(&mut self) {
        let cur = self.cur;
        if let Some(&i) = self.order().iter().find(|&&i| i > cur) {
            self.go(i);
        }
    }

    /// Previous photo the filter shows.
    pub fn prev(&mut self) {
        let cur = self.cur;
        if let Some(&i) = self.order().iter().rev().find(|&&i| i < cur) {
            self.go(i);
        }
    }

    /// First / last shown photo.
    pub fn go_end(&mut self, last: bool) {
        let o = self.order();
        let i = if last { o.last() } else { o.first() };
        if let Some(&i) = i {
            self.go(i);
        }
    }

    /// Sets a decision on the current photo; with `advance`, moves on.
    pub fn decide(&mut self, d: Option<Decision>, advance: bool) {
        self.mark(Edit::Decide(d), advance && d.is_some());
    }

    /// Applies an edit to the current photo; with `advance`, moves to the next shown photo.
    pub fn mark(&mut self, edit: Edit, advance: bool) {
        let Some(p) = self.lib.photos.get(self.cur) else {
            return;
        };
        let k = session::key(p);
        let all = self.all_photos();
        self.cull.apply(vec![(k, edit)], &all);
        if advance {
            self.next();
        }
    }

    /// Applies an edit to every photo the filter shows, as one undoable step.
    pub fn mark_shown(&mut self, edit: Edit) {
        let order = self.order().to_vec();
        let edits = order
            .iter()
            .filter_map(|&i| self.lib.photos.get(i))
            .map(|p| (session::key(p), edit))
            .collect();
        let all = self.all_photos();
        self.cull.apply(edits, &all);
    }

    /// Every photo, shown and hidden (hidden ones are still saved if marked).
    pub fn all_photos(&self) -> Vec<library::Photo> {
        self.lib
            .photos
            .iter()
            .chain(&self.lib.hidden)
            .cloned()
            .collect()
    }

    /// Undoes the last action and shows that photo.
    pub fn undo(&mut self) {
        let all = self.all_photos();
        if let Some(rel) = self.cull.undo(&all) {
            self.show_rel(&rel);
        }
    }

    /// Redoes the last undone action and shows that photo.
    pub fn redo(&mut self) {
        let all = self.all_photos();
        if let Some(rel) = self.cull.redo(&all) {
            self.show_rel(&rel);
        }
    }

    fn show_rel(&mut self, rel: &str) {
        if let Some(i) = self.lib.photos.iter().position(|p| p.rel == rel) {
            self.go(i);
        }
    }

    /// Applies the standalone-JPEG setting, keeping the current photo.
    pub fn set_standalone(&mut self, s: StandaloneJpegs) {
        self.standalone = s;
        let id = self.current().map(|p| p.id);
        self.lib.apply_standalone(s);
        self.reorder();
        self.reselect(id);
    }

    /// Changes the cache size.
    pub fn set_cache_bytes(&self, bytes: usize) {
        self.pipeline.set_cache_bytes(bytes);
    }

    fn reselect(&mut self, id: Option<usize>) {
        if let Some(i) = id.and_then(|id| self.lib.photos.iter().position(|p| p.id == id)) {
            self.cur = i;
        } else {
            self.cur = self.cur.min(self.lib.photos.len().saturating_sub(1));
        }
    }

    /// The full preview's upright size in pixels, if known.
    fn full_size(&self) -> Option<Vec2> {
        let p = self.current()?;
        let i = p.meta.as_ref()?.inspection.as_ref()?;
        let prev = i.preview.as_ref()?;
        let (w, h) = prev.upright_size(i.metadata.orientation);
        #[allow(clippy::cast_precision_loss)] // image sizes are far below 2^24
        Some(Vec2::new(w as f32, h as f32))
    }

    /// The focus point of the current photo in full-preview pixels.
    fn focus_center(&self) -> Option<Vec2> {
        let size = self.full_size()?;
        let f = self.focus()?;
        #[allow(clippy::cast_possible_truncation)] // fractions of an image size
        Some(Vec2::new(f.x as f32 * size.x, f.y as f32 * size.y))
    }

    /// The current photo's focus area (upright fractions), if recorded and shown.
    pub fn focus(&self) -> Option<imai_raw::FocusArea> {
        self.current()?
            .meta
            .as_ref()?
            .inspection
            .as_ref()?
            .metadata
            .focus
            .clone()
    }

    /// Fit ↔ 100 % at the focus point (or the centre).
    pub fn toggle_zoom(&mut self) {
        if self.zoom.scale.is_some() {
            self.zoom.scale = None;
        } else {
            let c = self
                .focus_center()
                .or_else(|| self.full_size().map(|s| s / 2.0))
                .unwrap_or(Vec2::ZERO);
            self.zoom = Zoom {
                scale: Some(1.0),
                center: c,
            };
        }
    }

    /// Steps through fit → 100 % → 200 % (or back), about the focus point when coming from fit.
    pub fn zoom_step(&mut self, up: bool) {
        let next = match (self.zoom.scale, up) {
            (None, true) => Some(1.0),
            (Some(s), true) if s < 1.5 => Some(2.0),
            (Some(_), true) => Some(2.0),
            (Some(s), false) if s > 1.5 => Some(1.0),
            (Some(_) | None, false) => None,
        };
        if self.zoom.scale.is_none() && next.is_some() {
            self.zoom.center = self
                .focus_center()
                .or_else(|| self.full_size().map(|s| s / 2.0))
                .unwrap_or(Vec2::ZERO);
        }
        self.zoom.scale = next;
    }

    /// Back to fit.
    pub fn fit(&mut self) {
        self.zoom.scale = None;
    }

    /// Collects worker results; call once per frame before drawing.
    #[allow(clippy::too_many_lines)] // metadata, card, histogram, decode and upload in turn
    pub fn update(&mut self, ctx: &egui::Context, closeup_open: bool, histogram_open: bool) {
        // Metadata.
        let mut finished = false;
        let mut index: Option<HashMap<usize, (bool, usize)>> = None;
        while let Ok(msg) = self.meta_rx.try_recv() {
            match msg {
                MetaMsg::One(id, meta) => {
                    let idx = index.get_or_insert_with(|| {
                        let mut m = HashMap::new();
                        for (i, p) in self.lib.photos.iter().enumerate() {
                            m.insert(p.id, (true, i));
                        }
                        for (i, p) in self.lib.hidden.iter().enumerate() {
                            m.insert(p.id, (false, i));
                        }
                        m
                    });
                    if let Some(&(shown, i)) = idx.get(&id) {
                        let list = if shown {
                            &mut self.lib.photos
                        } else {
                            &mut self.lib.hidden
                        };
                        if let Some(p) = list.get_mut(i) {
                            p.meta = Some(meta);
                        }
                    }
                    self.meta_done += 1;
                }
                MetaMsg::Done => finished = true,
            }
        }
        if finished && !self.ready {
            let id = self.current().map(|p| p.id);
            self.lib.finish(self.standalone);
            self.reorder();
            self.reselect(id);
            self.ready = true;
            tracing::info!(
                photos = self.lib.photos.len(),
                skipped = self.lib.skipped.len(),
                "metadata read; sorted by capture time"
            );
        }

        // The card.
        if let Some(rx) = &self.watch_rx {
            while let Ok(present) = rx.try_recv() {
                if !present {
                    // A card put back may hold other files under the same names.
                    self.card_bytes.clear();
                }
                if present && self.card_gone {
                    tracing::info!("card is back");
                    self.pipeline.retry_failed();
                }
                if !present && !self.card_gone {
                    tracing::warn!(op = "watch_card", "card removed during culling");
                }
                self.card_gone = !present;
            }
        }

        // RAW histogram for the current photo, once it has been shown for a moment.
        if let Some(rx) = &self.raw_rx {
            match rx.try_recv() {
                Ok((id, r)) => {
                    // A few hundred kept is plenty for going back and forth; each is small, but
                    // a long session would otherwise keep one per photo looked at.
                    if self.raw_hist.len() >= RAW_HISTOGRAMS_KEPT {
                        self.raw_hist.clear();
                    }
                    self.raw_hist.insert(id, r);
                    self.raw_rx = None;
                }
                // The worker stopped without an answer: let the next photo start a new one.
                Err(mpsc::TryRecvError::Disconnected) => self.raw_rx = None,
                Err(mpsc::TryRecvError::Empty) => {}
            }
        } else if histogram_open
            && let Some(p) = self.current()
            && !self.raw_hist.contains_key(&p.id)
            && self.cur_since.elapsed() > Duration::from_millis(300)
            && !self.card_gone
        {
            let (id, path, mode) = (p.id, p.path.clone(), self.mode);
            let (tx, rx) = mpsc::channel();
            let ctx2 = ctx.clone();
            let bytes = Arc::clone(&self.card_bytes);
            if std::thread::Builder::new()
                .name("imai-raw-histogram".into())
                .spawn(move || {
                    let r = bytes
                        .open(&path, mode)
                        .and_then(|f| f.histogram())
                        .map_err(|e| e.to_string());
                    let _ = tx.send((id, r));
                    ctx2.request_repaint();
                })
                .is_ok()
            {
                self.raw_rx = Some(rx);
            }
        } else if histogram_open && self.cur_since.elapsed() <= Duration::from_millis(300) {
            ctx.request_repaint_after(Duration::from_millis(320));
        }

        self.sharpness_tick();
        // What to decode, most urgent first (pipeline keys are photo ids).
        let order = self.order().to_vec();
        // The close-up wants the full preview only once the photo has been looked at for a
        // moment, so moving through photos with it open does not decode every full preview.
        let dwelt = self.cur_since.elapsed() >= CLOSEUP_DWELL;
        if closeup_open && !dwelt {
            ctx.request_repaint_after(CLOSEUP_DWELL);
        }
        let full = self.zoom.scale.is_some() || self.peeking || (closeup_open && dwelt);
        let wanted: Vec<Key> =
            pipeline::wanted_for(self.cur, &order, self.read_ahead, full, &self.visible)
                .into_iter()
                .filter_map(|(i, l)| self.lib.photos.get(i).map(|p| (p.id, l)))
                .collect();
        let wanted = if self.compare {
            // The compare frames right after the current photo, at the size they are drawn.
            let set = self.compare_set();
            let mut w: Vec<Key> = Vec::with_capacity(wanted.len() + 2 * set.len());
            w.extend(wanted.iter().take(3).copied());
            for &i in &set {
                if let Some(p) = self.lib.photos.get(i) {
                    if self.zoom.scale.is_some() {
                        w.push((p.id, Level::Full));
                    }
                    w.push((p.id, Level::Screen));
                }
            }
            for k in wanted.into_iter().skip(3) {
                if !w.contains(&k) {
                    w.push(k);
                }
            }
            w
        } else {
            wanted
        };
        self.pipeline.want(&wanted);

        // Upload what is ready, current photo first; a few others per frame so a frame never
        // stalls on uploads.
        let mut budget_screen = 2;
        let mut budget_thumb = 48;
        let mut pending = false;
        for (k, key) in wanted.iter().enumerate() {
            if self.textures.map.contains_key(key) {
                continue;
            }
            let urgent = k < 3;
            let allowed = urgent
                || match key.1 {
                    Level::Thumb => budget_thumb > 0,
                    Level::Screen | Level::Full => budget_screen > 0,
                };
            if !allowed {
                pending = true;
                continue;
            }
            if let Some(d) = self.pipeline.get(*key) {
                // Built on the worker: no pixel is converted or copied here.
                let img = egui::ImageData::Color(Arc::clone(&d.image));
                let opts = if key.1 == Level::Thumb {
                    TextureOptions::LINEAR
                } else {
                    TextureOptions {
                        magnification: egui::TextureFilter::Nearest,
                        minification: egui::TextureFilter::Linear,
                        ..TextureOptions::LINEAR
                    }
                };
                let h = ctx.load_texture(format!("photo-{}-{:?}", key.0, key.1), img, opts);
                self.textures.insert(*key, h);
                match key.1 {
                    Level::Thumb => budget_thumb -= 1,
                    _ => budget_screen -= 1,
                }
            }
        }
        if pending {
            ctx.request_repaint();
        }
    }

    /// Forgets decoded images (cache size changed a lot, or the theme).
    pub fn drop_textures(&mut self) {
        self.textures.clear();
        self.pipeline.reset();
        *self
            .paths
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = self.lib.paths_by_id();
    }

    /// The loupe: the current photo at fit or zoomed, with the focus box.
    #[allow(clippy::too_many_lines, clippy::many_single_char_names)] // one drawing, top to bottom
    pub fn loupe(&mut self, ui: &mut Ui) {
        let p = theme::current(ui.ctx());
        let rect = ui.available_rect_before_wrap();
        self.loupe_area = Some(rect);
        // Leave the panels' edges (right and bottom) to their resize grips.
        let grip = edge_grip(ui);
        let mut hit = rect;
        hit.max -= Vec2::splat(grip);
        let response = ui.allocate_rect(rect, Sense::hover());
        let response =
            response.union(ui.interact(hit, response.id.with("hit"), Sense::click_and_drag()));
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, CornerRadius::ZERO, p.bg);
        if self.compare && self.compare_view(ui, rect, &response) {
            return;
        }
        self.compare_tiles.clear();
        let Some(photo) = self.current().cloned() else {
            return;
        };
        let id = photo.id;
        let ppp = ui.ctx().pixels_per_point();
        let peek = self.peeking;
        let zoomed = self.zoom.scale.is_some() || peek;
        let tex = if zoomed {
            self.textures
                .get((id, Level::Full))
                .or_else(|| self.textures.get((id, Level::Screen)))
        } else {
            self.textures.get((id, Level::Screen))
        }
        .or_else(|| self.textures.get((id, Level::Thumb)));
        let Some(tex) = tex else {
            let msg = self
                .pipeline
                .error((id, Level::Screen))
                .unwrap_or_else(|| "Loading…".to_owned());
            let msg = if self.card_gone {
                CARD_REMOVED.to_owned()
            } else {
                msg
            };
            painter.text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                msg,
                egui::FontId::proportional(tokens::SIZE_BODY),
                p.text2,
            );
            return;
        };
        let tex_size = tex.resolution_vec2();
        let full = self.full_size().unwrap_or(tex_size);
        let margin = UNIT;
        let view = rect.shrink(margin);

        // Where the image goes.
        let (img_rect, scale_pts) = if !peek && self.zoom.scale.is_none() {
            let s = (view.width() / full.x).min(view.height() / full.y).min(4.0);
            (Rect::from_center_size(view.center(), full * s), s)
        } else {
            {
                let factor = if peek {
                    1.0
                } else {
                    self.zoom.scale.unwrap_or(1.0)
                };
                let s = factor / ppp;
                let center = if peek {
                    self.focus_center().unwrap_or(full / 2.0)
                } else {
                    self.zoom.center
                };
                let size = full * s;
                // Clamp so the image never leaves a gap on a side it could fill.
                let mut c = center;
                for axis in 0..2 {
                    let half_view = view.size()[axis] / 2.0 / s;
                    if size[axis] <= view.size()[axis] {
                        c[axis] = full[axis] / 2.0;
                    } else {
                        c[axis] = c[axis].clamp(half_view, full[axis] - half_view);
                    }
                }
                if !peek {
                    self.zoom.center = c;
                }
                let min = view.center() - c * s;
                (Rect::from_min_size(min, size), s)
            }
        };
        self.image_rect = Some(img_rect);
        painter.image(
            tex.id(),
            img_rect,
            Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
            Color32::WHITE,
        );

        // Focus box.
        if self.show_focus
            && let Some(f) = self.focus()
        {
            #[allow(clippy::cast_possible_truncation)] // fractions
            let (cx, cy, w, h) = (f.x as f32, f.y as f32, f.width as f32, f.height as f32);
            let c = img_rect.min + Vec2::new(cx * img_rect.width(), cy * img_rect.height());
            let size = Vec2::new(
                (w * img_rect.width()).max(2.0 * UNIT),
                (h * img_rect.height()).max(2.0 * UNIT),
            );
            let colour = if f.in_focus == Some(false) {
                tokens::SUGGEST
            } else {
                p.accent
            };
            painter.rect_stroke(
                Rect::from_center_size(c, size),
                CornerRadius::same(2),
                Stroke::new(1.5, colour),
                egui::StrokeKind::Outside,
            );
        }

        // Pan by dragging when zoomed.
        if self.zoom.scale.is_some() && response.dragged() {
            self.zoom.center -= response.drag_delta() / scale_pts;
        }
        // Double-click: fit ↔ 100 % at the cursor.
        if response.double_clicked() {
            if self.zoom.scale.is_some() {
                self.zoom.scale = None;
            } else if let Some(pos) = response.interact_pointer_pos() {
                let at = (pos - img_rect.min) / scale_pts;
                self.zoom = Zoom {
                    scale: Some(1.0),
                    center: at,
                };
            }
        }
        // Ctrl + wheel: zoom at the cursor between fit, 100 % and 200 %. egui turns Ctrl +
        // wheel into a zoom factor, never a scroll, so read the wheel events themselves; one
        // step per notch (a touchpad sends many small events: at most one step per 200 ms).
        let scroll = ui.input(|i| i.smooth_scroll_delta.y);
        let wheel_zoom: f32 = ui.input(|i| {
            i.events
                .iter()
                .filter_map(|e| match e {
                    egui::Event::MouseWheel {
                        delta, modifiers, ..
                    } if modifiers.command => Some(delta.y),
                    _ => None,
                })
                .sum()
        });
        let cooled = self
            .last_wheel_zoom
            .is_none_or(|t| t.elapsed() > Duration::from_millis(200));
        if response.hovered() && wheel_zoom.abs() > 0.0 {
            if cooled && let Some(pos) = response.hover_pos() {
                self.last_wheel_zoom = Some(Instant::now());
                let at = (pos - img_rect.min) / scale_pts;
                let before = self.zoom.scale;
                self.zoom_step(wheel_zoom > 0.0);
                if before.is_none() && self.zoom.scale.is_some() {
                    self.zoom.center = at;
                }
            }
        } else if response.hovered() && self.zoom.scale.is_some() && scroll.abs() > 0.0 {
            let d = ui.input(|i| i.smooth_scroll_delta);
            self.zoom.center -= d / scale_pts;
        }
        let label = match (peek, self.zoom.scale) {
            (true, _) => Some("100 % (Space)".to_owned()),
            (false, Some(s)) => Some(format!("{:.0} %", s * 100.0)),
            (false, None) => None,
        };
        if let Some(l) = label {
            let r = Rect::from_min_size(
                rect.min + Vec2::splat(UNIT),
                Vec2::new(12.0 * UNIT, 3.0 * UNIT),
            );
            painter.rect_filled(
                r,
                CornerRadius::same(tokens::RADIUS),
                p.surface.gamma_multiply(0.9),
            );
            painter.text(
                r.center(),
                egui::Align2::CENTER_CENTER,
                l,
                egui::FontId::proportional(tokens::SIZE_SMALL),
                p.text,
            );
        }
    }

    /// The filmstrip: the current photo centred, decision borders, JPEG and Pre-capture badges.
    /// Only the visible cells are drawn and decoded.
    #[allow(clippy::too_many_lines, clippy::many_single_char_names)] // one drawing, top to bottom
    pub fn filmstrip(&mut self, ui: &mut Ui, reduced_motion: bool) -> Option<usize> {
        let p = theme::current(ui.ctx());
        let rect = ui.available_rect_before_wrap();
        // Leave the top edge to the strip's resize grip.
        let mut hit = rect;
        hit.min.y += edge_grip(ui);
        let response = ui.allocate_rect(rect, Sense::hover());
        let response = response.union(ui.interact(hit, response.id.with("hit"), Sense::click()));
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, CornerRadius::ZERO, p.surface);
        let order = self.order().to_vec();
        let n = order.len();
        if n == 0 {
            self.visible.clear();
            if !self.lib.photos.is_empty() {
                painter.text(
                    rect.center(),
                    egui::Align2::CENTER_CENTER,
                    format!("No photos match “{}”", self.filter.name()),
                    egui::FontId::proportional(tokens::SIZE_SMALL),
                    p.text2,
                );
            }
            return None;
        }
        // The current photo's place in the shown order (where it would be, if filtered out).
        let pos = order.partition_point(|&i| i < self.cur).min(n - 1);
        let cell_h = rect.height() - 2.0 * UNIT;
        let cell_w = (cell_h * 1.5).round();
        let gap = UNIT;
        let step = cell_w + gap;
        #[allow(clippy::cast_precision_loss)] // indices far below 2^24
        let target = pos as f32 * step + cell_w / 2.0 - rect.width() / 2.0;
        if reduced_motion || (target - self.strip_offset).abs() > rect.width() * 3.0 {
            self.strip_offset = target;
        } else {
            let d = target - self.strip_offset;
            self.strip_offset += d * 0.35;
            if d.abs() > 0.5 {
                ui.ctx().request_repaint();
            } else {
                self.strip_offset = target;
            }
        }
        #[allow(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            clippy::cast_precision_loss
        )]
        let first = ((self.strip_offset / step).floor().max(0.0)) as usize;
        #[allow(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            clippy::cast_precision_loss
        )]
        let last =
            (((self.strip_offset + rect.width()) / step).ceil().max(0.0) as usize + 1).min(n);
        // Decode a little beyond the edges so scrolling shows thumbnails at once.
        // Decode around the shown cells: the photos in them, not those the filter hides.
        let lo = first.saturating_sub(4).min(n);
        let hi = (last + 4).min(n).max(lo);
        self.visible = order[lo..hi].to_vec();
        let mut clicked = None;
        self.strip_area = Some((rect, None));
        for (i, &idx) in order.iter().enumerate().take(last).skip(first) {
            let Some(photo) = self.lib.photos.get(idx).cloned() else {
                break;
            };
            #[allow(clippy::cast_precision_loss)]
            let x = rect.min.x + i as f32 * step - self.strip_offset;
            let cell =
                Rect::from_min_size(Pos2::new(x, rect.min.y + UNIT), Vec2::new(cell_w, cell_h));
            painter.rect_filled(cell, CornerRadius::same(tokens::RADIUS / 2), p.bg);
            if i == pos {
                self.strip_area = Some((rect, Some(cell)));
            }
            if let Some(t) = self.textures.get((photo.id, Level::Thumb)) {
                let s = t.resolution_vec2();
                let k = (cell.width() / s.x).min(cell.height() / s.y);
                let r = Rect::from_center_size(cell.center(), s * k);
                painter.image(
                    t.id(),
                    r,
                    Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                    Color32::WHITE,
                );
            }
            let marks = self.cull.marks(&photo);
            let decision = marks.decision;
            let border = match decision {
                Some(Decision::Pick) => Some(tokens::PICK),
                Some(Decision::Reject) => Some(tokens::REJECT),
                None => None,
            };
            if let Some(c) = border {
                painter.rect_stroke(
                    cell,
                    CornerRadius::same(tokens::RADIUS / 2),
                    Stroke::new(3.0, c),
                    egui::StrokeKind::Inside,
                );
            }
            if decision == Some(Decision::Reject) {
                painter.rect_filled(
                    cell.shrink(3.0),
                    CornerRadius::same(tokens::RADIUS / 2),
                    Color32::from_black_alpha(90),
                );
            }
            // Stars and label along the bottom edge.
            if marks.rating > 0 || marks.label.is_some() {
                let mut x = cell.min.x + UNIT / 2.0;
                let y = cell.max.y - UNIT / 2.0 - 12.0;
                if let Some(l) = marks.label {
                    let c = theme::label_colour(l);
                    painter.circle_filled(Pos2::new(x + 6.0, y + 6.0), 5.0, c);
                    painter.circle_stroke(
                        Pos2::new(x + 6.0, y + 6.0),
                        5.0,
                        Stroke::new(1.0, Color32::from_black_alpha(160)),
                    );
                    x += 15.0;
                }
                if marks.rating > 0 {
                    let font = egui::FontId::proportional(11.0);
                    let galley =
                        painter.layout_no_wrap(session::stars(marks.rating), font, Color32::WHITE);
                    let r =
                        Rect::from_min_size(Pos2::new(x, y), galley.size() + Vec2::new(6.0, 1.0));
                    painter.rect_filled(r, CornerRadius::same(3), Color32::from_black_alpha(170));
                    painter.galley(r.min + Vec2::new(3.0, 0.0), galley, Color32::WHITE);
                }
            }
            // Sharpness: the score bottom right; the sharpest of a burst marked top right; a
            // line under the frames of one burst, joining them.
            if let Some(Some(score)) = self.sharp.get(&photo.id) {
                let font = egui::FontId::proportional(11.0);
                let galley = painter.layout_no_wrap(score.to_string(), font, Color32::WHITE);
                let size = galley.size() + Vec2::new(6.0, 1.0);
                let r = Rect::from_min_size(
                    Pos2::new(
                        cell.max.x - UNIT / 2.0 - size.x,
                        cell.max.y - UNIT / 2.0 - 12.0,
                    ),
                    size,
                );
                painter.rect_filled(r, CornerRadius::same(3), Color32::from_black_alpha(170));
                painter.galley(r.min + Vec2::new(3.0, 0.0), galley, Color32::WHITE);
            }
            if self.is_sharpest(idx) {
                let font = egui::FontId::proportional(10.0);
                let galley = painter.layout_no_wrap("Sharpest".to_owned(), font, Color32::BLACK);
                let size = galley.size() + Vec2::new(6.0, 2.0);
                let r = Rect::from_min_size(
                    Pos2::new(cell.max.x - UNIT / 2.0 - size.x, cell.min.y + UNIT / 2.0),
                    size,
                );
                painter.rect_filled(r, CornerRadius::same(3), tokens::PICK);
                painter.galley(r.min + Vec2::new(3.0, 1.0), galley, Color32::BLACK);
            }
            if let Some(b) = self.bursts.get(idx).copied().flatten() {
                let joins_next = order
                    .get(i + 1)
                    .and_then(|&n| self.bursts.get(n).copied().flatten())
                    == Some(b);
                let right = if joins_next {
                    cell.max.x + gap
                } else {
                    cell.max.x
                };
                let y = cell.max.y + UNIT / 2.0;
                painter.line_segment(
                    [Pos2::new(cell.min.x, y), Pos2::new(right, y)],
                    Stroke::new(2.0, p.accent.gamma_multiply(0.7)),
                );
            }
            if idx == self.cur {
                painter.rect_stroke(
                    cell.expand(2.0),
                    CornerRadius::same(tokens::RADIUS / 2 + 2),
                    Stroke::new(2.0, p.accent),
                    egui::StrokeKind::Outside,
                );
            }
            // Badges.
            let mut bx = cell.min.x + UNIT / 2.0;
            let pre = photo.meta.as_ref().is_some_and(|m| m.pre_capture);
            for (show, text) in [(photo.kind == Kind::Jpeg, "JPEG"), (pre, "Pre-capture")] {
                if !show {
                    continue;
                }
                let font = egui::FontId::proportional(10.0);
                let galley = painter.layout_no_wrap(text.to_owned(), font, Color32::WHITE);
                let r = Rect::from_min_size(
                    Pos2::new(bx, cell.min.y + UNIT / 2.0),
                    galley.size() + Vec2::new(6.0, 2.0),
                );
                let fill = if text == "JPEG" {
                    Color32::from_black_alpha(170)
                } else {
                    tokens::SUGGEST.gamma_multiply(0.9)
                };
                painter.rect_filled(r, CornerRadius::same(3), fill);
                painter.galley(r.min + Vec2::new(3.0, 1.0), galley, Color32::WHITE);
                bx = r.max.x + 3.0;
            }
            if response.clicked()
                && let Some(pos) = response.interact_pointer_pos()
                && cell.contains(pos)
            {
                clicked = Some(idx);
            }
        }
        // Wheel over the filmstrip steps through photos.
        if response.hovered() {
            let s = ui.input(|i| i.smooth_scroll_delta);
            let d = if s.x.abs() > s.y.abs() { -s.x } else { -s.y };
            if d > 10.0 {
                clicked = order.iter().copied().find(|&i| i > self.cur);
            } else if d < -10.0 {
                clicked = order.iter().rev().copied().find(|&i| i < self.cur);
            }
        }
        clicked
    }

    /// Takes in sharpness scores, regroups bursts when the photos change, and tells the scorer
    /// what matters most now: the current photo's burst, then the photos nearest to it.
    fn sharpness_tick(&mut self) {
        let mut changed = false;
        for (id, score) in self.scorer.poll() {
            self.sharp.insert(id, score);
            changed = true;
        }
        let key = (self.lib.photos.len(), self.ready);
        if self.bursts_key != Some(key) {
            self.bursts_key = Some(key);
            self.bursts = if self.ready {
                let shots: Vec<Option<(String, f64)>> = self.lib.photos.iter().map(shot).collect();
                imai_vision::group_bursts(&shots, imai_vision::BURST_GAP_SECONDS)
            } else {
                vec![None; self.lib.photos.len()]
            };
            changed = true;
        }
        if changed {
            self.burst_best.clear();
            for (i, b) in self.bursts.iter().enumerate() {
                let Some(b) = b else { continue };
                let score = self.lib.photos.get(i).and_then(|p| self.sharp.get(&p.id));
                let e = self.burst_best.entry(*b).or_insert((i, true));
                match score {
                    Some(Some(s)) => {
                        let best = self
                            .lib
                            .photos
                            .get(e.0)
                            .and_then(|p| self.sharp.get(&p.id).copied().flatten());
                        if e.0 == i || best.is_none_or(|bs| *s > bs) {
                            e.0 = i;
                        }
                    }
                    Some(None) => {}
                    None => e.1 = false,
                }
            }
        }
        let plan = (
            self.cur,
            self.lib.photos.len(),
            self.ready,
            self.sharp.len(),
        );
        if self.score_plan.map(|p| (p.0, p.1, p.2)) != Some((plan.0, plan.1, plan.2)) {
            self.score_plan = Some(plan);
            let cur = self.cur;
            let burst = self.bursts.get(cur).copied().flatten();
            let mut idx: Vec<usize> = (0..self.lib.photos.len())
                .filter(|&i| {
                    let p = &self.lib.photos[i];
                    !self.sharp.contains_key(&p.id)
                        && p.meta
                            .as_ref()
                            .and_then(|m| m.inspection.as_ref())
                            .is_some()
                })
                .collect();
            idx.sort_by_key(|&i| {
                let same = burst.is_some() && self.bursts.get(i).copied().flatten() == burst;
                (!same, i.abs_diff(cur))
            });
            let jobs = idx
                .into_iter()
                .map(|i| {
                    let p = &self.lib.photos[i];
                    let focus = p
                        .meta
                        .as_ref()
                        .and_then(|m| m.inspection.as_ref())
                        .and_then(|ins| ins.metadata.focus.as_ref())
                        .map(|f| (f.x, f.y, f.width, f.height));
                    crate::sharpness::Job {
                        id: p.id,
                        path: p.path.clone(),
                        focus,
                    }
                })
                .collect();
            self.scorer.want(jobs);
        }
    }

    /// A shown photo's burst: (frame number from 1, frames, sharpest frame's index, every frame
    /// scored).
    pub fn burst_of(&self, i: usize) -> Option<(usize, usize, usize, bool)> {
        let b = self.bursts.get(i).copied().flatten()?;
        let members: Vec<usize> = self
            .bursts
            .iter()
            .enumerate()
            .filter(|(_, x)| **x == Some(b))
            .map(|(j, _)| j)
            .collect();
        let pos = members.iter().position(|&j| j == i)? + 1;
        let (best, complete) = self.burst_best.get(&b).copied()?;
        Some((pos, members.len(), best, complete))
    }

    /// The shown photos in photo `i`'s burst, in order (empty for a single shot).
    pub fn burst_members(&self, i: usize) -> Vec<usize> {
        let Some(b) = self.bursts.get(i).copied().flatten() else {
            return Vec::new();
        };
        self.bursts
            .iter()
            .enumerate()
            .filter(|(_, x)| **x == Some(b))
            .map(|(j, _)| j)
            .collect()
    }

    /// Keep best (B): picks the sharpest frame of the current photo's burst and rejects the
    /// others, as one undoable step, then moves to the photo after the burst. Frames the user
    /// already picked stay picked, so a second keeper is never thrown away. Does nothing (and
    /// says why) for a single shot or a burst still being measured.
    pub fn keep_best(&mut self) {
        let members = self.burst_members(self.cur);
        let Some((_, n, best, complete)) = self.burst_of(self.cur) else {
            self.note = Some(if members.is_empty() {
                "Keep best: this photo is not part of a burst".to_owned()
            } else {
                "Keep best: still measuring this burst".to_owned()
            });
            return;
        };
        if !complete {
            self.note = Some("Keep best: still measuring this burst".to_owned());
            return;
        }
        let mut edits = Vec::new();
        let mut kept = 0usize;
        for &j in &members {
            let Some(p) = self.lib.photos.get(j) else {
                continue;
            };
            let d = if j == best {
                Some(Decision::Pick)
            } else if self.cull.marks(p).decision == Some(Decision::Pick) {
                kept += 1;
                continue;
            } else {
                Some(Decision::Reject)
            };
            edits.push((session::key(p), Edit::Decide(d)));
        }
        let all = self.all_photos();
        self.cull.apply(edits, &all);
        let name = self
            .lib
            .photos
            .get(best)
            .map(|p| p.rel.rsplit('/').next().unwrap_or(&p.rel).to_owned())
            .unwrap_or_default();
        let rejected = n - 1 - kept;
        let note = if kept > 0 {
            format!(
                "Kept {name}, the sharpest; rejected {rejected} ({kept} you picked stay picked)"
            )
        } else {
            format!("Kept {name}, the sharpest; rejected {rejected}")
        };
        // On to the first shown photo after the burst.
        let last = members.last().copied().unwrap_or(self.cur);
        if let Some(&next) = self.order().iter().find(|&&i| i > last) {
            self.go(next);
        }
        self.note = Some(note);
    }

    /// The facts for the session scorecard: every shown photo, its decision, settings, burst
    /// and sharpness.
    pub fn scorecard(&self) -> imai_cull::scorecard::Scorecard {
        let mut sizes: HashMap<usize, usize> = HashMap::new();
        for b in self.bursts.iter().flatten() {
            *sizes.entry(*b).or_default() += 1;
        }
        let shots: Vec<imai_cull::scorecard::Shot> = self
            .lib
            .photos
            .iter()
            .enumerate()
            .map(|(i, p)| {
                let burst_id = self.bursts.get(i).copied().flatten();
                let mut s = imai_cull::scorecard::Shot {
                    decision: self.cull.marks(p).decision,
                    burst_id,
                    burst_len: burst_id.and_then(|b| sizes.get(&b).copied()).unwrap_or(1),
                    pre_capture: p.meta.as_ref().is_some_and(|m| m.pre_capture),
                    sharpness: self.sharp.get(&p.id).copied().flatten(),
                    captured_s: shot(p).map(|(_, t)| t),
                    ..Default::default()
                };
                if let Some(m) = p
                    .meta
                    .as_ref()
                    .and_then(|m| m.inspection.as_ref())
                    .map(|i| &i.metadata)
                {
                    s.lens.clone_from(&m.lens);
                    s.body = m.model.clone().or_else(|| m.make.clone());
                    s.focal_mm = m.focal_length_mm;
                    s.shutter_s = m.shutter_s;
                    s.aperture = m.aperture;
                    s.iso = m.iso;
                    s.ev = m.exposure_compensation_ev;
                    s.af_mode.clone_from(&m.af_area_mode);
                    s.hour = m.captured.as_ref().map(|t| t.hour);
                }
                s
            })
            .collect();
        imai_cull::scorecard::build(&shots, self.lib.skipped.len())
    }

    /// The most frames the compare view shows at once.
    pub const COMPARE_MAX: usize = 4;

    /// The frames the compare view shows: up to four of the current photo's burst, among the
    /// photos the filter shows, in pages that keep still while you move within them.
    pub fn compare_set(&mut self) -> Vec<usize> {
        let cur = self.cur;
        let shown: std::collections::HashSet<usize> = self.order().iter().copied().collect();
        let members: Vec<usize> = self
            .burst_members(cur)
            .into_iter()
            .filter(|i| shown.contains(i))
            .collect();
        if members.len() < 2 {
            return Vec::new();
        }
        let k = members.len().min(Self::COMPARE_MAX);
        let pos = members.iter().position(|&j| j == cur).unwrap_or(0);
        let start = ((pos / k) * k).min(members.len() - k);
        members[start..start + k].to_vec()
    }

    /// Turns the compare view on or off (V); says why when the photo has no burst to compare.
    pub fn toggle_compare(&mut self) {
        if self.compare {
            self.compare = false;
        } else if self.compare_set().is_empty() {
            self.note = Some("Compare: this photo is not part of a burst".to_owned());
        } else {
            self.compare = true;
        }
    }

    /// Where the compare tiles were drawn in the last frame, with their photos (tests).
    pub fn compare_rects(&self) -> &[(usize, Rect)] {
        &self.compare_tiles
    }

    /// The compare view: the burst's frames side by side at the same zoom and place (fit, or
    /// 100 % at the current frame's focus point; drag pans them all). Click a frame to make it
    /// the current one, so P, X, stars and labels apply to it.
    #[allow(clippy::too_many_lines, clippy::many_single_char_names)] // one drawing, top to bottom
    fn compare_view(&mut self, ui: &mut Ui, rect: Rect, response: &egui::Response) -> bool {
        let set = self.compare_set();
        if set.is_empty() {
            self.compare = false;
            self.note = Some("Compare: this photo is not part of a burst".to_owned());
            return false;
        }
        let p = theme::current(ui.ctx());
        let painter = ui.painter_at(rect);
        let ppp = ui.ctx().pixels_per_point();
        let n = set.len();
        // Two frames side by side; three or four in a 2 × 2 grid when the area is not wide.
        let wide = rect.width() > rect.height() * 2.2;
        let (cols, rows) = if n <= 2 || wide {
            (n, 1)
        } else {
            (2, n.div_ceil(2))
        };
        let gap = UNIT / 2.0;
        #[allow(clippy::cast_precision_loss)] // at most four tiles
        let tile = Vec2::new(
            (rect.width() - gap * (cols as f32 + 1.0)) / cols as f32,
            (rect.height() - gap * (rows as f32 + 1.0)) / rows as f32,
        );
        let full = self.full_size();
        let zoom = self.zoom;
        let mut tiles = Vec::with_capacity(n);
        let mut clicked = None;
        let mut pan_scale = None;
        for (k, &idx) in set.iter().enumerate() {
            let Some(photo) = self.lib.photos.get(idx).cloned() else {
                continue;
            };
            #[allow(clippy::cast_precision_loss)]
            let min = rect.min
                + Vec2::new(
                    gap + (k % cols) as f32 * (tile.x + gap),
                    gap + (k / cols) as f32 * (tile.y + gap),
                );
            let t = Rect::from_min_size(min, tile);
            tiles.push((idx, t));
            let tp = painter.with_clip_rect(t);
            tp.rect_filled(t, CornerRadius::same(tokens::RADIUS / 2), p.surface);
            let tex = if zoom.scale.is_some() {
                self.textures
                    .get((photo.id, Level::Full))
                    .or_else(|| self.textures.get((photo.id, Level::Screen)))
            } else {
                self.textures.get((photo.id, Level::Screen))
            }
            .or_else(|| self.textures.get((photo.id, Level::Thumb)));
            if let Some(tex) = tex {
                let size = full.unwrap_or_else(|| tex.resolution_vec2());
                let mut view = t.shrink(UNIT / 2.0);
                if zoom.scale.is_none() {
                    // At fit, keep the whole frame below the name strip.
                    view.min.y = t.min.y + 3.0 * UNIT;
                }
                let img = if let Some(f) = zoom.scale {
                    let s = f / ppp;
                    pan_scale = Some(s);
                    let mut c = zoom.center;
                    for axis in 0..2 {
                        let half = view.size()[axis] / 2.0 / s;
                        c[axis] = if size[axis] * s <= view.size()[axis] {
                            size[axis] / 2.0
                        } else {
                            c[axis].clamp(half, size[axis] - half)
                        };
                    }
                    Rect::from_min_size(view.center() - c * s, size * s)
                } else {
                    let s = (view.width() / size.x).min(view.height() / size.y);
                    Rect::from_center_size(view.center(), size * s)
                };
                tp.image(
                    tex.id(),
                    img,
                    Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                    Color32::WHITE,
                );
            } else {
                tp.text(
                    t.center(),
                    egui::Align2::CENTER_CENTER,
                    "Loading…",
                    egui::FontId::proportional(tokens::SIZE_BODY),
                    p.text2,
                );
            }
            // Name and score on a strip at the top; the burst's sharpest marked.
            let name = photo
                .rel
                .rsplit('/')
                .next()
                .unwrap_or(&photo.rel)
                .to_owned();
            let score = match self.sharp.get(&photo.id) {
                Some(Some(v)) => format!("{v} / 100"),
                Some(None) => "not measured".to_owned(),
                None => "measuring…".to_owned(),
            };
            let bar = Rect::from_min_size(t.min, Vec2::new(t.width(), 3.0 * UNIT));
            tp.rect_filled(bar, CornerRadius::ZERO, p.surface.gamma_multiply(0.85));
            let font = egui::FontId::proportional(tokens::SIZE_SMALL);
            tp.text(
                bar.left_center() + Vec2::new(UNIT, 0.0),
                egui::Align2::LEFT_CENTER,
                format!("{name}  ·  sharpness {score}"),
                font.clone(),
                p.text,
            );
            if self.is_sharpest(idx) {
                let galley = tp.layout_no_wrap("Sharpest".to_owned(), font, Color32::BLACK);
                let size = galley.size() + Vec2::new(8.0, 2.0);
                let r = Rect::from_min_size(
                    Pos2::new(bar.max.x - UNIT - size.x, bar.center().y - size.y / 2.0),
                    size,
                );
                tp.rect_filled(r, CornerRadius::same(3), tokens::PICK);
                tp.galley(r.min + Vec2::new(4.0, 1.0), galley, Color32::BLACK);
            }
            let border = match self.cull.marks(&photo).decision {
                Some(Decision::Pick) => Some(tokens::PICK),
                Some(Decision::Reject) => Some(tokens::REJECT),
                None => None,
            };
            if let Some(c) = border {
                tp.rect_stroke(
                    t.shrink(1.0),
                    CornerRadius::same(tokens::RADIUS / 2),
                    Stroke::new(2.0, c),
                    egui::StrokeKind::Inside,
                );
            }
            if idx == self.cur {
                painter.rect_stroke(
                    t,
                    CornerRadius::same(tokens::RADIUS / 2),
                    Stroke::new(2.0, p.accent),
                    egui::StrokeKind::Outside,
                );
            }
            if response.clicked()
                && response
                    .interact_pointer_pos()
                    .is_some_and(|pos| t.contains(pos))
            {
                clicked = Some(idx);
            }
            let id = response.id.with(("compare", idx));
            ui.interact(t, id, Sense::hover()).widget_info(|| {
                egui::WidgetInfo::labeled(egui::Role::Image, true, format!("Compare {name}"))
            });
        }
        self.compare_tiles = tiles;
        if let Some(i) = clicked {
            self.go(i);
        }
        if let Some(s) = pan_scale
            && response.dragged()
        {
            self.zoom.center -= response.drag_delta() / s;
        }
        if response.double_clicked() {
            self.toggle_zoom();
        }
        true
    }

    /// Whether a shown photo is the sharpest of its (fully scored) burst.
    pub fn is_sharpest(&self, i: usize) -> bool {
        let Some(b) = self.bursts.get(i).copied().flatten() else {
            return false;
        };
        self.burst_best.get(&b) == Some(&(i, true))
    }

    /// The Info panel's rows.
    pub fn info_rows(&self) -> Vec<(&'static str, String)> {
        let Some(photo) = self.current() else {
            return Vec::new();
        };
        let mut rows = vec![("File", photo.rel.clone())];
        let Some(i) = photo.meta.as_ref().and_then(|m| m.inspection.as_ref()) else {
            rows.push(("", "Reading…".to_owned()));
            return rows;
        };
        let m = &i.metadata;
        let camera = [m.make.as_deref(), m.model.as_deref()]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" ");
        if !camera.is_empty() {
            rows.push(("Camera", camera));
        }
        if let Some(l) = &m.lens {
            rows.push(("Lens", l.clone()));
        }
        let mut exp = Vec::new();
        if let Some(s) = m.shutter_s {
            exp.push(shutter_text(s));
        }
        if let Some(a) = m.aperture {
            exp.push(format!("f/{}", trim(a, 1)));
        }
        if let Some(iso) = m.iso {
            exp.push(format!("ISO {iso}"));
        }
        if let Some(ev) = m.exposure_compensation_ev
            && ev.abs() > 0.01
        {
            exp.push(format!("{ev:+.1} EV"));
        }
        if !exp.is_empty() {
            rows.push(("Exposure", exp.join(" · ")));
        }
        if let Some(f) = m.focal_length_mm {
            rows.push(("Focal length", format!("{} mm", trim(f, 0))));
        }
        if let Some(t) = &m.captured {
            rows.push(("Date", t.to_string()));
        }
        if let Some(g) = &m.gps {
            rows.push((
                "GPS",
                format!(
                    "{:.5}° {}, {:.5}° {}",
                    g.latitude.abs(),
                    if g.latitude >= 0.0 { "N" } else { "S" },
                    g.longitude.abs(),
                    if g.longitude >= 0.0 { "E" } else { "W" }
                ),
            ));
        }
        let focus = match (&m.af_area_mode, &m.focus) {
            (Some(mode), Some(_)) => format!("{mode} · point shown"),
            (Some(mode), None) => format!("{mode} · no point shown"),
            (None, Some(_)) => "Point shown".to_owned(),
            (None, None) => "Not recorded".to_owned(),
        };
        rows.push(("Focus", focus));
        let sharp = match self.sharp.get(&photo.id) {
            Some(Some(s)) => format!("{s} / 100"),
            Some(None) => "Could not be measured".to_owned(),
            None => "Measuring…".to_owned(),
        };
        rows.push(("Sharpness", sharp));
        if let Some((pos, n, best, complete)) = self.burst_of(self.cur) {
            let tail = if !complete {
                "finding the sharpest…".to_owned()
            } else if best == self.cur {
                "the sharpest".to_owned()
            } else {
                let name = self.lib.photos.get(best).map_or("", |p| p.name.as_str());
                format!("sharpest: {name}")
            };
            rows.push(("Burst", format!("frame {pos} of {n} · {tail}")));
        }
        if let Some(c) = &m.raw_compression {
            rows.push(("Compression", c.clone()));
        }
        if let Some(pv) = &i.preview {
            let (w, h) = pv.upright_size(m.orientation);
            rows.push(("Preview", format!("{w} × {h}")));
        }
        if photo.sidecar.is_some() {
            rows.push(("Sidecar", "JPEG saved with the RAW".to_owned()));
        }
        rows
    }

    /// The Histogram panel.
    #[allow(clippy::many_single_char_names, clippy::too_many_lines)] // one drawing; p, w, h, f, k, v
    pub fn histogram_panel(&self, ui: &mut Ui) {
        let p = theme::current(ui.ctx());
        let Some(photo) = self.current() else { return };
        #[allow(clippy::cast_precision_loss)]
        let f64s = |v: &Vec<u64>| v.iter().map(|&x| x as f32).collect::<Vec<f32>>();
        let lum = |r: &[f32], g: &[f32], b: &[f32]| -> Vec<f32> {
            (0..256)
                .map(|i| 0.2126 * r[i] + 0.7152 * g[i] + 0.0722 * b[i])
                .collect()
        };
        // What the graph shows, named above it; the RAW histogram whenever it can be read, the
        // camera's JPEG only when it cannot (and why, below it).
        let (source, source_colour, series, note): (
            String,
            Color32,
            Option<[Vec<f32>; 4]>,
            String,
        ) = if photo.kind == Kind::Jpeg {
            let screen = self.pipeline.get((photo.id, Level::Screen));
            let s = screen.as_ref().and_then(|d| d.histogram.clone()).map(|hh| {
                #[allow(clippy::cast_precision_loss)]
                let f = |v: &Vec<u32>| v.iter().map(|&x| x as f32).collect::<Vec<f32>>();
                [f(&hh[0]), f(&hh[1]), f(&hh[2]), f(&hh[3])]
            });
            ("JPEG (no RAW file)".to_owned(), p.text2, s, String::new())
        } else {
            match self.raw_hist.get(&photo.id) {
                Some(Ok(hist)) => {
                    let (r, g, b) = (f64s(&hist.red), f64s(&hist.green), f64s(&hist.blue));
                    let l = lum(&r, &g, &b);
                    let clipped = format!(
                        "Clipped: R {:.1} %  G {:.1} %  B {:.1} %",
                        hist.clipped[0] * 100.0,
                        hist.clipped[1] * 100.0,
                        hist.clipped[2] * 100.0
                    );
                    match &hist.source {
                        imai_raw::HistogramSource::Raw => (
                            "RAW data".to_owned(),
                            tokens::PICK,
                            Some([l, r, g, b]),
                            clipped,
                        ),
                        imai_raw::HistogramSource::EmbeddedJpeg { reason } => {
                            // The decoder's own words go to the log; the panel stays short.
                            let short = reason.split(" (").next().unwrap_or(reason);
                            (
                                "Embedded JPEG (RAW could not be read)".to_owned(),
                                tokens::SUGGEST,
                                Some([l, r, g, b]),
                                format!("{clipped}\n{short}"),
                            )
                        }
                    }
                }
                Some(Err(e)) => {
                    // No RAW histogram at all: the preview's, said plainly.
                    let screen = self.pipeline.get((photo.id, Level::Screen));
                    let s = screen.as_ref().and_then(|d| d.histogram.clone()).map(|hh| {
                        #[allow(clippy::cast_precision_loss)]
                        let f = |v: &Vec<u32>| v.iter().map(|&x| x as f32).collect::<Vec<f32>>();
                        [f(&hh[0]), f(&hh[1]), f(&hh[2]), f(&hh[3])]
                    });
                    (
                        "Embedded JPEG (RAW could not be read)".to_owned(),
                        tokens::SUGGEST,
                        s,
                        e.clone(),
                    )
                }
                None => (
                    "RAW data: reading…".to_owned(),
                    p.text2,
                    None,
                    String::new(),
                ),
            }
        };
        ui.label(
            RichText::new(source)
                .font(theme::semibold(tokens::SIZE_SMALL))
                .color(source_colour),
        );
        let w = ui.available_width().max(16.0 * UNIT);
        let h = (w * 0.375).clamp(8.0 * UNIT, 20.0 * UNIT);
        let (rect, _) = ui.allocate_exact_size(Vec2::new(w, h), Sense::hover());
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, CornerRadius::same(tokens::RADIUS / 2), p.bg);
        let label = note;
        if let Some(series) = series {
            let max = series[1..]
                .iter()
                .flat_map(|v| v[2..254].iter().copied())
                .fold(1.0f32, f32::max);
            let colours = [
                p.text2.gamma_multiply(0.5),
                Color32::from_rgb(220, 80, 80),
                Color32::from_rgb(90, 190, 110),
                Color32::from_rgb(90, 140, 230),
            ];
            for (k, v) in series.iter().enumerate() {
                #[allow(clippy::cast_precision_loss)]
                let pts: Vec<Pos2> = v
                    .iter()
                    .enumerate()
                    .map(|(i, &c)| {
                        Pos2::new(
                            rect.min.x + i as f32 / 255.0 * rect.width(),
                            rect.max.y - (c / max).min(1.0) * (rect.height() - 4.0),
                        )
                    })
                    .collect();
                if k == 0 {
                    let mut poly = pts.clone();
                    poly.push(rect.right_bottom());
                    poly.push(rect.left_bottom());
                    for w in pts.windows(2) {
                        painter.add(egui::Shape::convex_polygon(
                            vec![
                                w[0],
                                w[1],
                                Pos2::new(w[1].x, rect.max.y),
                                Pos2::new(w[0].x, rect.max.y),
                            ],
                            colours[0],
                            Stroke::NONE,
                        ));
                    }
                } else {
                    painter.add(egui::Shape::line(pts, Stroke::new(1.2, colours[k])));
                }
            }
        } else {
            painter.text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                "Reading…",
                egui::FontId::proportional(tokens::SIZE_SMALL),
                p.text2,
            );
        }
        if !label.is_empty() {
            ui.label(RichText::new(label).small().color(p.text2));
        }
    }

    /// The Close-up panel: 100 % around the focus point, following the current photo.
    pub fn closeup_panel(&mut self, ui: &mut Ui) {
        let p = theme::current(ui.ctx());
        // As wide as the panel (which the user sizes), within reason.
        let side = ui.available_width().clamp(16.0 * UNIT, 64.0 * UNIT);
        let (rect, _) = ui.allocate_exact_size(Vec2::splat(side), Sense::hover());
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, CornerRadius::same(tokens::RADIUS / 2), p.bg);
        let Some(photo) = self.current().cloned() else {
            return;
        };
        let full_tex = self.textures.get((photo.id, Level::Full));
        let tex = full_tex
            .clone()
            .or_else(|| self.textures.get((photo.id, Level::Screen)));
        let Some(tex) = tex else {
            painter.text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                "Loading…",
                egui::FontId::proportional(tokens::SIZE_SMALL),
                p.text2,
            );
            return;
        };
        let full = self.full_size().unwrap_or_else(|| tex.resolution_vec2());
        let center = self.focus_center().unwrap_or(full / 2.0);
        let ppp = ui.ctx().pixels_per_point();
        // 100 %: the crop is as many preview pixels as the panel has screen pixels.
        let crop = Vec2::splat(side * ppp).min(full);
        let min = (center - crop / 2.0).clamp(Vec2::ZERO, full - crop);
        let uv = Rect::from_min_max(
            Pos2::new(min.x / full.x, min.y / full.y),
            Pos2::new((min.x + crop.x) / full.x, (min.y + crop.y) / full.y),
        );
        painter.image(tex.id(), rect, uv, Color32::WHITE);
        let note = if full_tex.is_some() {
            if self.focus().is_some() {
                "100 % at the focus point"
            } else {
                "100 % at the centre (no focus point shown)"
            }
        } else {
            "Loading the full preview…"
        };
        ui.label(RichText::new(note).small().color(p.text2));
    }
}

/// Watches a card's folder once a second on a worker; sends `false` when it goes, `true` when
/// it is back. Stops when the viewer is dropped.
fn watch(root: PathBuf, ctx: egui::Context) -> Receiver<bool> {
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

/// 0.0005 → "1/2000 s"; 2.0 → "2 s".
pub fn shutter_text(s: f64) -> String {
    if s >= 0.3 {
        format!("{} s", trim(s, 1))
    } else {
        format!("1/{} s", (1.0 / s).round())
    }
}

/// A number without trailing zeros, to `places` decimals.
fn trim(v: f64, places: usize) -> String {
    let s = format!("{v:.places$}");
    if s.contains('.') {
        s.trim_end_matches('0').trim_end_matches('.').to_owned()
    } else {
        s
    }
}

/// True if `path` looks like a folder Imai can open (exists and is a folder). Called on a
/// worker by the picker, never on the UI thread.
pub fn is_folder(path: &Path) -> bool {
    path.is_dir()
}

/// How far from a panel's edge its resize grip reaches; clicks there are left to the grip.
fn edge_grip(ui: &Ui) -> f32 {
    ui.style().interaction.resize_grab_radius_side + 1.0
}

/// A photo's camera and capture time in seconds, for burst grouping.
fn shot(p: &library::Photo) -> Option<(String, f64)> {
    let m = &p.meta.as_ref()?.inspection.as_ref()?.metadata;
    let t = m.captured.as_ref()?;
    let camera = format!(
        "{} {}",
        m.model.as_deref().unwrap_or(""),
        m.serial.as_deref().unwrap_or("")
    );
    Some((
        camera,
        imai_vision::seconds(
            i64::from(t.year),
            u32::from(t.month),
            u32::from(t.day),
            (u32::from(t.hour), u32::from(t.minute), u32::from(t.second)),
            t.nanos,
        ),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exposure_text() {
        assert_eq!(shutter_text(0.0005), "1/2000 s");
        assert_eq!(shutter_text(1.0 / 60.0), "1/60 s");
        assert_eq!(shutter_text(2.0), "2 s");
        assert_eq!(trim(6.3, 1), "6.3");
        assert_eq!(trim(8.0, 1), "8");
        assert_eq!(trim(600.0, 0), "600");
    }
}
