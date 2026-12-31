// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! Measuring photos for Field Notes, on a worker thread. Photos are only read.

use std::path::PathBuf;
use std::sync::Arc;

use imai_id::detector::{Finder, Found};
use imai_id::head::{EYE_ROOM, Head, Pair, Told};
use imai_id::image::{Box4, Filter, Rgb, crop, resize, square_around};
use imai_id::search::SearchModel;
use imai_raw::{Histogram, RawFile, ReadMode, RgbImage};
use imai_vision::clarity::{self, FACE_PX, HEAD_ROOM, HEAD_SHARP, HEAD_SOFT, Verdict, WORK_PX};
use imai_vision::quality::Light;
use imai_vision::sharpness::Region;

use super::report::{Assessed, Eye};
use crate::decoder::CardBytes;

/// One photo to measure.
#[derive(Debug, Clone)]
pub struct Job {
    /// Its id ([`crate::session::photo_id`]).
    pub id: String,
    /// Its file.
    pub path: PathBuf,
    /// Its moment: within one, the animal is followed from frame to frame.
    pub moment: usize,
    /// The camera's focus point, as fractions of the frame.
    pub focus: Option<(f64, f64)>,
    /// Read the RAW data too, for the highlights: slower, so only for some.
    pub raw: bool,
    /// Where the user says the face is.
    pub told: Option<ToldFace>,
    /// Only where the animal and its face are: what it does is looked for with its focus at full
    /// size, so the next photo's face is found sooner.
    pub quick: bool,
    /// What was measured before, and the one thing to add to it.
    pub more: Option<(Assessed, More)>,
}

/// Where the user says a face is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ToldFace {
    /// As fractions of the frame.
    pub at: [f32; 2],
    /// Shown in this photo; else in another frame of its burst, so it is near there.
    pub exact: bool,
}

/// Something to add to a photo measured before.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum More {
    /// Its focus at full size.
    Closer,
    /// The room its highlights have, from the RAW data.
    Room,
}

/// Finds animals and their heads, following them through a moment.
pub struct Seer {
    finder: Finder,
    /// The moment last looked at, what was found in it, and how often it was followed since the
    /// animal was last looked for anew.
    last: Option<(usize, Found, u8)>,
    /// What can be learned from the photo just looked at, and whether the user showed it.
    lesson: Option<(bool, Pair)>,
    /// Photos looked at.
    looked: usize,
}

/// Of faces surely found, one in this many is noted, to compare with.
const NOTED: usize = 8;

/// Frames an animal is followed before it is looked for anew.
const FOLLOW: u8 = 7;

impl Seer {
    /// With a finder.
    pub fn new(finder: Finder) -> Self {
        Self {
            finder,
            last: None,
            lesson: None,
            looked: 0,
        }
    }

    /// What can be learned from the photo last looked at, and whether the user showed it.
    pub fn take_lesson(&mut self) -> Option<(bool, Pair)> {
        self.lesson.take()
    }

    fn look(&mut self, img: &Rgb, job: &Job) -> Found {
        let found = self.found(img, job);
        self.looked += 1;
        let shown = job.told.is_some_and(|t| t.exact);
        let pair = self.finder.take_pair();
        self.lesson = pair
            .filter(|_| shown || (job.told.is_none() && self.looked.is_multiple_of(NOTED)))
            .map(|p| (shown, p));
        found
    }

    fn found(&mut self, img: &Rgb, job: &Job) -> Found {
        if let Some(t) = job.told {
            #[allow(clippy::cast_precision_loss)] // image sizes
            let told = Told {
                x: f64::from(t.at[0]) * img.width as f64,
                y: f64::from(t.at[1]) * img.height as f64,
                exact: t.exact,
            };
            match self.finder.look_told(img, job.focus, told) {
                Ok(f) if f.head.is_some() => {
                    // The frames after it are followed from there.
                    self.last = Some((job.moment, f, 0));
                    return f;
                }
                Ok(_) => {}
                Err(e) => tracing::warn!(op = "notes", error = %e, "face not taken over"),
            }
        }
        let before = self
            .last
            .filter(|(m, _, n)| *m == job.moment && *n < FOLLOW);
        let found = self.finder.look(img, job.focus, before.map(|b| b.1));
        let found = found.unwrap_or_else(|e| {
            tracing::warn!(op = "notes", error = %e, "animal not looked for");
            Found::default()
        });
        self.last = Some((job.moment, found, before.map_or(0, |b| b.2 + 1)));
        found
    }

    /// The eye of `head` in the photo at full size.
    fn eye(&mut self, img: &Rgb, head: Head) -> Eye {
        if !self.finder.sees_heads() {
            return Eye::Unknown;
        }
        let eye = match self.finder.eye(img, head) {
            Ok(Some(e)) => e,
            Ok(None) => return Eye::NotSeen,
            Err(e) => {
                tracing::warn!(op = "notes", error = %e, "eye not looked for");
                return Eye::Unknown;
            }
        };
        measure_eye(img, head, eye)
    }
}

/// A head's square, with a little around it, as times its size.
const HEAD: f64 = 1.25;
/// A head smaller than this many pixels of [`WORK_PX`] says too little about focus.
const HEAD_PX: f64 = 56.0;

/// Around the focus point when no animal was found, as a fraction of the short side.
const WITHOUT_ANIMAL: f64 = 0.25;

fn rgb(img: RgbImage) -> Rgb {
    Rgb {
        width: img.width as usize,
        height: img.height as usize,
        pixels: img.pixels,
    }
}

fn open(bytes: &CardBytes, mode: ReadMode, job: &Job) -> Option<Arc<RawFile>> {
    bytes.open(&job.path, mode).ok()
}

/// The width a photo is judged at for its eyes, in pixels: sharper than that cannot be seen on a
/// large screen or a print.
const EYE_PX: f64 = 4096.0;

#[allow(clippy::cast_possible_truncation, clippy::many_single_char_names)] // places in the photo
fn measure_eye(img: &Rgb, head: Head, eye: Head) -> Eye {
    #[allow(clippy::cast_precision_loss)] // image sizes
    let (w, h) = (img.width as f64, img.height as f64);
    let at = [(eye.x / w) as f32, (eye.y / h) as f32, (eye.r / w) as f32];
    let side = head.r * 2.0 * EYE_ROOM;
    let half = side / 2.0;
    // Within the photo, moved inwards rather than cut, so it stays a square.
    let side = side.min(w).min(h);
    let x = (head.x - half).clamp(0.0, w - side);
    let y = (head.y - half).clamp(0.0, h - side);
    let face = crop(img, (x, y, x + side, y + side));
    #[allow(clippy::cast_precision_loss)] // image sizes
    let (have, most) = (face.width.min(face.height) as f64, FACE_PX as f64);
    let scale = (most / have).min(EYE_PX / w.max(h)).min(1.0);
    #[allow(clippy::cast_sign_loss)] // positive
    let n = (have * scale).round() as usize;
    let small = if n == face.width && n == face.height {
        face
    } else if n > 0 {
        resize(&face, n, n, Filter::Bilinear)
    } else {
        return Eye::Small(at);
    };
    let grey = imai_vision::grey_from_rgb(&small.pixels);
    let to = |v: f64, from: f64| ((v - from) * scale) as f32;
    let place = (to(eye.x, x), to(eye.y, y));
    match clarity::eye(&grey, n, place, (eye.r * scale) as f32) {
        Some(l) => Eye::Seen(at, l.eye, l.face),
        None => Eye::Small(at),
    }
}

/// The most pixels half a head is measured at: a larger one is made smaller, as it is on any
/// screen.
const HEAD_MOST: f64 = 300.0;

/// How clear the head is at full size, measured on it alone ([`clarity::head`]).
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss
)] // places in the photo
fn clear_head(img: &Rgb, head: Head) -> Option<f32> {
    let half = head.r * f64::from(HEAD_ROOM);
    let at = region(
        (head.x - half, head.y - half, head.x + half, head.y + half),
        img.width,
        img.height,
    );
    if at.x1 <= at.x0 || at.y1 <= at.y0 {
        return None;
    }
    let area = |v: usize| v as f64;
    let face = crop(img, (area(at.x0), area(at.y0), area(at.x1), area(at.y1)));
    let scale = (HEAD_MOST / head.r).min(1.0);
    let face = if scale < 1.0 {
        let to = |n: usize| ((n as f64 * scale).round() as usize).max(1);
        let (w, h) = (to(face.width), to(face.height));
        resize(&face, w, h, Filter::Bilinear)
    } else {
        face
    };
    let place = |v: f64, from: usize| ((v - from as f64) * scale) as f32;
    clarity::head(
        &face.pixels,
        face.width,
        face.height,
        (place(head.x, at.x0), place(head.y, at.y0)),
        (head.r * scale) as f32,
    )
}

/// What the face says, seen at full size. The first look took in what is behind the animal, so
/// its "sharp" may have been the ground.
fn judged(first: Verdict, clear: f32) -> Verdict {
    match first {
        _ if clear >= HEAD_SHARP => Verdict::Sharp,
        _ if clear >= HEAD_SOFT => Verdict::Unknown,
        // Something in the frame was sharp, and it was not the face.
        Verdict::Sharp => Verdict::FocusMiss,
        Verdict::Unknown => Verdict::Soft,
        fault => fault,
    }
}

/// What can be said without a face: a fault, but not that the animal is sharp.
fn without_face(first: Verdict) -> Verdict {
    if first == Verdict::Sharp {
        Verdict::Unknown
    } else {
        first
    }
}

/// Compares the focus at full size: on the head; if that was not found, on the focus point if it
/// is on the animal (with eye detection, that is the eye), else in the middle of the animal. The
/// best frames of a burst differ by less than the smaller picture shows. `None` if the photo
/// cannot be read.
#[allow(clippy::many_single_char_names)] // places in the image
fn closer(
    bytes: &CardBytes,
    mode: ReadMode,
    job: &Job,
    before: Assessed,
    seer: Option<&mut Seer>,
    search: Option<&mut SearchModel>,
) -> Option<Assessed> {
    let mut out = Assessed {
        closer_tried: true,
        ..before
    };
    if before.animal.is_some() {
        out.verdict = without_face(before.verdict);
    }
    let Some([x, y, r]) = before.animal.and(before.head) else {
        // No face to look at, as on a bird far off in flight: what it does still shows, and the
        // smaller picture is enough for that.
        if let Some(m) = search.filter(|_| before.doing.is_none()) {
            let small = open(bytes, mode, job)?.decode_preview(Some((WORK_PX, WORK_PX)));
            out.doing = small.ok().and_then(|p| what_it_does(m, &rgb(p)));
        }
        return Some(out);
    };
    let img = rgb(open(bytes, mode, job)?.decode_preview(None).ok()?);
    if before.doing.is_none() {
        out.doing = search.and_then(|m| what_it_does(m, &img));
    }
    #[allow(clippy::cast_precision_loss)] // image sizes
    let (w, h) = (img.width as f64, img.height as f64);
    let head = Head {
        x: f64::from(x) * w,
        y: f64::from(y) * h,
        r: f64::from(r) * w,
        score: 0.0,
    };
    out.closer = clear_head(&img, head);
    if let Some(c) = out.closer {
        out.verdict = judged(before.verdict, c);
    }
    // In a blurred face there is no eye to be found, only guessed at.
    if let Some(seer) = seer
        && out.closer.is_none_or(|c| c >= HEAD_SOFT)
    {
        out.eye = seer.eye(&img, head);
    }
    if out.face().is_none() {
        // Perhaps the back of it: how clear that is says nothing about the face.
        out.closer = None;
        out.verdict = without_face(out.verdict);
    }
    Some(out)
}

fn room(file: &RawFile) -> Option<(f32, bool)> {
    file.histogram().ok().map(|h| (headroom(&h), h.is_raw()))
}

/// What the animal does ([`imai_id::search::Doing::bit`]s).
fn what_it_does(m: &mut SearchModel, img: &Rgb) -> Option<u8> {
    let numbers = m.photo(img).map_err(|e| {
        tracing::warn!(op = "notes", error = %e, "behaviour not looked for");
    });
    Some(m.doing(&numbers.ok()?))
}

/// Measures one photo. `None` if it cannot be read.
pub fn assess(
    bytes: &CardBytes,
    mode: ReadMode,
    job: &Job,
    seer: Option<&mut Seer>,
    search: Option<&mut SearchModel>,
) -> Option<Assessed> {
    match job.more {
        Some((before, More::Closer)) => return closer(bytes, mode, job, before, seer, search),
        Some((before, More::Room)) => {
            return Some(Assessed {
                room: room(open(bytes, mode, job)?.as_ref()),
                room_tried: true,
                ..before
            });
        }
        None => {}
    }
    let file = open(bytes, mode, job)?;
    let img = rgb(file.decode_preview(Some((WORK_PX, WORK_PX))).ok()?);
    let (w, h) = (img.width, img.height);
    if w == 0 || h == 0 {
        return None;
    }
    let Found { animal, head } = seer.map_or_else(Found::default, |s| s.look(&img, job));
    #[allow(clippy::cast_precision_loss)] // image sizes
    let (fw, fh) = (w as f64, h as f64);
    let around_focus = || {
        let half = fw.min(fh) * WITHOUT_ANIMAL / 2.0;
        let (x, y) = job.focus?;
        Some((x * fw - half, y * fh - half, x * fw + half, y * fh + half))
    };
    let grey = imai_vision::grey_from_rgb(&img.pixels);
    let head_at = |half: f64| {
        let h = head?;
        Some((h.x - half, h.y - half, h.x + half, h.y + half))
    };
    let half = head.map_or(0.0, |h| h.r * HEAD);
    // Without the detector's word for it, about the size of an insect around its head.
    let place = animal
        .or_else(|| head_at(half * 2.0))
        .or_else(around_focus)
        .map(|b| region(b, w, h));
    let see = |r: Region| clarity::look(&grey, w, h, r);
    // A sharp wing does not make up for a soft face.
    let face = head_at(half)
        .filter(|_| half * 2.0 >= HEAD_PX)
        .map(|b| see(region(b, w, h)))
        .filter(|l| l.verdict() != Verdict::Unknown);
    let on_head = face.is_some();
    let look = face.or_else(|| place.map(see));
    #[allow(clippy::cast_possible_truncation)] // fractions
    let share = |v: f64, of: f64| (v / of).clamp(0.0, 1.0) as f32;
    let room = if job.raw { room(&file) } else { None };
    Some(Assessed {
        verdict: look.map_or(Verdict::Unknown, |l| l.verdict()),
        clear: look.and_then(|l| l.least()),
        focus: look.and_then(|l| Some(l.subject?.mean())),
        closer: None,
        closer_tried: false,
        eye: Eye::Unknown,
        doing: search
            .filter(|_| !job.quick)
            .and_then(|m| what_it_does(m, &img)),
        light: place.map_or_else(Light::default, |r| Light::of(&img.pixels, w, r)),
        animal: animal.map(|b| {
            [
                share(b.0, fw),
                share(b.1, fh),
                share(b.2, fw),
                share(b.3, fh),
            ]
        }),
        head: head.map(|h| [share(h.x, fw), share(h.y, fh), share(h.r, fw)]),
        head_sure: head.map_or(0.0, |h| h.score),
        on_head,
        grain: clarity::grain(&grey, w, h),
        room,
        room_tried: job.raw,
    })
}

#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // clamped to the image
fn region(b: Box4, w: usize, h: usize) -> Region {
    let at = |v: f64, most: usize| (v.max(0.0) as usize).min(most);
    Region {
        x0: at(b.0, w),
        y0: at(b.1, h),
        x1: at(b.2, w),
        y1: at(b.3, h),
    }
}

/// Stops between the brightest thousandth of the photo and white, in the channel nearest to it.
pub fn headroom(h: &Histogram) -> f32 {
    let top = [&h.red, &h.green, &h.blue]
        .into_iter()
        .filter_map(|c| {
            let total: u64 = c.iter().sum();
            let mut above = 0;
            c.iter().rposition(|n| {
                above += n;
                above * 1000 >= total && total > 0
            })
        })
        .max()
        .unwrap_or(255);
    if top >= 254 {
        return 0.0;
    }
    #[allow(clippy::cast_precision_loss)] // up to 255
    let level = (top as f32 + 0.5) / 255.0;
    // RAW values are linear; a JPEG's are bent by its tone curve, roughly this much.
    let linear = if h.is_raw() { level } else { level.powf(2.2) };
    -linear.log2()
}

/// The animal (or what is around the focus point) with a little room, to show in a lesson.
pub fn example(
    bytes: &CardBytes,
    mode: ReadMode,
    job: &Job,
    animal: Option<[f32; 4]>,
    px: usize,
) -> Option<Rgb> {
    let img = rgb(open(bytes, mode, job)?
        .decode_preview(Some((WORK_PX, WORK_PX)))
        .ok()?);
    #[allow(clippy::cast_precision_loss)] // image sizes
    let (w, h) = (img.width as f64, img.height as f64);
    let b = match (animal, job.focus) {
        (Some([x0, y0, x1, y1]), _) => (
            f64::from(x0) * w,
            f64::from(y0) * h,
            f64::from(x1) * w,
            f64::from(y1) * h,
        ),
        (None, Some((x, y))) => {
            let half = w.min(h) * WITHOUT_ANIMAL / 2.0;
            (x * w - half, y * h - half, x * w + half, y * h + half)
        }
        (None, None) => (0.0, 0.0, w, h),
    };
    // Never enlarged: enlarging would make a sharp photo look soft.
    let cut = crop(
        &img,
        square_around(b, img.width, img.height, 0.15, px_side(px)),
    );
    Some(if cut.width > px {
        resize(&cut, px, px * cut.height / cut.width, Filter::Bilinear)
    } else {
        cut
    })
}

#[allow(clippy::cast_precision_loss)] // a few hundred
fn px_side(px: usize) -> f64 {
    px as f64
}

#[cfg(test)]
mod tests {
    use super::*;
    use imai_raw::HistogramSource;

    #[test]
    fn room_is_counted_in_stops_from_the_channel_nearest_to_white() {
        let one = |bin: usize| {
            let mut v = vec![0u64; 256];
            v[10] = 100_000;
            v[bin] = 1_000;
            // A few hot pixels do not count.
            v[255] += 5;
            v
        };
        let of = |r: usize, source: HistogramSource| Histogram {
            source,
            red: one(r),
            green: one(20),
            blue: one(30),
            clipped: [0.0; 3],
        };
        let raw = headroom(&of(63, HistogramSource::Raw));
        assert!((raw - 2.0).abs() < 0.02, "{raw}");
        let jpeg = headroom(&of(
            186,
            HistogramSource::EmbeddedJpeg {
                reason: String::new(),
            },
        ));
        assert!((jpeg - 1.0).abs() < 0.02, "{jpeg}");
        assert!(headroom(&of(255, HistogramSource::Raw)).abs() < f32::EPSILON);
    }
}
