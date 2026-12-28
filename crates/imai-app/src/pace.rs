// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! The photo on screen comes first: long background reading of a card waits here while a photo to
//! look at is being read or decoded.

use std::sync::{Condvar, Mutex, PoisonError};
use std::time::Duration;

/// Told by the window whether a photo to look at is on its way; asked by background readers
/// before each piece of their work.
#[derive(Default)]
pub struct Pace {
    busy: Mutex<bool>,
    free: Condvar,
}

impl Pace {
    /// A photo to look at is on its way, or no more.
    pub fn set(&self, busy: bool) {
        let mut b = self.busy.lock().unwrap_or_else(PoisonError::into_inner);
        if *b != busy {
            *b = busy;
            drop(b);
            self.free.notify_all();
        }
    }

    /// Waits until none is, but no longer than `most`: the work goes on, slowly, even for someone
    /// who never stops moving through the photos, and whatever becomes of the window.
    pub fn wait(&self, most: Duration) {
        let b = self.busy.lock().unwrap_or_else(PoisonError::into_inner);
        drop(self.free.wait_timeout_while(b, most, |busy| *busy));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::time::Instant;

    #[test]
    fn background_work_waits_but_never_for_ever() {
        let p = Arc::new(Pace::default());
        let t = Instant::now();
        p.wait(Duration::from_secs(20));
        assert!(t.elapsed() < Duration::from_secs(10), "nothing to wait for");
        p.set(true);
        let t = Instant::now();
        p.wait(Duration::from_millis(50));
        assert!(t.elapsed() >= Duration::from_millis(45));
        let q = Arc::clone(&p);
        let waiting = std::thread::spawn(move || q.wait(Duration::from_mins(1)));
        p.set(false);
        assert!(waiting.join().is_ok());
    }
}
