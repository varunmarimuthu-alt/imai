// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! Notices a camera's card being put in, so that Imai can offer to copy it to the computer.

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver};
use std::time::Duration;

use sysinfo::{DiskRefreshKind, Disks};

/// How often the drives are looked at.
const EVERY: Duration = Duration::from_secs(2);

/// Where the drives are now. Only their names are asked for: nothing is read from them.
fn drives() -> BTreeSet<PathBuf> {
    let Ok(disks) = Disks::new_with_refreshed_list_specifics(DiskRefreshKind::nothing()) else {
        return BTreeSet::new();
    };
    disks
        .iter()
        .map(|d| d.mount_point().to_path_buf())
        .collect()
}

/// What changed about the cards between two looks at the drives. A drive is looked into once,
/// when it appears, so a disk that sleeps is left asleep.
struct Watch {
    known: BTreeSet<PathBuf>,
    card: Option<PathBuf>,
}

impl Watch {
    /// Looks again; true if the card changed.
    fn look(&mut self, now: BTreeSet<PathBuf>, is_card: impl Fn(&PathBuf) -> bool) -> bool {
        let new = now.difference(&self.known).find(|d| is_card(d)).cloned();
        let gone = self.card.as_ref().is_some_and(|c| !now.contains(c));
        self.known = now;
        if new.is_some() || gone {
            self.card = new;
            return true;
        }
        false
    }
}

/// Tells of each card put in, and `None` when it is taken out, until the receiver is dropped.
pub fn watch(ctx: egui::Context) -> Receiver<Option<PathBuf>> {
    let (tx, rx) = mpsc::sync_channel(1);
    let started = std::thread::Builder::new()
        .name("imai-cards".into())
        .spawn(move || {
            let mut w = Watch {
                known: BTreeSet::new(),
                card: None,
            };
            loop {
                if w.look(drives(), |d| imai_raw::media::is_camera_card(d)) {
                    if tx.send(w.card.clone()).is_err() {
                        return;
                    }
                    ctx.request_repaint();
                }
                std::thread::sleep(EVERY);
            }
        });
    if let Err(e) = started {
        tracing::error!(op = "watch_cards", error = %e, "cards will not be noticed");
    }
    rx
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_card_is_told_of_when_it_comes_and_when_it_goes() {
        let set = |v: &[&str]| v.iter().map(PathBuf::from).collect::<BTreeSet<_>>();
        let is_card = |p: &PathBuf| p.starts_with("F:") || p.starts_with("G:");
        let mut w = Watch {
            known: BTreeSet::new(),
            card: None,
        };
        for (drives, changed, card, why) in [
            (&["C:"][..], false, None, "no card"),
            (&["C:", "F:"], true, Some("F:"), "put in"),
            (&["C:", "F:"], false, Some("F:"), "told once"),
            (&["C:", "E:", "F:"], false, Some("F:"), "another drive"),
            (&["C:", "F:", "G:"], true, Some("G:"), "a second card"),
            (&["C:"], true, None, "taken out"),
            (&["C:", "F:"], true, Some("F:"), "put in again"),
        ] {
            assert_eq!(w.look(set(drives), is_card), changed, "{why}");
            assert_eq!(w.card, card.map(PathBuf::from), "{why}");
        }
    }
}
