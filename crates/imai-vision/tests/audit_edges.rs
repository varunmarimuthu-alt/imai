// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later
//! From the independent audit of Part 5: edge sizes, odd focus boxes, non-finite values and
//! interleaved cameras never panic or misnumber.

#![allow(
    clippy::unnecessary_wraps,
    clippy::unwrap_used,
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation
)]
use imai_vision::bursts::{Frame, group_bursts, moments, split_moments};
use imai_vision::overlay::{Sensitivity, peaking_mask};
use imai_vision::{focus_region, normalise, rank, sharpness};

#[test]
fn tiny_and_odd_sizes_and_edge_focus_never_panic() {
    let foci = [
        None,
        Some((0.0, 0.0, 0.0, 0.0)),
        Some((1.0, 1.0, 0.0, 0.0)),
        Some((1.0, 0.0, 2.0, 2.0)),
        Some((f64::NAN, f64::INFINITY, f64::NAN, -1.0)),
        Some((0.5, 0.5, f64::INFINITY, f64::INFINITY)),
    ];
    for w in 0..12usize {
        for h in 0..12usize {
            let g: Vec<u8> = (0..w * h).map(|i| (i * 37 % 256) as u8).collect();
            for f in foci {
                let s = sharpness(&g, w, h, f);
                assert!(s.frame.is_finite());
                assert!(s.focus.is_none_or(f64::is_finite));
                let r = focus_region(w, h, f);
                assert!(
                    r.x0 <= r.x1 && r.x1 <= w && r.y0 <= r.y1 && r.y1 <= h,
                    "{w}x{h} {f:?} {r:?}"
                );
            }
            let _ = peaking_mask(&g, w, h, Sensitivity::High);
        }
    }
    for (w, h) in [(1601usize, 3usize), (3, 1601), (49, 47), (1600, 1067)] {
        let g = vec![7u8; w * h];
        for f in foci {
            let r = focus_region(w, h, f);
            assert!(r.x1 <= w && r.y1 <= h);
            let _ = sharpness(&g, w, h, f);
        }
    }
}

#[test]
fn normalise_and_rank_with_non_finite() {
    // A single NaN among a camera's measures makes every one of its frames score 0.
    let s = normalise(&[("a", Some(100.0)), ("a", Some(f64::NAN)), ("a", Some(25.0))]);
    println!("normalise with NaN: {s:?}");
    let s = normalise(&[("a", Some(100.0)), ("a", Some(f64::INFINITY))]);
    println!("normalise with inf: {s:?}");
    println!(
        "rank with NaN: {:?}",
        rank(&[Some(1.0), Some(f64::NAN), Some(2.0)])
    );
}

fn fr(cam: &str, t: f64) -> Option<Frame> {
    Some(Frame {
        camera: cam.into(),
        t,
        pre_capture: false,
        focus_at: None,
    })
}

#[test]
fn moments_interleaved_and_unknown() {
    let s = vec![
        fr("a", 0.0),
        None,
        fr("b", 0.01),
        fr("a", 0.05),
        fr("b", 0.06),
        None,
        fr("a", 0.1),
        fr("b", 0.11),
    ];
    let (m, _) = moments(&s, 0.7);
    println!("{m:?} {:?}", group_bursts(&s, 0.7));
    assert_eq!(m, vec![0, 1, 2, 0, 2, 3, 0, 2]);
    let _ = split_moments(&[]);
}
