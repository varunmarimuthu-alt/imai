<!--
SPDX-FileCopyrightText: 2026 Varun Marimuthu
SPDX-License-Identifier: GPL-3.0-or-later
-->

# Part 10 self-audit: quality score, best in focus, Autopick

Asked for by the owner on 26 December 2026. Built on Part 9 (#34).

## What was built, and how it is tested

| Requirement | How | Tests |
| --- | --- | --- |
| A score out of 100, weighted | `imai_vision::quality`: sharpness 60, light 20, framing 10, size 10; never more than 35 above the sharpness | `quality::tests`; real photos, below |
| ISO included, not scored | Shown in the Coach and in Info; two lessons that held a high ISO against the user are gone | `iso_is_shown_and_never_judged_and_blown_highlights_are` |
| Keepers shown, not counted | The session's score is the mean of its moments' means of keepers | `the_session_is_scored_by_its_keepers_and_not_by_what_was_culled`: a thousand rejected frames change nothing |
| The best of a burst in focus | On the animal; frames within 0.05 of the best again at full size, on the focus point if it is on the animal | `every_photo_is_scored_while_culling_and_the_best_in_focus_is_marked`; real photos, below |
| Autopick as an option only | `imai_vision::autopick`; off by default, no menu entry until turned on, shows its plan, one undo | `autopick::tests`, `autopick_is_not_there_until_it_is_turned_on`, `autopick_shows_what_it_will_do_…` |

### On real photos, with the real models

| Set | Result |
| --- | --- |
| Demo shoot of 129 (free web photos, some spoiled on purpose), the 87 judged sharp | Score 56 to 100, median 90 |
| The 40 of them judged out of focus or smeared | Score 24 to 61, median 35 |
| 5 bursts of 6 made from one sharp photo each, five frames blurred more and more | The sharp frame named best in 5 of 5; Autopick picked those 5 and rejected 25 |
| Frames softened by 1, 1.6 and 2.4 pixels, with noise and a shifted box | Put in the right order in 156 of 156 pairs |

These faults were made by computer. Real misses are less tidy.

## Checklist

1. **Automatic.** fmt, clippy, tests, deny, audit, reuse, notices locally; CI on the PR.
2. **Data safety.** No new write path. Autopick goes through the same marks as a key press, so the
   guarded writer does the copying. `tests/score.rs` compares the card before and after, and
   `tests/random_use.rs` now drives Autopick too.
3. **Responsiveness.** Measured on the coach's worker, which waits while the photo on screen is
   decoded. The window's own work was timed at 2.5 ms a second for 1,000 photos in a debug build.
4. **Network and privacy.** None. The log has counts only.
5. **Code.** No new library; two unused ones removed.
6. **UI.** Theme colours; looked at in screenshots; every colour is also named in words.
7. **Process.** Its own PR.

## Found by reading the new code again, all fixed

| Fault | Fixed by |
| --- | --- |
| Measuring the photo in hand twice whenever the order was worked out anew | The worker names the photo it holds |
| A photo unreadable for a moment (card pulled) was written down as compared at full size, for good | Only written down when read; tried again when the card is back |
| The Coach measured photos again that already had a score, two seconds each, only for the RAW highlights | Reads the RAW data alone |
| A frame best in focus on the animal could still be marked soft, and rejected by the first pass, because the focus point lay beside the animal | The animal decides |
| The last pass could call another pick sharper than the one marked best in focus | Uses the same ranking |

## Areas for improvement

In the order they matter to the photographer:

1. **Real NEFs.** Nothing here has seen the owner's files: not the limits, not the weights, not the
   speed. Everything below depends on it.
2. **Speed of scoring.** Finding the animal takes 1.5 to 2 seconds a photo on the two-core test
   machine without a graphics card, so 4,000 photos would take about two hours there. A faster
   computer needs less; how much is not measured. Next: the graphics card, and looking for the
   animal in only some frames of a burst.
3. **Insects and spiders.** The model did not find the animal in 16 of 72 test photos, 14 of them
   insects and spiders. With a recorded focus point they still get a score, without size and
   framing; without one, none, and Autopick leaves them.
4. **The weights are chosen, not learned.** They could be fitted to the owner's own picks once a few
   sessions are there.
5. **The eye.** Sharpness is measured on the whole animal, and at full size at the focus point. An
   animal with a sharp wing and a soft eye scores too well when the focus point is not on the eye.
6. **Filter and sort by score**, so that weak photos can be gone through in one go.
7. **Code.** `app.rs` has 3,600 lines, the Settings window alone 300, and the key handling 290.
   Split them before more is added.
8. **Two Imai windows** open at once write the same settings files; the last one wins. Whether two
   windows can disturb each other in one output folder was not checked.
9. **Seven stacked pull requests** wait for the owner. A fault found in the first has to be carried
   through all of them.
