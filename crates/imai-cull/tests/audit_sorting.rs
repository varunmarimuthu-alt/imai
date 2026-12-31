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

/// A sorted shoot has no empty folders left over; whatever else is in one keeps it.
#[test]
fn a_folder_left_empty_goes_and_one_with_anything_in_it_stays() {
    let mut s = sorted("Birds/To name");
    s.sort("Birds/Robin");
    assert!(!s.picks.join("Birds/To name").exists(), "left empty");
    assert!(s.picks.join("Birds/Robin/DSC_1.NEF").is_file());
    // Something of the user's, hidden or not, and a folder of theirs with nothing in it.
    fs::write(s.picks.join("Birds/Robin/.mine"), b"x").unwrap();
    s.sort("Mammals/Gaur");
    assert!(s.picks.join("Birds/Robin/.mine").is_file());
    fs::create_dir(s.picks.join("Mammals/Gaur/Mine")).unwrap();
    s.sort("Others");
    assert!(s.picks.join("Mammals/Gaur/Mine").is_dir());
    // No pick any more: the bin itself stays.
    s.ledger.set_marks(&s.src, Marks::default());
    s.ledger.reconcile(&s.w, &s.src);
    assert!(!s.picks.join("Others").exists());
    assert!(s.picks.is_dir());
    // Asked straight out: never the bin, the output, or anything outside.
    let empty = s.w.output_root().join("Empty");
    fs::create_dir(&empty).unwrap();
    for p in ["Empty", "", ".", "..", "../card", "Picks/../Empty"] {
        s.w.tidy_empty(std::path::Path::new(p));
    }
    assert!(empty.is_dir() && s.picks.is_dir() && s.src.path.is_file());
}

impl Setup {
    /// Killed now: opened again with the session as it was when last saved.
    fn killed(&mut self) -> imai_cull::ledger::Recovered {
        self.ledger = Ledger::open(self.w.output_root(), with_jpegs()).unwrap();
        self.ledger.recover(&self.w)
    }

    fn all(&self) -> Vec<String> {
        let mut all: Vec<_> = self.w.files_in("Picks").into_iter().map(|f| f.0).collect();
        all.sort();
        all
    }
}

/// Killed after a copy was removed and before that was recorded: the record said it was there, so
/// a photo picked again was never copied, and nobody was told.
#[test]
fn a_keeper_whose_copy_is_gone_after_a_crash_is_copied_again() {
    let mut s = sorted("Birds/Robin");
    assert!(s.ledger.begin());
    s.ledger.save(&s.w).unwrap();
    let pick = s.ledger.marks(&s.src.id());
    s.ledger.set_marks(&s.src, Marks::default());
    s.ledger.reconcile(&s.w, &s.src);
    assert_eq!(s.all(), Vec::<String>::new());
    assert_eq!(s.killed().gone, 1);
    s.ledger.set_marks(&s.src, pick);
    s.ledger.reconcile(&s.w, &s.src);
    assert_eq!(s.all(), ["Picks/Birds/Robin/DSC_1.NEF"]);
    // Done and closed: what the user takes out then stays out.
    assert!(s.ledger.end());
    s.ledger.save(&s.w).unwrap();
    fs::remove_file(s.picks.join("Birds/Robin/DSC_1.NEF")).unwrap();
    assert_eq!(s.killed(), imai_cull::ledger::Recovered::default());
    s.ledger.reconcile(&s.w, &s.src);
    assert_eq!(s.all(), Vec::<String>::new());
}

/// Killed between two moves, or in the middle of one: the copy is found, and there is one.
#[test]
fn a_copy_moved_before_a_crash_is_found_wherever_it_goes_next() {
    let mut s = sorted("Birds/Robin");
    s.ledger.begin();
    s.ledger.save(&s.w).unwrap();
    s.sort("Mammals/Lion");
    let r = s.killed();
    assert_eq!((r.moved, r.gone), (1, 0));
    assert_eq!(
        s.ledger.placed_in(&s.src.id()).as_deref(),
        Some("Mammals/Lion")
    );
    s.sort("Others/Tree frog");
    assert_eq!(s.all(), ["Picks/Others/Tree frog/DSC_1.NEF"]);
    // Both names were there when it ended.
    s.ledger.save(&s.w).unwrap();
    let second = s.picks.join("Birds/Pitta");
    fs::create_dir_all(&second).unwrap();
    fs::hard_link(
        s.picks.join("Others/Tree frog/DSC_1.NEF"),
        second.join("DSC_1.NEF"),
    )
    .unwrap();
    assert_eq!(s.killed().twice, 1);
    assert_eq!(s.all(), ["Picks/Others/Tree frog/DSC_1.NEF"]);
    // A copy of the user's with the same name and contents is another file, and stays.
    fs::create_dir_all(&second).unwrap();
    fs::copy(&s.src.path, second.join("DSC_1.NEF")).unwrap();
    assert_eq!(s.killed(), imai_cull::ledger::Recovered::default());
    assert_eq!(s.all().len(), 2);
}

/// A save of many is recorded every 25 photos. Copies made since then are Imai's own: sorted
/// with the others, not left lying beside the folders while a second copy goes there.
#[test]
fn copies_made_just_before_a_crash_are_sorted_too() {
    let mut s = sorted("Birds/Robin");
    // As if this had been the first copy, not yet recorded.
    fs::remove_file(s.w.output_root().join("imai-session.json")).ok();
    s.ledger = Ledger::open(s.w.output_root(), with_jpegs()).unwrap();
    s.ledger.begin();
    s.ledger.save(&s.w).unwrap();
    let pick = Marks {
        decision: Some(Decision::Pick),
        ..Marks::default()
    };
    fs::remove_dir_all(&s.picks).unwrap();
    s.ledger.set_marks(&s.src, pick);
    s.ledger.reconcile(&s.w, &s.src);
    s.killed();
    s.ledger.set_marks(&s.src, pick);
    s.ledger.reconcile(&s.w, &s.src);
    s.sort("Birds/Pitta");
    assert_eq!(s.all(), ["Picks/Birds/Pitta/DSC_1.NEF"]);
    // One the user put there is not.
    let mut s = sorted("Birds/Robin");
    fs::remove_dir_all(&s.picks).unwrap();
    s.ledger = Ledger::open(s.w.output_root(), with_jpegs()).unwrap();
    s.ledger.begin();
    s.ledger.save(&s.w).unwrap();
    // Closed as it should be.
    s.ledger.end();
    s.ledger.save(&s.w).unwrap();
    fs::create_dir_all(&s.picks).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(1100));
    s.ledger = Ledger::open(s.w.output_root(), with_jpegs()).unwrap();
    s.ledger.begin();
    s.ledger.save(&s.w).unwrap();
    fs::copy(&s.src.path, s.picks.join("DSC_1.NEF")).unwrap();
    s.killed();
    s.ledger.set_marks(&s.src, pick);
    s.ledger.reconcile(&s.w, &s.src);
    s.sort("Birds/Pitta");
    assert_eq!(
        s.all(),
        ["Picks/Birds/Pitta/DSC_1.NEF", "Picks/DSC_1.NEF"],
        "the user's own stays"
    );
}
