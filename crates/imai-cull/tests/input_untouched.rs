// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! The standing data-safety test: after every writer operation, successful or refused, the
//! input folder is byte-identical (same files, same bytes, same sizes and modification times).

// Test helpers may unwrap; CLAUDE.md bans it outside tests only.
#![allow(clippy::unwrap_used, clippy::cast_possible_truncation)]

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use imai_cull::{CullError, GuardedWriter};

#[derive(Debug, PartialEq, Eq)]
struct Entry {
    bytes: Option<Vec<u8>>, // None for folders
    modified: SystemTime,
}

/// Every file and folder under `root`, with contents and modification time.
fn snapshot(root: &Path) -> BTreeMap<PathBuf, Entry> {
    fn walk(root: &Path, dir: &Path, out: &mut BTreeMap<PathBuf, Entry>) {
        for e in fs::read_dir(dir).unwrap() {
            let e = e.unwrap();
            let p = e.path();
            let meta = fs::symlink_metadata(&p).unwrap();
            let rel = p.strip_prefix(root).unwrap().to_path_buf();
            if meta.is_dir() {
                out.insert(
                    rel,
                    Entry {
                        bytes: None,
                        modified: meta.modified().unwrap(),
                    },
                );
                walk(root, &p, out);
            } else {
                out.insert(
                    rel,
                    Entry {
                        bytes: Some(fs::read(&p).unwrap()),
                        modified: meta.modified().unwrap(),
                    },
                );
            }
        }
    }
    let mut out = BTreeMap::new();
    let meta = fs::metadata(root).unwrap();
    out.insert(
        PathBuf::new(),
        Entry {
            bytes: None,
            modified: meta.modified().unwrap(),
        },
    );
    walk(root, root, &mut out);
    out
}

/// A fake card: DCIM folder with RAW-like files of different sizes.
fn make_card(root: &Path) {
    let dcim = root.join("DCIM").join("100NZ8__");
    fs::create_dir_all(&dcim).unwrap();
    for i in 0..5u8 {
        let body: Vec<u8> = (0..(1000 + usize::from(i) * 777))
            .map(|n| (n % 251) as u8 ^ i)
            .collect();
        fs::write(dcim.join(format!("DSC_000{i}.NEF")), body).unwrap();
    }
    fs::write(dcim.join("DSC_0000.JPG"), b"\xFF\xD8\xFF fake jpeg").unwrap();
    fs::write(root.join("empty.bin"), b"").unwrap();
}

struct Fixture {
    _tmp: tempfile::TempDir,
    input: PathBuf,
    output: PathBuf,
}

fn fixture() -> Fixture {
    let tmp = tempfile::tempdir().unwrap();
    let input = tmp.path().join("card");
    let output = tmp.path().join("culled");
    make_card(&input);
    Fixture {
        _tmp: tmp,
        input,
        output,
    }
}

#[test]
fn copies_leave_the_input_byte_identical() {
    let f = fixture();
    let before = snapshot(&f.input);
    let w = GuardedWriter::new(&f.input, &f.output).unwrap();

    let src = f.input.join("DCIM/100NZ8__/DSC_0003.NEF");
    let out = w.copy_file(&src, Path::new("Picks/DSC_0003.NEF")).unwrap();
    assert_eq!(fs::read(&out.final_path).unwrap(), fs::read(&src).unwrap());
    w.copy_file(&f.input.join("empty.bin"), Path::new("empty.bin"))
        .unwrap();
    w.write_bytes(Path::new("Picks/DSC_0003.xmp"), b"<x:xmpmeta/>")
        .unwrap();

    assert_eq!(snapshot(&f.input), before);
}

#[test]
fn never_overwrites_and_leaves_no_temp_files() {
    let f = fixture();
    let before = snapshot(&f.input);
    let w = GuardedWriter::new(&f.input, &f.output).unwrap();
    let src = f.input.join("DCIM/100NZ8__/DSC_0001.NEF");
    w.copy_file(&src, Path::new("Picks/a.NEF")).unwrap();
    let err = w
        .write_bytes(Path::new("Picks/a.NEF"), b"other")
        .unwrap_err();
    assert!(matches!(err, CullError::Exists(_)), "{err}");
    assert_eq!(
        fs::read(f.output.join("Picks/a.NEF")).unwrap(),
        fs::read(&src).unwrap()
    );

    let names: Vec<_> = fs::read_dir(f.output.join("Picks"))
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(names, vec!["a.NEF".to_string()], "no temporary files left");
    assert_eq!(snapshot(&f.input), before);
}

#[test]
fn refuses_output_inside_input_and_input_inside_output() {
    let f = fixture();
    let before = snapshot(&f.input);
    for out in [
        f.input.clone(),
        f.input.join("Picks"),
        f.input.join("DCIM/new/deeper"),
    ] {
        let err = GuardedWriter::new(&f.input, &out).unwrap_err();
        assert!(matches!(err, CullError::Overlap { .. }), "{err}");
    }
    let parent = f.input.parent().unwrap();
    assert!(matches!(
        GuardedWriter::new(&f.input, parent),
        Err(CullError::Overlap { .. })
    ));
    assert_eq!(
        snapshot(&f.input),
        before,
        "refused writers created nothing in the input"
    );
}

#[test]
fn refuses_escaping_destinations() {
    let f = fixture();
    let before = snapshot(&f.input);
    let w = GuardedWriter::new(&f.input, &f.output).unwrap();
    // `sub/C:evil.NEF`: on Windows, joining this component replaced the whole output path with
    // a drive-relative one, so the write landed in drive C's current folder.
    for bad in [
        "../card/evil.NEF",
        "Picks/../../card/evil.NEF",
        "",
        ".",
        "Picks/C:evil.NEF",
        "Picks/evil.NEF:stream",
        "Picks/NUL",
        "Picks/evil.NEF.",
    ] {
        let err = w.write_bytes(Path::new(bad), b"x").unwrap_err();
        assert!(
            matches!(err, CullError::BadDestination(_)),
            "{bad:?}: {err}"
        );
    }
    assert!(!f.output.join("Picks").exists(), "nothing was created");
    let abs = f.input.join("evil.NEF");
    assert!(matches!(
        w.write_bytes(&abs, b"x"),
        Err(CullError::BadDestination(_))
    ));
    assert_eq!(snapshot(&f.input), before);
}

#[test]
fn failed_copy_of_missing_source_writes_nothing() {
    let f = fixture();
    let before = snapshot(&f.input);
    let w = GuardedWriter::new(&f.input, &f.output).unwrap();
    let err = w
        .copy_file(&f.input.join("missing.NEF"), Path::new("Picks/m.NEF"))
        .unwrap_err();
    assert!(matches!(err, CullError::Io { .. }), "{err}");
    assert!(!f.output.join("Picks").exists());
    assert_eq!(snapshot(&f.input), before);
}

#[cfg(unix)]
#[test]
fn refuses_symlinks_that_point_into_the_input() {
    let f = fixture();
    let w = GuardedWriter::new(&f.input, &f.output).unwrap();
    std::os::unix::fs::symlink(&f.input, f.output.join("sneaky")).unwrap();
    let before = snapshot(&f.input);
    let err = w
        .write_bytes(Path::new("sneaky/evil.NEF"), b"x")
        .unwrap_err();
    assert!(matches!(err, CullError::Escapes(_)), "{err}");
    let err = w
        .write_bytes(Path::new("sneaky/DCIM/new/evil.NEF"), b"x")
        .unwrap_err();
    assert!(matches!(err, CullError::Escapes(_)), "{err}");
    assert_eq!(snapshot(&f.input), before);
}

#[cfg(unix)]
#[test]
fn never_writes_through_a_symlink_at_the_destination_name() {
    let f = fixture();
    let w = GuardedWriter::new(&f.input, &f.output).unwrap();
    let picks = f.output.join("Picks");
    fs::create_dir(&picks).unwrap();
    // One link to an input file, one dangling link to a name inside the input.
    std::os::unix::fs::symlink(
        f.input.join("DCIM/100NZ8__/DSC_0002.NEF"),
        picks.join("a.NEF"),
    )
    .unwrap();
    std::os::unix::fs::symlink(f.input.join("DCIM/new.NEF"), picks.join("b.NEF")).unwrap();
    let before = snapshot(&f.input);
    for dest in ["Picks/a.NEF", "Picks/b.NEF"] {
        let err = w.write_bytes(Path::new(dest), b"evil").unwrap_err();
        assert!(matches!(err, CullError::Exists(_)), "{dest}: {err}");
        let err = w
            .copy_file(&f.input.join("empty.bin"), Path::new(dest))
            .unwrap_err();
        assert!(matches!(err, CullError::Exists(_)), "{dest}: {err}");
    }
    assert!(
        fs::symlink_metadata(picks.join("b.NEF"))
            .unwrap()
            .is_symlink()
    );
    assert_eq!(snapshot(&f.input), before);
}

#[cfg(unix)]
#[test]
fn refuses_output_that_is_a_symlink_to_the_input() {
    let f = fixture();
    let link = f.input.parent().unwrap().join("link-to-card");
    std::os::unix::fs::symlink(&f.input, &link).unwrap();
    let before = snapshot(&f.input);
    assert!(matches!(
        GuardedWriter::new(&f.input, &link),
        Err(CullError::Overlap { .. })
    ));
    assert!(matches!(
        GuardedWriter::new(&f.input, &link.join("Picks")),
        Err(CullError::Overlap { .. })
    ));
    assert_eq!(snapshot(&f.input), before);
}

/// On a case-insensitive file system (Windows, and FAT/exFAT cards anywhere) `CARD` is the
/// input folder `card`, and must be refused. On a case-sensitive one it is a different folder.
#[test]
fn refuses_a_case_variant_of_the_input_where_names_ignore_case() {
    let f = fixture();
    let before = snapshot(&f.input);
    let variant = f.input.parent().unwrap().join("CARD");
    let ignores_case = variant.exists();
    for out in [
        variant.clone(),
        variant.join("Picks"),
        variant.join("dcim").join("new"),
    ] {
        let result = GuardedWriter::new(&f.input, &out);
        if ignores_case {
            assert!(
                matches!(result, Err(CullError::Overlap { .. })),
                "{}: {result:?}",
                out.display()
            );
        } else {
            assert!(result.is_ok(), "{}: {result:?}", out.display());
        }
    }
    assert_eq!(snapshot(&f.input), before);
}

/// The same folder reached through a second path (a bind mount here; a case-variant name on
/// FAT/exFAT cards behaves the same) must count as the input. Needs root, so it is ignored by
/// default; run with `sudo -E cargo test -p imai-cull --test input_untouched -- --ignored`.
#[cfg(target_os = "linux")]
#[test]
#[ignore = "needs root to bind-mount"]
fn refuses_output_through_a_bind_mount_of_the_input() {
    use std::process::Command;
    struct Unmount(PathBuf);
    impl Drop for Unmount {
        fn drop(&mut self) {
            let _ = Command::new("umount").arg(&self.0).status();
        }
    }
    let f = fixture();
    let view = f.input.parent().unwrap().join("view");
    fs::create_dir(&view).unwrap();
    let ok = Command::new("mount")
        .arg("--bind")
        .arg(&f.input)
        .arg(&view)
        .status()
        .is_ok_and(|s| s.success());
    assert!(ok, "bind mount failed (not root?)");
    let _guard = Unmount(view.clone());
    // A leftover-looking temporary name in the card: never Imai's to clean up.
    fs::write(f.input.join(".imai-tmp-not-ours"), b"card data").unwrap();

    let before = snapshot(&f.input);
    for out in [view.clone(), view.join("Picks"), view.join("DCIM/new")] {
        let err = GuardedWriter::new(&f.input, &out).unwrap_err();
        assert!(matches!(err, CullError::Overlap { .. }), "{err}");
    }
    // A bind mount of the input inside a good output folder.
    let w = GuardedWriter::new(&f.input, &f.output).unwrap();
    let inner = f.output.join("mnt");
    fs::create_dir(&inner).unwrap();
    assert!(
        Command::new("mount")
            .arg("--bind")
            .arg(&f.input)
            .arg(&inner)
            .status()
            .unwrap()
            .success()
    );
    let _guard2 = Unmount(inner.clone());
    for dest in ["mnt/evil.NEF", "mnt/DCIM/evil.NEF", "mnt/DCIM/new/evil.NEF"] {
        let err = w.write_bytes(Path::new(dest), b"x").unwrap_err();
        assert!(matches!(err, CullError::Escapes(_)), "{dest}: {err}");
    }
    // Cleaning stale temporary files does not walk into the mounted card.
    w.clean_stale_temps(std::time::Duration::ZERO);
    assert_eq!(snapshot(&f.input), before);
}

/// Part 3 write paths: a save with the checksum list, an already-saved keeper, a conflict, and
/// a resumed save. The card stays byte-identical throughout.
#[test]
fn saving_resuming_and_the_checksum_list_leave_the_input_byte_identical() {
    use imai_cull::{Job, save_keepers};
    let f = fixture();
    let before = snapshot(&f.input);
    let w = GuardedWriter::new(&f.input, &f.output).unwrap();
    let jobs: Vec<Job> = (0..5)
        .map(|i| Job {
            src: f.input.join(format!("DCIM/100NZ8__/DSC_000{i}.NEF")),
            dest: PathBuf::from(format!("Picks/DSC_000{i}.NEF")),
        })
        .collect();

    // An interrupted save: stopped after two keepers.
    let mut n = 0;
    let first = save_keepers(&w, &jobs, || {
        n += 1;
        n > 2
    });
    assert_eq!((first.copied.len(), first.not_attempted.len()), (2, 3));
    assert_eq!(snapshot(&f.input), before);

    // Resume: the two already there count as saved, the other three are copied.
    let second = save_keepers(&w, &jobs, || false);
    assert_eq!((second.already_saved.len(), second.copied.len()), (2, 3));
    assert!(second.failed.is_empty() && second.conflicts.is_empty());
    let list = fs::read_to_string(f.output.join("imai-checksums.csv")).unwrap();
    assert_eq!(list.lines().count(), 1 + 5, "{list}");
    assert!(list.starts_with("path,bytes,xxh3_128,verified,written_utc\n"));
    assert!(list.contains("Picks/DSC_0004.NEF,"));

    // A different file under a keeper's name is a conflict and stays untouched.
    let mut other = fs::read(&jobs[0].src).unwrap();
    other[10] ^= 0xFF;
    w.write_bytes(Path::new("Other/DSC_0000.NEF"), &other)
        .unwrap();
    let clash = Job {
        src: jobs[0].src.clone(),
        dest: PathBuf::from("Other/DSC_0000.NEF"),
    };
    let third = save_keepers(&w, std::slice::from_ref(&clash), || false);
    assert_eq!(third.conflicts, vec![clash]);
    assert_eq!(
        fs::read(f.output.join("Other/DSC_0000.NEF")).unwrap(),
        other
    );
    assert_eq!(
        fs::read_to_string(f.output.join("imai-checksums.csv"))
            .unwrap()
            .lines()
            .count(),
        6,
        "nothing appended for a conflict"
    );

    assert_eq!(snapshot(&f.input), before);
}

/// The checksum list is appended in place, so a link at its name would change the linked file:
/// a symlink or a hard link to a card file is refused and the card stays byte-identical.
#[cfg(unix)]
#[test]
fn the_checksum_list_never_appends_through_a_link() {
    use imai_cull::{Job, save_keepers};
    let f = fixture();
    let before = snapshot(&f.input);
    let w = GuardedWriter::new(&f.input, &f.output).unwrap();
    let card_file = f.input.join("DCIM/100NZ8__/DSC_0001.NEF");
    let list = f.output.join("imai-checksums.csv");
    let job = Job {
        src: f.input.join("DCIM/100NZ8__/DSC_0000.NEF"),
        dest: PathBuf::from("Picks/DSC_0000.NEF"),
    };

    std::os::unix::fs::symlink(&card_file, &list).unwrap();
    let r = save_keepers(&w, std::slice::from_ref(&job), || false);
    assert_eq!(r.copied.len(), 1);
    assert!(
        matches!(r.checksum_error, Some(CullError::Escapes(_))),
        "{:?}",
        r.checksum_error
    );
    assert_eq!(snapshot(&f.input), before);
    fs::remove_file(&list).unwrap();

    // Same file system in this test, so a hard link is possible.
    fs::hard_link(&card_file, &list).unwrap();
    let err = w.append_checksums(&r.copied).unwrap_err();
    assert!(matches!(err, CullError::Escapes(_)), "{err}");
    assert_eq!(snapshot(&f.input), before);
}

/// Copies that fail part-way (a copy that does not verify, a full drive) and a copy begun but
/// never finished leave the card byte-identical, like successful ones.
#[test]
fn failed_and_abandoned_copies_leave_the_input_byte_identical() {
    use imai_cull::Begun;
    use imai_cull::writer::hooks::{self, Stage};
    let f = fixture();
    let before = snapshot(&f.input);
    let w = GuardedWriter::new(&f.input, &f.output).unwrap();
    let src = f.input.join("DCIM/100NZ8__/DSC_0002.NEF");

    hooks::set(|stage| {
        if let Stage::BeforeVerify { tmp } = stage {
            let mut b = fs::read(tmp)?;
            b[0] ^= 0xFF;
            fs::write(tmp, b)?;
        }
        Ok(())
    });
    let err = w.copy_file(&src, Path::new("Picks/a.NEF")).unwrap_err();
    assert!(matches!(err, CullError::VerifyMismatch { .. }), "{err}");

    hooks::set(|stage| match stage {
        Stage::Copying { .. } => Err(std::io::Error::new(
            std::io::ErrorKind::StorageFull,
            "simulated",
        )),
        Stage::BeforeVerify { .. } => Ok(()),
    });
    let err = w.copy_file(&src, Path::new("Picks/b.NEF")).unwrap_err();
    assert!(matches!(err, CullError::Io { .. }), "{err}");
    hooks::clear();

    let Begun::Pending(p) = w.begin_copy(&src, Path::new("Picks/c.NEF")).unwrap() else {
        panic!("nothing was there, so the copy is pending");
    };
    drop(p);
    let left: Vec<_> = fs::read_dir(f.output.join("Picks")).unwrap().collect();
    assert!(left.is_empty(), "no final or temporary files: {left:?}");
    assert_eq!(snapshot(&f.input), before);
}

#[test]
fn replacing_and_removing_own_files_leave_the_input_byte_identical() {
    let f = fixture();
    let before = snapshot(&f.input);
    let w = GuardedWriter::new(&f.input, &f.output).unwrap();
    let dest = Path::new("Picks/DSC_0001.xmp");

    // Create, replace with the right hash, refuse with a wrong one or when it must be new.
    let (_, h1) = w.replace_own(dest, b"one", None).unwrap();
    assert!(matches!(
        w.replace_own(dest, b"x", None),
        Err(CullError::Exists(_))
    ));
    let (_, h2) = w.replace_own(dest, b"two", Some(h1)).unwrap();
    assert!(matches!(
        w.replace_own(dest, b"three", Some(h1)),
        Err(CullError::NotOwn(_))
    ));
    assert_eq!(fs::read(f.output.join(dest)).unwrap(), b"two");

    // A file changed by someone else is not removed; Imai's own is.
    fs::write(f.output.join("Picks/other.NEF"), b"user's file").unwrap();
    let other = xxhash_rust::xxh3::xxh3_128(b"something else");
    assert!(matches!(
        w.remove_own(Path::new("Picks/other.NEF"), other),
        Err(CullError::NotOwn(_))
    ));
    assert!(f.output.join("Picks/other.NEF").exists());
    w.remove_own(dest, h2).unwrap();
    assert!(!f.output.join(dest).exists());
    // Already gone counts as removed.
    w.remove_own(dest, h2).unwrap();

    // Never reaches the input, even with a matching hash.
    let card = f.input.join("DCIM/100NZ8__/DSC_0002.NEF");
    let card_hash = xxhash_rust::xxh3::xxh3_128(&fs::read(&card).unwrap());
    assert!(
        w.remove_own(Path::new("../card/DCIM/100NZ8__/DSC_0002.NEF"), card_hash)
            .is_err()
    );
    assert!(
        w.replace_own(Path::new("../card/empty.bin"), b"x", None)
            .is_err()
    );

    assert_eq!(snapshot(&f.input), before);
}

#[cfg(unix)]
#[test]
fn removing_through_a_link_into_the_input_is_refused() {
    let f = fixture();
    fs::create_dir(f.input.join("DCIM/EMPTY")).unwrap();
    let before = snapshot(&f.input);
    let w = GuardedWriter::new(&f.input, &f.output).unwrap();
    fs::create_dir_all(f.output.join("Picks")).unwrap();
    let card = f.input.join("DCIM/100NZ8__/DSC_0002.NEF");
    let card_hash = xxhash_rust::xxh3::xxh3_128(&fs::read(&card).unwrap());
    // A link to the card's folder, and a link to a card file, inside the output.
    std::os::unix::fs::symlink(f.input.join("DCIM"), f.output.join("Picks/DCIM")).unwrap();
    std::os::unix::fs::symlink(&card, f.output.join("Picks/link.NEF")).unwrap();
    assert!(
        w.remove_own(Path::new("Picks/DCIM/100NZ8__/DSC_0002.NEF"), card_hash)
            .is_err()
    );
    assert!(matches!(
        w.remove_own(Path::new("Picks/link.NEF"), card_hash),
        Err(CullError::NotOwn(_))
    ));
    assert!(
        w.replace_own(Path::new("Picks/link.NEF"), b"x", Some(card_hash))
            .is_err()
    );
    // An empty folder of the card, reached through the link, and the link itself, stay.
    w.tidy_empty(Path::new("Picks/DCIM/EMPTY"));
    w.tidy_empty(Path::new("Picks/DCIM"));
    assert!(f.input.join("DCIM/EMPTY").is_dir());
    assert!(fs::symlink_metadata(f.output.join("Picks/DCIM")).is_ok());
    // A hard link to a card file is refused too (it has another name).
    if fs::hard_link(&card, f.output.join("Picks/hard.NEF")).is_ok() {
        assert!(matches!(
            w.remove_own(Path::new("Picks/hard.NEF"), card_hash),
            Err(CullError::NotOwn(_))
        ));
    }
    assert_eq!(snapshot(&f.input), before);
}

#[test]
fn culling_and_importing_leave_the_card_byte_identical() {
    use imai_cull::book::{Decision, Marks};
    use imai_cull::import::{FileKind, ImportFile, ImportPlan, import};
    use imai_cull::ledger::{Ledger, SessionSettings, Source};

    let f = fixture();
    let before = snapshot(&f.input);
    let w = GuardedWriter::new(&f.input, &f.output).unwrap();
    let settings = SessionSettings {
        copy_rejects: true,
        copy_jpegs: true,
        ..SessionSettings::default()
    };
    let mut ledger = Ledger::open(w.output_root(), settings).unwrap();
    let dcim = f.input.join("DCIM/100NZ8__");
    let src = Source {
        rel: "DCIM/100NZ8__/DSC_0000.NEF".into(),
        path: dcim.join("DSC_0000.NEF"),
        bytes: fs::metadata(dcim.join("DSC_0000.NEF")).unwrap().len(),
        captured: None,
        sidecars: vec![dcim.join("DSC_0000.JPG")],
    };
    for marks in [
        Marks {
            decision: Some(Decision::Pick),
            rating: 3,
            label: None,
        },
        Marks {
            decision: Some(Decision::Reject),
            rating: 3,
            label: None,
        },
        Marks::default(),
    ] {
        ledger.set_marks(&src, marks);
        let events = ledger.reconcile(&w, &src);
        assert!(events.iter().all(|e| !e.is_failure()), "{events:?}");
        ledger.save(&w).unwrap();
    }

    let tmp = tempfile::tempdir().unwrap();
    let plan = ImportPlan {
        card: f.input.clone(),
        working: tmp.path().join("work"),
        backup: Some(tmp.path().join("backup")),
        template: imai_cull::import::DEFAULT_TEMPLATE.into(),
        date_folders: true,
        free: imai_cull::space::free,
    };
    let files: Vec<ImportFile> = fs::read_dir(&dcim)
        .unwrap()
        .map(|e| {
            let p = e.unwrap().path();
            ImportFile {
                // Every way a file can go: by its last digit, one of each.
                kind: match p.file_stem().unwrap().to_string_lossy().as_bytes().last() {
                    Some(b'1') => FileKind::Video,
                    Some(b'2') => FileKind::Other,
                    _ => FileKind::Photo,
                },
                bytes: fs::metadata(&p).unwrap().len(),
                path: p,
            }
        })
        .collect();
    let stop = std::sync::atomic::AtomicBool::new(false);
    let r = import(
        &plan,
        &files,
        &|_| Some("2026-12-01".into()),
        &mut |_| {},
        &stop,
    )
    .unwrap();
    assert!(r.all_verified(), "{r:?}");
    assert_eq!(snapshot(&f.input), before);
}

#[test]
fn exporting_the_scorecard_writes_new_files_only_and_leaves_the_input_byte_identical() {
    use imai_cull::ledger::Event;
    use imai_cull::worker::{Command, CullWorker, Report, SaveMode};

    let f = fixture();
    let before = snapshot(&f.input);
    // A file the user keeps at that name is never touched.
    fs::create_dir_all(&f.output).unwrap();
    fs::write(f.output.join("imai-scorecard.csv"), b"the user's own").unwrap();
    let noop: std::sync::Arc<dyn Fn() + Send + Sync> = std::sync::Arc::new(|| {});
    let (worker, _) =
        CullWorker::start(&f.input, &f.output, SaveMode::Live, with_jpegs(), noop).unwrap();
    let card = imai_cull::scorecard::build(&[], 0);
    for _ in 0..2 {
        worker.send(Command::Export(vec![
            ("imai-scorecard.csv".to_owned(), card.to_csv().into_bytes()),
            ("imai-scorecard.json".to_owned(), card.to_json()),
        ]));
    }
    // Names that try to leave the output folder are refused.
    worker.send(Command::Export(vec![(
        "../escape.csv".to_owned(),
        b"x".to_vec(),
    )]));
    let reports = worker.finish();
    let exported: Vec<String> = reports
        .iter()
        .filter_map(|r| match r {
            Report::Event(Event::Exported { dest }) => Some(dest.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(
        exported,
        [
            "imai-scorecard-2.csv",
            "imai-scorecard.json",
            "imai-scorecard-3.csv",
            "imai-scorecard-2.json"
        ]
    );
    assert!(reports.iter().any(
        |r| matches!(r, Report::Event(Event::Failed { what, .. }) if what == "../escape.csv")
    ));
    assert_eq!(
        fs::read(f.output.join("imai-scorecard.csv")).unwrap(),
        b"the user's own"
    );
    assert!(!f.output.parent().unwrap().join("escape.csv").exists());
    assert_eq!(snapshot(&f.input), before);
}

/// Sorting picks into species folders, renaming the species, taking them out again, and the
/// refusals on the way.
#[test]
fn sorting_into_species_folders_leaves_the_card_byte_identical() {
    use imai_cull::book::{Decision, Marks};
    use imai_cull::ledger::{Event, Ledger, SORTED_SCHEMA_VERSION, Source};

    let f = fixture();
    let before = snapshot(&f.input);
    let w = GuardedWriter::new(&f.input, &f.output).unwrap();
    let mut ledger = Ledger::open(w.output_root(), with_jpegs()).unwrap();
    let dcim = f.input.join("DCIM/100NZ8__");
    let src = Source {
        rel: "DCIM/100NZ8__/DSC_0000.NEF".into(),
        path: dcim.join("DSC_0000.NEF"),
        bytes: fs::metadata(dcim.join("DSC_0000.NEF")).unwrap().len(),
        captured: None,
        sidecars: vec![dcim.join("DSC_0000.JPG")],
    };
    let id = src.id();
    let out = w.output_root().to_path_buf();
    let picked = |rating| Marks {
        decision: Some(Decision::Pick),
        rating,
        label: None,
    };
    let put = |l: &mut Ledger, folder: Option<&str>| {
        l.set_folder(&id, folder.map(Into::into));
        let events = l.reconcile(&w, &src);
        l.save(&w).unwrap();
        events
    };
    let there = |dir: &str| {
        ["DSC_0000.NEF", "DSC_0000.JPG", "DSC_0000.xmp"]
            .map(|n| out.join("Picks").join(dir).join(n).is_file())
    };
    ledger.set_marks(&src, picked(3));
    ledger.reconcile(&w, &src);
    assert_eq!(there("DCIM/100NZ8__"), [true; 3]);

    // Into a folder, to another, and the rating follows.
    for (to, from) in [
        ("Birds/Indian Pitta", "DCIM/100NZ8__"),
        ("Birds/Indian Roller", "Birds/Indian Pitta"),
    ] {
        let events = put(&mut ledger, Some(to));
        assert!(!events.iter().any(Event::is_failure), "{events:?}");
        assert_eq!((there(to), there(from)), ([true; 3], [false; 3]));
        assert_eq!(ledger.placed_in(&id).as_deref(), Some(to));
    }
    ledger.set_marks(&src, picked(5));
    ledger.reconcile(&w, &src);
    let xmp = out.join("Picks/Birds/Indian Roller/DSC_0000.xmp");
    assert!(fs::read_to_string(&xmp).unwrap().contains('5'));

    // An older Imai would forget the folders, so it must not open this session.
    let text = fs::read_to_string(out.join("imai-session.json")).unwrap();
    assert!(text.contains(&format!("\"schema_version\": {SORTED_SCHEMA_VERSION}")));
    let again = Ledger::open(&out, with_jpegs()).unwrap();
    assert_eq!(again.placed_in(&id).as_deref(), Some("Birds/Indian Roller"));

    // Edited in Lightroom since: it stays, with its edits.
    let ours = fs::read(&xmp).unwrap();
    fs::write(&xmp, "edited").unwrap();
    let events = put(&mut ledger, Some("Birds/Indian Pitta"));
    assert!(matches!(&events[0], Event::Left { .. }), "{events:?}");
    assert_eq!(there("Birds/Indian Roller"), [true; 3]);
    assert_eq!(there("Birds/Indian Pitta"), [false; 3]);
    assert_eq!(fs::read(&xmp).unwrap(), b"edited");
    fs::write(&xmp, ours).unwrap();

    // A folder that would leave the output is refused, and the copy stays.
    for bad in ["../../elsewhere", "/etc", "Birds/CON"] {
        let events = put(&mut ledger, Some(bad));
        assert!(events.iter().any(Event::is_failure), "{bad}: {events:?}");
        assert_eq!(there("Birds/Indian Roller"), [true; 3], "{bad}");
    }
    // Imai's own copy is moved, so the card need not be there.
    let gone = Source {
        path: f.input.join("no such folder/DSC_0000.NEF"),
        ..src.clone()
    };
    ledger.set_folder(&id, Some("Birds/Indian Pitta".into()));
    let events = ledger.reconcile(&w, &gone);
    assert!(!events.iter().any(Event::is_failure), "{events:?}");
    assert_eq!(there("Birds/Indian Pitta"), [true; 3]);

    // Back to the usual place, then unpicked: nothing of Imai's is left.
    put(&mut ledger, None);
    assert_eq!(there("DCIM/100NZ8__"), [true; 3]);
    ledger.set_marks(&src, Marks::default());
    ledger.reconcile(&w, &src);
    assert_eq!(there("DCIM/100NZ8__"), [false; 3]);
    assert_eq!(snapshot(&f.input), before);
}

/// The folder chooser makes and renames folders where the user puts keepers, and nowhere on the
/// card: not in it, not the card itself, not a folder that holds it.
#[test]
fn the_folder_chooser_changes_nothing_on_the_card() {
    let f = fixture();
    let before = snapshot(&f.input);
    let reading = [f.input.clone()];
    let dcim = f.input.join("DCIM");
    for parent in [&f.input, &dcim, &dcim.join("100NZ8__")] {
        let e = GuardedWriter::new_folder(parent, "Keepers", &reading).unwrap_err();
        assert!(matches!(e, CullError::ReadOnly(_)), "{e}");
    }
    let above = f.input.parent().unwrap();
    for dir in [&f.input, &dcim, &dcim.join("100NZ8__"), above] {
        let e = GuardedWriter::rename_folder(dir, "Other", &reading, &[]).unwrap_err();
        assert!(matches!(e, CullError::ReadOnly(_)), "{e}");
    }
    // A camera's folders are left alone even when the caller does not know of the card.
    assert!(GuardedWriter::new_folder(&dcim, "Keepers", &[]).is_err());
    assert!(GuardedWriter::rename_folder(&dcim, "Other", &[], &[]).is_err());
    assert_eq!(snapshot(&f.input), before);

    let made = GuardedWriter::new_folder(above, "Keepers", &reading).unwrap();
    GuardedWriter::rename_folder(&made, "Kabini", &reading, &[]).unwrap();
    assert!(above.join("Kabini").is_dir());
    assert_eq!(snapshot(&f.input), before);
}

/// The camera's JPEG is copied beside its RAW too, so the pair's own rules are tested.
fn with_jpegs() -> imai_cull::ledger::SessionSettings {
    imai_cull::ledger::SessionSettings {
        copy_jpegs: true,
        ..imai_cull::ledger::SessionSettings::default()
    }
}
