<!--
SPDX-FileCopyrightText: 2026 Varun Marimuthu
SPDX-License-Identifier: GPL-3.0-or-later
-->

# Part 5 self-audit: imai-vision and the photographer's aids

Branch `rs/part-5-vision`, PR into `next`, closes #8. Built on `next` after #23 and #24
(which had already brought Laplacian sharpness, 1 s bursts, keep best and a first compare
view; this part reworks them to the Part 5 prompt). The owner asked on 2026-12-21 for Imai 1's
behaviour as the target ("done when Imai 2 does everything Imai 1.x does for culling"), so the
keys follow Imai 1; `docs/PARITY.md` maps every 1.x culling feature.

## What was built, and how it is tested

| Requirement | How | Tests |
| --- | --- | --- |
| Sharpness: Laplacian or Tenengrad, picked by test; on the screen preview; focus point first, then the whole frame; normalised per camera; background; cached in the session | `imai_vision::sharpness`: both measures on a 3 × 3-blurred grey image; Tenengrad chosen (`MEASURE`). Focus region from the camera's focus area; the whole frame as the 90th percentile of an 8 × 8 tile grid. `normalise` scores each camera against its own 90th percentile (square root, so scores follow contrast). Measured on `imai-sharpness` from the 1600-px preview; kept per folder in Imai's data folder (`analysis/`). | `tests/sharpness.rs`: steps of blur keep their order; **the choice**: with noise, Tenengrad kept all five scenes in order, the Laplacian three (the Laplacian separates sharp from slightly soft more, but swaps neighbours); shuffled frames rank back; the focus point is measured where focused; per-camera normalisation. App: `measurements_are_kept_and_not_measured_again`. |
| Benchmark: under 20 ms per preview | Everything done to a decoded 1600 × 1067 preview (grey, Tenengrad in whole numbers for the focus region and the tile grid in one pass, clipped shares): about 11 ms here in release. The JPEG decode before it is benchmarked in imai-raw. | criterion `benches/sharpness.rs` with a CI check (< 20 ms); a release-only test with the same target |
| Focus peaking (colour selectable) and clipping, by keys, on the GPU | `imai_app::gpu`: wgpu paint callback, WGSL shader reading the photo's pixels (plain RGBA, uploaded once per photo and level, at most six kept); rules from `imai_vision::overlay`. E and H; colour and sensitivity in Settings. Drawn in the loupe and in every moment view. | `tests/gpu_overlays.rs` (lavapipe in CI): every pixel of a test card matches the CPU rule, peaking and clipping; `overlay` unit rules; screenshots `peaking` and `clipping` |
| Bursts: gap setting, default 0.7 s, same camera; a pre-capture burst and the frames after it form one burst | `group_bursts` per body (interleaved bodies stay apart); pre-capture → normal allowed up to 2 s | `moments.rs` golden cases, `pre_capture_frames_and_the_frames_after_the_press_are_one_burst` |
| Moments: split where the gap grows or the focus point jumps; explainable; shown as Moments | `split_moments`: a pause ≥ 0.25 s and ≥ 3 × the median of up to four gaps either side; a focus jump > 25 % of the frame. Each split carries its reason (`Split::describe`), shown in Info. | `golden_moment_splits`, `each_split_says_why` |
| Ranking within each moment; best suggested (amber), not decided | `rank`; `assist::first_pass`: suggested unless soft; amber tag and border in the filmstrip and tiles; nothing is marked | `first_pass_suggests_the_sharpest_and_marks_the_soft`, `every_photo_gets_a_score_a_moment_and_each_moment_one_suggestion` |
| Compare 2–4, synced zoom and pan at the focus point, suggested pinned first, exits when the moment ends; Survey for a whole moment | `viewer::views`: Compare (C, Shift+C, Shift+P/X), Survey (V, Z to each own focus point), Burst view (B). Leaving the moment closes the view with a note. | `compare_pins_the_suggested_frame_first_and_survey_and_burst_show_them_all`; screenshots |
| First pass (optional): soft frames suggested as rejects at the end of the filmstrip, never copied until confirmed | Settings: first pass (on), suggested rejects at the end (off). `order()` puts undecided soft frames last; Ctrl+Shift+A rejects them as one step. | `the_first_pass_puts_soft_frames_last_and_rejects_them_only_when_confirmed` |
| Last pass: review of picks with warnings (soft, clipped, duplicates) | `assist::last_pass` (softer pick of the same moment, soft, much softer than the best, > 2 % blown, undecided); review window (Ctrl+L), flagged picks optionally last, dashed red | `last_pass_warns_about_picks_and_lists_the_undecided`, `the_last_pass_flags_the_softer_of_two_picks_and_can_put_it_last` |
| Done when: everything Imai 1.x does for culling | `docs/PARITY.md`. Added for it: J/K per moment, filters by ISO, lens and time, N, A/F/L/S, Ctrl+1/2/3, R (render from RAW), Ctrl+E / Ctrl+Shift+O, resume at the first undecided photo | `imai_1_keys_work_for_the_aids`, `filters_by_iso_lens_and_time_join_the_decision_filter`, reopen test |

Issue #8's draft also asked for clipping figures in the scorecard: blown highlights (from the
preview) are now a scorecard breakdown.

## Checklist

### 1. Automatic
- [x] `cargo fmt --all --check`
- [x] `cargo clippy --workspace --all-targets --all-features -- -D warnings`; every new pedantic
      allow carries a reason (single-letter image names, long drawing functions)
- [x] Tests on windows-latest and ubuntu-22.04 (CI on #25, all features)
- [x] Fuzz smoke and benchmarks (CI; the new sharpness bench passes its 20 ms check)
- [x] `cargo deny check`
- [x] `cargo audit`
- [x] `reuse lint`
- [x] Screenshots for both themes, looked at: compare, survey, burst, peaking, clipping
- [x] Release builds uploaded (CI artifacts)
- [x] This file

### 2. Data safety
- [x] Nothing new writes to the input. The RAW render and the overlays only read; the
      measurements go to Imai's data folder through `imai_app::storage` (listed in SECURITY.md).
- [x] No new write path in the output folder (the first pass's confirmed rejects go through the
      existing writer; nothing is copied before confirmation).
- [x] `input_untouched.rs`: no new output write path, so no new case; the existing cases cover
      rejects.
- [x] Copies unchanged.
- [x] Paths: the cache file name is Imai's own (`analysis-<hash>.json`), checked by the store.

### 3. Responsiveness
- [x] Measuring, the RAW render and starting the file manager run on their own threads. The
      first pass, ranking and moment splits are worked out on the UI thread: pure arithmetic over
      the folder's numbers, no disk or pixels. Timed for 5,000 photos: about 2 ms in a release
      build (14 ms in debug), so while measurements stream in it runs at most every 200 ms.
      The overlay upload happens in the render callback, not in the UI code.
- [x] The scorer's queue is replaced each time the current photo changes; dropped work stops.
- [x] Errors: an unmeasurable photo says so in Info; a failed RAW render says why in the status
      bar; a missing GPU renderer says so when an overlay is asked for.

### 4. Network and privacy
- [x] No network. One external program: the file manager, on request (SECURITY.md).

### 5. Code
- [x] `imai-vision` forbids unsafe; no unsafe in the app's new code.
- [x] No unwrap/expect/panic outside tests.
- [x] Logs: one new warning (file manager not started), no paths.
- [x] New dependencies: `bytemuck` (MIT/Apache/Zlib, already in the tree via wgpu) for the
      uniform buffer; `criterion` as a dev-dependency of `imai-vision` (already used by
      `imai-raw`).
- [x] SPDX on every new file.
- [x] Nothing copied from other apps; the 1.x Python was read for behaviour (the first and last
      pass thresholds, 60 % and 25 %, are kept so suggestions match 1.x).
- [x] No secrets.

### 6. UI
- [x] Theme tokens throughout (amber is `tokens::SUGGEST`); overlay colours come from the
      peaking setting and two clipping constants.
- [x] Dark and light screenshots; reduced motion respected (no new animation).
- [x] Every new action has a key, shown in the shortcuts sheet; tiles, combos and checkboxes
      have accessible names (the accessibility check runs in every UI test).

### 7. Process
- [x] Branch, small commits with trailers, PR into `next`.
- [x] PR #25: `Closes #8`, `part-5` label, milestone 5 (#8 on the board: the owner moves it).
- [x] CHANGELOG under *Unreleased* (alpha.5).
- [x] Risks and what was not tested: below.

## Risks

- **Key changes from alpha.4.** B, C and V mean what they meant in Imai 1, not what alpha.4
  shipped two days earlier; the shortcuts sheet and CHANGELOG say so.
- **Thresholds tuned on synthetic frames.** The moment rule (0.25 s, 3 ×, 25 % of the frame)
  and the soft thresholds (60 %, 25 %) are explainable but untested on the owner's own bursts.
  The portrait fixture showed one effect: a rotated frame's focus point is elsewhere, so it
  starts a moment; real rotated bursts keep their orientation, so this should be rare.
- **Normalisation drifts while measuring.** A camera's reference (its 90th percentile) settles
  only once its frames are measured; early scores can move a few points. Ranks within a moment
  do not depend on it.
- **GPU memory.** Up to six photo textures are kept for the overlays (a full preview is up to
  180 MB); they are freed least-recently-used. With overlays off, nothing is uploaded.
- **Suggested rejects at the end** change the filmstrip's order; navigation now goes by place
  in that order (a regression risk for any code that assumed ascending indices; the known
  places were changed and tested).

## Not tested

- Real Nikon bursts (Z 8 / Z 9) for the moment splits, the sharpest pick and peaking's
  sensitivity; CC0 samples would help.
- The RAW render on real files (the synthetic NEFs have no decodable raw data), and on Windows.
- Ctrl+E on each system (it starts an external program).
- Peaking on very large full previews on low-end GPUs.

## Follow-up: the owner's independent audit (2026-12-23)

Two fresh reviewers audited the PR, one for imai-vision, the GPU overlays and data safety, one
for the app, the keys and parity with 1.x. Every confirmed finding is fixed and its test is in
the repository: `crates/imai-app/tests/audit_part5.rs`, `audit_gpu.rs` (GPU, in the CI
screenshot job), `audit_cache.rs`, `crates/imai-vision/tests/audit_edges.rs`, plus new cases
in `viewer.rs` and `gpu_overlays.rs`.

Confirmed and fixed:
- **Peaking vanished with clipping on**: both overlays shared one uniform buffer (found by both
  the reviewer and me). Each overlay has its own entry now.
- **Another photo's peaking over a new one**: textures were keyed by the pixels' address, and
  the allocator reuses a freed preview's address for the next photo of the same size (20 of 20
  times in the audit). Entries now hold their image, so the address cannot be reused.
- **Overlays missing on Survey tiles past the sixth**: eviction counted callbacks, not frames.
  Entries are stamped with egui's pass and never evicted in the frame that draws them.
- **A photo that failed to measure once was never measured again**, even after reopening:
  failures are no longer saved. The cache key adds the capture time (a reformatted card's
  same-named, same-size file is measured afresh), and entries for files no longer in the
  folder are dropped.
- **The time filter's end crept forward** each frame; **K under the Unmarked filter** stayed on
  a hidden photo; **N from a hidden photo** skipped the first shown one; **Compare pinned a
  hidden frame**.

Fixed from plausible findings: index-held state cleared on re-sort (and places worked out
before resuming); R waits its turn behind a render under way; flagged picks leave the end once
no longer picked; Esc closes the Last pass and Filters; the last pass lists flagged picks only
(undecided photos as a count); filter ranges worked out once; Ctrl+E waits for the file manager;
suggested rejects move to the end only once every photo is measured, so frames do not hop while
you cull. Parity: Delete rejects, Backspace goes back, Space goes forward, peeking with Space is
a setting (off, as in 1.x); PARITY.md now says where Imai 2 differs (wheel, L).

The benchmark now times everything done to a decoded preview, not only the sharpness pass. That
first measured 22 ms, over the target; integer luma (54/183/19 of 256, used by the shader too,
so CPU and GPU peaking still agree pixel for pixel) and an integer Tenengrad pass without a
per-pixel closure bring it to about 11 ms.

Settled with the owner: the camera's pause while writing its pre-capture buffer (assumed
1.2 s in the test, not measured on a Z 8 or Z 9) is not a pause for moments, so the pre-capture
JPEGs and the RAW frames after the press are one moment; a real pause later still splits.
Golden test: `pre_capture_frames_and_the_frames_after_the_press_are_one_burst`.

Left as is: the analysis cache is serialised on the UI thread every 5 s while measuring (about
a millisecond for a few thousand photos).
