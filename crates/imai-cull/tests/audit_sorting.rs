// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! Findings of the audit of sorting (2026-12-25): each of these lost or misplaced something.

#![allow(clippy::unwrap_used, clippy::missing_panics_doc)]

use std::fs;
use std::path::PathBuf;

use imai_cull::GuardedWriter;
use imai_cull::book::{Decision, Marks};
use imai_cull::ledger::{Event, Ledger, SessionSettings, Source};

struct Setup {
    _tmp: tempfile::TempDir,
    w: GuardedWriter,
    ledger: Ledger,
    src: Source,
    picks: PathBuf,
}

/// One unrated pick, copied and sorted into `folder`.
fn sorted(folder: &str) -> Setup {
    let tmp = tempfile::tempdir().unwrap();
    let card = tmp.path().join("card");
    fs::create_dir_all(&card).unwrap();
    fs::write(card.join("DSC_1.NEF"), vec![7u8; 5000]).unwrap();
    let w = GuardedWriter::new(&card, &tmp.path().join("out")).unwrap();
    let mut ledger = Ledger::open(w.output_root(), with_jpegs()).unwrap();
    let src = Source {
        rel: "DSC_1.NEF".into(),
        path: card.join("DSC_1.NEF"),
        bytes: 5000,
        captured: None,
        sidecars: Vec::new(),
    };
    ledger.set_marks(
        &src,
        Marks {
            decision: Some(Decision::Pick),
            ..Marks::default()
        },
    );
    let picks = w.output_root().join("Picks");
    let mut s = Setup {
        _tmp: tmp,
        w,
        ledger,
        src,
        picks,
    };
    s.ledger.reconcile(&s.w, &s.src);
    s.sort(folder);
    assert!(s.picks.join(folder).join("DSC_1.NEF").is_file());
    s
}

impl Setup {
    fn sort(&mut self, folder: &str) -> Vec<Event> {
        self.ledger
            .set_folder(&self.src.id(), Some(folder.to_owned()));
        self.ledger.reconcile(&self.w, &self.src)
    }
}

/// Imai writes no XMP for an unrated pick; the one Lightroom makes later is unknown to it.
#[test]
fn edits_in_a_sidecar_imai_never_wrote_are_not_left_behind() {
    for edits in ["DSC_1.xmp", "DSC_1.NEF.xmp", "DSC_1.NEF.pp3", "dsc_1.XMP"] {
        let mut s = sorted("Birds/Indian Pitta");
        fs::write(s.picks.join("Birds/Indian Pitta").join(edits), "edits").unwrap();
        let events = s.sort("Birds/Indian Roller");
        assert!(
            s.picks.join("Birds/Indian Pitta/DSC_1.NEF").is_file(),
            "{edits}: the photo left its edits behind: {events:?}"
        );
        assert!(events.iter().any(|e| matches!(e, Event::Left { .. })));
    }
}

/// On Windows and on cards "Tree frog" and "tree frog" are one folder; a link does the same
/// here. The copy must not be removed as "the earlier one" from under its new name.
#[cfg(unix)]
#[test]
fn a_folder_under_two_names_never_costs_the_copy() {
    let mut s = sorted("Other/Tree frog");
    std::os::unix::fs::symlink(
        s.picks.join("Other/Tree frog"),
        s.picks.join("Other/Frog of trees"),
    )
    .unwrap();
    let events = s.sort("Other/Frog of trees");
    assert!(
        s.picks.join("Other/Tree frog/DSC_1.NEF").is_file(),
        "the only copy was removed: {events:?}"
    );
}

/// The same name typed with other capitals is the same folder everywhere.
#[test]
fn another_spelling_of_a_folder_is_the_same_folder() {
    let mut s = sorted("Other/Tree frog");
    s.sort("Other/tree Frog");
    assert_eq!(
        s.ledger.placed_in(&s.src.id()).as_deref(),
        Some("Other/Tree frog")
    );
}

/// Sorting moves Imai's copy, it does not read and write the photo again.
#[cfg(unix)]
#[test]
fn the_copy_is_moved_with_or_without_the_card() {
    use std::os::unix::fs::MetadataExt as _;
    let mut s = sorted("Birds/Indian Pitta");
    let at = |s: &Setup, d: &str| s.picks.join(d).join("DSC_1.NEF");
    let inode = fs::metadata(at(&s, "Birds/Indian Pitta")).unwrap().ino();
    fs::remove_dir_all(s.src.path.parent().unwrap()).unwrap();
    let events = s.sort("Birds/Indian Roller");
    assert!(!events.iter().any(Event::is_failure), "{events:?}");
    let m = fs::metadata(at(&s, "Birds/Indian Roller")).unwrap();
    assert_eq!((m.ino(), m.nlink()), (inode, 1));
    assert!(!at(&s, "Birds/Indian Pitta").exists());
    let list = fs::read_to_string(s.w.output_root().join("imai-checksums.csv")).unwrap();
    let row = list.lines().last().unwrap();
    assert!(
        row.starts_with("Picks/Birds/Indian Roller/DSC_1.NEF,5000,") && row.contains(",moved,"),
        "{row}"
    );
}

/// Another file at the name is never replaced: the photo and its sidecars take the next number,
/// and the card's own name again in a folder where it is free.
#[test]
fn a_taken_name_is_never_replaced_and_sidecars_follow() {
    let mut s = sorted("Birds/Indian Pitta");
    let mut marks = s.ledger.marks(&s.src.id());
    marks.rating = 4;
    s.ledger.set_marks(&s.src, marks);
    s.ledger.reconcile(&s.w, &s.src);
    let roller = s.picks.join("Birds/Indian Roller");
    fs::create_dir_all(&roller).unwrap();
    fs::write(roller.join("DSC_1.NEF"), "someone else's").unwrap();
    s.sort("Birds/Indian Roller");
    assert_eq!(
        fs::read(roller.join("DSC_1.NEF")).unwrap(),
        b"someone else's"
    );
    assert_eq!(
        fs::metadata(roller.join("DSC_1-2.NEF")).unwrap().len(),
        5000
    );
    assert!(roller.join("DSC_1-2.xmp").is_file());
    s.sort("Birds/Hoopoe");
    for name in ["DSC_1.NEF", "DSC_1.xmp"] {
        assert!(s.picks.join("Birds/Hoopoe").join(name).is_file(), "{name}");
    }
    assert!(!roller.join("DSC_1-2.NEF").exists() && !roller.join("DSC_1-2.xmp").exists());
}

/// The power goes after the files moved and before the session was saved.
#[test]
fn a_crash_right_after_a_move_loses_nothing() {
    let mut s = sorted("Birds/Indian Pitta");
    s.ledger.save(&s.w).unwrap();
    s.sort("Birds/Indian Roller");
    // Opened again with the session as it was before the move.
    s.ledger = Ledger::open(s.w.output_root(), with_jpegs()).unwrap();
    let id = s.src.id();
    assert_eq!(
        s.ledger.placed_in(&id).as_deref(),
        Some("Birds/Indian Pitta")
    );
    let events = s.sort("Birds/Indian Roller");
    assert!(
        !events.iter().any(|e| matches!(e, Event::Left { .. })),
        "{events:?}"
    );
    assert_eq!(
        s.ledger.placed_in(&id).as_deref(),
        Some("Birds/Indian Roller")
    );
    assert!(s.picks.join("Birds/Indian Roller/DSC_1.NEF").is_file());
    assert!(!s.picks.join("Birds/Indian Roller/DSC_1-2.NEF").exists());
}

/// The writer's own refusals.
#[test]
fn moving_refuses_what_is_not_as_recorded() {
    use std::path::Path;
    let s = sorted("Birds/Indian Pitta");
    let from = Path::new("Picks/Birds/Indian Pitta/DSC_1.NEF");
    let to = Path::new("Picks/Birds/x/DSC_1.NEF");
    assert!(s.w.move_own(from, to, 4999).is_err(), "another size");
    assert!(s.w.move_own(Path::new("Picks/none.NEF"), to, 5000).is_err());
    assert!(s.w.move_own(from, Path::new("../DSC_1.NEF"), 5000).is_err());
    #[cfg(unix)]
    {
        let elsewhere = s.w.output_root().join("mine.NEF");
        fs::hard_link(s.w.output_root().join(from), &elsewhere).unwrap();
        assert!(s.w.move_own(from, to, 5000).is_err(), "has another name");
        fs::remove_file(elsewhere).unwrap();
        // Stopped between the two steps of a move: finished the next time.
        fs::create_dir_all(s.picks.join("Birds/x")).unwrap();
        fs::hard_link(s.w.output_root().join(from), s.w.output_root().join(to)).unwrap();
        s.w.move_own(from, to, 5000).unwrap();
        assert!(!s.w.output_root().join(from).exists());
        assert_eq!(
            fs::metadata(s.w.output_root().join(to)).unwrap().len(),
            5000
        );
    }
    #[cfg(not(unix))]
    s.w.move_own(from, to, 5000).unwrap();
}

/// The camera's JPEG is copied beside its RAW too, so the pair's own rules are tested.
fn with_jpegs() -> imai_cull::ledger::SessionSettings {
    SessionSettings {
        copy_jpegs: true,
        ..SessionSettings::default()
    }
}

/// Imai picks RAW files (29 December 2026): the camera's JPEG of a pick stays where it is, unless
/// the user asks for it, and one copied before is taken out again.
#[test]
fn only_the_raw_of_a_pick_is_copied() {
    let t = tempfile::tempdir().unwrap();
    let card = t.path().join("card");
    std::fs::create_dir_all(&card).unwrap();
    for (name, body) in [
        ("A.NEF", "raw"),
        ("A.JPG", "jpeg"),
        ("A.xmp", "<x:xmpmeta/>"),
    ] {
        std::fs::write(card.join(name), body).unwrap();
    }
    let w = imai_cull::GuardedWriter::new(&card, &t.path().join("out")).unwrap();
    let mut l = Ledger::open(w.output_root(), SessionSettings::default()).unwrap();
    let src = Source {
        rel: "A.NEF".into(),
        path: card.join("A.NEF"),
        bytes: 3,
        captured: None,
        sidecars: vec![card.join("A.JPG"), card.join("A.xmp")],
    };
    let pick = Marks {
        decision: Some(Decision::Pick),
        ..Marks::default()
    };
    let there = || ["A.NEF", "A.JPG", "A.xmp"].map(|n| t.path().join("out/Picks").join(n).exists());
    l.set_marks(&src, pick);
    l.reconcile(&w, &src);
    assert_eq!(there(), [true, false, true]);
    l.set_settings(with_jpegs());
    l.reconcile(&w, &src);
    assert_eq!(there(), [true; 3]);
    l.set_settings(SessionSettings::default());
    l.reconcile(&w, &src);
    assert_eq!(there(), [true, false, true], "the keepers are RAW files");
    // The user's own work on a copy is never taken away, nor the only copy there is.
    l.set_settings(with_jpegs());
    l.reconcile(&w, &src);
    std::fs::write(t.path().join("out/Picks/A.JPG"), "retouched").unwrap();
    l.set_settings(SessionSettings::default());
    l.reconcile(&w, &src);
    assert_eq!(there(), [true; 3], "retouched");
    std::fs::remove_file(t.path().join("out/Picks/A.JPG")).unwrap();
    l.set_settings(with_jpegs());
    l.reconcile(&w, &src);
    std::fs::rename(card.join("A.JPG"), card.join("moved")).unwrap();
    l.set_settings(SessionSettings::default());
    l.reconcile(&w, &src);
    assert_eq!(there(), [true; 3], "the original is gone");
    assert_eq!(std::fs::read(card.join("moved")).unwrap(), b"jpeg");
    l.set_marks(&src, Marks::default());
    l.reconcile(&w, &src);
    assert_eq!(
        there(),
        [false; 3],
        "a pick taken back takes all of its own"
    );
}
