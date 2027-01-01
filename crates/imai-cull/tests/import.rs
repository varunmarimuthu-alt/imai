// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! Card import with simulated cards: renaming, date folders, pairs kept together, skipping what
//! was already imported, the backup copy, a card pulled out part-way, and the card untouched.

#![allow(
    clippy::unwrap_used,
    clippy::panic,
    clippy::cast_possible_truncation,
    clippy::unnecessary_debug_formatting,
    missing_docs
)]

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use imai_cull::backup::{BackupPlan, back_up};
use imai_cull::import::{DEFAULT_TEMPLATE, ImportFile, ImportPlan, import};

fn tree(root: &Path) -> BTreeMap<String, Vec<u8>> {
    fn walk(root: &Path, dir: &Path, out: &mut BTreeMap<String, Vec<u8>>) {
        let Ok(rd) = fs::read_dir(dir) else { return };
        for e in rd {
            let p = e.unwrap().path();
            if p.is_dir() {
                walk(root, &p, out);
            } else {
                let rel = p
                    .strip_prefix(root)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/");
                out.insert(rel, fs::read(&p).unwrap());
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(root, root, &mut out);
    out
}

/// A card: two days of shooting, RAW+JPEG pairs and a RAW alone.
fn card(root: &Path) -> Vec<ImportFile> {
    let dir = root.join("DCIM/100NZ8__");
    fs::create_dir_all(&dir).unwrap();
    let mut out = Vec::new();
    for (i, ext) in [(1, "NEF"), (1, "JPG"), (2, "NEF"), (3, "NEF"), (3, "JPG")] {
        let p = dir.join(format!("DSC_000{i}.{ext}"));
        let body: Vec<u8> = (0..(500 + i * 31 + ext.len()))
            .map(|n| (n % 233) as u8 ^ i as u8)
            .collect();
        fs::write(&p, &body).unwrap();
        out.push(ImportFile {
            kind: imai_cull::import::FileKind::Photo,
            path: p,
            bytes: body.len() as u64,
        });
    }
    out
}

fn date_of(p: &Path) -> Option<String> {
    let name = p.file_name()?.to_string_lossy().into_owned();
    Some(
        if name.contains("0003") {
            "2026-12-02"
        } else {
            "2026-12-01"
        }
        .into(),
    )
}

struct Setup {
    _tmp: tempfile::TempDir,
    card: PathBuf,
    plan: ImportPlan,
    files: Vec<ImportFile>,
}

fn setup(backup: bool) -> Setup {
    let tmp = tempfile::tempdir().unwrap();
    let card_root = tmp.path().join("card");
    let files = card(&card_root);
    let plan = ImportPlan {
        card: card_root.clone(),
        working: tmp.path().join("Photos"),
        backup: backup.then(|| tmp.path().join("Backup")),
        template: DEFAULT_TEMPLATE.into(),
        date_folders: true,
    };
    Setup {
        _tmp: tmp,
        card: card_root,
        plan,
        files,
    }
}

#[test]
fn imports_rename_file_by_date_keep_pairs_and_back_up() {
    let s = setup(true);
    let before = tree(&s.card);
    let stop = AtomicBool::new(false);
    let mut last = None;
    let r = import(&s.plan, &s.files, &date_of, &mut |p| last = Some(p), &stop).unwrap();
    assert!(r.all_verified(), "{r:?}");
    assert_eq!((r.imported, r.backed_up, r.skipped), (5, 5, 0));
    let p = last.unwrap();
    assert_eq!((p.files_done, p.files_total), (5, 5));
    assert_eq!(p.bytes_done, p.bytes_total);

    let work = tree(&s.plan.working);
    let names: Vec<&str> = work.keys().map(String::as_str).collect();
    assert_eq!(
        names,
        vec![
            "2026-12-01/2026-12-01_0001_DSC_0001.JPG",
            "2026-12-01/2026-12-01_0001_DSC_0001.NEF",
            "2026-12-01/2026-12-01_0002_DSC_0002.NEF",
            "2026-12-02/2026-12-02_0003_DSC_0003.JPG",
            "2026-12-02/2026-12-02_0003_DSC_0003.NEF",
            "imai-checksums.csv",
            "imai-imports.json",
        ]
    );
    assert_eq!(
        work["2026-12-01/2026-12-01_0001_DSC_0001.NEF"],
        before["DCIM/100NZ8__/DSC_0001.NEF"]
    );
    let backup = tree(s.plan.backup.as_ref().unwrap());
    assert_eq!(
        backup["2026-12-02/2026-12-02_0003_DSC_0003.NEF"],
        before["DCIM/100NZ8__/DSC_0003.NEF"]
    );
    assert_eq!(tree(&s.card), before);
}

#[test]
fn a_second_import_skips_what_is_already_there_by_hash() {
    let s = setup(false);
    let before = tree(&s.card);
    let stop = AtomicBool::new(false);
    import(&s.plan, &s.files, &date_of, &mut |_| {}, &stop).unwrap();

    // The camera adds a photo, and reuses a name for a different picture (counter reset).
    let dir = s.card.join("DCIM/100NZ8__");
    fs::write(dir.join("DSC_0004.NEF"), vec![7u8; 600]).unwrap();
    let mut files = card_files(&s.card);
    files.sort_by(|a, b| a.path.cmp(&b.path));
    let r = import(&s.plan, &files, &date_of, &mut |_| {}, &stop).unwrap();
    assert!(r.all_verified(), "{r:?}");
    assert_eq!((r.imported, r.skipped), (1, 5));
    // Sequence numbers are never reused.
    assert!(
        tree(&s.plan.working).contains_key("2026-12-01/2026-12-01_0004_DSC_0004.NEF"),
        "{:?}",
        tree(&s.plan.working).keys().collect::<Vec<_>>()
    );

    // Same name and size, different bytes: not skipped.
    let same_size = fs::metadata(dir.join("DSC_0002.NEF")).unwrap().len() as usize;
    fs::write(dir.join("DSC_0002.NEF"), vec![9u8; same_size]).unwrap();
    let files = card_files(&s.card);
    let r = import(&s.plan, &files, &date_of, &mut |_| {}, &stop).unwrap();
    assert_eq!((r.imported, r.skipped), (1, 5));
    let _ = before;
}

fn card_files(root: &Path) -> Vec<ImportFile> {
    let dir = root.join("DCIM/100NZ8__");
    fs::read_dir(&dir)
        .unwrap()
        .map(|e| {
            let p = e.unwrap().path();
            ImportFile {
                kind: imai_cull::import::FileKind::Photo,
                bytes: fs::metadata(&p).unwrap().len(),
                path: p,
            }
        })
        .collect()
}

#[test]
fn a_card_pulled_out_part_way_loses_nothing_already_copied() {
    let s = setup(false);
    let stop = AtomicBool::new(false);
    // The third file vanishes, as if the card were pulled.
    fs::remove_file(&s.files[2].path).unwrap();
    let r = import(&s.plan, &s.files, &date_of, &mut |_| {}, &stop).unwrap();
    assert!(!r.all_verified());
    assert_eq!(r.failed.len(), 1);
    assert_eq!(r.imported, 4);
    // The record lists exactly what was copied; a retry with the file back imports only it.
    fs::write(&s.files[2].path, vec![1u8; s.files[2].bytes as usize]).unwrap();
    let r = import(&s.plan, &s.files, &date_of, &mut |_| {}, &stop).unwrap();
    assert_eq!((r.imported, r.skipped), (1, 4));
    assert!(
        !tree(&s.plan.working)
            .keys()
            .any(|k| k.contains(".imai-tmp-"))
    );
}

#[test]
fn stopping_ends_after_the_current_file_and_bad_setups_are_refused() {
    let s = setup(false);
    let stop = AtomicBool::new(true);
    let r = import(&s.plan, &s.files, &date_of, &mut |_| {}, &stop).unwrap();
    assert!(r.stopped && r.imported == 0);

    let mut inside = s.plan.clone();
    inside.working = s.card.join("Imported");
    assert!(
        import(
            &inside,
            &s.files,
            &date_of,
            &mut |_| {},
            &AtomicBool::new(false)
        )
        .is_err()
    );
    assert!(!s.card.join("Imported").exists());

    let mut bad = s.plan.clone();
    bad.template = "{date}".into();
    assert!(
        import(
            &bad,
            &s.files,
            &date_of,
            &mut |_| {},
            &AtomicBool::new(false)
        )
        .is_err()
    );
}

#[test]
fn without_a_capture_date_the_file_date_is_used() {
    let s = setup(false);
    let mut plan = s.plan.clone();
    plan.date_folders = false;
    plan.template = "{name}_{seq}".into();
    let r = import(
        &plan,
        &s.files,
        &|_| None,
        &mut |_| {},
        &AtomicBool::new(false),
    )
    .unwrap();
    assert!(r.all_verified());
    assert!(tree(&plan.working).contains_key("DSC_0001_0001.NEF"));
}

/// A different file already has the planned name in the working folder: the copy is numbered,
/// and the backup gets the same name, so the two folders match.
#[test]
fn a_numbered_working_copy_is_backed_up_under_the_same_name() {
    let s = setup(true);
    let taken = s.plan.working.join("2026-12-01");
    fs::create_dir_all(&taken).unwrap();
    fs::write(
        taken.join("2026-12-01_0002_DSC_0002.NEF"),
        b"someone else's file",
    )
    .unwrap();
    let stop = AtomicBool::new(false);
    let r = import(&s.plan, &s.files, &date_of, &mut |_| {}, &stop).unwrap();
    assert_eq!((r.imported, r.backed_up), (5, 5), "{r:?}");
    let work = tree(&s.plan.working);
    let backup = tree(s.plan.backup.as_ref().unwrap());
    let numbered = "2026-12-01/2026-12-01_0002_DSC_0002-2.NEF";
    assert!(work.contains_key(numbered), "{:?}", work.keys());
    assert_eq!(
        backup.get(numbered),
        work.get(numbered),
        "{:?}",
        backup.keys()
    );
    assert!(!backup.contains_key("2026-12-01/2026-12-01_0002_DSC_0002.NEF"));
}

/// Everything on the card is copied: videos and other files into folders of their own, the photos
/// numbered without gaps; and nothing twice.
#[test]
fn videos_and_other_files_go_to_their_own_folders() {
    use imai_cull::import::FileKind::{Other, Photo, Video};
    let t = tempfile::tempdir().unwrap();
    let dcim = t.path().join("card/DCIM");
    std::fs::create_dir_all(dcim.join("b")).unwrap();
    let files: Vec<ImportFile> = [
        ("A.MOV", Video, "film"),
        ("B.NEF", Photo, "one"),
        ("B.MOV", Video, "another film"),
        ("C.DAT", Other, ""),
        ("D.NEF", Photo, "two"),
        ("b/C.DAT", Other, "same name, other file"),
    ]
    .into_iter()
    .map(|(name, kind, body)| {
        let path = dcim.join(name);
        std::fs::write(&path, body).unwrap();
        ImportFile {
            kind,
            path,
            bytes: body.len() as u64,
        }
    })
    .collect();
    let plan = ImportPlan {
        card: t.path().join("card"),
        working: t.path().join("Work"),
        backup: Some(t.path().join("Backup")),
        template: "{seq}_{name}".into(),
        date_folders: false,
    };
    let stop = std::sync::atomic::AtomicBool::new(false);
    let run = || import(&plan, &files, &|_| None, &mut |_| {}, &stop).unwrap();
    let r = run();
    assert!(r.all_verified(), "{r:?}");
    assert_eq!((r.imported, r.videos, r.others, r.backed_up), (6, 2, 2, 6));
    assert_eq!(r.photo_folders.iter().collect::<Vec<_>>(), [""]);
    for root in [&plan.working, plan.backup.as_ref().unwrap()] {
        for (name, body) in [
            ("0001_B.NEF", "one"),
            ("0002_D.NEF", "two"),
            ("Videos/0003_A.MOV", "film"),
            ("Videos/0004_B.MOV", "another film"),
            ("Others/C.DAT", ""),
        ] {
            assert_eq!(
                std::fs::read_to_string(root.join(name)).unwrap(),
                body,
                "{name}"
            );
        }
        assert_eq!(std::fs::read_dir(root.join("Others")).unwrap().count(), 2);
    }
    let again = run();
    assert_eq!((again.imported, again.skipped), (0, 6));
    assert_eq!(again.photo_folders, r.photo_folders);
}

/// Everything on the card, as it is there: same names, same folders, nothing left out.
#[test]
fn a_card_is_backed_up_as_it_is_and_again_only_what_is_new() {
    let s = setup(false);
    let odd = s.card.join("PRIVATE/M4ROOT/CLIP.MP4");
    fs::create_dir_all(odd.parent().unwrap()).unwrap();
    fs::write(&odd, b"a video").unwrap();
    let mut files = s.files.clone();
    files.push(ImportFile {
        kind: imai_cull::import::FileKind::Video,
        path: odd,
        bytes: 7,
    });
    let before = tree(&s.card);
    let plan = BackupPlan {
        card: s.card.clone(),
        into: s.card.with_file_name("Cards"),
    };
    let run = |files: &[ImportFile], stop: bool| {
        let mut came = Vec::new();
        let r = back_up(
            &plan,
            files,
            &date_of,
            &mut |_| {},
            &mut |p: &Path| came.push(p.to_path_buf()),
            &AtomicBool::new(stop),
            None,
        )
        .unwrap();
        (r, came)
    };
    let (r, _) = run(&files, true);
    assert!(r.stopped && r.imported == 0);
    // Part of it, as if stopped; then the rest.
    let (r, came) = run(&files[..3], false);
    assert_eq!((r.imported, r.skipped, came.len()), (3, 0, 3));
    let (r, came) = run(&files, false);
    assert_eq!((r.imported, r.skipped, r.videos), (3, 3, 1));
    assert_eq!(came.len(), 5, "every photo that is there now, old or new");
    assert!(
        came.iter()
            .all(|p| p.starts_with(&plan.into) && p.is_file())
    );
    assert_eq!(
        r.photo_folders.iter().collect::<Vec<_>>(),
        ["Card 2026-12-01"]
    );
    let there = tree(&plan.into.join("Card 2026-12-01"));
    for (rel, bytes) in &before {
        assert_eq!(there.get(rel), Some(bytes), "{rel}");
    }
    assert_eq!(tree(&s.card), before, "the card is never changed");
}

/// The camera's numbers start again at 0001: another photo of that name is there already.
#[test]
fn a_backup_never_replaces_another_photo_and_keeps_pairs_together() {
    let s = setup(false);
    let before = tree(&s.card);
    let plan = BackupPlan {
        card: s.card.clone(),
        into: s.card.with_file_name("Cards"),
    };
    let dir = plan.into.join("Card 2026-12-01/DCIM/100NZ8__");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("DSC_0001.JPG"), b"another photo").unwrap();
    fs::write(dir.join("DSC_0001.NEF"), b"another RAW").unwrap();
    for (imported, skipped) in [(5, 0), (0, 5)] {
        let r = back_up(
            &plan,
            &s.files,
            &date_of,
            &mut |_| {},
            &mut |_| {},
            &AtomicBool::new(false),
            None,
        )
        .unwrap();
        assert!(r.failed.is_empty(), "{:?}", r.failed);
        assert_eq!((r.imported, r.skipped), (imported, skipped));
    }
    assert_eq!(
        fs::read(dir.join("DSC_0001.JPG")).unwrap(),
        b"another photo"
    );
    assert_eq!(fs::read(dir.join("DSC_0001.NEF")).unwrap(), b"another RAW");
    let names: Vec<String> = tree(&dir)
        .into_keys()
        .filter(|n| n.contains("0001"))
        .collect();
    assert_eq!(names.len(), 4, "{names:?}");
    assert_eq!(tree(&s.card), before);
    // Never into the card itself.
    let bad = BackupPlan {
        into: s.card.join("DCIM"),
        ..plan
    };
    let stop = AtomicBool::new(false);
    assert!(
        back_up(
            &bad,
            &s.files,
            &date_of,
            &mut |_| {},
            &mut |_| {},
            &stop,
            None
        )
        .is_err()
    );
    assert_eq!(tree(&s.card), before);
}
