// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! Bursts, moments and ranking. A burst is a run of frames from one camera, each close in time
//! to the one before. A moment is a part of a burst where the action held together: Imai splits
//! a burst where the photographer paused (a gap much longer than the frames around it) or
//! where the focus point jumped across the frame (a new subject, or the same one somewhere
//! else). Every split carries its reason, so the interface can say why. No learning, no
//! guessing: the rule is the rule.

/// What is known about one frame for grouping.
#[derive(Debug, Clone, PartialEq)]
pub struct Frame {
    /// The camera: model and serial, so two bodies are kept apart.
    pub camera: String,
    /// Capture time in seconds (any epoch, with sub-seconds).
    pub t: f64,
    /// A pre-capture (pre-release) frame.
    pub pre_capture: bool,
    /// The focus point's centre as fractions of the upright frame, when recorded.
    pub focus_at: Option<(f64, f64)>,
}

/// The default longest gap between two frames of a burst, in seconds (a setting).
pub const BURST_GAP_DEFAULT: f64 = 0.7;
/// The setting's range, in seconds.
pub const BURST_GAP_RANGE: std::ops::RangeInclusive<f64> = 0.2..=3.0;
/// The longest gap allowed between the last pre-capture frame and the first frame after it:
/// the camera writes its buffer before the frames that follow the full press, so that gap is
/// longer than the others, yet it is one burst.
pub const PRE_CAPTURE_JOIN_SECONDS: f64 = 2.0;

/// Groups frames (in capture order) into bursts: frames from the same camera, each taken within
/// `gap` seconds of that camera's frame before (or within [`PRE_CAPTURE_JOIN_SECONDS`] where
/// pre-capture frames give way to the frames after the full press). Two bodies shooting at once
/// are kept apart even when their frames interleave. `frames[i]` is `None` when its time or
/// camera is unknown. Returns each frame's burst number, or `None` for a single shot; bursts
/// are numbered from 0 in the order they start and have at least two frames.
pub fn group_bursts(frames: &[Option<Frame>], gap: f64) -> Vec<Option<usize>> {
    // Each camera's frames, in order; a run within the gap is one burst.
    let mut last: std::collections::HashMap<&str, (usize, usize)> =
        std::collections::HashMap::new(); // camera -> (last frame, its run id)
    let mut run = vec![usize::MAX; frames.len()];
    let mut runs = 0usize;
    for (i, fr) in frames.iter().enumerate() {
        let Some(b) = fr else { continue };
        let joins = last.get(b.camera.as_str()).and_then(|&(j, id)| {
            let a = frames[j].as_ref()?;
            let allowed = if a.pre_capture && !b.pre_capture {
                gap.max(PRE_CAPTURE_JOIN_SECONDS)
            } else {
                gap
            };
            (0.0..=allowed).contains(&(b.t - a.t)).then_some(id)
        });
        let id = joins.unwrap_or_else(|| {
            runs += 1;
            runs - 1
        });
        run[i] = id;
        last.insert(b.camera.as_str(), (i, id));
    }
    let mut size = vec![0usize; runs];
    for &r in &run {
        if r != usize::MAX {
            size[r] += 1;
        }
    }
    // Number the runs of two or more in the order they start.
    let mut number = vec![None; runs];
    let mut next = 0usize;
    run.iter()
        .map(|&r| {
            if r == usize::MAX || size[r] < 2 {
                return None;
            }
            Some(*number[r].get_or_insert_with(|| {
                next += 1;
                next - 1
            }))
        })
        .collect()
}

/// A pause must be at least this long to start a new moment, in seconds.
pub const MOMENT_PAUSE_MIN: f64 = 0.25;
/// …and at least this many times the frames' usual spacing around it.
pub const MOMENT_PAUSE_FACTOR: f64 = 3.0;
/// The frames on each side whose spacing is "usual".
pub const MOMENT_NEIGHBOURS: usize = 4;
/// A focus point moving further than this (a fraction of the frame's width and height, as a
/// straight-line distance) between frames starts a new moment.
pub const FOCUS_JUMP: f64 = 0.25;

/// Why a new moment starts at a frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Split {
    /// A pause: `gap` seconds, against a usual spacing of `usual` seconds.
    Pause {
        /// The pause, in seconds.
        gap: f64,
        /// The usual spacing of the frames around it, in seconds.
        usual: f64,
    },
    /// The focus point jumped `distance` (fraction of the frame) since the frame before.
    FocusJump {
        /// How far, as a fraction of the frame.
        distance: f64,
    },
}

impl Split {
    /// The reason in words: "a 0.4 s pause (frames 0.05 s apart)", "the focus point moved
    /// across the frame".
    pub fn describe(&self) -> String {
        match self {
            Self::Pause { gap, usual } => {
                format!("a {gap:.2} s pause (frames {usual:.2} s apart)")
            }
            Self::FocusJump { distance } => format!(
                "the focus point moved {:.0} % across the frame",
                distance * 100.0
            ),
        }
    }
}

/// Splits one burst (its frames in order) into moments. Returns, for each frame, `None` if it
/// continues the moment before, or the reason it starts a new one; the first frame starts the
/// first moment and gets `None`.
pub fn split_moments(burst: &[&Frame]) -> Vec<Option<Split>> {
    let gaps: Vec<f64> = burst
        .windows(2)
        .map(|w| (w[1].t - w[0].t).max(0.0))
        .collect();
    let mut out = vec![None; burst.len()];
    for k in 1..burst.len() {
        let g = gaps[k - 1];
        // The usual spacing: the median of up to four gaps on each side, this one left out.
        let lo = (k - 1).saturating_sub(MOMENT_NEIGHBOURS);
        let hi = (k - 1 + MOMENT_NEIGHBOURS + 1).min(gaps.len());
        let mut around: Vec<f64> = (lo..hi).filter(|&i| i != k - 1).map(|i| gaps[i]).collect();
        around.sort_by(f64::total_cmp);
        let usual = median(&around);
        // The camera writing its pre-capture buffer after the full press is not the
        // photographer pausing: the frames before and after the press are one moment.
        let press = burst[k - 1].pre_capture && !burst[k].pre_capture;
        let paused = !press
            && g >= MOMENT_PAUSE_MIN
            && usual.is_none_or(|u| g >= MOMENT_PAUSE_FACTOR * u);
        if paused {
            out[k] = Some(Split::Pause {
                gap: g,
                usual: usual.unwrap_or(0.0),
            });
            continue;
        }
        if let (Some(a), Some(b)) = (burst[k - 1].focus_at, burst[k].focus_at) {
            let d = (a.0 - b.0).hypot(a.1 - b.1);
            if d > FOCUS_JUMP {
                out[k] = Some(Split::FocusJump { distance: d });
            }
        }
    }
    out
}

fn median(sorted: &[f64]) -> Option<f64> {
    match sorted.len() {
        0 => None,
        n if n % 2 == 1 => Some(sorted[n / 2]),
        n => Some(f64::midpoint(sorted[n / 2 - 1], sorted[n / 2])),
    }
}

/// Moment numbers for a whole folder: frames in a burst get its moments in order, and a single
/// shot is a moment of its own. Returns (moment number per frame, reason a moment starts at
/// that frame); moments are numbered from 0 in the order they start.
pub fn moments(frames: &[Option<Frame>], gap: f64) -> (Vec<usize>, Vec<Option<Split>>) {
    let bursts = group_bursts(frames, gap);
    let mut members: Vec<Vec<usize>> = Vec::new();
    for (i, b) in bursts.iter().enumerate() {
        if let Some(b) = *b {
            if members.len() <= b {
                members.resize(b + 1, Vec::new());
            }
            members[b].push(i);
        }
    }
    // A key per frame: (burst, moment within it) or the frame itself for a single shot.
    let mut key = vec![(usize::MAX, 0usize, 0usize); frames.len()];
    let mut reasons = vec![None; frames.len()];
    for (b, idx) in members.iter().enumerate() {
        let fr: Vec<&Frame> = idx.iter().filter_map(|&i| frames[i].as_ref()).collect();
        let mut m = 0usize;
        for (k, s) in split_moments(&fr).into_iter().enumerate() {
            if k > 0 && s.is_some() {
                m += 1;
            }
            key[idx[k]] = (b, m, 0);
            reasons[idx[k]] = s;
        }
    }
    let mut number = std::collections::HashMap::new();
    let mut next = 0usize;
    let moment = (0..frames.len())
        .map(|i| {
            let k = if key[i].0 == usize::MAX {
                (usize::MAX, 0, i)
            } else {
                key[i]
            };
            *number.entry(k).or_insert_with(|| {
                next += 1;
                next - 1
            })
        })
        .collect();
    (moment, reasons)
}

/// Frames ranked sharpest to softest: indexes into `keys` (each frame's [`crate::Sharpness::key`],
/// or `None` while unmeasured), measured frames first, ties in capture order.
pub fn rank(keys: &[Option<f64>]) -> Vec<usize> {
    let mut order: Vec<usize> = (0..keys.len()).collect();
    order.sort_by(|&a, &b| match (keys[a], keys[b]) {
        (Some(x), Some(y)) => y.total_cmp(&x).then(a.cmp(&b)),
        (Some(_), None) => std::cmp::Ordering::Less,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (None, None) => a.cmp(&b),
    });
    order
}

/// Seconds since 1970-01-01 for a civil date and time (no time zone applied).
pub fn seconds(year: i64, month: u32, day: u32, hms: (u32, u32, u32), nanos: u32) -> f64 {
    // Howard Hinnant's days-from-civil.
    let (y, m) = if month <= 2 {
        (year - 1, i64::from(month) + 9)
    } else {
        (year, i64::from(month) - 3)
    };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * m + 2) / 5 + i64::from(day) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    let secs = days * 86_400 + i64::from(hms.0) * 3600 + i64::from(hms.1) * 60 + i64::from(hms.2);
    #[allow(clippy::cast_precision_loss)] // seconds since 1970 fit f64 exactly
    let s = secs as f64 + f64::from(nanos) / 1e9;
    s
}
