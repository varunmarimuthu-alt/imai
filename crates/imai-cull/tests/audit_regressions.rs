// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later
//! Regression tests from the independent audit of Part 4 (each failed before its fix).

#![allow(
    clippy::unwrap_used,
    clippy::panic,
    clippy::cast_possible_truncation,
    clippy::doc_markdown,
    missing_docs
)]

use std::fs;
use std::path::Path;
use std::sync::atomic::AtomicBool;

use imai_cull::GuardedWriter;
use imai_cull::book::{Decision, Marks};
use imai_cull::import::{ImportFile, ImportPlan, import};
use imai_cull::ledger::{Ledger, SessionSettings, Source};
use imai_cull::xmp::{self, Label, XmpMarks};

fn src(card: &Path, body: &[u8]) -> Source {
    let dir = card.join("DCIM/100NZ8__");
    fs::create_dir_all(&dir).unwrap();
    let p = dir.join("DSC_0001.NEF");
    fs::write(&p, body).unwrap();
    Source {
        rel: "DCIM/100NZ8__/DSC_0001.NEF".into(),
        path: p,
        bytes: body.len() as u64,
        captured: None,
        sidecars: vec![],
    }
}

fn pick() -> Marks {
    Marks {
        decision: Some(Decision::Pick),
        ..Marks::default()
    }
}

/// Card 1 culled into an output; card 2 (same camera numbering, other photo) opened with the
/// same output. The app's attach() sends every ledger rel with the book's marks for the photo
/// now at that rel, which are empty (other size). Card 1's verified pick is deleted.
#[test]
fn second_card_same_rel_deletes_first_cards_pick() {
    let t = tempfile::tempdir().unwrap();
    let (c1, c2, out) = (
        t.path().join("c1"),
        t.path().join("c2"),
        t.path().join("out"),
    );
    let s1 = src(&c1, b"card one photo bytes");
    let w1 = GuardedWriter::new(&c1, &out).unwrap();
    let mut l = Ledger::open(w1.output_root(), SessionSettings::default()).unwrap();
    l.set_marks(&s1, pick());
    l.reconcile(&w1, &s1);
    l.save(&w1).unwrap();
    let copy = out.join("Picks/DCIM/100NZ8__/DSC_0001.NEF");
    assert_eq!(fs::read(&copy).unwrap(), b"card one photo bytes");

    // Card 2, a new session on the same output.
    let s2 = src(&c2, b"card two: a different photo, other size");
    let w2 = GuardedWriter::new(&c2, &out).unwrap();
    let mut l = Ledger::open(w2.output_root(), SessionSettings::default()).unwrap();
    // What attach() + flush() send for that rel: book.marks(key) is empty (bytes differ).
    l.set_marks(&s2, Marks::default());
    let ev = l.reconcile(&w2, &s2);
    eprintln!("{ev:?}");
    assert!(copy.exists(), "card 1's pick was removed by opening card 2");
}

/// Same setup, but the user picks card 2's photo: it is never copied.
#[test]
fn second_card_same_rel_pick_is_not_copied() {
    let t = tempfile::tempdir().unwrap();
    let (c1, c2, out) = (
        t.path().join("c1"),
        t.path().join("c2"),
        t.path().join("out"),
    );
    let s1 = src(&c1, b"card one photo bytes");
    let w1 = GuardedWriter::new(&c1, &out).unwrap();
    let mut l = Ledger::open(w1.output_root(), SessionSettings::default()).unwrap();
    l.set_marks(&s1, pick());
    l.reconcile(&w1, &s1);
    l.save(&w1).unwrap();

    let s2 = src(&c2, b"card two: a different photo, other size");
    let w2 = GuardedWriter::new(&c2, &out).unwrap();
    let mut l = Ledger::open(w2.output_root(), SessionSettings::default()).unwrap();
    l.set_marks(&s2, pick());
    let ev = l.reconcile(&w2, &s2);
    eprintln!("{ev:?}");
    let picks: Vec<_> = fs::read_dir(out.join("Picks/DCIM/100NZ8__"))
        .unwrap()
        .map(|e| fs::read(e.unwrap().path()).unwrap())
        .collect();
    assert!(
        picks
            .iter()
            .any(|b| b == b"card two: a different photo, other size"),
        "card 2's pick was not copied: {} files",
        picks.len()
    );
}

/// A reject copied to Rejects/; card pulled; the user re-marks it a pick. The pick cannot be
/// copied (source gone), yet the Rejects/ copy (the only one off the card) is removed.
#[test]
fn failed_copy_still_removes_copy_in_other_bin() {
    let t = tempfile::tempdir().unwrap();
    let (c1, out) = (t.path().join("c1"), t.path().join("out"));
    let s1 = src(&c1, b"reject bytes");
    let settings = SessionSettings {
        copy_rejects: true,
        ..SessionSettings::default()
    };
    let w = GuardedWriter::new(&c1, &out).unwrap();
    let mut l = Ledger::open(w.output_root(), settings).unwrap();
    l.set_marks(
        &s1,
        Marks {
            decision: Some(Decision::Reject),
            ..Marks::default()
        },
    );
    l.reconcile(&w, &s1);
    let rej = out.join("Rejects/DCIM/100NZ8__/DSC_0001.NEF");
    assert!(rej.exists());
    fs::remove_file(&s1.path).unwrap(); // card pulled (test's own fake card)
    l.set_marks(&s1, pick());
    let ev = l.reconcile(&w, &s1);
    eprintln!("{ev:?}");
    assert!(
        rej.exists() || out.join("Picks/DCIM/100NZ8__/DSC_0001.NEF").exists(),
        "no copy left anywhere"
    );
}

/// exiftool-style XMP: one rdf:Description per namespace, xmp: bound only on the second.
#[test]
fn merge_writes_unbound_prefix_on_first_description() {
    let src = r#"<x:xmpmeta xmlns:x="adobe:ns:meta/">
<rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
 <rdf:Description rdf:about="" xmlns:exif="http://ns.adobe.com/exif/1.0/" exif:FNumber="56/10"/>
 <rdf:Description rdf:about="" xmlns:xmp="http://ns.adobe.com/xap/1.0/" xmp:Rating="2"/>
</rdf:RDF></x:xmpmeta>"#;
    let out = xmp::merge(
        src.as_bytes(),
        XmpMarks {
            rating: 4,
            label: Some(Label::Red),
        },
    )
    .unwrap();
    let text = String::from_utf8(out.clone()).unwrap();
    eprintln!("{text}");
    let first = &text[text.find("<rdf:Description").unwrap()..];
    let tag = &first[..first.find('>').unwrap()];
    assert!(
        !tag.contains("xmp:Rating") || tag.contains("xmlns:xmp"),
        "xmp: prefix used where it is not bound: {tag}"
    );
}

/// Backup folder = working folder: the "second copy" is the same file, yet counted.
#[test]
fn backup_same_as_working_counts_as_backed_up() {
    let t = tempfile::tempdir().unwrap();
    let card = t.path().join("card");
    fs::create_dir_all(&card).unwrap();
    let f = card.join("DSC_1.NEF");
    fs::write(&f, b"raw").unwrap();
    let work = t.path().join("work");
    let plan = ImportPlan {
        card: card.clone(),
        working: work.clone(),
        backup: Some(work.clone()),
        template: "{name}".into(),
        date_folders: false,
        free: imai_cull::space::free,
    };
    let r = import(
        &plan,
        &[ImportFile {
            kind: imai_cull::import::FileKind::Photo,
            path: f,
            bytes: 3,
        }],
        &|_| Some("2026-12-01".into()),
        &mut |_| {},
        &AtomicBool::new(false),
    );
    assert!(
        r.is_err(),
        "a backup in the photo folder is no second copy: {r:?}"
    );
}

/// Needs root: `mount --bind /tmp/bm/in/sub /tmp/bm/out/x` beforehand.
#[test]
#[ignore = "needs root and `mount --bind /tmp/bm/in/sub /tmp/bm/out/x`"]
fn bind_mount_of_input_subfolder_inside_output() {
    let input = Path::new("/tmp/bm/in");
    let w = GuardedWriter::new(input, Path::new("/tmp/bm/out")).unwrap();
    let r = w.write_bytes(Path::new("x/new.txt"), b"written");
    eprintln!("write: {r:?}");
    let h = imai_cull::writer::hash_file(&input.join("sub/a")).unwrap();
    let r2 = w.remove_own(Path::new("x/a"), h);
    eprintln!("remove_own: {r2:?}");
    assert!(!input.join("sub/new.txt").exists(), "wrote into the input");
    assert!(input.join("sub/a").exists(), "removed an input file");
}

/// An orphan (Imai's copy whose removal failed, e.g. the file was open in another program on
/// Windows) and the photo is picked again: the copy is now "found" for the pick, and the next
/// retry_orphans removes it while the photo is picked.
#[test]
fn orphan_retry_removes_a_repicked_copy() {
    let t = tempfile::tempdir().unwrap();
    let (c1, out) = (t.path().join("c1"), t.path().join("out"));
    let body = b"orphan photo";
    let s1 = src(&c1, body);
    let w = GuardedWriter::new(&c1, &out).unwrap();
    // The state after a failed removal: copy still there, recorded as an orphan.
    let copy = out.join("Picks/DCIM/100NZ8__/DSC_0001.NEF");
    fs::create_dir_all(copy.parent().unwrap()).unwrap();
    fs::write(&copy, body).unwrap();
    let h = format!("{:032x}", imai_cull::writer::hash_file(&copy).unwrap());
    let json = format!(
        r#"{{"schema_version":1,"photos":{{}},"orphans":[{{"dest":"Picks/DCIM/100NZ8__/DSC_0001.NEF","bin":"Picks","kind":"original","bytes":{},"xxh3_128":"{h}"}}]}}"#,
        body.len()
    );
    fs::write(out.join("imai-session.json"), json).unwrap();
    let mut l = Ledger::open(w.output_root(), SessionSettings::default()).unwrap();
    l.set_marks(&s1, pick());
    eprintln!("{:?}", l.reconcile(&w, &s1));
    eprintln!("{:?}", l.retry_orphans(&w));
    assert!(
        copy.exists(),
        "the picked photo's copy was removed by retry_orphans"
    );
}

#[test]
fn session_deleted_by_user_can_never_be_saved_again() {
    let t = tempfile::tempdir().unwrap();
    let (c1, out) = (t.path().join("c1"), t.path().join("out"));
    let s1 = src(&c1, b"x");
    let w = GuardedWriter::new(&c1, &out).unwrap();
    let mut l = Ledger::open(w.output_root(), SessionSettings::default()).unwrap();
    l.set_marks(&s1, pick());
    l.reconcile(&w, &s1);
    l.save(&w).unwrap();
    fs::remove_file(out.join("imai-session.json")).unwrap();
    let r = l.save(&w);
    eprintln!("{r:?}");
    assert!(r.is_ok());
}

/// The backup copy fails (drive full); the user runs the import again to fix it. The file is
/// skipped as already imported (the working copy exists), the backup never gets it, and the
/// second report says everything was verified.
#[test]
fn failed_backup_is_never_retried_and_rerun_reports_success() {
    let t = tempfile::tempdir().unwrap();
    let card = t.path().join("card");
    fs::create_dir_all(&card).unwrap();
    let f = card.join("DSC_1.NEF");
    fs::write(&f, b"raw").unwrap();
    let (work, backup) = (t.path().join("work"), t.path().join("backup"));
    let plan = ImportPlan {
        card,
        working: work,
        backup: Some(backup.clone()),
        template: "{name}".into(),
        date_folders: false,
        free: imai_cull::space::free,
    };
    let files = [ImportFile {
        kind: imai_cull::import::FileKind::Photo,
        path: f,
        bytes: 3,
    }];
    let b2 = backup.clone();
    imai_cull::writer::hooks::set(move |s| match s {
        imai_cull::writer::hooks::Stage::Copying { tmp, .. } if tmp.starts_with(&b2) => {
            Err(std::io::Error::other("drive full"))
        }
        _ => Ok(()),
    });
    let r1 = import(
        &plan,
        &files,
        &|_| None,
        &mut |_| {},
        &AtomicBool::new(false),
    )
    .unwrap();
    imai_cull::writer::hooks::clear();
    eprintln!("first: {r1:?}");
    let r2 = import(
        &plan,
        &files,
        &|_| None,
        &mut |_| {},
        &AtomicBool::new(false),
    )
    .unwrap();
    eprintln!("second: {r2:?}");
    let in_backup = fs::read_dir(&backup)
        .unwrap()
        .filter(|e| {
            e.as_ref()
                .unwrap()
                .path()
                .extension()
                .is_some_and(|x| x == "NEF")
        })
        .count();
    assert!(
        !(r2.all_verified() && in_backup == 0),
        "rerun reports all verified, but the backup has no copy"
    );
}

#[test]
fn stop_mid_group_splits_the_pair_on_resume() {
    let t = tempfile::tempdir().unwrap();
    let card = t.path().join("card");
    fs::create_dir_all(&card).unwrap();
    let (n, j) = (card.join("DSC_1.NEF"), card.join("DSC_1.JPG"));
    fs::write(&n, b"raw").unwrap();
    fs::write(&j, b"jpeg").unwrap();
    let work = t.path().join("work");
    let plan = ImportPlan {
        card,
        working: work.clone(),
        backup: None,
        template: "{seq}".into(),
        date_folders: false,
        free: imai_cull::space::free,
    };
    let files = [
        ImportFile {
            kind: imai_cull::import::FileKind::Photo,
            path: n,
            bytes: 3,
        },
        ImportFile {
            kind: imai_cull::import::FileKind::Photo,
            path: j,
            bytes: 4,
        },
    ];
    let stop = AtomicBool::new(false);
    let r1 = import(
        &plan,
        &files,
        &|_| None,
        &mut |_| stop.store(true, std::sync::atomic::Ordering::Relaxed),
        &stop,
    )
    .unwrap();
    eprintln!("{r1:?}");
    let r2 = import(
        &plan,
        &files,
        &|_| None,
        &mut |_| {},
        &AtomicBool::new(false),
    )
    .unwrap();
    eprintln!("{r2:?}");
    let mut names: Vec<_> = fs::read_dir(&work)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .filter(|s| !s.starts_with("imai-"))
        .collect();
    names.sort();
    eprintln!("{names:?}");
    let stems: std::collections::BTreeSet<_> = names
        .iter()
        .map(|s| s.split('.').next().unwrap().to_owned())
        .collect();
    assert_eq!(stems.len(), 1, "pair split: {names:?}");
}

/// Two photos with one name and one size (uncompressed RAWs are all one size, and the camera's
/// counter starts again), told apart by when they were taken: neither costs the other its copy,
/// whichever is opened, picked or unmarked, and each finds its own record again.
#[test]
fn photos_of_the_same_name_and_size_never_cost_each_other_their_copies() {
    let t = tempfile::tempdir().unwrap();
    let out = t.path().join("out");
    let taken = |card: &str, body: &[u8], day: &str| {
        let mut s = src(&t.path().join(card), body);
        s.captured = Some(format!("{day}T07:42:09"));
        s
    };
    let first = taken("c1", b"photo one, 20 bytes!", "2026-12-26");
    let second = taken("c2", b"photo two, 20 bytes!", "2027-01-03");
    assert_eq!(first.id(), second.id());
    let picks = || {
        let mut v: Vec<Vec<u8>> = fs::read_dir(out.join("Picks/DCIM/100NZ8__"))
            .unwrap()
            .map(|e| fs::read(e.unwrap().path()).unwrap())
            .collect();
        v.sort();
        v
    };
    let mark = |s: &Source, card: &str, marks: Marks| {
        let w = GuardedWriter::new(&t.path().join(card), &out).unwrap();
        let mut l = Ledger::open(w.output_root(), SessionSettings::default()).unwrap();
        l.set_marks(s, marks);
        let events = l.reconcile(&w, s);
        l.save(&w).unwrap();
        events
    };
    let (one, two) = (
        b"photo one, 20 bytes!".to_vec(),
        b"photo two, 20 bytes!".to_vec(),
    );
    mark(&first, "c1", pick());
    // The second is only looked at.
    assert_eq!(mark(&second, "c2", Marks::default()), vec![]);
    assert_eq!(picks().as_slice(), std::slice::from_ref(&one));
    // Picked, it gets a copy of its own.
    mark(&second, "c2", pick());
    assert_eq!(picks(), [one.clone(), two.clone()]);
    // The first again: known, and not copied once more.
    assert_eq!(mark(&first, "c1", pick()), vec![]);
    assert_eq!(picks(), [one.clone(), two.clone()]);
    // A time that cannot be read this once does not make it a photo without one.
    let mut unread = first.clone();
    unread.captured = None;
    mark(&unread, "c1", pick());
    assert_eq!(mark(&second, "c2", Marks::default()), vec![]);
    assert_eq!(picks(), [one.clone(), two.clone()]);
    // Unmarked, each takes only its own copy with it.
    mark(&first, "c1", Marks::default());
    assert_eq!(picks(), [two]);
}
