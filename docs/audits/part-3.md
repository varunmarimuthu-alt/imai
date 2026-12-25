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

## The viewer (`rs/part-3-viewer`)

### What was built, against the prompt

| Prompt | Where | Test |
| --- | --- | --- |
| Open a folder (recursive option) or a card; RAWs plus every JPEG without a same-name RAW; natural sort; paired JPEGs hidden; standalone JPEGs in time order with JPEG and Pre-capture badges; setting All / Pre-capture only / Off | `library.rs`, `viewer.rs` (filmstrip badges), Settings | `library::tests::*`, `opens_a_folder_lists_photos_and_reports_skipped_files`, `standalone_jpeg_setting_filters_the_filmstrip` |
| Pipeline: worker pool, priority levels (thumb, screen, full), cancellation, read-ahead of next 3 and previous 1, LRU caches per level sized by memory, uploads off the critical path | `pipeline.rs`, `decoder.rs`, `Viewer::update` (current photo uploaded first, then at most 2 screen and 48 thumbnail textures a frame) | `pipeline::tests::{most_urgent_first, moving_on_cancels…, caches_evict…, failures…, read_ahead…}` with fake decoders |
| Next photo's screen preview in under 50 ms once read-ahead has run | read-ahead screen textures are uploaded ahead of navigation | `read_ahead_shows_the_next_photo_in_under_50_ms`: 7 moves; each shows the screen preview in the first frame after the key press, median under 50 ms (debug build; one move took 57 ms on the Windows runner while other tests ran alongside, hence the median and serial tests) |
| Loupe: fit, 100 %, 200 % at cursor or focus point, smooth pan, hold Space to peek, Z to toggle | `Viewer::loupe`, keys in `app.rs` | `zoom_toggles_and_space_peeks_at_100_percent` |
| Filmstrip at the bottom, current centred, decision borders, virtualised for 10,000 | `Viewer::filmstrip` draws and decodes only visible cells ± 4 | `a_thousand_photos_scroll…`: median frame while scrolling, 50 vs 1,000 photos, runs alternated (a later run in one process is slower whatever its size): 10.3 vs 9.6 ms in a debug build, under 33 ms required. The first version grew with the folder (texture eviction scanned every texture; fixed). The viewer tests run one at a time so timings are not distorted by each other. |
| Floating panels, movable, collapsible, dockable right, positions saved: Info, Histogram (luminance + RGB from the preview; RAW when available), Close-up | `app.rs` `panels`, `panel_header`; `settings.rs`; `storage.rs` | `panels_show_info…`, `panel_positions_and_settings_persist_across_runs` (drag, quit, reopen at the same place) |
| Slim toolbar with the brand icons; menus with shortcuts; shortcuts sheet (?) | `app.rs` `toolbar`, `cheatsheet` | `toolbar_icon_buttons_have_accessible_names`, `f1_and_question_mark_toggle_the_shortcuts_sheet` |
| Settings window: theme, cache size, read-ahead, panel defaults | `settings_window` (also motion, standalone JPEGs, subfolders, auto-advance) | `preferences_open_from_the_keyboard…`, `motion_preference…` |
| Everything keyboard-driven | every action has a key; the folder chooser works with arrows, Enter, Backspace, Ctrl+Enter | `keyboard_navigation_decisions_undo_and_auto_advance`, `folder_chooser_opens_a_typed_folder` |
| Kittest tests opening a fixture folder, navigating, zooming, screenshots | `tests/viewer.rs`, `tests/screenshots.rs` | 10 viewer tests; 24 screenshots |
| Done: 1,000 files scroll smoothly in CI screenshots; panels persist; before/after in both themes | `imai-*-1000-photos.png`; persistence test; `docs/screenshots/part-1` (before) and `part-3` (after) | |

Also in this PR, from `docs/WORKFLOW.md` and the addendum: pick / reject / clear / undo with
auto-advance, the session record kept between runs, Save keepers with the summary (B.8), the
card banner (B.7), *Card removed. Put it back to continue.* (C.12), *Resume saving* (C.11), and
the skipped-files pop-up.

### Checklist (docs/AUDIT-CHECKLIST.md)

**1. Automatic.** fmt, clippy (all features, all targets, pedantic), tests on Linux and Windows,
fuzz and benchmarks, deny, audit, REUSE, screenshots: run locally on Linux; CI on the PR.
`docs/audits/part-3.md` exists.

**2. Data safety.**
- The input is only read: listing, metadata, previews, the RAW histogram and the card watcher
  all open files read-only; files on a card are copied into memory (`ReadMode::Copied`).
- Writes: keeper copies and `imai-checksums.csv` through `GuardedWriter` (copy-safety section
  above); Imai's own settings and session records through `imai_app::storage`, which writes only
  ASCII names it builds itself inside its own folder, with temporary file, `fsync` and rename,
  and is listed in SECURITY.md. Nothing else in `imai-app` writes (checked by search for
  `fs::write`, `File::create`, `OpenOptions`, `rename`, `remove_`, `create_dir`: only
  `storage.rs` and unit tests; logs are written by `tracing_appender` as before).
- Saving uses the photo's path relative to the opened folder as the destination; `GuardedWriter`
  refuses anything that is not a plain relative name.

**3. Responsiveness.** No disk, decode or network work on the UI thread: folder listing, card
detection, metadata, decoding, histograms, folder chooser listings, the drives list, saving and
settings writes all run on workers (see ARCHITECTURE.md, Threads). The UI reads results with
`try_recv` and uploads textures within a per-frame budget. Long work reports progress (status
bar: reading *n* of *m*, saving *n* of *m*) and can be cancelled (moving on cancels decodes;
Escape closes the chooser). Errors reach the user (status bar, loupe message, summary, skipped
pop-up) and the error log.

**4. Network and privacy.** No network calls. Session records keep relative paths and sizes, in
Imai's own folder.

**5. Code.** `imai-app` keeps `#![forbid(unsafe_code)]`. No `unwrap`/`expect`/`panic!` outside
tests. New dependencies: `sysinfo` (system and disk features, memory and drive list),
`xxhash-rust` (session file names), `imai-cull`, `imai-raw` with `full-decode` (the RAW histogram;
this brings `rawler`, LGPL-2.1, into the app as it already was in `imai-cli`). All pass `cargo
deny`; THIRD-PARTY-NOTICES.txt regenerated. New files carry SPDX headers. The layout (loupe,
filmstrip, floating panels) is Imai's own; nothing was taken from other culling apps or from
`legacy/`.

**6. UI.** Colours come from `theme.rs` tokens (pick, reject, suggest, accent, palette); the
histogram's red, green and blue are fixed channel colours. Both themes are rendered; reduced
motion turns off the filmstrip's glide. Every action has a key, listed in the shortcuts sheet;
icon-only buttons and painted header buttons have accessible names (the accessibility check in
kittest runs on every UI test and caught two unlabelled sliders, fixed).

**7. Process.** Branch `rs/part-3-viewer`, PR into `next`, `Closes #6`, label `part-3`,
milestone 2.0.0-alpha.3. The Project board cannot be updated from here (no GraphQL access).

### Risks and what was not tested

- **Real cards:** removable detection, the *Card removed* banner and *Resume saving* after a
  real card is pulled out and put back were not tested on hardware. The decoder's
  card-removed message and the save's stop-and-resume are tested with simulated faults.
- **Resume identity:** Imai offers *Resume saving* when the folder path is back; it does not yet
  compare the volume label or capture times (the addendum's "same volume, same files by name,
  size and capture time"). Sizes are checked when copying, and an identical file already saved
  counts as saved, so a different card at the same path cannot overwrite anything, but it could
  be offered a resume it does not need.
- **Rejects folder:** copying rejects to a Rejects folder (WORKFLOW §4, "only if the user turns
  that on") is not built yet.
- **Large real files:** screenshots and tests use synthetic files; on the owner's Z 8 files the
  engine was measured in Part 2 (1.4 ms per thumbnail). The full-size preview (8256 × 5504) is
  decoded only for 100 % and the Close-up.
- **GPU memory:** at most 800 thumbnails, 8 screen previews and 2 full previews stay on the GPU.
- **Windows:** the folder chooser lists drives through `sysinfo`; not tried on a Windows desktop.
- **Session records** are named by a hash of the folder path, so a card mounted at a different
  path starts a new record.

## Follow-ups from issue #15 (2026-12-25)

- Quit asks first (File → Quit, Ctrl+Q and the window's close button) while keepers are being
  copied or imported, and when picks have not reached an output folder. Marks are kept either
  way. Stopping an import waits for the file in hand, so no half-written copy is left.
- Settings and About open side by side. Wrong keys in the Options menu and toolbar fixed.
- Checked in the code and already done: folders and cards open, the skipped-files pop-up, one
  read mode per folder from `is_removable`, the card warning, and no shortcuts under a menu.
- Not tested: quitting during an import from a real card.
