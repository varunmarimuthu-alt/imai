// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! Keeper copy safety (Part 3 addendum): every copy is verified before it gets its final name,
//! and every fault ends in a clear error with no file under the final name and no temporary
//! file left behind. Faults are injected with `imai_cull::writer::hooks` (the `test-hooks`
//! feature, test builds only).

#![allow(clippy::unwrap_used, clippy::cast_possible_truncation)]

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use imai_cull::writer::hooks::{self, Stage};
use imai_cull::{CopyStatus, CullError, GuardedWriter, Verified};

struct Setup {
    _tmp: tempfile::TempDir,
    src: PathBuf,
    out: PathBuf,
    w: GuardedWriter,
}

/// A source folder with one 3 MiB file (several copy chunks) and an output folder.
fn setup() -> Setup {
    let tmp = tempfile::tempdir().unwrap();
    let input = tmp.path().join("card");
    fs::create_dir_all(&input).unwrap();
    let src = input.join("DSC_8172.NEF");
    let body: Vec<u8> = (0..3 * 1024 * 1024u32)
        .map(|n| (n.wrapping_mul(2_654_435_761) >> 13) as u8)
        .collect();
    fs::write(&src, body).unwrap();
    let out = tmp.path().join("culled");
    let w = GuardedWriter::new(&input, &out).unwrap();
    Setup {
        _tmp: tmp,
        src,
        out,
        w,
    }
}

/// No temporary files anywhere under `dir`.
fn assert_no_temp_files(dir: &Path) {
    for e in fs::read_dir(dir).unwrap().flatten() {
        let p = e.path();
        assert!(
            !e.file_name().to_string_lossy().starts_with(".imai-tmp-"),
            "temporary file left: {}",
            p.display()
        );
        if p.is_dir() {
            assert_no_temp_files(&p);
        }
    }
}

/// Nothing under the final name, and no temporary files anywhere in the output.
fn assert_nothing_published(out: &Path, dest: &str) {
    assert!(!out.join(dest).exists(), "{dest} must not exist");
    assert_no_temp_files(out);
}

#[test]
fn a_verified_copy_matches_and_has_a_receipt() {
    let s = setup();
    let r =
        s.w.copy_file(&s.src, Path::new("Picks/DSC_8172.NEF"))
            .unwrap();
    assert_eq!(r.status, CopyStatus::Copied);
    assert_eq!(fs::read(&r.final_path).unwrap(), fs::read(&s.src).unwrap());
    assert_eq!(r.bytes, 3 * 1024 * 1024);
    assert_eq!(r.hash_hex().len(), 32);
    // On CI runners (ext4 on Linux, NTFS on Windows) the cache bypass must work.
    if std::env::var_os("CI").is_some() && cfg!(any(target_os = "linux", windows)) {
        assert_eq!(r.verified, Verified::FromDisk);
    }
    eprintln!("verified: {:?}", r.verified);
}

#[test]
fn a_byte_flipped_before_verifying_is_caught() {
    let s = setup();
    hooks::set(|stage| {
        if let Stage::BeforeVerify { tmp } = stage {
            let mut b = fs::read(tmp)?;
            b[1_500_000] ^= 0x01;
            fs::write(tmp, b)?;
        }
        Ok(())
    });
    let err = s.w.copy_file(&s.src, Path::new("Picks/a.NEF")).unwrap_err();
    hooks::clear();
    assert!(matches!(err, CullError::VerifyMismatch { .. }), "{err}");
    assert_nothing_published(&s.out, "Picks/a.NEF");
}

#[test]
fn a_source_shortened_mid_copy_is_refused() {
    let s = setup();
    hooks::set(|stage| {
        if let Stage::Copying { src, .. } = stage {
            let f = fs::OpenOptions::new().write(true).open(src)?;
            f.set_len(1024)?;
        }
        Ok(())
    });
    let err = s.w.copy_file(&s.src, Path::new("Picks/a.NEF")).unwrap_err();
    hooks::clear();
    assert!(matches!(err, CullError::SourceChanged(_)), "{err}");
    assert_nothing_published(&s.out, "Picks/a.NEF");
}

#[test]
fn a_source_deleted_mid_copy_is_refused() {
    let s = setup();
    hooks::set(|stage| {
        if let Stage::Copying { src, .. } = stage {
            fs::remove_file(src)?;
        }
        Ok(())
    });
    let err = s.w.copy_file(&s.src, Path::new("Picks/a.NEF")).unwrap_err();
    hooks::clear();
    assert!(
        matches!(err, CullError::SourceChanged(_) | CullError::Io { .. }),
        "{err}"
    );
    assert_nothing_published(&s.out, "Picks/a.NEF");
}

#[test]
fn a_full_destination_fails_cleanly() {
    let s = setup();
    hooks::set(|stage| match stage {
        Stage::Copying { .. } => Err(io::Error::new(
            io::ErrorKind::StorageFull,
            "no space left on device (simulated)",
        )),
        Stage::BeforeVerify { .. } => Ok(()),
    });
    let err = s.w.copy_file(&s.src, Path::new("Picks/a.NEF")).unwrap_err();
    hooks::clear();
    assert!(matches!(err, CullError::Io { .. }), "{err}");
    assert!(err.to_string().contains("no space"), "{err}");
    assert_nothing_published(&s.out, "Picks/a.NEF");
}

#[test]
fn the_destination_removed_mid_write_fails_cleanly() {
    let s = setup();
    hooks::set(|stage| {
        if let Stage::Copying { tmp, .. } = stage {
            fs::remove_file(tmp)?;
        }
        Ok(())
    });
    let err = s.w.copy_file(&s.src, Path::new("Picks/a.NEF")).unwrap_err();
    hooks::clear();
    assert!(matches!(err, CullError::Io { .. }), "{err}");
    assert_nothing_published(&s.out, "Picks/a.NEF");
}

#[cfg(unix)]
#[test]
fn a_read_only_destination_fails_cleanly() {
    use std::os::unix::fs::PermissionsExt as _;
    let s = setup();
    let picks = s.out.join("Picks");
    fs::create_dir(&picks).unwrap();
    fs::set_permissions(&picks, fs::Permissions::from_mode(0o555)).unwrap();
    // Root ignores folder permissions: nothing to test there.
    if fs::write(picks.join("probe"), b"x").is_ok() {
        eprintln!("running as root: read-only folders are writable; skipped");
        return;
    }
    let err = s.w.copy_file(&s.src, Path::new("Picks/a.NEF")).unwrap_err();
    fs::set_permissions(&picks, fs::Permissions::from_mode(0o755)).unwrap();
    assert!(matches!(err, CullError::Io { .. }), "{err}");
    assert_nothing_published(&s.out, "Picks/a.NEF");
}

#[test]
fn an_identical_file_counts_as_saved_and_a_different_one_is_refused() {
    let s = setup();
    let first = s.w.copy_file(&s.src, Path::new("Picks/a.NEF")).unwrap();
    let again = s.w.copy_file(&s.src, Path::new("Picks/a.NEF")).unwrap();
    assert_eq!(again.status, CopyStatus::AlreadySaved);
    assert_eq!(again.xxh3_128, first.xxh3_128);

    // Same size, one byte different: refused, and the file there is untouched.
    let mut other = fs::read(&s.src).unwrap();
    other[0] ^= 0xFF;
    s.w.write_bytes(Path::new("Picks/b.NEF"), &other).unwrap();
    let err = s.w.copy_file(&s.src, Path::new("Picks/b.NEF")).unwrap_err();
    assert!(matches!(err, CullError::Exists(_)), "{err}");
    assert_eq!(fs::read(s.out.join("Picks/b.NEF")).unwrap(), other);
}

#[test]
fn an_interrupted_save_stops_after_the_current_file_and_resumes() {
    use imai_cull::{Job, save_keepers};
    let s = setup();
    let card = s.src.parent().unwrap().to_path_buf();
    let jobs: Vec<Job> = (0..4)
        .map(|i| {
            let src = card.join(format!("DSC_{i}.NEF"));
            fs::write(&src, vec![u8::try_from(i).unwrap(); 200_000 + i * 1000]).unwrap();
            Job {
                src,
                dest: PathBuf::from(format!("Picks/DSC_{i}.NEF")),
            }
        })
        .collect();
    // The card "goes away" while the third keeper is copied.
    let mut copies = 0;
    hooks::set(move |stage| {
        if let Stage::Copying { .. } = stage {
            copies += 1;
            if copies == 3 {
                return Err(io::Error::new(io::ErrorKind::NotFound, "card removed"));
            }
        }
        Ok(())
    });
    let report = save_keepers(&s.w, &jobs, || false);
    hooks::clear();
    assert_eq!(report.copied.len(), 2);
    assert_eq!(report.failed.len(), 1);
    assert_eq!(report.failed[0].0, jobs[2]);
    assert_eq!(report.not_attempted, vec![jobs[3].clone()]);
    assert_eq!(report.not_copied().len(), 2);
    assert_nothing_published(&s.out, "Picks/DSC_2.NEF");

    let resumed = save_keepers(&s.w, &jobs, || false);
    assert_eq!((resumed.already_saved.len(), resumed.copied.len()), (2, 2));
    let list = fs::read_to_string(s.out.join("imai-checksums.csv")).unwrap();
    assert_eq!(list.lines().count(), 1 + 4, "one row per keeper:\n{list}");
}

/// A copy on a file system that lives in memory (tmpfs) is never reported as read back from
/// the drive.
#[cfg(target_os = "linux")]
#[test]
fn a_copy_in_memory_is_marked_verified_from_cache() {
    let shm = Path::new("/dev/shm");
    let Ok(tmp) = tempfile::tempdir_in(shm) else {
        eprintln!("no /dev/shm here; skipped");
        return;
    };
    let input = tmp.path().join("card");
    fs::create_dir(&input).unwrap();
    fs::write(input.join("a.NEF"), vec![7u8; 100_000]).unwrap();
    let w = GuardedWriter::new(&input, &tmp.path().join("out")).unwrap();
    let r = w
        .copy_file(&input.join("a.NEF"), Path::new("a.NEF"))
        .unwrap();
    assert_eq!(r.verified, Verified::CachedRead);
}

/// Regression: a checksum list whose last write was cut short (power lost, drive full) got the
/// next save's first row glued onto its partial line. The new rows now start on a line of their
/// own, and an empty list gets its header.
#[test]
fn the_checksum_list_starts_new_rows_on_a_new_line() {
    let s = setup();
    let list = s.out.join("imai-checksums.csv");
    s.w.write_bytes(
        Path::new("imai-checksums.csv"),
        b"path,bytes,xxh3_128,verified,written_utc\nPicks/x.NEF,12",
    )
    .unwrap();
    s.w.copy_file(&s.src, Path::new("Picks/a.NEF")).unwrap();
    let r = s.w.copy_file(&s.src, Path::new("Picks/b.NEF")).unwrap();
    s.w.append_checksums(std::slice::from_ref(&r)).unwrap();
    let text = fs::read_to_string(&list).unwrap();
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), 3, "{text}");
    assert_eq!(lines[1], "Picks/x.NEF,12");
    assert!(lines[2].starts_with("Picks/b.NEF,3145728,"), "{text}");

    // An empty list (created, then the write was lost) gets the header.
    fs::remove_file(&list).unwrap();
    s.w.write_bytes(Path::new("imai-checksums.csv"), b"")
        .unwrap();
    s.w.append_checksums(std::slice::from_ref(&r)).unwrap();
    let text = fs::read_to_string(&list).unwrap();
    assert!(
        text.starts_with("path,bytes,xxh3_128,verified,written_utc\nPicks/b.NEF,"),
        "{text}"
    );
}

/// Regression: a source rewritten in place mid-copy (same size, another program writing it)
/// produced a copy that verified, because it matched the mix of old and new bytes that was
/// read. A changed modification time now refuses it.
#[test]
fn a_source_rewritten_mid_copy_at_the_same_size_is_refused() {
    use std::io::{Seek as _, SeekFrom, Write as _};
    let s = setup();
    hooks::set(|stage| {
        if let Stage::Copying { src, .. } = stage {
            let mut f = fs::OpenOptions::new().write(true).open(src)?;
            f.seek(SeekFrom::Start(2 * 1024 * 1024))?;
            f.write_all(b"rewritten")?;
            let later = fs::metadata(src)?.modified()? + std::time::Duration::from_secs(10);
            f.set_modified(later)?;
        }
        Ok(())
    });
    let err = s.w.copy_file(&s.src, Path::new("Picks/a.NEF")).unwrap_err();
    hooks::clear();
    assert!(matches!(err, CullError::SourceChanged(_)), "{err}");
    assert_nothing_published(&s.out, "Picks/a.NEF");
}

/// Camera files are rarely a whole number of sectors long. The 3 MiB fixture above is, so it
/// could not catch a read-back that fails at an unaligned end of file (Windows unbuffered reads
/// must start on a sector boundary) and falls back to the cache. On CI the odd-sized copy must
/// be read back from the drive too.
#[test]
fn an_odd_sized_copy_is_read_back_from_the_drive() {
    let s = setup();
    let odd = s.src.with_file_name("DSC_8173.NEF");
    let mut body = fs::read(&s.src).unwrap();
    body.extend_from_slice(&[0x5A; 1234]);
    fs::write(&odd, &body).unwrap();
    let r = s.w.copy_file(&odd, Path::new("Picks/odd.NEF")).unwrap();
    assert_eq!(r.bytes, 3 * 1024 * 1024 + 1234);
    assert_eq!(fs::read(&r.final_path).unwrap(), body);
    if std::env::var_os("CI").is_some() && cfg!(any(target_os = "linux", windows)) {
        assert_eq!(r.verified, Verified::FromDisk);
    }
}
