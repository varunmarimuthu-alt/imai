// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! How long a photo takes to be on screen while culling, with the scores and Field Notes
//! worked out in the background and without. Run by hand, in release, on a folder of full-size
//! files with the species models installed:
//!
//! `IMAI_SPEED=<folder> cargo test --release -p imai-app --test culling_speed -- --ignored --nocapture`

#![allow(clippy::unwrap_used)]

mod common;

use std::path::PathBuf;
use std::time::{Duration, Instant};

use common::{harness, pump, wait_ready};
use egui::Key;

#[test]
#[ignore = "needs a folder, the model pack and ONNX Runtime"]
fn how_long_a_photo_takes_with_and_without_background_work() {
    let Some(root) = std::env::var_os("IMAI_SPEED").map(PathBuf::from) else {
        println!("skipped: IMAI_SPEED is not set");
        return;
    };
    // How long the user looks at each photo: running through a burst, or choosing.
    for look in [250, 1000] {
        for background in [false, true] {
            let mut h = harness(egui::Theme::Dark, Some(&root), None);
            h.state_mut().settings.score = background;
            wait_ready(&mut h);
            if background {
                // The models are loaded by now, as they are after the first minute.
                pump(&mut h, |h| {
                    h.state().viewer.as_ref().unwrap().scored().0 > 0
                });
            }
            let photos = h.state().viewer.as_ref().unwrap().len();
            let (mut shown, mut frames) = (Vec::new(), Vec::new());
            for _ in 1..photos {
                h.key_press(Key::P);
                h.key_press(Key::ArrowRight);
                let t = Instant::now();
                let mut on_screen = None;
                while t.elapsed() < Duration::from_millis(look) || on_screen.is_none() {
                    let f = Instant::now();
                    h.step();
                    frames.push(f.elapsed());
                    let v = h.state_mut().viewer.as_mut().unwrap();
                    if on_screen.is_none() && v.current_screen_ready() {
                        on_screen = Some(t.elapsed());
                    }
                    std::thread::sleep(Duration::from_millis(4));
                }
                shown.extend(on_screen);
                if h.state().viewer.as_ref().unwrap().cur == 1 {
                    // The question where to save, on the first pick.
                    h.key_press(Key::Escape);
                    h.step();
                }
            }
            shown.sort();
            frames.sort();
            let at = |v: &[Duration], part: usize| v[(v.len() - 1) * part / 100];
            println!(
                "{look} ms a photo, background {background}: on screen in {:?} (median), {:?} \
                 (9 of 10), {:?} (slowest); frame {:?} / {:?}; scored {:?}",
                at(&shown, 50),
                at(&shown, 90),
                at(&shown, 100),
                at(&frames, 50),
                at(&frames, 99),
                h.state().viewer.as_ref().unwrap().scored(),
            );
            h.state_mut().finish();
        }
    }
}
