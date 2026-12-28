// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! Sharpness and clipping for every photo, measured on a worker thread from the screen-size
//! preview ([`imai_vision`]): at the camera's focus point, and in the sharpest part of the
//! frame. The viewer says which photos matter most (the current photo's moment, then the
//! nearest); the scorer works through them in that order and sends each result back. Card files come through the shared card bytes, so a file already
//! read for its preview is not read again.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Condvar, Mutex};

use imai_raw::ReadMode;

use crate::decoder::CardBytes;

/// The preview size measured, as on screen: large enough to tell a sharp eye from a soft one,
/// small enough to decode quickly (the JPEG is decoded at 1/2, 1/4 or 1/8 size).
pub const SCORE_PX: u32 = 1600;

/// What the scorer measured for one photo.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Measured {
    /// At the focus point, when the camera recorded one (raw measure).
    pub focus: Option<f64>,
    /// In the sharpest part of the frame (raw measure).
    pub frame: f64,
    /// Share of the preview with a blown channel, 0–1.
    pub clip_hi: f64,
    /// Share of the preview with blocked shadows, 0–1.
    pub clip_lo: f64,
}

impl Measured {
    /// What ranks the frame: the focus point first, else the whole frame.
    pub fn key(&self) -> f64 {
        self.focus.unwrap_or(self.frame)
    }
}

/// One photo to score.
#[derive(Debug, Clone)]
pub struct Job {
    /// The photo's id.
    pub id: usize,
    /// Its file.
    pub path: PathBuf,
    /// The camera's focus area: centre and size as fractions of the upright image.
    pub focus: Option<(f64, f64, f64, f64)>,
}

struct Shared {
    queue: Mutex<VecDeque<Job>>,
    ready: Condvar,
    stop: AtomicBool,
    hold: AtomicBool,
}

/// The scoring thread's handle; dropping it stops the thread after the current photo.
pub struct Scorer {
    shared: Arc<Shared>,
    rx: Receiver<(usize, Option<Measured>)>,
}

impl Scorer {
    /// Starts the scorer for a folder.
    pub fn start(
        bytes: Arc<CardBytes>,
        mode: ReadMode,
        repaint: Arc<dyn Fn() + Send + Sync>,
    ) -> Self {
        let shared = Arc::new(Shared {
            queue: Mutex::new(VecDeque::new()),
            ready: Condvar::new(),
            stop: AtomicBool::new(false),
            hold: AtomicBool::new(false),
        });
        let (tx, rx) = mpsc::channel();
        let s = Arc::clone(&shared);
        let _ = std::thread::Builder::new()
            .name("imai-sharpness".into())
            .spawn(move || {
                loop {
                    let job = {
                        let Ok(mut q) = s.queue.lock() else { return };
                        loop {
                            if s.stop.load(Ordering::Relaxed) {
                                return;
                            }
                            if !s.hold.load(Ordering::Relaxed)
                                && let Some(j) = q.pop_front()
                            {
                                break j;
                            }
                            q = match s.ready.wait(q) {
                                Ok(g) => g,
                                Err(_) => return,
                            };
                        }
                    };
                    let score = crate::logging::unharmed("sharpness", &job.path, || {
                        measure(&bytes, mode, &job)
                    })
                    .flatten();
                    if tx.send((job.id, score)).is_err() {
                        return;
                    }
                    repaint();
                }
            });
        Self { shared, rx }
    }

    /// Makes the scorer wait after the photo in hand, while a photo to look at is decoded.
    pub fn hold(&self, on: bool) {
        if self.shared.hold.swap(on, Ordering::Relaxed) && !on {
            // Taken, so the worker cannot miss it between looking and waiting.
            drop(self.shared.queue.lock());
            self.shared.ready.notify_all();
        }
    }

    /// Replaces what is to be scored, most important first.
    pub fn want(&self, jobs: Vec<Job>) {
        if let Ok(mut q) = self.shared.queue.lock() {
            *q = jobs.into();
        }
        self.shared.ready.notify_all();
    }

    /// How many photos are waiting to be measured.
    pub fn queued(&self) -> usize {
        self.shared.queue.lock().map_or(0, |q| q.len())
    }

    /// Results since the last call: (photo id, what was measured, or `None` if it could not
    /// be).
    pub fn poll(&self) -> Vec<(usize, Option<Measured>)> {
        self.rx.try_iter().collect()
    }
}

impl Drop for Scorer {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Relaxed);
        self.shared.ready.notify_all();
    }
}

/// Measures one photo (on the scorer's thread).
fn measure(bytes: &CardBytes, mode: ReadMode, job: &Job) -> Option<Measured> {
    let file = bytes.open(&job.path, mode).ok()?;
    let img = file.decode_preview(Some((SCORE_PX, SCORE_PX))).ok()?;
    let (w, h) = (img.width as usize, img.height as usize);
    let grey = imai_vision::grey_from_rgb(&img.pixels);
    let s = imai_vision::sharpness(&grey, w, h, job.focus);
    let (clip_hi, clip_lo) = imai_vision::overlay::clipped_shares(&img.pixels);
    Some(Measured {
        focus: s.focus,
        frame: s.frame,
        clip_hi,
        clip_lo,
    })
}
