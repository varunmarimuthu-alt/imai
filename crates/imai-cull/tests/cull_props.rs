// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! Property tests: random sequences of decisions, ratings, labels, batches, undos, redos,
//! setting changes and restarts always leave the output folder exactly as the marks say, the
//! XMP sidecars carrying the right rating and label with foreign tags kept, and the card
//! byte-identical.

#![allow(
    clippy::unwrap_used,
    clippy::panic,
    clippy::cast_possible_truncation,
    clippy::unnecessary_debug_formatting,
    missing_docs
)]

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use imai_cull::GuardedWriter;
use imai_cull::book::{Book, Decision, Edit, Marks, PhotoKey};
use imai_cull::ledger::{Bin, Ledger, SessionSettings, Source, bin_for};
use imai_cull::worker::{Command, CullWorker, SaveMode};
use imai_cull::xmp::{self, Label};
use proptest::prelude::*;

const FOREIGN_XMP: &str = r#"<x:xmpmeta xmlns:x="adobe:ns:meta/">
 <rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
  <rdf:Description rdf:about="" xmlns:xmp="http://ns.adobe.com/xap/1.0/"
    xmlns:dc="http://purl.org/dc/elements/1.1/" xmp:Rating="1">
   <dc:subject><rdf:Bag><rdf:li>hornbill</rdf:li></rdf:Bag></dc:subject>
  </rdf:Description>
 </rdf:RDF>
</x:xmpmeta>"#;

/// Six photos in two folders: some with a JPEG sidecar, one with an XMP from another program.
fn make_card(root: &Path) -> Vec<Source> {
    let mut out = Vec::new();
    for i in 0..6u8 {
        let sub = if i < 3 {
            "DCIM/100NZ8__"
        } else {
            "DCIM/101NZ8__"
        };
        let dir = root.join(sub);
        fs::create_dir_all(&dir).unwrap();
        let name = format!("DSC_{i:04}");
        let raw = dir.join(format!("{name}.NEF"));
        let body: Vec<u8> = (0..(300 + usize::from(i) * 97))
            .map(|n| (n % 241) as u8 ^ i)
            .collect();
        fs::write(&raw, &body).unwrap();
        let mut sidecars = Vec::new();
        if i % 2 == 0 {
            let j = dir.join(format!("{name}.JPG"));
            fs::write(&j, [0xFF, 0xD8, 0xFF, i]).unwrap();
            sidecars.push(j);
        }
        if i == 1 {
            let x = dir.join(format!("{name}.xmp"));
            fs::write(&x, FOREIGN_XMP).unwrap();
            sidecars.push(x);
        }
        out.push(Source {
            rel: format!("{sub}/{name}.NEF"),
            path: raw,
            bytes: body.len() as u64,
            captured: Some(format!("2026-12-01T06:00:0{i}")),
            sidecars,
        });
    }
    out
}

fn key(s: &Source) -> PhotoKey {
    PhotoKey {
        rel: s.rel.clone(),
        bytes: s.bytes,
        captured: s.captured.clone(),
    }
}

/// Every file under `root` with its bytes.
fn files(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    fn walk(root: &Path, dir: &Path, out: &mut BTreeMap<PathBuf, Vec<u8>>) {
        let Ok(rd) = fs::read_dir(dir) else { return };
        for e in rd {
            let p = e.unwrap().path();
            if p.is_dir() {
                walk(root, &p, out);
            } else {
                out.insert(
                    p.strip_prefix(root).unwrap().to_path_buf(),
                    fs::read(&p).unwrap(),
                );
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(root, root, &mut out);
    out
}

fn mtimes(root: &Path) -> BTreeMap<PathBuf, std::time::SystemTime> {
    files(root)
        .keys()
        .map(|k| {
            (
                k.clone(),
                fs::metadata(root.join(k)).unwrap().modified().unwrap(),
            )
        })
        .collect()
}

/// The output holds exactly what the marks say.
fn check_output(output: &Path, card: &[Source], book: &Book, settings: SessionSettings) {
    let have = files(output);
    let mut expected: BTreeSet<PathBuf> = BTreeSet::new();
    for s in card {
        let marks = book.marks(&key(s));
        let Some(bin) = bin_for(marks, settings) else {
            continue;
        };
        let dir = Path::new(bin.dir());
        let orig = dir.join(&s.rel);
        assert_eq!(
            have.get(&orig),
            Some(&fs::read(&s.path).unwrap()),
            "{orig:?} missing or different"
        );
        expected.insert(orig.clone());
        let mut has_source_xmp = false;
        for side in &s.sidecars {
            let p = orig.with_file_name(side.file_name().unwrap());
            if side.extension().unwrap() == "xmp" {
                has_source_xmp = true;
                continue;
            }
            assert_eq!(have.get(&p), Some(&fs::read(side).unwrap()), "{p:?}");
            expected.insert(p);
        }
        let xmp_path = orig.with_extension("xmp");
        let wants_xmp = has_source_xmp || marks.rating > 0 || marks.label.is_some();
        if wants_xmp {
            let bytes = have
                .get(&xmp_path)
                .unwrap_or_else(|| panic!("{xmp_path:?} missing"));
            let m = xmp::read(bytes).unwrap();
            assert_eq!(
                (m.rating, m.label),
                (marks.rating, marks.label),
                "{xmp_path:?}"
            );
            if has_source_xmp {
                assert!(
                    String::from_utf8_lossy(bytes).contains("hornbill"),
                    "foreign tag lost in {xmp_path:?}"
                );
            }
            expected.insert(xmp_path);
        }
    }
    let actual: BTreeSet<PathBuf> = have
        .keys()
        .filter(|p| p.starts_with(Bin::Picks.dir()) || p.starts_with(Bin::Rejects.dir()))
        .cloned()
        .collect();
    assert_eq!(actual, expected, "output files differ from the marks");
    assert!(
        have.keys()
            .all(|p| !p.to_string_lossy().contains(".imai-tmp-")),
        "temporary file left"
    );
}

#[derive(Debug, Clone)]
enum Op {
    Edit(usize, Edit),
    Batch(Vec<usize>, Option<Decision>),
    Undo,
    Redo,
    Restart,
    CopyRejects(bool),
}

fn edit() -> impl Strategy<Value = Edit> {
    prop_oneof![
        prop_oneof![
            Just(None),
            Just(Some(Decision::Pick)),
            Just(Some(Decision::Reject))
        ]
        .prop_map(Edit::Decide),
        (0u8..=5).prop_map(Edit::Rate),
        prop_oneof![
            Just(None),
            Just(Some(Label::Red)),
            Just(Some(Label::Yellow)),
            Just(Some(Label::Green)),
            Just(Some(Label::Blue))
        ]
        .prop_map(Edit::Label),
    ]
}

fn op() -> impl Strategy<Value = Op> {
    prop_oneof![
        6 => (0usize..6, edit()).prop_map(|(i, e)| Op::Edit(i, e)),
        1 => (
            proptest::collection::vec(0usize..6, 1..4),
            prop_oneof![Just(None), Just(Some(Decision::Pick)), Just(Some(Decision::Reject))]
        )
            .prop_map(|(v, d)| Op::Batch(v, d)),
        2 => Just(Op::Undo),
        1 => Just(Op::Redo),
        1 => Just(Op::Restart),
        1 => any::<bool>().prop_map(Op::CopyRejects),
    ]
}

struct World {
    _tmp: tempfile::TempDir,
    input: PathBuf,
    output: PathBuf,
    card: Vec<Source>,
}

fn world() -> World {
    let tmp = tempfile::tempdir().unwrap();
    let input = tmp.path().join("card");
    let output = tmp.path().join("out");
    let card = make_card(&input);
    World {
        _tmp: tmp,
        input,
        output,
        card,
    }
}

fn send_changes(
    ledger: &mut Ledger,
    w: &GuardedWriter,
    card: &[Source],
    keys: &[PhotoKey],
    book: &Book,
) {
    for k in keys {
        let s = card.iter().find(|s| s.rel == k.rel).unwrap();
        ledger.set_marks(s, book.marks(k));
        let ev = ledger.reconcile(w, s);
        assert!(ev.iter().all(|e| !e.is_failure()), "{ev:?}");
    }
    ledger.save(w).unwrap();
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 48, failure_persistence: None, ..ProptestConfig::default() })]

    #[test]
    fn random_culls_keep_the_output_consistent_and_the_card_untouched(
        ops in proptest::collection::vec(op(), 1..40)
    ) {
        let wd = world();
        let card_before = files(&wd.input);
        let card_times = mtimes(&wd.input);
        let w = GuardedWriter::new(&wd.input, &wd.output).unwrap();
        let mut settings = with_jpegs();
        let mut ledger = Ledger::open(w.output_root(), settings).unwrap();
        let mut book = Book::default();

        for op in ops {
            let changed: Vec<PhotoKey> = match op {
                Op::Edit(i, e) => book.apply([(key(&wd.card[i]), e)]).into_iter().map(|c| c.key).collect(),
                Op::Batch(v, d) => book
                    .apply(v.into_iter().map(|i| (key(&wd.card[i]), Edit::Decide(d))))
                    .into_iter()
                    .map(|c| c.key)
                    .collect(),
                Op::Undo => book.undo().unwrap_or_default().into_iter().map(|c| c.key).collect(),
                Op::Redo => book.redo().unwrap_or_default().into_iter().map(|c| c.key).collect(),
                Op::Restart => {
                    ledger = Ledger::open(w.output_root(), settings).unwrap();
                    let reopened = Book::from_entries(ledger.doc().entries());
                    for s in &wd.card {
                        prop_assert_eq!(reopened.marks(&key(s)), book.marks(&key(s)));
                    }
                    book = reopened;
                    Vec::new()
                }
                Op::CopyRejects(on) => {
                    settings.copy_rejects = on;
                    ledger.set_settings(settings);
                    wd.card.iter().map(key).collect()
                }
            };
            send_changes(&mut ledger, &w, &wd.card, &changed, &book);
            check_output(&wd.output, &wd.card, &book, settings);
            prop_assert_eq!(&files(&wd.input), &card_before);
            prop_assert_eq!(&mtimes(&wd.input), &card_times);
        }
    }
}

#[test]
fn the_writer_thread_in_live_and_batch_modes() {
    let wd = world();
    let card_before = files(&wd.input);
    let noop: std::sync::Arc<dyn Fn() + Send + Sync> = std::sync::Arc::new(|| {});
    let settings = SessionSettings {
        copy_rejects: true,
        copy_jpegs: true,
        ..SessionSettings::default()
    };
    let (worker, doc) = CullWorker::start(
        &wd.input,
        &wd.output,
        SaveMode::Live,
        settings,
        noop.clone(),
    )
    .unwrap();
    assert_eq!(doc.photos, std::collections::BTreeMap::new());
    let mut book = Book::default();
    let pick = Marks {
        decision: Some(Decision::Pick),
        rating: 4,
        label: Some(Label::Green),
    };
    book.apply(wd.card.iter().take(3).map(|s| (key(s), Edit::Set(pick))));
    book.apply([(key(&wd.card[3]), Edit::Decide(Some(Decision::Reject)))]);
    let items: Vec<(Source, Marks)> = wd
        .card
        .iter()
        .take(4)
        .map(|s| (s.clone(), book.marks(&key(s))))
        .collect();
    worker.send(Command::Marks(items));
    let reports = worker.wait_idle(std::time::Duration::from_secs(20));
    assert!(
        reports
            .iter()
            .any(|r| matches!(r, imai_cull::worker::Report::Idle))
    );
    check_output(&wd.output, &wd.card, &book, settings);

    // Batch mode: marks are recorded but nothing is copied until Save.
    worker.send(Command::Settings(SaveMode::Batch, settings));
    book.apply([(key(&wd.card[5]), Edit::Decide(Some(Decision::Pick)))]);
    worker.send(Command::Marks(vec![(
        wd.card[5].clone(),
        book.marks(&key(&wd.card[5])),
    )]));
    worker.wait_idle(std::time::Duration::from_secs(20));
    worker.wait_idle(std::time::Duration::from_secs(20));
    assert!(!wd.output.join("Picks").join(&wd.card[5].rel).exists());
    worker.send(Command::SaveAll(wd.card.clone()));
    let reports = worker.finish();
    let failures: Vec<_> = reports
        .iter()
        .filter(|r| matches!(r, imai_cull::worker::Report::Event(e) if e.is_failure()))
        .collect();
    assert_eq!(failures, Vec::<&imai_cull::worker::Report>::new());
    check_output(&wd.output, &wd.card, &book, settings);

    // Reopening resumes the marks.
    let (_w2, doc) =
        CullWorker::start(&wd.input, &wd.output, SaveMode::Live, settings, noop).unwrap();
    let reopened = Book::from_entries(doc.entries());
    for s in &wd.card {
        assert_eq!(reopened.marks(&key(s)), book.marks(&key(s)));
    }
    assert_eq!(files(&wd.input), card_before);
}

#[test]
fn a_file_changed_by_the_user_is_never_removed() {
    let wd = world();
    let w = GuardedWriter::new(&wd.input, &wd.output).unwrap();
    let mut ledger = Ledger::open(w.output_root(), with_jpegs()).unwrap();
    let s = &wd.card[0];
    ledger.set_marks(
        s,
        Marks {
            decision: Some(Decision::Pick),
            ..Marks::default()
        },
    );
    ledger.reconcile(&w, s);
    let copy = wd.output.join("Picks").join(&s.rel);
    fs::write(&copy, b"edited by the user").unwrap();
    ledger.set_marks(s, Marks::default());
    let ev = ledger.reconcile(&w, s);
    assert!(
        ev.iter()
            .any(|e| matches!(e, imai_cull::ledger::Event::Left { .. })),
        "{ev:?}"
    );
    assert_eq!(fs::read(&copy).unwrap(), b"edited by the user");
}

#[test]
fn a_different_file_at_the_name_gets_the_next_free_number() {
    let wd = world();
    let w = GuardedWriter::new(&wd.input, &wd.output).unwrap();
    let s = &wd.card[0];
    let dir = wd
        .output
        .join("Picks")
        .join(Path::new(&s.rel).parent().unwrap());
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("DSC_0000.NEF"), b"someone else's").unwrap();
    fs::write(dir.join("DSC_0000-2.NEF"), b"and another").unwrap();
    let mut ledger = Ledger::open(w.output_root(), with_jpegs()).unwrap();
    ledger.set_marks(
        s,
        Marks {
            decision: Some(Decision::Pick),
            rating: 2,
            label: None,
        },
    );
    let ev = ledger.reconcile(&w, s);
    assert!(ev.iter().all(|e| !e.is_failure()), "{ev:?}");
    assert_eq!(
        fs::read(dir.join("DSC_0000-3.NEF")).unwrap(),
        fs::read(&s.path).unwrap()
    );
    assert!(dir.join("DSC_0000-3.JPG").exists());
    assert_eq!(
        xmp::read(&fs::read(dir.join("DSC_0000-3.xmp")).unwrap())
            .unwrap()
            .rating,
        2
    );
    // Unmarking removes only Imai's copies.
    ledger.set_marks(s, Marks::default());
    ledger.reconcile(&w, s);
    assert!(!dir.join("DSC_0000-3.NEF").exists() && !dir.join("DSC_0000-3.xmp").exists());
    assert_eq!(
        fs::read(dir.join("DSC_0000.NEF")).unwrap(),
        b"someone else's"
    );
    assert_eq!(
        fs::read(dir.join("DSC_0000-2.NEF")).unwrap(),
        b"and another"
    );
}

#[test]
fn a_newer_session_file_is_not_opened() {
    let wd = world();
    fs::create_dir_all(&wd.output).unwrap();
    fs::write(
        wd.output.join(imai_cull::ledger::SESSION_FILE),
        br#"{"schema_version": 99, "photos": {}}"#,
    )
    .unwrap();
    let noop: std::sync::Arc<dyn Fn() + Send + Sync> = std::sync::Arc::new(|| {});
    let err = CullWorker::start(&wd.input, &wd.output, SaveMode::Live, with_jpegs(), noop)
        .err()
        .unwrap();
    assert!(err.user.contains("newer"), "{err}");
}

#[test]
fn sidecars_follow_the_chosen_editors() {
    use imai_cull::ledger::Sidecars;
    let wd = world();
    let w = GuardedWriter::new(&wd.input, &wd.output).unwrap();
    let all = Sidecars {
        stem: true,
        with_extension: true,
        extras: imai_cull::xmp::Extras {
            urgency: true,
            digikam: true,
            ..Default::default()
        },
    };
    let mut ledger = Ledger::open(
        w.output_root(),
        SessionSettings {
            sidecars: all,
            ..with_jpegs()
        },
    )
    .unwrap();
    let s = &wd.card[0];
    let marks = Marks {
        decision: Some(Decision::Pick),
        rating: 4,
        label: Some(Label::Green),
    };
    ledger.set_marks(s, marks);
    let ev = ledger.reconcile(&w, s);
    assert!(ev.iter().all(|e| !e.is_failure()), "{ev:?}");
    let dir = wd
        .output
        .join("Picks")
        .join(Path::new(&s.rel).parent().unwrap());
    let lr = fs::read_to_string(dir.join("DSC_0000.xmp")).unwrap();
    let dk = fs::read_to_string(dir.join("DSC_0000.NEF.xmp")).unwrap();
    for x in [&lr, &dk] {
        assert!(
            x.contains("Rating=\"4\"") && x.contains("Label=\"Green\""),
            "{x}"
        );
        assert!(
            x.contains("Urgency=\"2\"") && x.contains("ColorLabel=\"4\""),
            "{x}"
        );
    }
    // Back to Lightroom only: Imai's DSC_0000.NEF.xmp goes, DSC_0000.xmp loses the extras.
    ledger.set_settings(with_jpegs());
    let ev = ledger.reconcile(&w, s);
    assert!(ev.iter().all(|e| !e.is_failure()), "{ev:?}");
    assert!(!dir.join("DSC_0000.NEF.xmp").exists());
    let lr = fs::read_to_string(dir.join("DSC_0000.xmp")).unwrap();
    assert!(!lr.contains("Urgency") && !lr.contains("ColorLabel") && lr.contains("Rating=\"4\""));
    // A sidecar another program left under a chosen name is left alone and reported once.
    fs::write(dir.join("DSC_0000.NEF.xmp"), b"digiKam's own").unwrap();
    ledger.set_settings(SessionSettings {
        sidecars: all,
        ..with_jpegs()
    });
    let ev = ledger.reconcile(&w, s);
    assert!(ev.iter().all(|e| !e.is_failure()), "{ev:?}");
    assert_eq!(
        fs::read(dir.join("DSC_0000.NEF.xmp")).unwrap(),
        b"digiKam's own"
    );
}

/// The camera's JPEG is copied beside its RAW too, so the pair's own rules are tested.
fn with_jpegs() -> imai_cull::ledger::SessionSettings {
    imai_cull::ledger::SessionSettings {
        copy_jpegs: true,
        ..imai_cull::ledger::SessionSettings::default()
    }
}
