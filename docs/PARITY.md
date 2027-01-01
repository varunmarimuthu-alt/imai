<!--
SPDX-FileCopyrightText: 2026 Varun Marimuthu
SPDX-License-Identifier: GPL-3.0-or-later
-->

# Imai 1.x culling, in Imai 2

Part 5's "done when": Imai 2 does everything Imai 1.x does for culling. Each line of the 1.x
README's culling features, and where it is in Imai 2 (keys as in 1.x unless noted).

| Imai 1.x | Imai 2 | Where / test |
| --- | --- | --- |
| P / X / U with auto-advance; Delete rejects; Ctrl+Z (a burst action undoes in one step) | Same; K and first-pass confirmations undo in one step | `viewer.rs` tests, `space_backspace_and_delete_work_as_in_imai_1` |
| Space next, Backspace previous; hold Space to peek (an option, off by default) | Same | same |
| Stars 1–5 / 0, labels 6–9, written as XMP next to copies | Same; sidecars per editor (Part 4) | `cull_props`, `xmp` |
| Filters: decision, ISO, lens, capture time, stars, label | Same (Ctrl+F, Ctrl+Shift+F) | `filters_by_iso_lens_and_time_join_the_decision_filter` |
| Progress saved; reopening resumes at the first undecided frame | Same | `decisions_survive_reopening_the_same_folder_at_once` |
| Bursts within 1 s (adjustable), two bodies kept apart | 0.7 s by default (adjustable); bodies kept apart even when interleaved; pre-capture joins | `crates/imai-vision/tests/moments.rs` |
| Burst view (B) | B: the whole burst, moment by moment | `compare_pins_…_show_them_all` |
| Sharpness at the focus point, or the sharpest part; % of the burst's best, ★ on the best | Score per camera, % of the moment's best in Info and Compare; amber "Best focus" | `analysis.rs`, `every_photo_gets_a_score_…` |
| J sharpest; K keep current, reject rest | Same, per moment | `j_jumps_…_k_keeps_it_…` |
| Compare (C): sharpest pinned, step through the rest, synced zoom, closes at the next burst; Shift+C, Shift+P / Shift+X | Same, per moment | `compare_pins_…` |
| Survey (V): 2–4 frames, Z zooms each to its own focus point | V: the whole moment, Z each to its own focus point | same |
| Z / double-click 100 % at the focus point or cursor | Same | `viewer.rs` tests |
| Focus point box (A) | Same | `imai_1_keys_work_for_the_aids` |
| Close-up panel (/) | Same (it was C in alpha.4) | same |
| Focus peaking (E), sensitivity and colour | Same, on the GPU | `tests/gpu_overlays.rs` |
| RAW histogram and clipping view (H), per-channel clipped % | Histogram panel (Shift+H) from the RAW data, clipping view on H | Part 3, `gpu_overlays` |
| First pass: keeper ◆ and soft ≈; optional reject + move to the end; Ctrl+Shift+A | Same (suggested amber, "Soft"); never copied until confirmed | `the_first_pass_puts_soft_frames_last_…` |
| Last pass (Ctrl+L): softer duplicate picks, soft picks, blown, undecided; optional move to end | Same; dashed red in the filmstrip | `the_last_pass_flags_…` |
| Card import (Ctrl+I) with backup, renaming, date folders, verify | Left out (the owner, 1 January 2027): backing up is the user's own business. Ctrl+I culls straight from the card | `tests/windows.rs` |
| Card cache: RAWs copied to a fast disk while culling from a card | Different by design: each card file is read once into memory and shared by every reader (Part 3), cleared when the card is pulled | `a_card_file_is_read_once_for_every_reader` |
| Filmstrip boxes: green picked, red rejected, dashed red flagged, amber current | Green, red, dashed red; the current photo in the accent colour, amber for the suggested frame | screenshots |
| Zoom: F fit, Ctrl+1/2/3 | Same | `imai_1_keys_…` |
| Wheel: smooth zoom at the cursor | **Different:** Ctrl + wheel steps fit → 100 % → 200 % at the cursor; the plain wheel moves between photos | `ctrl_wheel_zooms_…` |
| L locks zoom *and position* across frames, off by default | **Different:** L keeps the zoom between photos, on by default, re-centred on each photo's focus point (the eye moves between frames); off, each photo opens at fit | `imai_1_keys_…` |
| Ctrl+O, Ctrl+Shift+O, Ctrl+E | Same | menu, shortcuts sheet |
| R: render this frame from RAW data | Same | `develop.rs` (manual check: synthetic NEFs have no decodable raw data) |
| I info, S filmstrip, F11, F1 | Same | `imai_1_keys_…` |
| Every optional feature can be switched off in Settings | First pass, suggested rejects, peaking colour and sensitivity, burst gap, sidecars, saving mode | Settings window |

Not culling, and not in Imai 2 yet: species identification (imai-id, Part 6).
