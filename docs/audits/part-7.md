<!--
SPDX-FileCopyrightText: 2026 Varun Marimuthu
SPDX-License-Identifier: GPL-3.0-or-later
-->

# Part 7 self-audit: naming in the app

Part 7 comes in small steps, each its own PR: **7a naming (this one)**, 7b sorting into species
folders, 7c settings (language, AI choice and key), 7d learning from confirmed names. Built on
Part 6 (#27), which waits for the owner's photos.

## 7a: what was built, and how it is tested

| Requirement | How | Tests |
| --- | --- | --- |
| One button names the culled list, offline, with progress | `imai_app::naming` runs `imai_id::workflow` on its own thread; only picks, one name per moment, sharpest first | `tests/naming.rs`, `picks_are_named_…` |
| Confirm or correct from the top three | Names window: 1–3, Enter, Up/Down, search, typed name, Take back, Confirm the sure | same, and `another_name_is_searched_…` |
| Nothing lost | Names kept per photo in the settings folder; a confirmed name is never replaced by a run | `a_run_can_be_stopped_…`, `the_record_comes_back_…` |
| Models missing | The window says what to install | `without_the_models_…` |
| Works with the real models | `real_photos_are_named_by_the_real_models` (ignored: needs the pack) | Run here on 12 labelled sample photos: 8 sorted without asking, all 8 right; 4 to check; photos unchanged |

## Checklist

1. **Automatic.** fmt, clippy, tests, deny, audit, reuse green locally; CI on the PR. Screenshots
   of the window in both themes looked at.
2. **Data safety.** No new write to the input or the output. The one new file is
   `names/names-<hash>.json` through `imai_app::storage` (listed in SECURITY.md). The photos are
   byte-identical before and after (`tests/naming.rs`).
3. **Responsiveness.** Models, photos and lists are read on workers; one processor stays free;
   Stop ends the run after the moment in hand; closing waits at most 10 s for it. Rows are
   worked out only when marks or moments change.
4. **Network and privacy.** None: the app is built without `imai-id`'s network feature. The log
   has counts only, no names, places or paths.
5. **Code.** No `unsafe`, `unwrap` or `expect`. No new third-party library in the build that Part
   6 had not brought in.
6. **UI.** Theme tokens only; every action has a key or a labelled control; the reduced-motion
   setting is not concerned (no animation).
7. **Process.** Part of #10, which stays open until 7d.

## Risks and what was not tested

- Speed and accuracy on the owner's NEFs, and any GPU: not tested (files and hardware pending).
- Windows with the real models: CI builds and runs the pretend ones only.
- If two species were picked in one moment they get one name; 7b must let them be told apart.
- A place that is not found is reported, and names are then not checked against a place.
- The town typed for naming is kept in the settings file.
