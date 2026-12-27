// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! One question about one moment, when the user asks it: to the AI chosen in Settings, or as a
//! picture and words for the user to paste into an AI app of their own (then Imai sends
//! nothing). Both hold the same: a cut around the animal without any metadata, the region and
//! country, and the month. Never the photo, its name, its coordinates or the town.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};

use imai_id::ai::{question_to_paste, subject, subject_jpeg};
use imai_id::image::{Box4, Rgb};
use imai_id::photo::Photo;
use imai_id::second::{Answer, Question, SecondOpinion as _};
use imai_id::workflow::wide_place;

use super::{Models, ModelsFrom};
use crate::ai::Second;

/// What to ask.
pub struct About {
    /// The moment's sharpest photo.
    pub path: PathBuf,
    /// A town typed by the user; empty for the photo's GPS.
    pub place: String,
    /// Imai's guesses, "Shikra (Tachyspiza badia)".
    pub hints: Vec<String>,
    /// The AI to ask; `None` to copy the question instead.
    pub ai: Option<Second>,
}

/// A picture and its question, for the clipboard.
#[derive(Debug, Clone)]
pub struct Copied {
    /// The cut around the animal.
    pub picture: Rgb,
    /// The question.
    pub words: String,
}

pub(super) enum Done {
    Copied(Copied),
    /// Who, and what they said.
    Answered(String, Answer),
}

/// A question on its way.
pub struct Asking {
    pub(super) ids: Vec<String>,
    /// Who is asked; `None` while it is being copied.
    pub who: Option<&'static str>,
    rx: Receiver<Result<Done, String>>,
    stop: Arc<AtomicBool>,
}

impl Asking {
    /// Whether it is about this moment.
    pub fn is_about(&self, ids: &[String]) -> bool {
        self.ids == ids
    }

    pub(super) fn done(&self) -> Option<Result<Done, String>> {
        match self.rx.try_recv() {
            Ok(d) => Some(d),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(Err("Asking stopped unexpectedly.".into())),
        }
    }
}

// Taken back by the user, or the folder was closed.
impl Drop for Asking {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

pub(super) fn start(
    models: &ModelsFrom,
    ids: &[String],
    about: About,
    repaint: Arc<dyn Fn() + Send + Sync>,
) -> Result<Asking, String> {
    let (tx, rx) = mpsc::channel();
    let stop = Arc::new(AtomicBool::new(false));
    let (m, s) = (Arc::clone(&models.0), Arc::clone(&stop));
    let who = about.ai.as_ref().map(|a| a.choice.name());
    std::thread::Builder::new()
        .name("imai-asking".into())
        .spawn(move || {
            let _ = tx.send(ask(m.as_ref(), &about, &s));
            repaint();
        })
        .map_err(|e| format!("It could not be asked: {e}"))?;
    Ok(Asking {
        ids: ids.to_vec(),
        who,
        rx,
        stop,
    })
}

fn ask(models: &dyn Models, about: &About, stop: &AtomicBool) -> Result<Done, String> {
    // First, so that a missing key is said at once.
    let ai = about.ai.as_ref().map(Second::connect).transpose()?;
    let photo = load(&about.path)?;
    let cut = around(models, &photo);
    // Without the lists the question is still a good one.
    let place = models
        .places()
        .map_err(|e| tracing::warn!(op = "ask", why = %e, "asked without the place"))
        .ok()
        .and_then(|l| {
            let typed = Some(about.place.trim()).filter(|p| !p.is_empty());
            let p = l.place(photo.gps, typed)?;
            Some(wide_place(&l, &p))
        });
    if stop.load(Ordering::Relaxed) {
        return Err("Stopped.".into());
    }
    let Some(ai) = ai else {
        return Ok(Done::Copied(Copied {
            picture: subject(&photo.pixels, Some(cut)),
            words: question_to_paste(place.as_deref(), photo.month),
        }));
    };
    let question = Question {
        jpeg: subject_jpeg(&photo.pixels, Some(cut)).ok_or("The picture could not be made.")?,
        place,
        month: photo.month,
        hints: about.hints.clone(),
    };
    tracing::info!(op = "ask", "one photo is asked about");
    let who = about.ai.as_ref().map_or("", |a| a.choice.name());
    ai.ask(&question, stop)
        .map(|a| Done::Answered(a.by.clone().unwrap_or_else(|| who.to_owned()), a))
        .map_err(|e| format!("{who}: {e}."))
}

fn load(path: &Path) -> Result<Photo, String> {
    imai_id::photo::load(path).map_err(|e| format!("The photo could not be read: {e}."))
}

/// Where the animal is. Where none is found, a cut around the focus point, or the middle: never
/// the whole photo.
fn around(models: &dyn Models, photo: &Photo) -> Box4 {
    let found = models.finder().and_then(|mut f| {
        f.find(&photo.pixels, photo.focus)
            .map_err(|e| e.to_string())
    });
    let animal = found
        .map_err(|e| tracing::warn!(op = "ask", why = %e, "the animal was not looked for"))
        .ok()
        .flatten();
    animal.unwrap_or_else(|| {
        #[allow(clippy::cast_precision_loss)] // image sizes
        let (w, h) = (photo.pixels.width as f64, photo.pixels.height as f64);
        let (x, y) = photo.focus.unwrap_or((0.5, 0.5));
        // With the surroundings that are added, half of the short side.
        let half = w.min(h) * 0.15;
        let (x, y) = (x * w, y * h);
        (
            (x - half).max(0.0),
            (y - half).max(0.0),
            (x + half).min(w),
            (y + half).min(h),
        )
    })
}
