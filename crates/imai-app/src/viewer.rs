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

use egui::{Rect, TextureOptions, Vec2};
use imai_cull::book::Edit;
use imai_raw::ReadMode;

use crate::decoder::{CardBytes, RawDecoder};
use crate::library::{self, Library, PhotoMeta, StandaloneJpegs};
use crate::pace::Pace;
use crate::pipeline::{self, Decode, Key, Level, Pipeline};
use crate::session::{self, Cull, Decision, Filter};

pub mod bursts;
mod closeup;
mod cull_log;
mod develop;
mod faces;
mod filmstrip;
mod flash;
pub mod groups;
mod info;
pub mod keep;
mod loupe;
pub mod names;
pub mod notes;
mod opening;
mod overlays;
mod panels;
pub mod passes;
pub mod review;
mod tempo;
mod textures;
pub mod views;
mod way;
pub mod winner;
mod zoom;

pub use info::shutter_text;
pub use opening::{Card, NotOpened, Opened, Opening};
pub use zoom::Zoom;

use opening::watch;
use textures::Textures;

/// From the threads that read the photos' metadata.
enum MetaMsg {
    One(usize, PhotoMeta),
    Done,
}

/// How long a photo is shown with the Close-up open before its whole full preview is made too, so
/// that zooming in does not wait. It goes to the graphics card only when it is shown.
const SETTLED: Duration = Duration::from_secs(1);
/// How long a photo is shown before the Close-up asks for its part of the full preview.
pub const CLOSEUP_DWELL: Duration = Duration::from_millis(250);

/// RAW histograms kept in memory before the oldest are forgotten.
const RAW_HISTOGRAMS_KEPT: usize = 256;
/// How long reading a card's times waits for the photo to look at, before each photo.
const META_WAITS: Duration = Duration::from_millis(250);

/// The panels, by settings name.
pub const PANELS: [(&str, &str); 3] = [
    ("info", "Info"),
    ("histogram", "Histogram"),
    ("close-up", "Close-up"),
];

/// Something counted among all photos, and what it was counted from: again only when that changes.
type Counted<K, N> = std::cell::Cell<Option<(K, N)>>;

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
    /// A card the user wants to cull from: they were warned.
    pub from_card: bool,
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
    pub loupe_area: Option<Rect>,
    /// A left click picks and a right click rejects: a double click is two clicks then.
    pub mouse_culls: bool,
    /// The photo clicked on (index), and whether with the left button.
    pub(crate) clicked: Option<(usize, bool)>,
    /// The photos (ids) whose picture was on screen in this frame.
    pub(crate) painted: Vec<usize>,
    /// The decision being made comes from a click.
    pub(crate) by_mouse: bool,
    /// How each photo came to its decision, by photo id, for the culling log.
    pub(crate) trail: HashMap<usize, cull_log::How>,
    /// Decisions taken back.
    pub(crate) undone: usize,
    /// Frames drawn, how many took over 33 ms, and the slowest, for the culling log.
    pub(crate) frames: (u64, u64, Duration),
    /// The pointer is on the photo area.
    pub(crate) is_hovered: bool,
    /// Toolbar counts and what they were computed from.
    counts: (Option<(u64, Filter, usize, bool)>, session::Counts),
    /// Photos Autopick decided, and what that was counted from.
    autopicked: Counted<(u64, usize, usize), usize>,
    /// Photos picked, and decided, and what that was counted from.
    decided: Counted<(u64, usize, bool), (usize, usize)>,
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
    /// Which frame the user keeps, once that is learned well enough to go by.
    pub keeper: Option<imai_vision::keeper::Keeper>,
    /// Hardly anything the user keeps has a less sharp face than this (0 to 100).
    pub usual: Option<u8>,
    /// The user can show where a face is: photos are measured, and heads can be found.
    pub can_be_shown: bool,
    /// Where each tile of a moment view was drawn in the last frame, with its photo (tests).
    view_tiles: Vec<(usize, Rect)>,
    /// The face grid ([`faces`]).
    faces: faces::Faces,
    /// Makes its pictures.
    face_parts: crate::closeup::CloseUp,
    /// What a burst is looked at with (a setting); see [`Self::set_burst_view`].
    burst_view: crate::settings::BurstView,
    /// The burst in hand as the filter shows it, and what that was worked out from.
    burst_shown: bursts::Shown,
    /// Goes up whenever `order` is worked out again.
    order_times: u64,
    /// Where the row of faces is, in photos of the burst.
    ribbon_at: f32,
    /// A keeper is suggested in each burst (a setting).
    pub suggests: bool,
    /// The one suggested now ([`keep`]).
    keep: keep::Keep,
    /// Makes its picture.
    keep_part: crate::closeup::CloseUp,
    /// The comparison under way ([`winner`]).
    winner: winner::Winner,
    /// The face fills the photo area, from photo to photo (D).
    pub face_zoom: bool,
    /// The photo (id) and the place the zoom was last put at for that.
    face_zoomed: Option<(usize, Vec2, f32)>,
    /// What was just decided.
    flash: Option<flash::Flash>,
    /// How fast the user culls.
    tempo: tempo::Tempo,
    /// Show the focus box on the loupe.
    pub show_focus: bool,
    /// Metadata read for every photo, and the library sorted by time.
    pub ready: bool,
    /// Metadata read so far.
    pub meta_done: usize,
    /// The card's folder has gone (pulled out).
    pub card_gone: bool,
    /// The card is back, but it went while the photos were being read, and those left out then
    /// have to be read after all: the folder is to be opened again.
    pub read_again: bool,
    /// The card is back (the app takes this in).
    pub(crate) came_back: bool,
    /// Read-ahead depth.
    pub read_ahead: usize,
    /// Card files read once and shared by metadata, previews and the histogram.
    pub card_bytes: Arc<CardBytes>,
    /// Holds back the reading of the card while a photo to look at is on its way.
    pace: Arc<Pace>,
    /// Sharpness, bursts, moments, ranks and suggestions.
    pub analysis: crate::analysis::Analysis,
    /// The names of the picks, and the run that finds them.
    pub names: crate::naming::Names,
    rows: names::CachedRows,
    kinds: review::CachedKinds,
    /// A species is being looked over ([`review`]).
    reviewing: bool,
    /// The photos of it in view.
    in_view: Vec<usize>,
    /// What Field Notes measured.
    pub notes: crate::notes::Notes,
    notes_report: Option<([u64; 4], Arc<crate::notes::report::Report>)>,
    notes_todo: Option<([u64; 4], Arc<Vec<crate::notes::assess::Job>>, usize)>,
    /// The Field Notes' generation the focus comparison was last worked out from, and when.
    focus_from: Option<([u64; 2], Instant)>,
    /// What the parts of the quality score weigh.
    pub weights: [u32; 4],
    /// The Close-up shows 100 %, not the whole face.
    closeup_actual: bool,
    /// The Close-up was where the user put it, in the last frame.
    /// How much closer than usual the user looks in the Close-up.
    closeup_zoom: f32,
    /// Where the user last put the Close-up: the next bursts start there, until a face is found.
    carried: Option<closeup::Hand>,
    /// The Close-ups being made for the photos that come next.
    parts_ahead: Vec<crate::closeup::Ask>,
    /// Makes the Close-up's pictures.
    closeup: crate::closeup::CloseUp,
    /// Those shown lately, the last one last.
    parts: Vec<closeup::Shown>,
    /// What was asked for last.
    part_asked: Option<crate::closeup::Ask>,
    /// The longest gap between frames of a burst, in seconds (a setting).
    pub burst_gap: f64,
    /// Group by group ([`groups`]), instead of all photos (a setting).
    pub by_group: bool,
    /// Where the photo shown is among the groups, as of the last frame.
    pub group_place: Option<groups::GroupPlace>,
    /// The group last open in the filmstrip.
    /// Where the user came from, and what was passed over.
    way: way::Way,
    /// Where the user put the Close-up, by photo id, as fractions of the frame: kept for every
    /// frame of the burst it was done in.
    pub hands: HashMap<usize, closeup::Hand>,
    /// Thin circles around the face and the eye in the Close-up (a setting).
    pub circles: bool,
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
    waits: cull_log::Waits,
    watch_rx: Option<Receiver<bool>>,
    strip_offset: f32,
    /// The filmstrip and the shown photo's cell in the last frame (tests).
    strip_area: Option<(Rect, Option<Rect>)>,
    visible: Vec<usize>,
    /// Image rect on screen last frame, for zoom-at-cursor.
    pub image_rect: Option<Rect>,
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
            went_deeper: _,
            removable,
            pointer,
            analysis: saved_analysis,
            names,
        } = opened;
        let mut cull = Cull::new(pointer, cull.0, cull.1);
        cull.on_card = removable;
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
        let repaint_ctx = ctx.clone();
        let on_ready: Arc<dyn Fn() + Send + Sync> = Arc::new(move || repaint_ctx.request_repaint());
        let part_makers = |workers: usize| {
            let (bytes, ready) = (Arc::clone(&card_bytes), Arc::clone(&on_ready));
            crate::closeup::CloseUp::start(bytes, mode, ready, workers)
        };
        let closeup = part_makers(crate::closeup::WORKERS);
        let face_parts = part_makers(faces::WORKERS);
        let keep_part = part_makers(1);
        let decoder: Arc<dyn Decode> = Arc::new(
            RawDecoder::new(
                Arc::clone(&paths),
                lib.root.clone(),
                mode,
                Arc::clone(&card_bytes),
            )
            .sharing(closeup.held()),
        );
        let threads = std::thread::available_parallelism()
            .map_or(2, std::num::NonZero::get)
            .saturating_sub(1)
            .clamp(2, 6);
        let pipeline = Pipeline::new(&decoder, threads, cache_bytes, &on_ready);

        // Metadata for every photo, shown and hidden, on a few workers.
        let pace = Arc::new(Pace::default());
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
            let (work, next, tx, left, ctx, bytes, pace) = (
                Arc::clone(&work),
                Arc::clone(&next),
                tx.clone(),
                Arc::clone(&left),
                ctx.clone(),
                Arc::clone(&card_bytes),
                Arc::clone(&pace),
            );
            std::thread::Builder::new()
                .name(format!("imai-meta-{n}"))
                .spawn(move || {
                    loop {
                        let i = next.fetch_add(1, Ordering::Relaxed);
                        let Some((id, path)) = work.get(i) else { break };
                        // The photo to look at first, on a card: it can do little at once.
                        if removable {
                            pace.wait(META_WAITS);
                        }
                        let meta = crate::logging::unharmed("read_metadata", path, || {
                            library::metadata_of(bytes.open(path, mode).as_deref())
                        })
                        .unwrap_or_else(|| library::PhotoMeta {
                            error: Some("it could not be read".to_owned()),
                            ..library::PhotoMeta::default()
                        });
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

        let watch_rx = removable.then(|| {
            // Some from all over the card: one or the other may be deleted.
            let all: Vec<_> = lib.photos.iter().chain(&lib.hidden).collect();
            let some = all.iter().step_by((all.len() / 8).max(1));
            let some = some.map(|p| session::photo_id(p)).collect();
            watch(lib.root.clone(), some, ctx.clone())
        });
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
            from_card: false,
            mode,
            cull,
            filter: Filter::All,
            order: Vec::new(),
            order_key: None,
            counts: (None, session::Counts::default()),
            decided: std::cell::Cell::new(None),
            autopicked: std::cell::Cell::new(None),
            loupe_area: None,
            mouse_culls: false,
            clicked: None,
            painted: Vec::new(),
            by_mouse: false,
            trail: HashMap::new(),
            undone: 0,
            frames: (0, 0, Duration::ZERO),
            is_hovered: false,
            zoom: Zoom::default(),
            peeking: false,
            show_focus: true,
            ready: meta_total == 0,
            meta_done: 0,
            card_gone: false,
            read_again: false,
            came_back: false,
            read_ahead,
            card_bytes,
            pace,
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
            keeper: None,
            usual: None,
            can_be_shown: false,
            view_tiles: Vec::new(),
            faces: faces::Faces::default(),
            face_parts,
            burst_view: crate::settings::BurstView::default(),
            burst_shown: bursts::Shown::default(),
            order_times: 0,
            ribbon_at: 0.0,
            suggests: false,
            keep: keep::Keep::default(),
            keep_part,
            winner: winner::Winner::default(),
            face_zoom: false,
            face_zoomed: None,
            flash: None,
            tempo: tempo::Tempo::default(),
            analysis: crate::analysis::Analysis::new(scorer, saved_analysis.as_deref()),
            names,
            rows: None,
            kinds: None,
            reviewing: false,
            in_view: Vec::new(),
            notes: crate::notes::Notes::default(),
            notes_report: None,
            notes_todo: None,
            focus_from: None,
            weights: imai_vision::quality::WEIGHTS,
            closeup_actual: false,
            closeup_zoom: 1.0,
            carried: None,
            parts_ahead: Vec::new(),
            closeup,
            parts: Vec::new(),
            part_asked: None,
            burst_gap: imai_vision::BURST_GAP_DEFAULT,
            by_group: false,
            group_place: None,
            way: way::Way::default(),
            hands: HashMap::new(),
            circles: true,
            analysis_saved: Instant::now(),
            paths,
            pipeline,
            textures: Textures::default(),
            meta_rx,
            meta_total,
            raw_hist: HashMap::new(),
            raw_rx: None,
            cur_since: Instant::now(),
            waits: cull_log::Waits::default(),
            watch_rx,
            strip_offset: 0.0,
            strip_area: None,
            visible: Vec::new(),
            image_rect: None,
            standalone,
        }
    }

    /// The current photo.
    pub fn current(&self) -> Option<&library::Photo> {
        self.lib.photos.get(self.cur)
    }

    /// Whether the photo on screen or the next ones are being decoded.
    pub fn is_decoding(&self) -> bool {
        self.pipeline.is_busy_with(Level::Screen)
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
            self.waits.taken = false;
            self.note = None;
            self.moved = true;
            self.face_zoomed = None;
            if self.zoom.scale.is_some() && !self.zoom_lock {
                self.zoom.scale = None;
            } else if self.zoom.scale.is_some() {
                // Keep the zoom level, re-centred on the new photo's focus point.
                self.zoom.center = self.focus_center().unwrap_or(Vec2::ZERO);
            }
            self.arrived();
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
            // Group by group, a burst's frames stay together.
            self.soft_last && !self.by_group,
            self.flagged_last.len(),
            if self.facets.by_notes() {
                self.notes.generation
            } else {
                0
            },
        );
        if self.order_key != Some(k) || !self.ready_order() {
            let f = self.filter;
            let facets = self.facets.clone();
            let scores: Vec<Option<u8>> = if facets.by_notes() {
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
                        && facets.doing.is_none_or(|d| self.doing(i) & d.bit() != 0)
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
            let soft_ready = self.soft_last && !self.by_group && self.analysis.complete();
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
            self.order_times += 1;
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
        let next = if self.by_group && advance {
            self.after_in_groups(&[cur])
        } else {
            next
        };
        let next = if advance {
            self.onwards(next, &[cur])
        } else {
            next
        };
        if matches!(edit, Edit::Decide(Some(_))) {
            let how = if self.by_mouse { "mouse" } else { "key" };
            self.remember(cur, how);
            let first = self
                .current()
                .is_some_and(|p| self.cull.decision(p).is_none());
            self.note_decision(first);
        }
        let name = self.name_of(cur);
        // This one is all the writer has to hear of: a list of ten thousand for each decision
        // would be felt.
        let one: Vec<_> = self.current().cloned().into_iter().collect();
        self.apply_edits(vec![(k, edit)], &one);
        if let Edit::Decide(Some(d)) = edit {
            self.flash_decision(d, &name);
        }
        if advance && let Some(i) = next {
            self.go(i);
        }
    }

    fn name_of(&self, i: usize) -> String {
        let photo = self.lib.photos.get(i);
        photo.map(|p| p.name.clone()).unwrap_or_default()
    }

    fn flash_decision(&mut self, d: Decision, name: &str) {
        let what = match d {
            Decision::Pick => "Kept",
            Decision::Reject => "Rejected",
        };
        self.flash(d == Decision::Pick, format!("{what} {name}"));
    }

    /// Photos without a decision, and about how long they take at the user's pace.
    pub fn left(&mut self) -> (usize, Option<String>) {
        let left = self.counts().unmarked;
        (left, self.tempo.time_for(left).map(tempo::about))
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

    /// Whether the current photo's full preview is on the graphics card (tests).
    pub fn shows_full(&self) -> bool {
        self.current()
            .is_some_and(|p| self.textures.map.contains_key(&(p.id, Level::Full)))
    }

    /// Whether the photo itself was on screen in the last frame (tests).
    pub fn shows_the_photo(&self) -> bool {
        self.current().is_some_and(|p| self.painted.contains(&p.id))
    }

    /// Undoes the last action and shows that photo.
    pub fn undo(&mut self) {
        let all = self.all_photos();
        if let Some(rel) = self.cull.undo(&all) {
            self.undone += 1;
            self.skip_tempo();
            self.show_rel(&rel);
        }
    }

    /// Redoes the last undone action and shows that photo.
    pub fn redo(&mut self) {
        let all = self.all_photos();
        if let Some(rel) = self.cull.redo(&all) {
            self.skip_tempo();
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
        let (mut forget, mut back) = (false, false);
        if let Some(rx) = &self.watch_rx {
            while let Ok(present) = rx.try_recv() {
                if !present {
                    // A card put back may hold other files under the same names.
                    self.card_bytes.clear();
                }
                // Only when it changes: the watcher says every second how things are.
                forget |= present == self.card_gone;
                // Out and in again between two looks: only the photos missed tell.
                let missed = || self.pipeline.failed_for(crate::decoder::CARD_REMOVED);
                if present && (self.card_gone || missed()) {
                    tracing::info!("card is back");
                    self.pipeline.retry_failed();
                    self.notes.retry();
                    self.analysis.retry();
                    self.raw_hist.retain(|_, r| r.is_ok());
                    self.rendered.retain(|_, r| r.is_ok());
                    self.keep_part.forget();
                    self.keep.look_again();
                    back = true;
                    self.read_again |= self
                        .lib
                        .skipped
                        .iter()
                        .any(library::Skipped::may_be_read_later);
                }
                if !present && !self.card_gone {
                    tracing::warn!(op = "watch_card", "card removed during culling");
                }
                self.card_gone = !present;
            }
        }
        if back {
            self.came_back = true;
            self.forget_faces();
        }
        if back && !self.read_again {
            let all = self.all_photos();
            self.cull.copy_again(&all);
        }
        // A closed panel does not keep a whole preview in memory.
        if forget || (!closeup_open && self.part_asked.is_some()) {
            self.forget_parts();
        }

        // RAW histogram for the current photo, once it has been shown for a moment. It takes the
        // whole file: from a card only for a photo stayed with, and after the next ones are here.
        let histogram_after = Duration::from_millis(if self.removable { 900 } else { 300 });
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
            && self.cur_since.elapsed() > histogram_after
            && !(self.removable && self.is_decoding())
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
        } else if histogram_open && self.cur_since.elapsed() <= histogram_after {
            ctx.request_repaint_after(histogram_after + Duration::from_millis(20));
        }

        self.render_tick(ctx);
        self.analysis_tick(ctx);
        self.burst_tick();
        if !self.shows_faces() && !self.reviewing && !self.wants_faces() {
            self.forget_faces();
        }
        // What to decode, most urgent first (pipeline keys are photo ids).
        let order = self.order().to_vec();
        let full = self.zoom.scale.is_some() || self.peeking;
        let mut first =
            pipeline::wanted_for(self.cur, &order, self.read_ahead, full, &self.visible);
        self.group_place = None;
        if self.by_group {
            self.group_place = self.find_group_place();
            // The next group opens at its best frame, which may be far from here.
            let soon = self.next_group_opens_at().map(|i| (i, Level::Screen));
            if let Some(s) = soon.filter(|s| !first.contains(s)) {
                first.insert(first.len().min(3), s);
            }
        }
        // Looked at for a while: the full preview is made ready, after everything more urgent,
        // in case the user zooms in. Moving through photos never makes every one of them.
        let mut spare = None;
        if closeup_open && !full {
            let shown = self.cur_since.elapsed();
            if shown >= SETTLED {
                let after = first
                    .iter()
                    .take_while(|k| k.1 == Level::Screen || k.0 == self.cur);
                first.insert(after.count(), (self.cur, Level::Full));
                spare = self.current().map(|p| (p.id, Level::Full));
            } else {
                ctx.request_repaint_after(SETTLED.saturating_sub(shown));
            }
        }
        let wanted: Vec<Key> = first
            .into_iter()
            .filter_map(|(i, l)| self.lib.photos.get(i).map(|p| (p.id, l)))
            .collect();
        let mut wanted = self.view_wants(wanted);
        for &i in &self.in_view {
            if let Some(p) = self.lib.photos.get(i) {
                wanted.push((p.id, Level::Thumb));
            }
        }
        self.pipeline.want(&wanted);
        // The photo on screen and the next ones come before any measuring.
        let busy = self.is_decoding();
        self.analysis.hold(busy);
        self.pace.set(busy);

        // Upload what is ready, current photo first; a few others per frame so a frame never
        // stalls on uploads.
        let mut budget_screen = 2;
        let mut budget_thumb = 48;
        let mut pending = false;
        for (k, key) in wanted.iter().enumerate() {
            if self.textures.map.contains_key(key) || Some(*key) == spare {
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
        if !self.waits.taken && self.current_screen_ready() {
            self.waits.add(self.cur_since.elapsed());
        }
    }

    /// Forgets decoded images (cache size changed a lot, or the theme).
    pub fn drop_textures(&mut self) {
        self.textures.clear();
        self.pipeline.reset();
        self.forget_parts();
        *self
            .paths
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = self.lib.paths_by_id();
    }
}

/// True if `path` looks like a folder Imai can open (exists and is a folder). Called on a
/// worker by the picker, never on the UI thread.
pub fn is_folder(path: &Path) -> bool {
    path.is_dir()
}
