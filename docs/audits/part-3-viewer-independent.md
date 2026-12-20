<!--
SPDX-FileCopyrightText: 2026 Varun Marimuthu
SPDX-License-Identifier: GPL-3.0-or-later
-->

# Part 3 independent audit: the viewer

Audited cold against the owner's Part 3 prompt, CLAUDE.md, docs/AUDIT-CHECKLIST.md,
docs/LOGGING.md and the self-audit in `docs/audits/part-3.md`, after PR #20 merged into `next`
(13881af). Scope: `crates/imai-app` (`app.rs` shell, menus, toolbar, shortcuts, panels,
settings, chooser, banners; `viewer.rs`, `pipeline.rs`, `decoder.rs`, `library.rs`,
`picker.rs`, `settings.rs`, `storage.rs`, `session.rs` outside the save internals, `main.rs`)
and its tests. Copy safety and the save path were audited separately and are only mentioned
where the viewer touches them.

Fixes are separate commits on `rs/part-3-audit-viewer`. File:line references are to `next` at
13881af, where the defect was; each fixed finding has a regression test that fails on the old
code (checked by reverting the fix for the pipeline, decoder and sort findings; by reading
egui's source for the input findings).

## Findings, by severity

### High

1. **A Nikon Z 8 or Z 9 folder stops Imai as soon as it opens. Fixed (1f6b050).**
   `decoder.rs:58` decoded the full preview at its stored size. egui-wgpu asks the GPU for
   textures of at most 8192 px a side (`egui-wgpu` `setup.rs`, `max_texture_dimension_2d:
   8192`); the Z 8 and Z 9 embed 8256 × 5504 previews (the self-audit quotes this size). The
   upload fails `Context::load_texture`'s assertion in a debug build and is a wgpu validation
   error, which panics, in a release build. The Close-up panel is open by default and wants the
   full preview of the current photo, so this happens on the first photo, not only at 100 %.
   Full previews are now fitted inside 8192 × 8192 (`decoder::FULL_PX`); the loupe lays them
   out at their true size, so 100 % stays 100 %, very slightly softer. Test:
   `decoder::tests::full_previews_fit_the_largest_texture_the_gpu_takes` (an 8300-px JPEG).

2. **A photo you go back to quickly can stay on "Loading…" for ever. Fixed (d25cf88).**
   `pipeline.rs:251`: `want()` skipped any key in `running`, including one whose job had just
   been cancelled. Scenario: on photo 5, press Right four times (5's screen decode is cancelled
   while a slow card read is in progress) and Left four times before the worker notices. 5 is
   wanted again but marked running, so nothing is queued; the worker then discards the
   cancelled result; the wanted list no longer changes, so `want()` returns early every frame
   and 5 never loads until the user moves away and back. A cancelled run no longer counts as
   running, and a worker removes only its own `running` entry (`Cancel::same`). Test:
   `pipeline::tests::coming_back_before_a_cancelled_decode_stops_decodes_it_again`.

3. **Sorting by capture time was not a total order and can panic on the UI thread. Fixed
   (c65ede3).** `library.rs:340-347` compared by time when both photos had one, otherwise by
   name. With some photos lacking a time that is not transitive (A t=1 "z" < C t=2 "a" by
   time, C < B "m" by name, B < A by name). Since Rust 1.81 `sort_by` may panic on such a
   comparison, and `Library::finish` runs on the UI thread when reading finishes; otherwise the
   order is scrambled. Photos without a time now come after those with one, each group in
   natural name order (owner decision below). Tests:
   `photos_without_a_time_sort_consistently_after_those_with_one`, and
   `natural_order_is_a_total_order` (antisymmetry and sortedness over 576 tricky names; passes
   on the original `natural_cmp`).

4. **On a card, every file is read in full several times. Not fixed (design, imai-raw).**
   `viewer.rs:214-218` reads a removable volume with `ReadMode::Copied`, and
   `imai_raw::mmap` `read()` copies the *whole* file into memory on every open. Metadata
   (`library::read_metadata`, every photo), each pipeline level (thumbnail, screen, full: three
   opens) and the RAW histogram each open the file again. A 1,000-photo Z 8 card (~50 MB per
   NEF) means about 50 GB read before the filmstrip is sorted (about 9 minutes on a UHS-I
   reader) and about 150 MB per photo looked at; up to ten workers can each hold a 50 MB buffer.
   The `< 50 ms` read-ahead target is met on a fixed disk (mapped) but cannot be on a slow card.
   Suggested: read only the ranges needed (headers, then the preview JPEG's range) with
   positioned reads, mapping I/O errors to *card removed* as now; or keep one copied buffer per
   file in a small byte cache shared by metadata, levels and the histogram. This belongs to
   imai-raw's read mode and the owner should decide.

### Medium

5. **The session record was read from disk on the UI thread. Fixed (e3cdf99).**
   `app.rs:252-254` called `Store::load` in `poll_work` once a folder was listed (CLAUDE.md
   rule 5; the doc comment on `Store::load` said it ran on a worker). On a sleeping or network
   drive this froze the window. The read now runs on the store's thread, queued behind any
   pending record write, and the opening worker waits for it and parses the record. Test:
   `decisions_survive_reopening_the_same_folder_at_once` (also guards the write-then-read
   order) and `storage::tests` (`read_later`).

6. **Opening another folder froze the window until a decode finished. Fixed (d25cf88).**
   `pipeline.rs:358-371`: `Drop for Pipeline` joined the workers on the UI thread. A worker
   reading a whole RAW from a card (finding 4) only checks cancellation between steps, so
   File → Open during browsing blocked the UI for that read. Workers are now told to stop and
   left to end on their own. Test: `dropping_the_pipeline_does_not_wait_for_a_running_decode`.

7. **Texture uploads copied every pixel on the UI thread. Fixed (1f4f797).**
   `viewer.rs:602` built each texture with `ColorImage::from_rgba_unmultiplied`, a full copy
   per upload: 180 MB for a full preview, three "urgent" uploads a frame allowed. The
   self-audit's "uploads off the critical path" was not true for the copy. The worker now
   builds egui's `ColorImage` and the UI passes an `Arc` of it to egui; a preview whose pixel
   count does not match its size becomes an error for that photo instead of egui's assertion.

8. **Opening a folder during a save recorded the receipts against the wrong folder. Fixed
   (1353155).** `app.rs:223` let a folder open while a `SaveTask` ran; `finish_save` then used
   whatever viewer was open (`app.rs:557`), so photos of the new folder with the same relative
   names got the receipts and the summary counted the wrong folder. `open_path` now refuses,
   with a status message, until the save finishes. Test:
   `another_folder_does_not_open_while_keepers_are_being_saved`. (Reported to the copy-safety
   audit as well; `finish_save` itself is unchanged.)

9. **"Reset panel positions" did nothing until restart. Fixed (faf101f).** `app.rs:1457`
   cleared the saved positions, but egui ignores `default_pos` once a window has a remembered
   place, and the next frame saved the old place again. The frame after a reset now sets each
   floating panel's position explicitly. Test: `reset_panel_positions_moves_a_moved_panel_back`.

10. **Ctrl + wheel zoom at the cursor never worked. Fixed (2290b0e).** `viewer.rs:766` read
    `smooth_scroll_delta` with Ctrl held, but egui turns Ctrl + wheel into `zoom_delta` and
    leaves the scroll at zero. It now reads the wheel events, one step per notch (at most one
    per 200 ms for touchpads). Test: `ctrl_wheel_zooms_one_step_per_notch`.

11. **Errors with full paths went to the log. Fixed (1f6b050).** `imai_raw::RawError::Io`
    prints the full path; `decoder.rs:51,60` and `library.rs:277` turned it into the message
    that `decoder.rs:72` and `library.rs:301` log and the skipped list shows. docs/LOGGING.md
    allows file names only. `decoder::describe` drops the path. Also `logging.rs:147` logged
    the log folder's full path at every start (it names the user); now it does not. Test:
    `read_errors_do_not_carry_the_full_path`.

12. **Loaded settings were not range-checked. Fixed (3525700).** `settings.rs:109`: a
    hand-edited or damaged `read_ahead` of 255 makes `wanted_for` ask for 255 screen previews,
    and the LRU never evicts wanted keys, so several GB stay in memory whatever the cache size;
    0 turns read-ahead off. `read_ahead` and `cache_mb` are clamped to the sliders' ranges on
    load. Test: `settings::tests::round_trip_and_defaults_for_missing_fields`.

### Low

13. **Space peek could stick. Fixed (4f4b482).** `app.rs:460` only updated `peeking` when no
    menu, text field or chooser had the keyboard; opening one while Space was held left the
    loupe at 100 %. Test: `space_peek_ends_when_something_else_takes_the_keyboard`.
14. **Standalone-JPEG change while a folder was being read was lost. Fixed (4f4b482).**
    `app.rs:1466` skipped `set_standalone` until `ready`, and `finish` used the viewer's old
    value: Settings showed *Off* while JPEGs stayed. No UI test (timing-dependent); the
    library's re-application is covered by `standalone_setting_and_time_order`.
15. **Ctrl + plus, minus, 0 scaled the whole interface when no folder was open or a field had
    focus. Fixed (2290b0e).** egui's `zoom_with_keyboard` was on and runs at the end of the
    frame for any key the app did not consume. Test:
    `ctrl_plus_without_a_folder_does_not_scale_the_interface`.
16. **RAW histograms stopped for the folder if their thread ended without an answer, and one
    was kept per photo viewed. Fixed (daed850).** `viewer.rs:541-545` ignored a disconnected
    channel; the map now holds at most 256.
17. **`paths_by_id` lost the highest ids after unreadable photos were skipped. Fixed
    (c65ede3).** `library.rs:113` sized the table by count, not by largest id. Only
    `drop_textures` (unused) calls it after `finish`. Test:
    `ids_stay_mapped_to_paths_after_unreadable_photos_are_skipped`.
18. **Any focused widget turns off the single-key shortcuts. Not fixed.** `app.rs:350` uses
    `egui_wants_keyboard_input`, which is true for any focused widget, not only text fields:
    after Tab moves focus to a button, P, X, arrows and Z do nothing until Escape or a click.
    Switching to `text_edit_focused` would let Space and Enter reach both the focused button
    and the shortcuts; the owner should choose.
19. **The filmstrip and loupe are invisible to screen readers. Not fixed (design).** They are
    painted, with no AccessKit nodes: a screen reader cannot tell which photo is current or its
    decision. Icon buttons and panel headers are labelled.
20. **Small inefficiencies, not fixed.** The card watcher (`viewer.rs:1197`) sends a message
    every second even when nothing changed (to notice the viewer is gone); while no frame is
    drawn they pile up, one bool a second. `skipped_window` clones the skipped list every
    frame (`app.rs:1727`). `session.counts` walks every photo every frame for the status bar.
    `drop_textures` and `viewer::is_folder` are unused.
21. **One bad field resets every setting. Not fixed.** `Settings::from_json` falls back to
    all defaults on any error (an unknown theme name loses panel positions too). A temporary
    settings file left by a crash (`storage.rs:168`) is never cleaned up.
22. **The 100 % label is under the Histogram panel by default.** The loupe draws its zoom
    label at the top left, where the Histogram panel sits by default (see
    `imai-*-zoom-100.png`). Cosmetic; owner decision on default places.

### Investigated, no defect shown

- **Filmstrip wheel stepping several photos per notch** (`viewer.rs:931-939`, smoothed
  scroll with a 10-pt threshold): suspected, but a kittest notch moved exactly one photo with
  the original code, so no change was made.
- **1,000-photo timing test:** passes, but its absolute bound (33 ms median) is sensitive to
  load: on this 2-core machine with another build running it measured 27–36 ms medians for
  both 50 and 1,000 photos (one failed run, then a pass). The size comparison, which is what
  proves virtualisation, held every time.

## Verified correct

- **Read-only input:** listing, metadata, previews, RAW histogram and the card watcher only
  open files to read. `imai-app` writes only through `storage.rs` (Imai's own folder, ASCII
  names it builds, temp + `fsync` + rename; `std::fs::rename` replaces on Windows too) and the
  save path. Searched for `fs::write`, `File::create`, `OpenOptions`, `rename`, `remove_`,
  `create_dir` outside tests: only `storage.rs`.
- **No unwrap/expect/panic outside tests**; `#![forbid(unsafe_code)]` in `main.rs`; lints pass.
- **Library:** case-insensitive extensions; files without an extension skipped as *not a
  photo*; sidecar pairing per folder, so the same stem in two folders does not pair across
  them; symlinks are neither followed nor listed (`DirEntry::file_type`), so no loops; natural
  sort is a total order.
- **Pipeline:** priority order, cancellation of running work, dropping of queued work, LRU
  eviction sparing wanted keys, `set_cache_bytes` evicting at once, failures remembered until
  `retry_failed` (card back). Ids, not indices, key the caches, so re-sorting and the
  standalone filter keep the current photo (`reselect`).
- **Zoom maths:** fit scales the upright full size into the view; 100 % is one preview pixel
  per physical pixel (`factor / pixels_per_point`); the centre is clamped per axis and centred
  when the image is smaller than the view; double-click and Ctrl + wheel zoom at the cursor in
  full-preview pixels; focus centre uses upright fractions times upright size, so orientation
  is handled.
- **Panels:** positions are saved only when they change and settings are written only when no
  pointer button is down (no writes while dragging); `constrain(true)` keeps saved places on
  screen when the window is smaller.
- **Threads end:** metadata workers stop at their next send after the viewer goes, the
  watcher within a second, chooser listings when done; decode workers now after their current
  decode.
- **Theme:** colours come from `theme.rs` tokens except the histogram's fixed channel colours
  and the badge backdrops (documented). Reduced motion turns off the filmstrip glide.
- **Screenshots** re-rendered with lavapipe after the fixes (24 PNGs, both themes) and checked
  by eye: loupe, filmstrip borders and badges, panels, docked panels, 100 %, chooser, settings,
  summary, shortcuts.

## Not tested

- Real Z 8 / Z 9 files and a real GPU (the 8192 limit is from egui-wgpu's request; adapters
  that allow more still get 8192). Real cards, card removal, and card read speed (finding 4).
- Windows: the chooser's drive list, `rename` over an existing settings file, focus
  behaviour. All tests here ran on Linux with the stable toolchain (the pinned 1.100.1 could
  not be installed in this environment).
- Touchpad pinch and smooth scrolling; HiDPI (`pixels_per_point` ≠ 1) beyond the maths.
- Screen readers (finding 19).
- Memory use over a long session with thousands of photos (caps were reviewed, not measured).

## Owner decisions

- Photos without a capture time sort after those with one (finding 3); the alternative is
  before.
- Full previews larger than 8192 px are scaled (finding 1); showing them unscaled needs tiled
  textures.
- Opening a folder is refused while saving (finding 8); the alternative is to cancel the save.
- Card reading strategy (finding 4).
- Shortcut focus rule (finding 18), filmstrip accessibility (19), default panel places (22).
- The Close-up is open by default, so every photo looked at decodes its full preview (CPU and
  up to 180 MB in cache each); closing it by default would make browsing lighter.
- The status bar and About show `CARGO_PKG_VERSION` (2.0.0-alpha.0) while the changelog's
  heading is 2.0.0-alpha.3.
