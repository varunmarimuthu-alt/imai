<!--
SPDX-FileCopyrightText: 2026 Varun Marimuthu
SPDX-License-Identifier: GPL-3.0-or-later
-->

# Part 9 self-audit: the coach

Asked for by the owner on 25 December 2026: assess sharpness, quality, settings and focus misses
after culling, as charts, and act as a trainer. Built on Part 7 (#32).

## What was built, and how it is tested

| Requirement | How | Tests |
| --- | --- | --- |
| Tell a focus miss from movement | `imai_vision::clarity`: how much edges lose when blurred again (Crete et al., 2007), along four directions; opposite directions compared | On 53 real photos blurred in known ways, a new set after the limits were fixed: see below. Synthetic: `clarity::tests` |
| Sharpness, exposure, settings, framing | `coach::assess` measures on a worker; `coach::report` groups | `coach::assess::tests`, `coach::report::tests` |
| A trainer: few lessons, with evidence | Eight rules, each with a least number of photos, sorted by photos lost, three shown | One test a rule or more, on made-up sessions with known answers; none given for a good or a small session |
| Charts once culled | `app/coach.rs`, after the save summary or Ctrl+T | `tests/coach.rs`: 40 spoiled photos through the app; screenshots |
| Progress | `coach/history.json`, a line a session | `coach::tests`; not yet seen on real sessions |

### How often the verdict is right

Real photos at 1920 pixels, the animal blurred as named (`how_often_the_verdict_is_right`):

| Damage | Focus or movement told right | A sharp photo called a fault |
| --- | --- | --- |
| Strong (defocus 5 px, smear 15 px) | 184 of 194 | 0 of 53 |
| Mild (defocus 3 px, smear 9 px) | 161 of 194 | 0 of 53 |
| Slight (defocus 2 px, smear 6 px) | 93 of 194; most of the others are not noticed | 0 of 53 |
| Strong, with grain as at a high ISO | defocus 89 of 97, smears only 54 of 97 | 0 of 53 |

So it errs towards saying nothing. Whether the camera or the animal moved is measured but not
claimed on the page: grain and a blurred background hide it too often.

## Checklist

1. **Automatic.** fmt, clippy, tests, deny, audit, reuse locally; CI on the PR.
2. **Data safety.** No write to the input or the output; `tests/coach.rs` compares the photos
   before and after. New files only in the settings folder through `storage` (SECURITY.md).
3. **Responsiveness.** All reading on workers, one processor left free, Stop, and at most 400
   photos. The report is worked out again only when something changed.
4. **Network and privacy.** None. The log has counts only.
5. **Code.** No `unsafe`, `unwrap` or `expect`; no new library. The method is published; no code
   was copied.
6. **UI.** Theme colours; every colour is also named in words; charts have text for screen
   readers; no animation.
7. **Process.** Its own PR.

## Risks and what was not tested

- The map of focus points and the progress chart have not been looked at on real photos: the
  sample photos carry no focus point, and were one session.
- The owner's NEFs. The limits come from web photos blurred by computer, not from real misses.
- Nikon High Efficiency RAWs cannot be decoded, so exposure is read from the camera's JPEG for
  them, and the page says so.
- Advice follows from what goes together in one session, not from an experiment: the light may
  have changed with the setting.
- Without the models the coach looks around the focus point instead of at the animal, and says
  so.

## The audit after it was built

The coach and learning (Part 7d) were read again line by line, and the whole app was driven by
random keys and buttons (`tests/random_use.rs`: 36 different orders of 700 steps with naming,
sorting, undoing and measuring going on). In every one the card stayed byte-identical, the output
held exactly the picks, and reopening found the same marks. Reading found these, all fixed:

| Fault | Fixed by | Test |
| --- | --- | --- |
| P or X while the Coach or the save summary covers the photo decided on a photo not seen | Keys that move or decide wait until the page is closed | `a_photo_behind_the_page_is_not_decided_on` |
| Above 400 photos, half kept and half rejected ones were measured, so the first chart always showed about 50 % kept | Drawn by lot from all decided photos | `a_large_session_is_drawn_from_fairly_and_a_small_one_looked_at_whole` |
| Measured without the models, a photo was never measured again once they were there | Not kept | `what_was_measured_without_the_models_does_not_stand_in_the_way_later` |
| A second shoot from the same card replaced the first in the progress chart | One line a folder and day | `a_card_culled_on_two_days_counts_as_two_sessions` |
| Opening another folder while measuring lost the measurements | Kept | `opening_another_folder_keeps_what_was_measured_so_far` |
| Example pictures could show the wrong photo when the page was opened while the folder was still being read | Waits for the sorting; pictures made again after it | none: found by reading |
| Photos not readable because the card was out were left out for good | Tried again when the card is back | none: found by reading |
| A settings file that is there but could not be read (locked by another program) was later written over, also what was learned | Left alone; a damaged `learned.json` is set aside as `learned-damaged.json` | `writes_only_imai_names_and_round_trips`, `a_damaged_file_is_set_aside_not_written_over` |
