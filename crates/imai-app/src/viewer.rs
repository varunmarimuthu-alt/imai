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

mod develop;
pub mod names;
pub mod notes;
mod overlays;
pub mod passes;
pub mod views;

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
    /// The folder's saved measurements (sharpness and clipping), if any.
    pub analysis: Option<Vec<u8>>,
    /// The names given to the folder's picks, if any.
    pub names: crate::naming::Names,
}

impl Opening {
    /// Lists `root` on a worker thread, which also takes its record from `saved`
    /// (a [`crate::storage::Store::read_later`] answer) and parses it.
    pub fn start(
        root: PathBuf,
        recursive: bool,
        standalone: StandaloneJpegs,
        saved: Receiver<Option<Vec<u8>>>,
        analysis: Receiver<Option<Vec<u8>>>,
        names: Receiver<Option<Vec<u8>>>,
        free: Receiver<bool>,
    ) -> Self {
        let (tx, rx) = mpsc::channel();
        let r = root.clone();
        std::thread::Builder::new()
            .name("imai-open".into())
            .spawn(move || {
                let removable = imai_raw::media::is_removable(&r);
                // Two windows on one folder would write over each other's marks.
                if !free.recv().unwrap_or(true) {
                    let e = "it is open in another Imai window".to_owned();
                    let _ = tx.send(Err(e));
                    return;
                }
                let result = library::list(&r, recursive)
                    .map(|entries| {
                        let saved = saved.recv().ok().flatten();
                        Opened {
                            lib: library::build(&r, entries, standalone),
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
    /// Indices into `lib.photos` that the filter shows, as the filmstrip has them.
    order: Vec<usize>,
    /// What `order` was computed from: (marks generation, filter, photo count).
    order_key: Option<(u64, Filter, usize, u64, bool, usize, u64)>,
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
    /// Focus peaking on the photo (E).
    pub peaking: bool,
    /// The clipping view on the photo (H).
    pub clipping: bool,
    /// Peaking's colour (RGB) and threshold, from the settings.
    pub peaking_colour: [u8; 3],
    /// Peaking's threshold: the squared gradient an edge must pass.
    pub peaking_threshold: f32,
    /// Overlays painted so far (tests).
    pub overlays_drawn: usize,
    /// The photo shown rendered from its raw data (R), if any.
    pub raw_render: Option<usize>,
    /// RAW renders by photo id.
    rendered: HashMap<usize, develop::Rendered>,
    render_rx: Option<Receiver<(usize, Result<egui::ColorImage, String>)>>,
    /// A photo waiting to be rendered after the one under way.
    render_next: Option<usize>,
    /// Keep the zoom when moving to another photo (L); off, each photo opens at fit.
    pub zoom_lock: bool,
    /// The photo was changed since the folder opened.
    moved: bool,
    /// The first pass's suggested rejects shown at the end of the filmstrip (a setting).
    pub soft_last: bool,
    /// Picks the last pass flagged, shown at the end of the filmstrip while it is open.
    pub flagged_last: std::collections::HashSet<usize>,
    /// Filters by ISO, lens and capture time, on top of the decision filter.
    pub facets: passes::Facets,
    /// Counts re-sorts of the photos, so state held by index elsewhere can be dropped.
    pub sort_generation: u64,
    /// The folder's ISO and time ranges and lenses, for the filters (worked out once).
    facet_ranges: Option<(passes::Ranges, Vec<String>)>,
    /// Single photo, or one of the moment views (compare, survey, burst).
    pub view: views::View,
    /// Where each tile of a moment view was drawn in the last frame, with its photo (tests).
    view_tiles: Vec<(usize, Rect)>,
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
    /// Sharpness, bursts, moments, ranks and suggestions.
    pub analysis: crate::analysis::Analysis,
    /// The names of the picks, and the run that finds them.
    pub names: crate::naming::Names,
    rows: names::CachedRows,
    /// What Field Notes measured.
    pub notes: crate::notes::Notes,
    notes_report: Option<([u64; 4], Arc<crate::notes::report::Report>)>,
    notes_todo: Option<([u64; 3], Arc<Vec<crate::notes::assess::Job>>, usize)>,
    /// The Field Notes' generation the focus comparison was last worked out from, and when.
    focus_from: Option<([u64; 2], Instant)>,
    /// What the parts of the quality score weigh.
    pub weights: [u32; 4],
    /// The Close-up shows 100 %, not the whole face.
    closeup_actual: bool,
    /// The longest gap between frames of a burst, in seconds (a setting).
    pub burst_gap: f64,
    /// When the analysis was last saved to Imai's data folder.
    analysis_saved: Instant,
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
            analysis: saved_analysis,
            names,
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
            note: None,
            peaking: false,
            clipping: false,
            peaking_colour: crate::settings::PeakingColour::default().rgb(),
            peaking_threshold: imai_vision::overlay::Sensitivity::default().threshold(),
            overlays_drawn: 0,
            raw_render: None,
            rendered: HashMap::new(),
            render_rx: None,
            render_next: None,
            zoom_lock: true,
            moved: false,
            soft_last: false,
            flagged_last: std::collections::HashSet::new(),
            facets: passes::Facets::default(),
            sort_generation: 0,
            facet_ranges: None,
            view: views::View::Single,
            view_tiles: Vec::new(),
            analysis: crate::analysis::Analysis::new(scorer, saved_analysis.as_deref()),
            names,
            rows: None,
            notes: crate::notes::Notes::default(),
            notes_report: None,
            notes_todo: None,
            focus_from: None,
            weights: imai_vision::quality::WEIGHTS,
            closeup_actual: false,
            burst_gap: imai_vision::BURST_GAP_DEFAULT,
            analysis_saved: Instant::now(),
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
            self.moved = true;
            if self.zoom.scale.is_some() && !self.zoom_lock {
                self.zoom.scale = None;
            } else if self.zoom.scale.is_some() {
                // Keep the zoom level, re-centred on the new photo's focus point.
                self.zoom.center = self.focus_center().unwrap_or(Vec2::ZERO);
            }
        }
    }

    /// The photos the filter shows (indices into `lib.photos`), as the filmstrip has them. Recomputed only
    /// when marks, the filter or the photos change.
    pub fn order(&mut self) -> &[usize] {
        let k = (
            self.cull.generation,
            self.filter,
            self.lib.photos.len(),
            self.analysis.generation,
            self.soft_last,
            self.flagged_last.len(),
            if self.facets.by_score() {
                self.notes.generation
            } else {
                0
            },
        );
        if self.order_key != Some(k) || !self.ready_order() {
            let f = self.filter;
            let facets = self.facets.clone();
            let scores: Vec<Option<u8>> = if facets.by_score() {
                (0..self.lib.photos.len())
                    .map(|i| self.quality(i).map(|q| q.0))
                    .collect()
            } else {
                Vec::new()
            };
            let score = |i: usize| scores.get(i).copied().flatten();
            let mut shown: Vec<usize> = (0..self.lib.photos.len())
                .filter(|&i| {
                    let p = &self.lib.photos[i];
                    f.matches(self.cull.marks(p))
                        && facets.matches(p)
                        && facets
                            .score
                            .is_none_or(|(lo, hi)| score(i).is_some_and(|s| (lo..=hi).contains(&s)))
                })
                .collect();
            if facets.weakest_first {
                shown.sort_by_key(|&i| (score(i).is_none(), score(i), i));
            }
            // Suggested rejects (soft, undecided) and picks flagged by the last pass go to
            // the end, in that order, for review.
            // Only once every photo is measured: before that, frames would hop to the end of
            // the strip while you cull.
            let soft_ready = self.soft_last && self.analysis.complete();
            let soft = |i: usize| {
                soft_ready
                    && self.analysis.place(i).is_some_and(|p| p.marks.soft)
                    && self
                        .lib
                        .photos
                        .get(i)
                        .is_some_and(|p| self.cull.marks(p).decision.is_none())
            };
            // Flagged picks stay at the end only while they are still picked.
            let flagged = |i: usize| {
                self.flagged_last.contains(&i)
                    && self
                        .lib
                        .photos
                        .get(i)
                        .is_some_and(|p| self.cull.marks(p).decision == Some(Decision::Pick))
            };
            let (mut main, mut end_soft, mut end_flagged) = (Vec::new(), Vec::new(), Vec::new());
            for i in shown {
                if flagged(i) {
                    end_flagged.push(i);
                } else if soft(i) {
                    end_soft.push(i);
                } else {
                    main.push(i);
                }
            }
            main.extend(end_soft);
            main.extend(end_flagged);
            self.order = main;
            self.order_key = Some(k);
        }
        &self.order
    }

    // The library is re-sorted when metadata completes; `order` must follow it.
    fn ready_order(&self) -> bool {
        self.order.iter().all(|&i| i < self.lib.photos.len())
    }

    /// The first shown photo after all of `frames` (by place in the filmstrip), if any.
    pub fn after(&mut self, frames: &[usize]) -> Option<usize> {
        let order = self.order().to_vec();
        let last = frames
            .iter()
            .filter_map(|f| order.iter().position(|o| o == f))
            .max()?;
        order.get(last + 1).copied()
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
            && let Some(&i) = order
                .get(pipeline::position_in(&order, cur))
                .or(order.last())
        {
            self.go(i);
        }
    }

    /// Next photo the filter shows.
    pub fn next(&mut self) {
        let cur = self.cur;
        let order = self.order();
        let at = pipeline::position_in(order, cur);
        let next = if order.get(at) == Some(&cur) {
            at + 1
        } else {
            at
        };
        if let Some(&i) = order.get(next) {
            self.go(i);
        }
    }

    /// Previous photo the filter shows.
    pub fn prev(&mut self) {
        let cur = self.cur;
        let order = self.order();
        let at = pipeline::position_in(order, cur);
        if let Some(&i) = at.checked_sub(1).and_then(|p| order.get(p)) {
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
        // The next photo as the filmstrip stands now: deciding may move this one (a
        // suggested reject at the end of the strip goes back into place once decided).
        let cur = self.cur;
        let order = self.order();
        let at = pipeline::position_in(order, cur);
        let next = order
            .get(if order.get(at) == Some(&cur) {
                at + 1
            } else {
                at
            })
            .copied();
        let all = self.all_photos();
        self.apply_edits(vec![(k, edit)], &all);
        if advance && let Some(i) = next {
            self.go(i);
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
        self.apply_edits(edits, &all);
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

    /// How long the photo shown has been on screen.
    pub fn looked_at_for(&self) -> Duration {
        self.cur_since.elapsed()
    }

    /// Applies the standalone-JPEG setting, keeping the current photo.
    pub fn set_standalone(&mut self, s: StandaloneJpegs) {
        self.standalone = s;
        let id = self.current().map(|p| p.id);
        self.lib.apply_standalone(s);
        self.resorted();
        self.reorder();
        self.reselect(id);
    }

    /// The photos were re-sorted: state held by index (the last pass's flags, a moment view,
    /// a RAW render shown) no longer names the same photos, so it is cleared, and the
    /// analysis works its places out again.
    fn resorted(&mut self) {
        self.sort_generation += 1;
        self.flagged_last.clear();
        self.view = views::View::Single;
        self.analysis.invalidate();
        self.notes.resorted();
        self.facet_ranges = None;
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

    /// Ctrl+1/2/3: 100 %, 200 % or 50 % at the focus point.
    pub fn zoom_to(&mut self, scale: f32) {
        if self.zoom.scale.is_none() {
            self.zoom.center = self
                .focus_center()
                .or_else(|| self.full_size().map(|s| s / 2.0))
                .unwrap_or(Vec2::ZERO);
        }
        self.zoom.scale = Some(scale);
    }

    /// A folder opened again starts at its first undecided photo, as Imai 1 did: only when the
    /// earlier session decided some photos and nobody has moved yet.
    fn resume_at_first_undecided(&mut self) {
        if self.moved {
            return;
        }
        let order = self.order().to_vec();
        let decided = |v: &Self, i: usize| {
            v.lib
                .photos
                .get(i)
                .is_some_and(|p| v.cull.marks(p).decision.is_some())
        };
        if !order.iter().any(|&i| decided(self, i)) {
            return;
        }
        if let Some(&i) = order.iter().find(|&&i| !decided(self, i)) {
            self.go(i);
            self.moved = false;
            self.note = Some("Resumed at the first undecided photo".to_owned());
        }
    }

    /// N: to the next shown photo with no decision, wrapping round; says so when there is none.
    pub fn next_undecided(&mut self) {
        let cur = self.cur;
        let order = self.order().to_vec();
        let undecided = |v: &Self, i: usize| {
            v.lib
                .photos
                .get(i)
                .is_some_and(|p| v.cull.marks(p).decision.is_none())
        };
        // From the photo after this one; from where this one would be if the filter hides it.
        let at = pipeline::position_in(&order, cur);
        let from = if order.get(at) == Some(&cur) {
            at + 1
        } else {
            at
        };
        let next = order
            .iter()
            .copied()
            .skip(from)
            .chain(order.iter().copied().take(from))
            .filter(|&i| i != cur)
            .find(|&i| undecided(self, i));
        match next {
            Some(i) => self.go(i),
            None => self.note = Some("Every photo shown has a decision".to_owned()),
        }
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
            self.resorted();
            self.reorder();
            self.reselect(id);
            self.ready = true;
            // Places by index are worked out again for the sorted photos before resuming.
            self.analysis_tick(ctx);
            self.reorder();
            self.resume_at_first_undecided();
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
                    self.notes.retry();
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

        self.render_tick(ctx);
        self.analysis_tick(ctx);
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
        let wanted = self.view_wants(wanted);
        self.pipeline.want(&wanted);
        // The photo on screen and the next ones come before any measuring.
        self.analysis
            .hold(self.pipeline.is_busy_with(Level::Screen));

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
        if self.view != views::View::Single && self.moment_view(ui, rect, &response) {
            return;
        }
        self.view_tiles.clear();
        let Some(photo) = self.current().cloned() else {
            return;
        };
        let id = photo.id;
        let ppp = ui.ctx().pixels_per_point();
        let peek = self.peeking;
        let zoomed = self.zoom.scale.is_some() || peek;
        let tex = self.raw_texture(id).or_else(|| {
            if zoomed {
                self.textures
                    .get((id, Level::Full))
                    .or_else(|| self.textures.get((id, Level::Screen)))
            } else {
                self.textures.get((id, Level::Screen))
            }
            .or_else(|| self.textures.get((id, Level::Thumb)))
        });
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
        self.overlays_on(&painter, img_rect, id, zoomed);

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
        let pos = pipeline::position_in(&order, self.cur).min(n - 1);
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
            // Bottom right the quality score, on the accent colour; until it is known, the
            // sharpness on black. The best frame of a moment in amber top right, soft frames
            // marked; a line under a burst's frames, broken between moments.
            let place = self.analysis.place(idx).cloned().unwrap_or_default();
            let quality = self.quality(idx).map(|q| q.0);
            if let Some(score) = quality.or(place.score) {
                let font = egui::FontId::proportional(11.0);
                let galley = painter.layout_no_wrap(score.to_string(), font, Color32::PLACEHOLDER);
                let size = galley.size() + Vec2::new(6.0, 1.0);
                let r = Rect::from_min_size(
                    Pos2::new(
                        cell.max.x - UNIT / 2.0 - size.x,
                        cell.max.y - UNIT / 2.0 - 12.0,
                    ),
                    size,
                );
                let (fill, ink) = if quality.is_some() {
                    (p.accent, theme::on_accent(&p))
                } else {
                    (Color32::from_black_alpha(170), Color32::WHITE)
                };
                painter.rect_filled(r, CornerRadius::same(3), fill);
                painter.galley(r.min + Vec2::new(3.0, 0.0), galley, ink);
            }
            let tag = if place.marks.suggested {
                Some(("Best focus", tokens::SUGGEST, Color32::BLACK))
            } else if place.marks.soft {
                Some(("Soft", Color32::from_black_alpha(170), Color32::WHITE))
            } else {
                None
            };
            if let Some((text, fill, ink)) = tag {
                let font = egui::FontId::proportional(10.0);
                let galley = painter.layout_no_wrap(text.to_owned(), font, ink);
                let size = galley.size() + Vec2::new(6.0, 2.0);
                let r = Rect::from_min_size(
                    Pos2::new(cell.max.x - UNIT / 2.0 - size.x, cell.min.y + UNIT / 2.0),
                    size,
                );
                painter.rect_filled(r, CornerRadius::same(3), fill);
                painter.galley(r.min + Vec2::new(3.0, 1.0), galley, ink);
            }
            if self.flagged_last.contains(&idx) {
                // Flagged by the last pass: a dashed red frame.
                let r = cell.expand(1.0);
                let corners = [
                    r.left_top(),
                    r.right_top(),
                    r.right_bottom(),
                    r.left_bottom(),
                    r.left_top(),
                ];
                painter.extend(egui::Shape::dashed_line(
                    &corners,
                    Stroke::new(2.0, tokens::REJECT),
                    6.0,
                    4.0,
                ));
            }
            if place.marks.suggested {
                painter.rect_stroke(
                    cell.shrink(1.0),
                    CornerRadius::same(tokens::RADIUS / 2),
                    Stroke::new(1.5, tokens::SUGGEST),
                    egui::StrokeKind::Inside,
                );
            }
            if let Some(b) = place.burst {
                let next = order.get(i + 1).and_then(|&n| self.analysis.place(n));
                let same_moment =
                    next.is_some_and(|n| n.burst == Some(b) && n.moment == place.moment);
                let same_burst = next.is_some_and(|n| n.burst == Some(b));
                let right = if same_moment {
                    cell.max.x + gap
                } else {
                    cell.max.x
                };
                let y = cell.max.y + UNIT / 2.0;
                painter.line_segment(
                    [Pos2::new(cell.min.x, y), Pos2::new(right, y)],
                    Stroke::new(2.0, p.accent.gamma_multiply(0.7)),
                );
                // Between two moments of one burst: a short tick, so the burst still reads as one.
                if same_burst && !same_moment {
                    let x = cell.max.x + gap / 2.0;
                    painter.line_segment(
                        [Pos2::new(x, y - 3.0), Pos2::new(x, y + 3.0)],
                        Stroke::new(1.5, p.accent.gamma_multiply(0.7)),
                    );
                }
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
            for (show, text) in [
                (photo.kind == Kind::Jpeg, "JPEG"),
                (pre, "Pre-capture"),
                (self.is_auto(idx), "Auto"),
            ] {
                if !show {
                    continue;
                }
                let font = egui::FontId::proportional(10.0);
                let galley = painter.layout_no_wrap(text.to_owned(), font, Color32::WHITE);
                let r = Rect::from_min_size(
                    Pos2::new(bx, cell.min.y + UNIT / 2.0),
                    galley.size() + Vec2::new(6.0, 2.0),
                );
                let fill = if text == "Pre-capture" {
                    tokens::SUGGEST.gamma_multiply(0.9)
                } else {
                    Color32::from_black_alpha(170)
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
            let at = pipeline::position_in(&order, self.cur);
            let here = order.get(at) == Some(&self.cur);
            if d > 10.0 {
                clicked = order.get(if here { at + 1 } else { at }).copied();
            } else if d < -10.0 {
                clicked = at.checked_sub(1).and_then(|p| order.get(p)).copied();
            }
        }
        clicked
    }

    /// Takes in sharpness scores, regroups bursts when the photos change, and tells the scorer
    /// what matters most now: the current photo's burst, then the photos nearest to it.
    /// The facts for the session scorecard: every shown photo, its decision, settings, burst
    /// and sharpness.
    pub fn scorecard(&self) -> imai_cull::scorecard::Scorecard {
        imai_cull::scorecard::build(&self.shots(), self.lib.skipped.len())
    }

    /// Every shown photo's facts, for the scorecard and Field Notes.
    pub(crate) fn shots(&self) -> Vec<imai_cull::scorecard::Shot> {
        let mut sizes: HashMap<usize, usize> = HashMap::new();
        for b in self.analysis.places().iter().filter_map(|pl| pl.burst) {
            *sizes.entry(b).or_default() += 1;
        }
        self.lib
            .photos
            .iter()
            .enumerate()
            .map(|(i, p)| {
                let burst_id = self.analysis.place(i).and_then(|pl| pl.burst);
                let mut s = imai_cull::scorecard::Shot {
                    decision: self.cull.marks(p).decision,
                    burst_id,
                    burst_len: burst_id.and_then(|b| sizes.get(&b).copied()).unwrap_or(1),
                    pre_capture: p.meta.as_ref().is_some_and(|m| m.pre_capture),
                    sharpness: self.analysis.place(i).and_then(|pl| pl.score),
                    clipped: self.analysis.measured(p.id).flatten().map(|m| m.clip_hi),
                    captured_s: crate::analysis::captured_seconds(p),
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
            .collect()
    }

    /// The Info panel's rows.
    #[allow(clippy::too_many_lines, clippy::many_single_char_names)] // one row after another
    pub fn info_rows(&self) -> Vec<(&'static str, String)> {
        let Some(photo) = self.current() else {
            return Vec::new();
        };
        let mut rows = vec![("File", photo.rel.clone())];
        if self.cull.decision(photo) == Some(Decision::Pick)
            && let Some(e) = self.names.get(&session::photo_id(photo))
        {
            rows.push(("Name", e.info()));
        }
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
        let place = self.analysis.place(self.cur).cloned().unwrap_or_default();
        let measured = self.analysis.measured(photo.id);
        let sharp = match (place.score, measured) {
            (Some(s), Some(Some(mm))) => {
                let at = if mm.focus.is_some() {
                    "at the focus point"
                } else {
                    "sharpest part of the frame"
                };
                format!("{s} / 100 · {at}")
            }
            (_, Some(None)) => "Could not be measured".to_owned(),
            _ => "Measuring…".to_owned(),
        };
        if let Some((score, parts)) = self.quality(self.cur) {
            let names = ["sharpness", "light", "framing", "size"];
            let each = [
                parts.sharpness,
                Some(parts.light),
                parts.framing,
                parts.size,
            ];
            let words: Vec<String> = names
                .iter()
                .zip(each)
                .filter_map(|(n, v)| Some(format!("{n} {}", v?)))
                .collect();
            let on = if self.is_on_head(self.cur) {
                " (on the face)"
            } else {
                ""
            };
            rows.push(("Score", format!("{score} / 100{on} · {}", words.join(", "))));
        }
        rows.push(("Sharpness", sharp));
        let frames = self.analysis.moment_frames(self.cur);
        if frames.len() > 1 {
            let pos = frames.iter().position(|&j| j == self.cur).unwrap_or(0) + 1;
            let n = frames.len();
            let rank = match (place.rank, place.of_best) {
                (Some(1), _) => "the sharpest".to_owned(),
                (Some(r), Some(b)) => format!("{} sharpest · {b} % of the best", ordinal(r)),
                (Some(r), None) => format!("{} sharpest", ordinal(r)),
                _ => "ranking…".to_owned(),
            };
            let mut text = format!("frame {pos} of {n} · {rank}");
            if place.marks.suggested {
                text.push_str(" · best in focus");
            } else if place.marks.soft {
                text.push_str(" · looks soft");
            }
            rows.push(("Moment", text));
        }
        let moments = self.analysis.burst_moments(self.cur);
        if !moments.is_empty() {
            let k = moments
                .iter()
                .position(|(m, _)| *m == place.moment)
                .unwrap_or(0)
                + 1;
            let frames: usize = moments.iter().map(|(_, f)| f.len()).sum();
            let after = place
                .split
                .map(|sp| format!(" · new moment after {}", sp.describe()))
                .unwrap_or_default();
            let best = match self.best_of_burst(self.cur) {
                Some(b) if b == self.cur => " · this one is the best in focus".to_owned(),
                Some(b) => self
                    .lib
                    .photos
                    .get(b)
                    .map(|p| format!(" · best in focus: {}", p.name))
                    .unwrap_or_default(),
                None => String::new(),
            };
            let text = format!(
                "moment {k} of {} · {frames} frames{after}{best}",
                moments.len()
            );
            rows.push(("Burst", text));
        }
        if let Some(Some(mm)) = measured
            && (mm.clip_hi >= 0.001 || mm.clip_lo >= 0.001)
        {
            rows.push((
                "Clipping",
                format!(
                    "{:.1} % blown · {:.1} % blocked (preview)",
                    mm.clip_hi * 100.0,
                    mm.clip_lo * 100.0
                ),
            ));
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

    /// Where the Close-up looks: its middle and side in full-preview pixels, and what is there.
    pub fn closeup_at(&self, full: Vec2, px: f32) -> (Vec2, f32, &'static str) {
        let short = full.min_elem();
        let actual = px.min(short);
        let head = self.head(self.cur);
        let (at, side, what) = if let Some([x, y, r]) = head {
            // The whole face with a little around it, but never blown up beyond 100 %.
            let side = (r * full.x * 2.0 * FACE).clamp(actual, short);
            (Vec2::new(x * full.x, y * full.y), side, "The face")
        } else if let Some(c) = self.focus_center() {
            // Not looked for yet, or not found: with eye detection the face is there.
            (c, (short * AROUND_FOCUS).max(actual), "The focus point")
        } else {
            let side = (short * AROUND_FOCUS).max(actual);
            (full / 2.0, side, "The centre (no focus point shown)")
        };
        if self.closeup_actual {
            (at, actual, what)
        } else {
            (at, side, what)
        }
    }

    /// The Close-up panel: the animal's face, following the current photo. A click shows it at
    /// 100 % and back.
    pub fn closeup_panel(&mut self, ui: &mut Ui) {
        let p = theme::current(ui.ctx());
        // As wide as the panel (which the user sizes), within reason, and three quarters as
        // high, so the histogram and the settings stay in view below it.
        let wide = ui.available_width().clamp(16.0 * UNIT, 64.0 * UNIT);
        let shape = Vec2::new(wide, wide * 0.75);
        let (rect, response) = ui.allocate_exact_size(shape, Sense::click());
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, CornerRadius::same(tokens::RADIUS / 2), p.bg);
        let Some(photo) = self.current().cloned() else {
            return;
        };
        if response.clicked() {
            self.closeup_actual = !self.closeup_actual;
        }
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
        let px = shape.y * ui.ctx().pixels_per_point();
        let (center, high, what) = self.closeup_at(full, px);
        let (min, crop) = cut_out(full, shape, center, high);
        let uv = Rect::from_min_max(
            Pos2::new(min.x / full.x, min.y / full.y),
            Pos2::new((min.x + crop.x) / full.x, (min.y + crop.y) / full.y),
        );
        painter.image(tex.id(), rect, uv, Color32::WHITE);
        let note = if full_tex.is_some() {
            format!("{what} at {:.0} %", px / crop.y.max(1.0) * 100.0)
        } else {
            format!("{what} · loading the full preview…")
        };
        ui.label(RichText::new(note).small().color(p.text2));
        response.on_hover_text(if self.closeup_actual {
            "Click for the whole face"
        } else {
            "Click for 100 %"
        });
    }
}

/// The part of a photo of size `full` to show in a box shaped like `shape`: `high` pixels high
/// around `center` and as much wider as the box is, within the photo. Its corner and size.
fn cut_out(full: Vec2, shape: Vec2, center: Vec2, high: f32) -> (Vec2, Vec2) {
    let fits = (full.x / shape.x).min(full.y / shape.y);
    // Rounding may leave it a hair wider than the photo.
    let size = (shape * (high / shape.y).min(fits)).min(full);
    let corner = (center - size / 2.0).clamp(Vec2::ZERO, full - size);
    (corner, size)
}

/// How much of the face's surroundings the Close-up shows, as times its size.
const FACE: f32 = 1.7;
/// How much of the photo's short side it shows around a focus point.
const AROUND_FOCUS: f32 = 0.2;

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

/// 2 → "2nd", 3 → "3rd", 11 → "11th".
fn ordinal(n: usize) -> String {
    let suffix = match (n % 10, n % 100) {
        (1, x) if x != 11 => "st",
        (2, x) if x != 12 => "nd",
        (3, x) if x != 13 => "rd",
        _ => "th",
    };
    format!("{n}{suffix}")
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

    #[test]
    fn the_close_up_stays_within_the_photo_whatever_the_panel() {
        // Regression: rounding made the part a hair wider than the photo, which ended the app.
        for w in 0..700u16 {
            let shape = Vec2::new(1.0, 0.75) * (128.0 + f32::from(w) * 0.551);
            for full in [Vec2::new(1337.0, 1920.0), Vec2::new(8256.0, 5504.0)] {
                for high in [full.min_elem(), 400.0] {
                    let (min, size) = cut_out(full, shape, full * 0.98, high);
                    assert!(min.x >= 0.0 && min.y >= 0.0, "{shape:?} {min:?}");
                    let far = min + size;
                    assert!(far.x <= full.x + 0.01 && far.y <= full.y + 0.01);
                    assert!((size.x / size.y - shape.x / shape.y).abs() < 0.001);
                }
            }
        }
    }
}
