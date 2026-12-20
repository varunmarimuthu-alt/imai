<!--
SPDX-FileCopyrightText: 2026 Varun Marimuthu
SPDX-License-Identifier: GPL-3.0-or-later
-->

# Part 3, keeper copy safety: independent audit

Scope: `crates/imai-cull` (`writer.rs`, `save.rs`, `lib.rs`, `tests/copy_safety.rs`,
`tests/input_untouched.rs`, `examples/verify_bench.rs`, `Cargo.toml`) and how `imai-app` uses it
(`session.rs`: `SaveTask`, `jobs_for`, `Summary`; `app.rs`: `start_jobs`, `finish_save`,
`summary_window`, `banners`). Requirements: WORKFLOW.md sections 1 and 4, the *Copy safety*
section of `docs/audits/part-3.md`, LOGGING.md, SECURITY.md, CLAUDE.md.

Audited at `13881af` (merge of Part 3 into `next`), on branch `rs/part-3-audit-copy`. Line
numbers in findings are at `13881af`, before the fixes.

## Findings

### High

**H1. Resume saving (or saving after a card swap) copies another card's photos in the keepers'
place.** `app.rs:1035-1046`, `viewer.rs:1182-1206`, `session.rs:233-269`.
The card watcher treats a card as back when its folder path exists again. A second card from the
same camera mounts at the same place with the same folder (`DCIM/100NZ8_`) and the same file
names. *Resume saving* then copies by path: `DSC_0412.NEF` from the wrong card is copied,
verified (against itself) and recorded in the session record as the keeper; the real keeper
stays only on the other card, while the summary says it was copied and verified. WORKFLOW.md
section 4 asks for the *same* card (name, size, capture time); nothing checked it.
**Fixed** (`63babf7`): before copying, the save's worker checks each keeper's original against
the size it had when the folder was read (`session::check_identity`); a missing or resized
original holds back that photo's jobs, sidecar included, lists them as not copied (*is this the
same card?*) and keeps them in the resume list. Test:
`session::tests::a_different_file_at_a_keepers_path_is_held_back`. Residual: capture time and
volume identity are not compared, so a different photo of exactly the same size would pass (see
owner decisions).

### Medium

**M1. A second failure in one save vanished from the report.** `save.rs:141-160`.
`report.failed` held one job. When the keeper being verified and the keeper being written both
failed (an output USB drive pulled out does exactly this: the verifier's read and the writer's
write fail together), the second job was marked handled but put in no list: not in *Not copied*,
not in the resume list. **Fixed** (`fc3baa5`): `SaveReport::failed` is a list; one `assemble`
function puts every job in exactly one list. Test:
`save::tests::every_failure_is_reported_and_every_job_is_in_one_list`. Same commit: a file that
appears under a keeper's name between the up-front check and publishing is a conflict and no
longer stops the save.

**M2. "Verified from the drive" claimed where it is not true (Linux).** `writer.rs:608-625`.
Only tmpfs and ramfs fell back; every other file system was fadvised and recorded `FromDisk`.
Wrong on ZFS (the ARC ignores `DONTNEED`), FUSE drivers (ntfs-3g and exfat-fuse for USB drives
read through the block device's cache, which the advice does not touch), NFS/SMB (the server's
memory answers) and overlayfs on older kernels. The addendum says a cached read is never
reported as disk-verified. **Fixed** (`6e69e55`): an allow-list of local-drive file systems
(ext*, XFS, Btrfs, F2FS, FAT, exFAT, NTFS, HFS/HFS+, JFS, bcachefs); everything else is
`CachedRead` with the type logged. Tests: `uncached::tests::only_local_drive_file_systems_…`,
`copy_safety::a_copy_in_memory_is_marked_verified_from_cache` (tmpfs).

**M3. Windows read-back probably fell back to the cache for nearly every real file.**
`writer.rs:652-664`. The unbuffered loop read until a read returned 0. With
`FILE_FLAG_NO_BUFFERING` a read must start on a sector boundary; after the last short read the
position is the file's end, almost never a sector multiple for a camera file, so the final read
can fail with *invalid parameter* and the whole copy is recorded *verified from cache*. Safe
(never a false `FromDisk`) but it defeats A.3, and CI could not see it: its only fixture is
exactly 3 MiB. **Fixed** (`88ca3e4`): stop at the known size. Test:
`copy_safety::an_odd_sized_copy_is_read_back_from_the_drive` (asserts `FromDisk` on CI, Linux and
Windows). Not run on Windows here; the Windows CI job is the proof.

**M4. Receipts never reached the session record on Windows.** `app.rs:575-590`,
`session.rs:147-157`. Receipts were matched to photos by `output.join(dest) == final_path`, where
`output` is the folder as chosen and `final_path` starts with the writer's canonical root. On
Windows that root is always `\\?\D:\…`, on Linux it differs through any symlink, so nothing
matched: no receipts recorded, and the summary's cache list showed raw `\\?\` paths.
**Fixed** (`66e0283`): `SaveOutcome` carries the resolved root; receipts are matched by their
path relative to it (component comparison), summary lists relative names. Tests:
`session::tests::receipts_match_their_photos_through_the_resolved_root`; the app save test now
saves through a symlinked folder and checks the record.

**M5. "N other files are only on the card" was wrong after Resume or numbered saves.**
`app.rs:591-592`. It subtracted only the current save's files, so after resuming 3 of 145
keepers it told the user 142 saved keepers were only on the card. **Fixed** (`66e0283`): it
subtracts every file with a recorded verified copy in that output folder
(`Session::saved_files`). Keepers saved under numbered names were also recorded under an empty
owner, so never recorded at all; conflicts now keep their photo (same commit).

**M6. Logs carried full paths.** `save.rs:149-154,170`, `session.rs:261`, `writer.rs:291,886,908`.
LOGGING.md and SECURITY.md say logs hold file names only. `CullError`'s `Display` holds full
source, destination and temporary paths and was logged as `error = %e`; writer warnings printed
folders. **Fixed** (`876f7e3`): `CullError::log_text()` (names only) for every log line; writer
warnings log names. Test: `writer::tests::log_text_has_no_full_paths`. The on-screen summary
still shows paths, as intended.

### Low

**L1. Checksum list: cut-short last line, link swap, hard links.** `writer.rs:398-441`.
A write cut short (power, full drive) left a partial line that the next save's first row was
glued to; the symlink check happened before opening (a swap in between was followed); a hard
link at the name (to a card file on the same disk, or in a hard-link backup snapshot) would have
been appended to. Any inspect error other than not-found was silently ignored. **Fixed**
(`3e17deb`): new rows start on a fresh line, an empty list gets its header, the opened file must
be the checked one with one link (Unix). Tests: `copy_safety::the_checksum_list_starts_new_rows_…`,
`input_untouched::the_checksum_list_never_appends_through_a_link`. Windows: only the
symlink check (stable Rust cannot count hard links there).

**L2. A source rewritten in place at the same size produced a torn copy that verified.**
`writer.rs:372-376`. The hash is of the bytes read, so the read-back matches a mix of old and
new data. **Fixed** (`64a8848`): modification time compared too. Test:
`copy_safety::a_source_rewritten_mid_copy_at_the_same_size_is_refused`.

**L3. Input-untouched coverage of failing copies.** CLAUDE.md rule 3 requires the input to be
byte-identical after refused operations; copy faults were only checked in the output.
**Fixed** (`d6e4f8c`): verify mismatch, full drive, and an abandoned `PendingCopy` (no final or
temporary file left).

**L4. Temporary files survive a crash or kill.** `writer.rs:533-548`. A power cut mid-copy
leaves `.imai-tmp-*` in the keeper folder forever (visible on Windows, where a leading dot does
not hide a file). Nothing is published unverified, but C asks for no partial files.
**Not fixed: owner decision** (cleaning needs a rule for which temporary files are stale, e.g.
older than a day, so another running Imai's copy is never deleted).

**L5. "Save under numbered names" always appends `-2`.** `app.rs:1697-1712`, `session.rs:358`.
If `DSC_1-2.NEF` also exists and differs, the next try is `DSC_1-2-2.NEF`. Never overwrites,
never loops by itself (each retry is a click). **Not fixed: owner decision** on the naming
scheme (first free number would need a disk check on the worker).

**L6. Picks hidden by the Standalone JPEGs setting are not saved.** `session.rs:180-208`,
`app.rs:515-519`. A pre-capture JPEG picked, then hidden with *Pre-capture only* / *Off*, is
silently left out (it is counted among "other files only on the card"). **Not fixed: owner
decision** (save every pick, or only what the filmstrip shows).

**L7. Keepers already saved are never added to the checksum list.** `save.rs:167`. Only new
copies are appended, so a keeper whose row was lost (an earlier checksum-list error) or that was
already there never gets a row. **Not fixed: owner decision** (appending them needs reading the
list to avoid duplicates).

**L8. Resume is in memory only.** `app.rs:163,228`. Closing Imai or opening another folder
forgets the resume banner; saving again still copies only what is missing (A.6), so nothing is
lost. **Not fixed** (behaviour as designed in Part 3; mention for Part 4).

**L9. Save progress counts files started, not finished.** `session.rs:254-258`. Shows 1/N while
the first copy runs. Cosmetic. **Not fixed.**

**L10. Hard-link-less output drives (FAT/exFAT) use check-then-rename;** on Windows
`fs::rename` replaces an existing file, so a file created by another program in that window
would be replaced. Documented in the code and SECURITY.md. **Not fixed** (no portable no-replace
rename in stable Rust without `unsafe`/new dependencies).

## Verified as correct

- No path publishes an unverified copy: `begin_copy` writes only to `.imai-tmp-*`;
  `PendingCopy::finish` publishes only after the length and hash match; `publish_no_replace`
  uses a hard link (fails on an existing name). `write_bytes` publishes unverified bytes by
  design (sidecars, not copies); `copy_file_unverified` exists only with `test-hooks`.
- Temporary files on every error path: `PendingCopy` owns the temp file from creation; `?` on
  any error drops it and `Drop` removes it; after a successful hard link `done` is set before
  return, so the published file is never removed. A queued `PendingCopy` left in the channel when
  the verifier thread ends (panic) is dropped with the receiver and cleaned up.
- The two-thread pipeline cannot deadlock: the verifier never stops consuming before the
  channel closes and results go through an unbounded channel. Results are re-ordered by job
  index. After a failure at most two more copies (one queued, one being written) are completed
  and kept, which is safe.
- The test-hooks feature is enabled only by imai-cull's own dev-dependency; the app and the
  release build do not get `copy_file_unverified` or hooks.
- Windows aligned buffer: the window `start..start+CHUNK` is 4096-aligned and in bounds of a
  `CHUNK + 4096` vector; read length is 1 MiB (a multiple of 512 and 4096). A short read that is
  not a sector multiple leaves the position unaligned; the next read errors and falls back to a
  cached read reported as such, never `FromDisk`. Drives with logical sectors larger than 4 KiB
  also fail into the fallback.
- Linux: `fstatfs` on the temp file itself, `DONTNEED` after `fsync` (pages are clean), reopen
  and read. On 32-bit targets a negative `f_type` becomes 0 and falls back (conservative).
- `already_saved`: refuses a non-file or a size mismatch before reading; hashes source and
  target fully; a different file is `Exists` and untouched. A symlink at the name is refused.
- CSV quoting (comma, quote, CR, LF), `/` separators on every system, header only on a new or
  empty list, one `write_all` + `fsync`, no rewrite of earlier rows. A resumed save appends only
  new copies, so no duplicate rows for keepers already listed.
- Conflicts never overwrite (covered by `input_untouched` and the hard-link publish).
- The benchmark measures `save_keepers` (the shipped path) against plain copies through the same
  writer.

## Local checks (stable toolchain, Linux)

`cargo fmt --all --check`, `cargo clippy --workspace --all-features --all-targets -- -D warnings`,
`cargo test --workspace --all-features` (all pass; the bind-mount test is ignored as it needs
root to mount), `(cd crates/imai-raw/fuzz && cargo check)`, `cargo deny check`, `reuse lint`: all
green. `Cargo.lock` unchanged, so no notices regeneration. The pinned 1.100.1 clippy was not
available here.

## Not tested

- Windows: nothing here could compile or run for Windows. M3's fix and the `\\?\` matching of
  M4 rely on the Windows CI job (`an_odd_sized_copy_…` asserts `FromDisk` there).
- The verify benchmark could not be re-run: the shared disk had under 300 MB free during this
  audit (other sessions' build folders), and a tmpfs run would measure nothing useful. The fixes
  add one `metadata` call per copy and per read-back; the overlap design is unchanged.
- Real cards pulled out mid-save, real output drives pulled out, exFAT/NTFS over USB, ZFS, FUSE
  and network shares: only simulated (hooks, tmpfs) or reasoned.
- Running as root, so `a_read_only_destination_fails_cleanly` skipped itself.
- The UI wording of the new *not copied* reason was not screenshotted.

## Owner decisions

1. H1 residual: also compare capture time (or the card's volume serial) before resuming? Size
   alone is checked now.
2. L4: remove stale `.imai-tmp-*` files at the start of a save (for example older than a day)?
3. L5: number conflicts as the first free `-N` instead of appending `-2` each time?
4. L6: save picks hidden by the Standalone JPEGs setting, or keep saving only what is shown?
5. L7: add rows for already-saved keepers missing from `imai-checksums.csv`?
6. M2: the Linux allow-list means copies to ZFS, FUSE (ntfs-3g) and network shares are now
   marked *verified from cache*. Accept, or add per-file-system bypasses (`O_DIRECT`) later?
