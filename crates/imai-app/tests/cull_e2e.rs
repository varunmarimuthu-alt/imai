// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! Part 4's end-to-end test: a full cull of a generated 500-file folder through the window,
//! from the first key press to reopening the folder. Every pick, reject, rating and label goes
//! through the keyboard; the output folder must match the marks exactly, with verified copies
//! and XMP sidecars, and the input folder must be byte-identical afterwards.

#![allow(
    clippy::unwrap_used,
    clippy::panic,
    clippy::too_many_lines,
    clippy::cast_possible_truncation,
    clippy::many_single_char_names,
    missing_docs
)]

mod common;

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use common::{harness, make_folder, pump, wait_ready};
use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::kittest::Queryable as _;
use imai_app::session::{Decision, Label};
use imai_cull::xmp;

const FOREIGN_XMP: &str = r#"<x:xmpmeta xmlns:x="adobe:ns:meta/">
 <rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
  <rdf:Description rdf:about="" xmlns:xmp="http://ns.adobe.com/xap/1.0/"
    xmlns:dc="http://purl.org/dc/elements/1.1/" xmp:Rating="1">
   <dc:subject><rdf:Bag><rdf:li>malabar trogon</rdf:li></rdf:Bag></dc:subject>
  </rdf:Description>
 </rdf:RDF>
</x:xmpmeta>"#;

fn snapshot(root: &Path) -> BTreeMap<PathBuf, (Vec<u8>, SystemTime)> {
    let mut out = BTreeMap::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                stack.push(p);
            } else {
                let m = std::fs::metadata(&p).unwrap().modified().unwrap();
                out.insert(
                    p.strip_prefix(root).unwrap().to_path_buf(),
                    (std::fs::read(&p).unwrap(), m),
                );
            }
        }
    }
    out
}

fn files_under(root: &Path) -> BTreeSet<String> {
    snapshot(root)
        .into_keys()
        .map(|p| p.to_string_lossy().replace('\\', "/"))
        .collect()
}

#[test]
fn a_full_cull_of_500_files_end_to_end() {
    let f = make_folder(500);
    // Two photos carry another program's XMP, which must be merged, never lost.
    for n in [1, 3] {
        std::fs::write(f.root.join(format!("DSC_{n:04}.xmp")), FOREIGN_XMP).unwrap();
    }
    let card_before = snapshot(&f.root);
    let settings = tempfile::tempdir().unwrap();
    let out_tmp = tempfile::tempdir().unwrap();
    let out = out_tmp.path().join("Culled");
    std::fs::create_dir_all(&out).unwrap();
    let chosen = out.clone();

    let mut h = harness(egui::Theme::Dark, Some(&f.root), Some(settings.path()));
    wait_ready(&mut h);
    let n = h.state().viewer.as_ref().unwrap().len();
    assert_eq!(n, 500);

    // The first decision opens the output chooser; choose the folder by typing it.
    h.key_press(Key::P);
    h.step();
    h.step();
    assert_eq!(
        h.state().picker_purpose(),
        Some(imai_app::picker::Purpose::Home)
    );
    h.get_by_role(Role::TextInput).click();
    h.step();
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.step();
    h.get_by_role(Role::TextInput)
        .type_text(&out.to_string_lossy());
    h.step();
    h.key_press(Key::Enter);
    h.step();
    h.step();
    h.get_by_role_and_label(Role::Button, "Save here").click();
    h.step();
    assert_eq!(h.state().picker_purpose(), None);
    // The output folder opens on a worker thread.
    pump(&mut h, |h| {
        h.state()
            .viewer
            .as_ref()
            .is_some_and(|v| v.cull.output().is_some())
    });

    // Cull the rest from the keyboard, with auto-advance.
    let mut guard = 0;
    let mut undone = false;
    loop {
        let (cur, last) = {
            let v = h.state().viewer.as_ref().unwrap();
            (v.cur, v.cur + 1 == v.len())
        };
        match cur % 6 {
            0 => h.key_press(Key::P),
            1 | 5 => h.key_press(Key::X),
            2 => {
                h.key_press(Key::Num3);
                h.key_press(Key::P);
            }
            3 => {
                h.key_press(Key::Num8);
                h.key_press(Key::Num5);
                h.key_press(Key::P);
            }
            _ => h.key_press(Key::ArrowRight),
        }
        h.step();
        if cur == 200 && !undone {
            undone = true;
            // Undo and redo in the middle of the run (both show photo 200 again).
            h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
            h.step();
            h.key_press_modifiers(Modifiers::COMMAND.plus(Modifiers::SHIFT), Key::Z);
            h.step();
        }
        if last {
            break;
        }
        guard += 1;
        if guard > 2 * n {
            let a = h.state();
            panic!(
                "stuck at {cur}: picker {:?} typing {} summary {}",
                a.picker_purpose(),
                h.ctx.egui_wants_keyboard_input(),
                a.summary().is_some()
            );
        }
    }

    // Change two decisions: the first pick becomes a reject (its copy leaves Picks), and a
    // reject becomes a pick (it is copied in).
    h.key_press(Key::Home);
    h.step();
    h.key_press(Key::X);
    h.step();
    {
        let v = h.state_mut().viewer.as_mut().unwrap();
        v.go(5);
    }
    h.key_press(Key::P);
    h.step();

    // Copy rejects too, from here on: they are copied in now.
    {
        let v = h.state_mut().viewer.as_mut().unwrap();
        let all = v.all_photos();
        v.cull
            .set_mode(imai_app::session::SaveMode::Live, true, &all);
    }
    h.state_mut().settings.copy_rejects = true;

    // Filters: the Picks chip shows only picks.
    h.state_mut().wait_writes(Duration::from_mins(1));
    h.step();
    let counts = h.state_mut().viewer.as_mut().unwrap().counts();
    assert_eq!(counts.picks + counts.rejects + counts.unmarked, n);
    // At 1280 px there is room for every filter.
    h.get_by_label(&format!("All {n}"));
    h.get_by_label(&format!("Picks {}", counts.picks)).click();
    h.step();
    h.step();
    h.get_by_label(&format!("Picks {}", counts.picks));
    {
        let v = h.state_mut().viewer.as_mut().unwrap();
        assert_eq!(v.order().len(), counts.picks);
        assert_eq!(v.counts().shown, counts.picks);
    }

    h.step();
    h.step();
    h.get_by_label(&format!("All {n}")).click();
    h.step();

    // Let every write finish, then check the output against the marks.
    h.state_mut().wait_writes(Duration::from_mins(1));
    h.state_mut().wait_writes(Duration::from_secs(5));
    let v = h.state().viewer.as_ref().unwrap();
    assert_eq!(v.cull.failures, Vec::<String>::new());
    // The shoot's own folder in the one that was chosen.
    let out = v.cull.output().unwrap().to_path_buf();
    assert_eq!(out.parent(), Some(chosen.as_path()));
    let mut expected = BTreeSet::new();
    let mut rated = 0;
    for p in v.lib.photos.iter().chain(&v.lib.hidden) {
        let m = v.cull.marks(p);
        let bin = match m.decision {
            Some(Decision::Pick) => "Picks",
            Some(Decision::Reject) => "Rejects",
            None => continue,
        };
        let copy = format!("{bin}/{}", p.rel);
        assert_eq!(
            std::fs::read(out.join(&copy)).unwrap(),
            std::fs::read(&p.path).unwrap(),
            "{copy}"
        );
        expected.insert(copy.clone());
        let stem = Path::new(&p.rel).file_stem().unwrap().to_string_lossy();
        let xmp_rel = format!("{bin}/{stem}.xmp");
        if p.xmp.is_some() || m.rating > 0 || m.label.is_some() {
            let bytes =
                std::fs::read(out.join(&xmp_rel)).unwrap_or_else(|_| panic!("{xmp_rel} missing"));
            let x = xmp::read(&bytes).unwrap();
            assert_eq!((x.rating, x.label), (m.rating, m.label), "{xmp_rel}");
            if p.xmp.is_some() {
                assert!(
                    String::from_utf8_lossy(&bytes).contains("malabar trogon"),
                    "foreign tags lost in {xmp_rel}"
                );
            }
            expected.insert(xmp_rel);
            rated += usize::from(m.rating > 0);
        }
    }
    assert!(rated > 100, "ratings went through the keys");
    assert!(
        v.lib
            .photos
            .iter()
            .any(|p| v.cull.marks(p).label == Some(Label::Green))
    );
    let written: BTreeSet<String> = files_under(&out)
        .into_iter()
        .filter(|p| p.starts_with("Picks/") || p.starts_with("Rejects/"))
        .collect();
    assert_eq!(written, expected, "output differs from the marks");
    assert!(files_under(&out).iter().all(|p| !p.contains(".imai-tmp-")));

    // Every copy is in the checksum list; the session file records the marks.
    let sums = std::fs::read_to_string(out.join("imai-checksums.csv")).unwrap();
    let copies = expected
        .iter()
        .filter(|p| {
            !Path::new(p)
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("xmp"))
        })
        .count();
    assert!(
        sums.lines().count() > copies,
        "{} lines",
        sums.lines().count()
    );
    let doc = imai_cull::ledger::SessionDoc::load(&out)
        .unwrap()
        .unwrap()
        .0;
    assert_eq!(doc.schema_version, imai_cull::ledger::SCHEMA_VERSION);
    assert_eq!(doc.entries().len(), v.cull.book.entries().len());
    // The status line reported the writes.
    assert!(
        v.cull.totals.0 >= copies,
        "{:?} for {copies} copies",
        v.cull.totals
    );
    assert!(
        v.cull.totals.2 >= 1,
        "the changed decision removed Imai's copy"
    );

    let marks: BTreeMap<String, imai_app::session::Marks> = v
        .lib
        .photos
        .iter()
        .map(|p| (p.rel.clone(), v.cull.marks(p)))
        .collect();
    h.state_mut().finish();
    drop(h);

    // The card is exactly as it was.
    assert_eq!(snapshot(&f.root), card_before, "the input folder changed");

    // Reopening the folder resumes the marks and the output, with no dialog.
    let mut h = harness(egui::Theme::Dark, Some(&f.root), Some(settings.path()));
    wait_ready(&mut h);
    pump(&mut h, |h| {
        h.state()
            .viewer
            .as_ref()
            .is_some_and(|v| v.cull.output().is_some())
    });
    let v = h.state().viewer.as_ref().unwrap();
    for p in &v.lib.photos {
        assert_eq!(v.cull.marks(p), marks[&p.rel], "{}", p.rel);
    }
    assert_eq!(h.state().picker_purpose(), None);
    h.state_mut().wait_writes(Duration::from_secs(30));
    assert_eq!(
        h.state().viewer.as_ref().unwrap().cull.failures,
        Vec::<String>::new()
    );
    let after: BTreeSet<String> = files_under(&out)
        .into_iter()
        .filter(|p| p.starts_with("Picks/") || p.starts_with("Rejects/"))
        .collect();
    assert_eq!(after, expected, "reopening changed the output");
}

/// The folder that is open already, chosen again and again: its writers do not get in each
/// other's way, and closing leaves the record closed.
#[test]
fn the_same_output_chosen_again_goes_on_saving() {
    let f = make_folder(12);
    let tmp = tempfile::tempdir().unwrap();
    let out = tmp.path().join("Out");
    std::fs::create_dir(&out).unwrap();
    let mut h = harness(egui::Theme::Dark, Some(&f.root), None);
    wait_ready(&mut h);
    let ctx = h.ctx.clone();
    for i in 0..8 {
        h.state_mut().start_save(&ctx, &out);
        if i % 3 == 0 {
            // Twice at once.
            h.state_mut().start_save(&ctx, &out);
        }
        if i % 2 == 0 {
            pump(&mut h, |h| {
                !h.state().viewer.as_ref().unwrap().cull.is_attaching()
            });
        }
        let v = h.state_mut().viewer.as_mut().unwrap();
        v.go(i);
        v.decide(Some(Decision::Pick), false);
        h.step();
    }
    pump(&mut h, |h| {
        !h.state().viewer.as_ref().unwrap().cull.is_attaching()
    });
    h.state_mut().wait_writes(Duration::from_secs(30));
    h.step();
    let failures = &h.state().viewer.as_ref().unwrap().cull.failures;
    assert_eq!(*failures, Vec::<String>::new());
    assert_eq!(std::fs::read_dir(out.join("Picks")).unwrap().count(), 8);
    let record = || {
        let doc = imai_cull::ledger::SessionDoc::load(&out).unwrap();
        doc.unwrap().0
    };
    assert!(record().open_since.is_some(), "in the middle of it");
    h.state_mut().finish();
    let doc = record();
    assert_eq!((&doc.open_since, doc.entries().len()), (&None, 8));
}
