<!--
SPDX-FileCopyrightText: 2026 Varun Marimuthu
SPDX-License-Identifier: GPL-3.0-or-later
-->

# Part 4 self-audit: culling

Branch `rs/part-4-cull`, PR into `next`, closes #7. Owner's choices for this part (2026-12-20):

- **Saving:** both modes, chosen in Settings. Copy as you cull is the default; "When I save" is
  the other option.
- **Hash:** xxHash3-128 stays (not BLAKE3), as in Part 3.
- **Card import:** built into Imai now, in `imai-cull`, so Ferry can reuse it.
- **CLAUDE.md rule 4:** Imai may replace or remove its own files only. Rule 4 now says so.
- The Part 3 audit decisions recorded on #7 are all in this part.

## What was built, and how it is tested

| Requirement | How | Tests |
| --- | --- | --- |
| Session per output folder: decision, rating 0–5, colour label, schema version, resumed on reopen | `imai_cull::book` (marks, undo) and `ledger::SessionDoc` (`imai-session.json`, `schema_version` 1; a newer file is refused, not overwritten). The settings-folder record now points each input at its output and keeps a spare copy of the marks. Part 3 records are carried over. | `book::tests`, `cull_props::random_…` (restarts), `a_newer_session_file_is_not_opened`, `session::tests::old_records_carry_their_decisions_over`, e2e reopen |
| One guarded writer thread; RAW or standalone JPEG plus sidecars into `Picks/` / `Rejects/`; temp + fsync + rename; refuses outside the output or inside the input; verifies after copy; a changed decision copies to the new folder, then removes only Imai's earlier copy | `imai_cull::worker` (one thread per output; commands in order) and `Ledger::reconcile`. Copies are `GuardedWriter::copy_file` (verified by read-back, Part 3); old copies go through `remove_own` after the new copy, and only if the hash matches. Before a copy, the source's size is checked against the listing. | `cull_props` (every step: the output equals the marks, the card byte-identical), `the_writer_thread_in_live_and_batch_modes`, `a_file_changed_by_the_user_is_never_removed`, `input_untouched::*own*` |
| Hash: BLAKE3 in the prompt | **xxHash3-128, by the owner's choice** (same as Part 3 copies) | — |
| Undo/redo, single and batch | `Book::apply` records one `Action` per call (one key or "mark all shown"), up to 1,000 steps; a new action clears redo | `book::tests::undo_and_redo_single_and_batch`, `cull_props`, viewer keyboard test (Ctrl+Z, Ctrl+Shift+Z) |
| XMP next to copies only; merge, keeping foreign tags | `imai_cull::xmp` (quick-xml): sets `xmp:Rating` / `xmp:Label` in attribute or element form, under whatever prefix the file binds, and keeps every other tag. A file it cannot parse is left alone and reported. Imai's own XMP is removed when it no longer holds a rating or label; a copied XMP is kept. | `xmp::tests` (Lightroom-style file with `crs:` and `dc:subject`, element form with another prefix, no `Description`, broken XML), `cull_props` (foreign tag kept through every step), e2e |
| Card import: working folder plus optional backup, date folders, `{date}_{seq}_{name}`, skip by hash, verify, never touch the card | `imai_cull::import`. Pairs share one sequence number. `imai-imports.json` records hashes and the next number, and is saved after each file. Skipping compares name and size first, then the hash. | `tests/import.rs` (rename/date/pairs/backup, second import skips by hash and reuses no number, same name and size but other bytes is imported, card pulled part-way, stop, refusals), `input_untouched::culling_and_importing_…` |
| P / X / U with auto-advance, 1–5, 6–9, Ctrl+Z / Ctrl+Shift+Z, filters, counts | `app.rs` shortcuts; the toolbar shows stars and labels (clickable). Filters are chips with counts, or one menu button when the window is narrow (as at 1280 px). The filmstrip and arrow keys follow the filter. | viewer keyboard test, `cull_e2e` |
| Output dialog on first decision; Import window with progress, speed, verify result | The first mark without an output opens the chooser (once per folder). Closing it shows a banner with "Choose output folder". `import.rs` window. | viewer keyboard test, e2e, screenshots |
| Status line reports every write; failures shown | Every writer `Event` goes to the status bar (last write; click for the list). Failures stay in a red banner until dismissed. | e2e (counts of copies reported, no failures), `session::tests` |
| Done when: full cull of a 500-file folder, end to end, in a UI test | `crates/imai-app/tests/cull_e2e.rs`: chooses the output in the dialog, culls all 500 from the keyboard (picks, rejects, stars, labels, undo/redo), changes two decisions, turns on copying rejects, filters through the menu. It then checks the output file by file against the marks, the checksum list and session file, that the card is byte-identical, and that reopening resumes marks and output. About 20 s. | itself |
| SECURITY.md lists every place Imai writes | Rewritten table: copies, XMP, session, checksums, removals of Imai's own files, stale temp cleanup, import, settings and folder records, logs | — |

**Part 3 audit decisions (#7):**

| Decision | Done |
| --- | --- |
| Read each card file once | `imai_raw::MappedFile::read_shared` / `RawFile::from_shared`. The app's `CardBytes` gives metadata, every preview size and the RAW histogram one shared buffer; two readers of one file wait for a single read. rawler now reads from memory when Imai holds the bytes. The cache is a quarter of the image cache (at least 512 MB) and is cleared when the card is pulled. Test: `a_card_file_is_read_once_for_every_reader`. |
| Resume by size and capture time | `PhotoKey { rel, bytes, captured }`: a mark applies only to the same size and, when both are known, the same capture time. Test: `a_different_file_at_the_same_path_is_unmarked`. |
| Close-up full preview after a dwell | `CLOSEUP_DWELL` 250 ms |
| Undated photos sort last; opening waits for a save | kept (batch save: `open_path` refuses while a save is running; test updated) |
| Conflicts take the next free number, not -2-2 | `GuardedWriter::next_free` and `numbered()` from the base name; the photo's sidecars follow its number. Test: `a_different_file_at_the_name_gets_the_next_free_number`. |
| Every pick saved, hidden ones too | the writer gets photos and hidden photos (`Viewer::all_photos`) |
| Stale `.imai-tmp-*` cleaned at the next start (output only) | `GuardedWriter::clean_stale_temps` (older than 10 min), when the writer starts and when an import starts |

## Checklist

### 1. Automatic

- [x] `cargo fmt --all --check`. Local: clean.
- [x] `cargo clippy --workspace --all-targets -- -D warnings`. Local (stable 1.97): clean. New
  pedantic allows, each with a reason: `too_many_lines` on `xmp::merge`, `import::import`,
  `ImportWindow::ui` and `Viewer::new`; `struct_excessive_bools` on `Settings`. CI's 1.100 is
  stricter; checked there.
- [ ] Tests on windows-latest and ubuntu-22.04: in CI on the PR. Local Linux: all pass,
  including 600 cases of the property test.
- [ ] Fuzz smoke and benchmarks: CI (no change to the fuzzed parsers).
- [x] `cargo deny check`: advisories, bans, licences and sources ok. New dependencies:
  `quick-xml` 0.42 (MIT) and `proptest` 1.12 (MIT/Apache-2.0, dev only).
- [x] `cargo audit`: no advisories.
- [x] `reuse lint`: compliant (330/330).
- [x] Screenshots: 18 for Part 4 in `docs/screenshots/part-4` (both themes: viewer with stars
  and labels, output dialog, filter menu, filtered to picks, list of writes, Import window
  before and after, save summary, settings). Looked at. One fault was found and fixed: the
  toolbar overflowed at 1280 px, so the filters collapse into a menu there.
- [ ] Release builds: CI.
- [x] `docs/audits/part-4.md`: this file.

### 2. Data safety

- [x] Nothing writes to the input. Culling and import both use `GuardedWriter` with the folder
  or card as input. `input_untouched.rs` has new cases: replace/remove own files (and refusals,
  including links into the input and hard links), cull reconcile, and import. `cull_props`
  checks bytes and modification times after every step. The e2e test checks the whole card.
- [x] Every new write goes through `GuardedWriter`: `replace_own`, `remove_own`,
  `clean_stale_temps`, `copy_file`, `append_checksums`. The settings and folder records still
  use `imai_app::storage`, the listed helper.
- [x] `input_untouched.rs` covers every new path, refused ones too.
- [x] Temp → fsync → rename. Overwriting is the owner-approved exception only: Imai's own
  recorded files, hash-checked, plain files with one name. Card photos are never replaced.
  `found` files (already there, identical) are never removed.
- [x] Paths: destinations are built from the listing's relative path through
  `split_destination` (no `..`, plain portable names) and resolved inside the output. Session
  and import records give relative paths that go through the same checks before any remove.

### 3. Responsiveness

- [x] UI thread: marks and undo are in-memory. Copies, XMP, session writes, import and card
  reads are on worker threads. Opening another folder hands the old writer to a closing thread,
  so the window does not wait. `Cull::apply` clones the photo list on each key press (about 1 ms
  at 5,000 photos); noted below.
- [x] Long work: batch save and import show progress and can be stopped after the current file.
- [x] Errors: every writer event reaches the status bar; failures stay in a red banner and go to
  the error log with `op` (`cull_copy`, `cull_xmp`, `cull_remove`, `cull_session`,
  `cull_output`, `import_copy`, `import_backup`).

### 4. Network and privacy

- [x] No network. Nothing leaves the computer. Logs carry file names only. A refused output
  folder now logs `log_text` (names), while the user sees the full message.

### 5. Code

- [x] `#![forbid(unsafe_code)]` in imai-cull and imai-app. New `Data::Shared` in `mmap.rs` adds
  no unsafe.
- [x] No unwrap/expect/panic outside tests; `thiserror` in imai-cull (`XmpError`,
  `SessionError`, `TemplateError`, `CullError::NotOwn`).
- [x] `tracing` only.
- [x] Dependencies justified: quick-xml for a real XML parse (string patching would lose foreign
  tags or break on element-form XMP); proptest for the required property tests.
- [x] SPDX headers on every new file.
- [x] Original design; nothing from other apps. XMP field names and label words follow the
  public XMP specification so other apps can read them.
- [x] No secrets.

### 6. UI

- [x] Theme tokens. Label colours are fixed hues (`theme::label_colour`), the same in both
  themes, since a label means the same colour everywhere.
- [x] Dark and light screenshots; reduced motion unchanged.
- [x] Keyboard: every action has a key and is on the shortcuts sheet. Accessible names: the
  filter control is a menu button with text (a combo box had none, which kittest caught).

### 7. Process

- [x] Branch `rs/part-4-cull`, small commits with the trailer.
- [x] PR `Closes #7`, label `part-4`, milestone 2.0.0-alpha.4.
- [x] CHANGELOG under *Unreleased — 2.0.0-alpha.4 culling*.
- [x] Risks below.

## Risks and what was not tested

- ~~**Banners under floating panels.**~~ Resolved by the follow-up below: panels no longer
  float.
- **A copy changed by someone else** (edited in place) is left and reported, and no longer
  counted as Imai's. If the user then re-picks the photo, Imai copies again under the next free
  number. That is by design, but the folder can collect numbered copies.
- **Live mode on a slow drive:** copies queue on the writer thread while culling goes on. The
  status bar shows each write as it lands, and says "copying…" while any are queued (not yet
  how many).
- **Undo is per run:** after reopening, earlier steps cannot be undone (the marks are kept).
- **XMP:** tested on Lightroom-style and hand-written files. Not tested against darktable's own
  sidecar naming (`DSC_0001.NEF.xmp`). Imai writes `DSC_0001.xmp`, which darktable can import
  but does not pick up as its own sidecar automatically.
- **Import capture dates** come from metadata read in card mode (the file is read into memory);
  the copy then usually comes from the OS cache. Not measured on a real card reader.
- **Real cards:** pulled cards are simulated (deleted files). exFAT cache bypass is as in Part 3.
- **Windows:** `replace_own` uses `fs::rename` over an existing file (Windows replaces it).
  Run in CI only; not on the owner's PC.
- `Cull::apply` clones every photo on each mark (simple, about 1 ms at 5,000); to be replaced by
  borrowing if large folders show it.

## Follow-up: owner's review (2026-12-21)

The owner asked for the histogram and the camera and lens settings to move into a right-hand
panel, since floating windows cover the photo, and for the app to look like the RAW culler it is.

- **Panels:** Histogram, Info and Close-up are stacked, in that order, in a fixed panel at the
  right edge. The photo is drawn in the space left of it.
  - Floating panels, the dock button and the "Floating / Docked" setting are removed; Settings
    keeps "Show all panels".
  - Old settings files still load: the `docked` and `pos` fields are ignored.
  - The Info rows are tighter, and the Close-up sizes itself to the room left (at least 20
    units).
  - At 1280 × 800 the panel scrolls to reach the Close-up; on 1080p screens all three fit.
  - Tests: `panels_sit_beside_the_photo_in_order_and_their_state_persists` (order, inside the
    panel, photo never under it, folding persists) and `settings_from_floating_panels_still_load`.
- **RAW first:**
  - The screenshot folder is now Z 8 NEFs (every third RAW + JPEG) and two pre-capture JPEGs,
    not all JPEGs. `imai_raw::fixtures::nef_with` puts real-looking previews in the NEF.
  - Synthetic NEFs carry no decodable raw data, so their histogram falls back to the camera
    JPEG and says so. Real NEFs get the RAW histogram, as tested in Part 3 with the owner's
    files.
- **Status bar:** says "copying…" while writes are queued in live mode.

## Follow-up: independent audit and the owner's second review (2026-12-21)

Two fresh reviewers audited the PR, one for data safety and one for the app. Every confirmed
finding is fixed and has a regression test in `crates/imai-cull/tests/audit_regressions.rs`
(9, plus one bind-mount test that needs root and passed when run with `mount --bind`) or
`crates/imai-app/tests/audit_regressions.rs` (8). The most serious: a second card with the same
file names inherited the first card's marks and copies (photos are now keyed by relative path
and size); `remove_own` could reach outside `Picks/` and `Rejects/` given a crafted session
file (now confined); a card mounted at the output folder was accepted (mount points refused).

Not fixed, judged plausible but not shown: the window between the hash check and the rename in
`replace_own`/`remove_own` (another program writing in those microseconds), an output folder on
the card's own drive, Windows `same_plain_file` on network shares, an XMP with a byte-order
mark, `xmp:Rating="-1"` (Lightroom's reject) read from a card XMP, the cost of cloning marks on
each key press, and no progress shown while quitting waits for writes.

The owner then asked for:

- **Sidecars per editor** (Settings → Image editors): see SECURITY.md for the names and fields.
  darktable and Lightroom both read `DSC.xmp` with `xmp:Rating` and `xmp:Label`; digiKam
  `DSC.NEF.xmp` with `digiKam:ColorLabel`; Capture One `xmp:Label` and `photoshop:Urgency`.
  The digiKam and Capture One mappings come from their documentation and have not been
  checked in those programs. Test: `sidecars_follow_the_chosen_editors`.
- **RAW histogram first**, named above the graph. The synthetic NEFs used in tests and
  screenshots have no decodable raw data, so they show the JPEG fallback; real files were
  checked in Part 3.
- **Sharpness and bursts** (`imai-vision`): variance of the Laplacian after a light blur, in
  the focus area or the middle, on a preview decoded at about 1600 px, mapped to 0–100. Bursts
  are frames from one camera body within one second. Scores are comparable within a burst
  (same scene and settings); across different scenes they are a rough guide only. Not tested
  on the owner's real bursts yet. Test: `every_photo_gets_a_sharpness_score_and_each_burst_its_sharpest`.
- **Filmstrip centring and resizing:** the filmstrip is laid out after the right panel so it
  spans the photo's column; the panel and strip resize by their edges (egui's thin hover line
  only). Tests: `the_filmstrip_keeps_the_shown_photo_in_the_middle_under_the_photo` (first,
  middle, last, Home, window resize, panel drag) and
  `the_filmstrip_and_the_right_panel_resize_by_their_edges_and_remember_it`.

## Follow-up: the rest of issue #7 (2026-12-21)

PR #23 was merged with three items of #7's scope still open; this PR builds them.

- **Keep best (B):** `Viewer::keep_best`. Acts only on a fully measured burst; the sharpest is
  picked, frames the user picked stay picked, the rest are rejected, as one `Book` action.
  Test: `keep_best_picks_the_sharpest_rejects_the_rest_and_undoes_in_one_step`.
- **Compare (V):** `Viewer::compare_view`, drawn in the loupe's place; tiles in pages of four
  among the burst's shown frames; one zoom state shared by all tiles (burst frames share a size;
  a frame of another size is fitted by the first's size, a known limit); the frames on screen
  are queued for decoding right after the current photo. At 100 % up to four full previews are
  decoded, which the memory-sized texture cache bounds. Test:
  `compare_shows_the_burst_side_by_side_and_a_click_chooses_the_frame`.
- **Session scorecard:** `imai_cull::scorecard` (pure; four unit tests with hand-computed
  answers: groups, totals, breakdown order, findings and their thresholds, CSV quoting and
  formula guard) and the app window. Export is a new write path: `Command::Export` through
  `GuardedWriter::next_free` and `write_bytes`, with an `input_untouched` case
  (`exporting_the_scorecard_writes_new_files_only_and_leaves_the_input_byte_identical`: a
  user's file at the name is kept, `../` is refused, the input is byte-identical). App test:
  `the_scorecard_counts_the_session_and_follows_new_marks`.

Not tested: the scorecard on a real season of the owner's files (bucket edges such as the
time-of-day bands may want tuning); findings use the capture's local hour as the camera
recorded it, without time zones.
