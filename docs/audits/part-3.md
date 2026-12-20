<!--
SPDX-FileCopyrightText: 2026 Varun Marimuthu
SPDX-License-Identifier: GPL-3.0-or-later
-->

# Part 3 self-audit

Part 3 lands in two pull requests: **keeper copy safety** (`imai-cull`, the owner's addendum of
2026-12-20) and **the viewer** (`imai-app`, branch `rs/part-3-viewer`). This file grows with
each; the checklist walk for the viewer is added with that PR.

## Copy safety

Each rule of the addendum, how it is met, and how it is tested. Tests:
`crates/imai-cull/tests/copy_safety.rs` (fault injection through `writer::hooks`, compiled only
with the `test-hooks` feature, which only dev-dependencies enable) and
`crates/imai-cull/tests/input_untouched.rs`.

| Rule | How | Test |
| --- | --- | --- |
| A.1 Hash while copying, card read once | `begin_copy` feeds each 1 MiB chunk to xxHash3-128 (`xxhash-rust`, BSL-1.0) as it is written | `a_verified_copy_matches_and_has_a_receipt` |
| A.2 Read back before publishing; mismatch deletes and errors | `PendingCopy::finish` reads the flushed temp file back and compares; mismatch returns `CullError::VerifyMismatch`, the temp file is removed (also by `Drop`) | `a_byte_flipped_before_verifying_is_caught` |
| A.3 Read-back from the drive, not memory | Linux: `fstatfs` refuses tmpfs/ramfs, then `posix_fadvise(DONTNEED)` drops the clean pages before reopening (`rustix`, safe). Windows: `FILE_FLAG_NO_BUFFERING` with a 4 KiB-aligned window into a larger `Vec`, whole-chunk reads; no `unsafe`. Other systems, or any failure: verified through the cache, `Verified::CachedRead`, logged as a warning with the reason | `a_verified_copy_…` asserts `FromDisk` when `CI` is set (Linux ext4, Windows NTFS); local run on ext4: `FromDisk` |
| A.4 Receipt | `CopyReceipt { final_path, bytes, xxh3_128, verified, status }` | all copy tests |
| A.5 Checksum list | `append_checksums` appends rows in one write and `fsync`s; header only when new; refuses a non-file at that name; the save appends only newly copied keepers, so a resumed save ends with one row per keeper | `saving_resuming_and_the_checksum_list…`, `an_interrupted_save_…` |
| A.6 Saving again | An existing destination with the same size and hash returns `CopyStatus::AlreadySaved` (read back like a copy); anything else is `CullError::Exists` and untouched | `an_identical_file_counts_as_saved_and_a_different_one_is_refused`, conflict case in `input_untouched` |
| C.10 Card pulled out mid-save | Source size checked at open, after reading and against the bytes read; a vanished or shortened source is `CullError::SourceChanged`. `save_keepers` starts no new copy after any failure (a copy already written still finishes and is kept); the report lists failed, not attempted and conflicting keepers | `a_source_shortened_…`, `a_source_deleted_…`, `an_interrupted_save_stops_after_the_current_file_and_resumes` |
| C.11 Resume copies only what is missing | A second `save_keepers` over the same jobs: present keepers are *already saved* by A.6 | same tests |
| D Faults end with no file under the final name and no temp file | `assert_nothing_published` after each fault: flipped byte, shortened source, deleted source, full drive (simulated `StorageFull`), destination removed mid-write, read-only folder (Unix, skipped when run as root, which ignores permissions) | `copy_safety.rs` |
| D Input byte-identical | New case covers an interrupted save, a resume, the checksum list and a conflict | `saving_resuming_and_the_checksum_list_leave_the_input_byte_identical` |
| B, C.12 Banner, save summary, resume prompt, *Card removed* | UI; in the viewer PR | (viewer PR) |

**Overlapped verification.** `save_keepers` writes keeper *k + 1* while a second thread reads
back and publishes keeper *k* (a bounded channel of one). Ordering of results is restored before
the report is built. Repeated five times locally with no flaky result.

**Benchmark** (`cargo run --release -p imai-cull --features test-hooks --example verify_bench --
200`): 200 keepers × 30 MB, 20 distinct sources, on the development machine's ext4 virtual
disk:

| | Time | Throughput |
| --- | --- | --- |
| First version (verify after each copy) | 8.2 s vs 4.7 s unverified | ratio **1.73**, over the 1.5 target |
| Overlapped verification (shipped) | 5.3 s vs 5.8 s unverified | ratio **0.90** |

Run-to-run variation on this machine is about ±15 %, so the shipped figure means "about the
same time", well under the target. Not measured on a physical SSD or on the owner's Windows PC.

**Risks and what was not tested**

- The cache bypass on exFAT cards and drives, and on NTFS-over-USB card readers: no such device
  in CI. If `FILE_FLAG_NO_BUFFERING` or `fadvise` is refused, copies are marked *verified from
  cache*, never as disk-verified.
- A drive's own internal cache can still hold the data: "from the drive" means past the
  operating system's cache.
- A real card pulled out mid-save: simulated by the hook (errors on read and a deleted source).
- macOS (set aside): copies verify through the cache and are marked so.
- `copy_file_unverified` exists only with `test-hooks`, for the benchmark.

**Dependencies added:** `xxhash-rust` 0.8.21 (BSL-1.0, `xxh3` feature only) and, on Linux,
`rustix` 1.1.6 (Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT; `fs` and `std` features).
Both pass `cargo deny`; both are in THIRD-PARTY-NOTICES.txt and SECURITY.md.
