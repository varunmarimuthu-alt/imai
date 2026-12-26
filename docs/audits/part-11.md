<!--
SPDX-FileCopyrightText: 2026 Varun Marimuthu
SPDX-License-Identifier: GPL-3.0-or-later
-->

# Part 11 self-audit: Field Notes, the face, and work behind the culling

Asked for by the owner on 26 December 2026, with the improvements listed in `part-10.md`.
Built on Part 10 (#36).

## What was built, and how it is tested

| Requirement | How | Tests |
| --- | --- | --- |
| A better name than Coach | **Field Notes**, everywhere: page, files, settings folder | `tests/notes.rs` |
| Culling is fast first | One decoding worker is kept free of full previews; sharpness, scores and Field Notes wait while a photo is decoded, and the last two until it has been shown for half a second | `full_previews_leave_a_worker_for_the_next_photo`, `nothing_is_measured_while_the_user_moves_through_the_photos`, `tests/culling_speed.rs`, below |
| Cull with RAW files | A folder with RAW files shows those; the status bar counts the JPEGs left out | `library::tests` |
| The animal's face in the right panel | `imai_id::head`, shown by the Close-up panel, whole or at 100 % | `head::tests`, `the_close_up_shows_the_whole_face`; real photos, below |
| Field Notes in the background, shown at the end | On the scoring thread; a quiet line in the status bar; opens once when everything is decided or saved | `field_notes_open_once_when_every_photo_is_decided`, `field_notes_stay_closed_after_autopick_or_when_turned_off` |

### The improvements from Part 10

| Item | State |
| --- | --- |
| 1. Real NEFs | Waits for the owner's files |
| 2. Speed of scoring | In a burst the animal is followed by its head, about ten times quicker than finding it; the detector runs again every eighth frame |
| 3. Insects and spiders | Where the detector finds nothing, the head finder is asked alone |
| 4. Weights learned | Optional, off at first; after 40 bursts, never far from the usual weights, sharpness at least 40 |
| 5. The eye | Sharpness is measured on the face; the eye alone is not told from it |
| 6. Filter and sort by score | In Filters (Ctrl+F) |
| 7. Long files | `app.rs` 3,679 lines to about 1,080, in nine modules |
| 8. Two windows | A folder is open in one window only; shared files belong to the first window |

### On real photos, with the real models

| Set | Result |
| --- | --- |
| Head on 284 photos kept out of training | In the crop in 283 |
| Head through the whole app's own code, 57 free web photos of birds, mammals, reptiles and insects | 56; the one missed is a moth seen small on grass |
| Moved crops of the same photos, as in a burst | Head in 170 of 171; followed without the detector 139 times at 0.48 s, against 4.9 s for finding it (busy two-core machine) |
| Where the followed animal is said to be | Overlaps the detector's box by 0.86 in the middle, 0.64 at the worst tenth |

| Demo shoot of 129 pretend NEFs, 40 of them spoiled on purpose | 27 found out of focus and 13 smeared, as before the face was used |
| 5 bursts of 6, one sharp frame each | The sharp frame named in 5 of 5; all 30 scored within half a minute |

### Culling speed

30 pretend Z 8 NEFs with 45-megapixel previews, two cores, no graphics card, release build,
background work on:

| Pace | Photo on screen (median) | 9 of 10 | One frame, 99 of 100 |
| --- | --- | --- | --- |
| 4 photos a second | 8 ms | 1.0 s | 2.8 ms |
| 1 photo a second | 3 ms | 13 ms | 2.5 ms |

With the background work off the numbers are no better, so it costs the culling nothing that can
be measured here. The slow ones are the first photos after opening the folder. A computer with
more cores decodes more photos ahead; the owner's was not measured.

## Checklist

1. **Automatic.** fmt, clippy, tests, deny, audit, reuse, notices locally; CI on the PR. The model
   pack with the head output was built and checked by the models workflow on both systems.
2. **Data safety.** No new write to the input or output folder. New in Imai's own folder: the
   empty lock files (SECURITY.md). The new developer example only writes into a folder it creates.
3. **Responsiveness.** Nothing new on the UI thread but arithmetic; frame times above. Locks are taken
   on the storage thread.
4. **Network and privacy.** None. The log has counts only.
5. **Code.** No new library. No `unsafe` outside `imai-raw`'s `mmap`.
6. **UI.** Theme colours, looked at in screenshots.
7. **Process.** Its own PR.

## Found by reading the new code again, all fixed

| Fault | Fixed by |
| --- | --- |
| Looking at Field Notes in the middle of a cull kept them from opening at the end | Only a look at the end counts |
| Closing the save summary opened Field Notes a second time | Once a folder |
| A window refused a folder also let go of the one it still had open, so another window could take it | It keeps its folder |
| Learned weights could stay just under 100 and never reach the floor | Shared out again at every step |
| A Close-up as wide as a portrait photo could end the app, through a rounding error (seen in the demo run) | `the_close_up_stays_within_the_photo_whatever_the_panel` |
| The face was the last panel on the right, half below the window's edge | It is the first |
| Full previews for the Close-up could fill every decoder, and the next photo waited | One worker is kept free |

## Not tested, and what is left

1. **Real NEFs, real misses.** All of the above was seen on web photos and faults made by computer.
   Reading real NEFs was tried on six free ones (D5600 and D7200, from raw.pixls.us) in CI: all
   six opened, in 1.9 ms each; no focus point was found in them. None was from a Z 8.
2. **The eye.** A face in focus with the eye just out of it still counts as sharp.
3. **Weights.** The learning was tested with made-up picks only; that is why it is off at first.
4. **The graphics card.** The detector runs on it where Windows allows; its speed was not measured.
5. **Windows by hand.** Two windows and the locks are tested by CI on Windows, not with the
   finished program.
6. **An older model package** has no head output. Imai then measures the animal instead of the
   face, and the Close-up stays on the focus point.
7. **Eight stacked pull requests** wait for the owner.
