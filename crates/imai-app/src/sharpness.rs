// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! Sharpness scores for every photo, measured on a worker thread from a reduced preview
//! around the camera's focus point ([`imai_vision`]). The viewer says which photos matter most
//! (the current photo's burst, then the nearest); the scorer works through them in that order
//! and sends each score back. Card files come through the shared card bytes, so a file already
//! read for its preview is not read again.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Condvar, Mutex};

use imai_raw::ReadMode;

use crate::decoder::CardBytes;

/// The preview size scored: large enough to tell a sharp eye from a soft one, small enough to
/// decode quickly (the JPEG is decoded at 1/2, 1/4 or 1/8 size).
pub const SCORE_PX: u32 = 1600;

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
}

/// The scoring thread's handle; dropping it stops the thread after the current photo.
pub struct Scorer {
    shared: Arc<Shared>,
    rx: Receiver<(usize, Option<u8>)>,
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
                            if let Some(j) = q.pop_front() {
                                break j;
                            }
                            q = match s.ready.wait(q) {
                                Ok(g) => g,
                                Err(_) => return,
                            };
                        }
                    };
                    let score = measure(&bytes, mode, &job);
                    if tx.send((job.id, score)).is_err() {
                        return;
                    }
                    repaint();
                }
            });
        Self { shared, rx }
    }

    /// Replaces what is to be scored, most important first.
    pub fn want(&self, jobs: Vec<Job>) {
        if let Ok(mut q) = self.shared.queue.lock() {
            *q = jobs.into();
        }
        self.shared.ready.notify_all();
    }

    /// Scores measured since the last call: (photo id, score, or `None` if it could not be
    /// measured).
    pub fn poll(&self) -> Vec<(usize, Option<u8>)> {
        self.rx.try_iter().collect()
    }
}

impl Drop for Scorer {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Relaxed);
        self.shared.ready.notify_all();
    }
}

/// Scores one photo (on the scorer's thread).
fn measure(bytes: &CardBytes, mode: ReadMode, job: &Job) -> Option<u8> {
    let file = bytes.open(&job.path, mode).ok()?;
    let img = file.decode_preview(Some((SCORE_PX, SCORE_PX))).ok()?;
    let (w, h) = (img.width as usize, img.height as usize);
    let grey = imai_vision::grey_from_rgb(&img.pixels);
    let region = imai_vision::focus_region(w, h, job.focus);
    Some(imai_vision::score(imai_vision::laplacian_variance(
        &grey, w, h, region,
    )))
}
