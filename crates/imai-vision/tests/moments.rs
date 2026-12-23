// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! Golden tests for bursts and moments: hand-written sequences and the split Imai must make,
//! written as one letter per frame (a new letter is a new moment; `.` is a single shot).

#![allow(clippy::unwrap_used, clippy::unnecessary_wraps)] // tests; helpers build the Option the API takes

use imai_vision::assist::{self, Item, Marks, Warning};
use imai_vision::bursts::{BURST_GAP_DEFAULT, Frame, Split, group_bursts, moments};
use imai_vision::overlay::{Clip, Sensitivity, clip, clipped_shares, peaking_mask};

fn f(t: f64) -> Option<Frame> {
    Some(Frame {
        camera: "Z 8 #3001".into(),
        t,
        pre_capture: false,
        focus_at: None,
    })
}

fn at(t: f64, x: f64, y: f64) -> Option<Frame> {
    let mut fr = f(t).unwrap();
    fr.focus_at = Some((x, y));
    Some(fr)
}

fn pre(t: f64) -> Option<Frame> {
    let mut fr = f(t).unwrap();
    fr.pre_capture = true;
    Some(fr)
}

/// Frames at `fps` from `start`.
fn run(start: f64, fps: f64, n: usize) -> Vec<Option<Frame>> {
    #[allow(clippy::cast_precision_loss)]
    (0..n).map(|i| f(start + i as f64 / fps)).collect()
}

/// The split as letters: frames of one moment share a letter; a single shot is `.`.
fn letters(frames: &[Option<Frame>]) -> String {
    let bursts = group_bursts(frames, BURST_GAP_DEFAULT);
    let (m, _) = moments(frames, BURST_GAP_DEFAULT);
    let mut names = std::collections::HashMap::new();
    let mut out = String::new();
    for (i, mi) in m.iter().enumerate() {
        if bursts[i].is_none() {
            out.push('.');
            continue;
        }
        let n = names.len();
        let c = *names
            .entry(*mi)
            .or_insert_with(|| char::from(b'a' + u8::try_from(n).unwrap()));
        out.push(c);
    }
    out
}

#[test]
fn golden_moment_splits() {
    // A steady 20 fps burst: one moment.
    assert_eq!(letters(&run(0.0, 20.0, 8)), "aaaaaaaa");

    // 20 fps, a 0.4 s pause (8 × the spacing), 20 fps again: two moments of one burst.
    let mut s = run(0.0, 20.0, 5);
    s.extend(run(0.2 + 0.4, 20.0, 5));
    assert_eq!(letters(&s), "aaaaabbbbb");

    // A 0.2 s hiccup is below the 0.25 s floor: still one moment.
    let mut s = run(0.0, 20.0, 4);
    s.extend(run(0.15 + 0.2, 20.0, 4));
    assert_eq!(letters(&s), "aaaaaaaa");

    // A gap over 0.7 s ends the burst; a lone frame later is a single shot.
    let mut s = run(0.0, 10.0, 3);
    s.extend(run(1.2, 10.0, 3));
    s.push(f(5.0));
    assert_eq!(letters(&s), "aaabbb.");

    // The focus point jumps from the left third to the right third: a new moment.
    let s = vec![
        at(0.0, 0.3, 0.5),
        at(0.05, 0.31, 0.5),
        at(0.10, 0.32, 0.51),
        at(0.15, 0.72, 0.45),
        at(0.20, 0.73, 0.45),
    ];
    assert_eq!(letters(&s), "aaabb");

    // A slow pan of the focus point, under a quarter of the frame each step: one moment.
    let s = vec![
        at(0.0, 0.2, 0.5),
        at(0.05, 0.35, 0.5),
        at(0.10, 0.5, 0.5),
        at(0.15, 0.65, 0.5),
    ];
    assert_eq!(letters(&s), "aaaa");

    // Two bodies interleaved in time are kept apart.
    let mut s = run(0.0, 10.0, 3);
    let mut other = f(0.05).unwrap();
    other.camera = "Z 9 #7002".into();
    s.insert(1, Some(other));
    assert_eq!(letters(&s), "a.aa");
}

#[test]
fn pre_capture_frames_and_the_frames_after_the_press_are_one_burst() {
    // 120 fps pre-capture JPEGs, then 1.2 s while the buffer is written, then 20 fps RAWs.
    #[allow(clippy::cast_precision_loss)]
    let mut s: Vec<Option<Frame>> = (0..6).map(|i| pre(f64::from(i) / 120.0)).collect();
    let last = 5.0 / 120.0;
    s.extend(run(last + 1.2, 20.0, 4));
    let bursts = group_bursts(&s, BURST_GAP_DEFAULT);
    assert!(bursts.iter().all(|b| *b == Some(0)), "{bursts:?}");
    // The 1.2 s is the camera writing its buffer, not a pause: one moment mixes the
    // pre-capture JPEGs and the RAW frames after the press.
    assert_eq!(letters(&s), "aaaaaaaaaa");
    // A real pause later in the same burst still starts a new moment.
    let mut s2 = s.clone();
    let end = last + 1.2 + 3.0 / 20.0;
    s2.extend(run(end + 0.5, 20.0, 3));
    assert_eq!(letters(&s2), "aaaaaaaaaabbb");
    // Without the pause the moment mixes both kinds.
    let mut s: Vec<Option<Frame>> = (0..6).map(|i| pre(f64::from(i) / 120.0)).collect();
    s.extend(run(last + 0.05, 20.0, 4));
    assert_eq!(letters(&s), "aaaaaaaaaa");
    // A gap that long between ordinary frames ends the burst.
    let mut s = run(0.0, 20.0, 3);
    s.extend(run(0.1 + 1.2, 20.0, 3));
    assert_eq!(letters(&s), "aaabbb");
    assert_eq!(group_bursts(&s, BURST_GAP_DEFAULT)[3], Some(1));
}

#[test]
fn each_split_says_why() {
    let mut s = run(0.0, 20.0, 5);
    s.extend(run(0.2 + 0.4, 20.0, 2));
    s.push(at(0.7, 0.9, 0.1));
    s.push(at(0.75, 0.1, 0.9));
    let (_, why) = moments(&s, BURST_GAP_DEFAULT);
    match why[5] {
        Some(Split::Pause { gap, usual }) => {
            assert!((gap - 0.4).abs() < 1e-9 && (usual - 0.05).abs() < 1e-9);
        }
        other => panic!("{other:?}"),
    }
    assert!(why[5].unwrap().describe().contains("0.40 s pause"));
    assert!(matches!(why[8], Some(Split::FocusJump { .. })));
    assert!(why[8].unwrap().describe().contains("% across the frame"));
    assert_eq!(why.iter().filter(|w| w.is_some()).count(), 2);
}

#[test]
fn first_pass_suggests_the_sharpest_and_marks_the_soft() {
    let item = |moment, key| Item {
        moment,
        camera: "Z 8",
        key,
    };
    let items = vec![
        item(0, Some(100.0)),
        item(0, Some(90.0)),
        item(0, Some(50.0)), // under 60 % of the moment's best
        item(1, Some(80.0)),
        item(1, None),       // not measured yet: no suggestion in this moment
        item(2, Some(10.0)), // a single shot, far under a quarter of the median
        item(3, Some(85.0)), // a single shot: never suggested
    ];
    let marks = assist::first_pass(&items);
    let s = |suggested, soft| Marks { suggested, soft };
    assert_eq!(
        marks,
        vec![
            s(true, false),
            s(false, false),
            s(false, true),
            s(false, false),
            s(false, false),
            s(false, true),
            s(false, false),
        ]
    );
    // A whole moment that is soft gets no suggestion.
    let soft_moment = vec![
        item(0, Some(100.0)),
        item(0, Some(100.0)),
        item(0, Some(100.0)),
        item(0, Some(100.0)),
        item(1, Some(12.0)),
        item(1, Some(10.0)),
    ];
    let m = assist::first_pass(&soft_moment);
    assert!(!m[4].suggested && m[4].soft && m[5].soft);
}

#[test]
fn last_pass_warns_about_picks_and_lists_the_undecided() {
    let item = |moment, key| Item {
        moment,
        camera: "Z 8",
        key,
    };
    let items = vec![
        item(0, Some(100.0)),
        item(0, Some(95.0)),
        item(0, Some(40.0)),
        item(1, Some(90.0)),
        item(2, Some(10.0)),
    ];
    let picked = [Some(true), Some(true), Some(true), None, Some(true)];
    let clipped = [Some(0.0), Some(0.05), None, None, None];
    let w = assist::last_pass(&items, &picked, &clipped);
    assert_eq!(w[0], vec![]);
    assert_eq!(
        w[1],
        vec![Warning::SharperPickInMoment(0), Warning::Clipped(0.05)]
    );
    assert_eq!(
        w[2],
        vec![
            Warning::SharperPickInMoment(0),
            Warning::SofterThanMomentBest
        ]
    );
    assert_eq!(w[3], vec![Warning::Undecided]);
    assert_eq!(w[4], vec![Warning::Soft]);
}

#[test]
fn clipping_and_peaking_rules() {
    assert_eq!(clip([255, 10, 10]), Clip::Highlight);
    assert_eq!(clip([252, 252, 252]), Clip::Highlight);
    assert_eq!(clip([2, 3, 1]), Clip::Shadow);
    assert_eq!(clip([4, 3, 3]), Clip::None);
    let px = [[255u8, 0, 0], [1, 1, 1], [100, 100, 100], [128, 128, 128]].concat();
    assert_eq!(clipped_shares(&px), (0.25, 0.25));

    // A hard vertical edge lights up at every sensitivity; a gentle ramp only at High.
    let (w, h) = (40, 20);
    let edge: Vec<u8> = (0..w * h)
        .map(|i| if i % w < 20 { 30 } else { 220 })
        .collect();
    #[allow(clippy::cast_possible_truncation)]
    let ramp: Vec<u8> = (0..w * h).map(|i| (60 + (i % w) * 3) as u8).collect();
    for s in Sensitivity::ALL {
        let m = peaking_mask(&edge, w, h, s);
        assert!(m[10 * w + 19] || m[10 * w + 20], "{s:?}");
        assert!(!m[10 * w + 5], "{s:?}: flat area lit");
    }
    let lit = |s| peaking_mask(&ramp, w, h, s).iter().filter(|b| **b).count();
    assert_eq!(lit(Sensitivity::Medium), 0);
    assert!(lit(Sensitivity::Low) <= lit(Sensitivity::Medium));
}
