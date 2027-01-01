<!--
SPDX-FileCopyrightText: 2026 Varun Marimuthu
SPDX-License-Identifier: GPL-3.0-or-later
-->

# Part 16 self-audit: culling group by group

Issue #48; asked for by the owner on 27 December 2026: cull in groups made from the times of the photos, go on to the next
group automatically, a star on the best, a choice at first start and in Settings. Built on Part 15 (#47).

| Requirement | Tests |
| --- | --- |
| Groups by time; the open one in full, the others as stacks | `a_group_is_decided_and_the_next_opens_at_its_best` |
| The next group opens by itself, at its best frame; passed-over ones come back | the same, `groups_are_stepped_through_and_left_open_ones_come_round_again` |
| A star on the best of the group | the first test; looked at in the pictures of `showcase_groups` |
| Asked at first start, changed later; all photos stays as it was | `the_first_folder_asks_how_to_cull_once`, `groups_are_stepped_through…`, and every older test, which runs with all photos |

## Checklist

1. **Automatic.** fmt, clippy, tests, deny, audit, reuse.
2. **Data safety.** No new write but the choice in Imai's settings file. Decisions go the same way as before.
   `random_use` now also presses G, Page Down and Page Up at random, with the card checked byte for byte.
3. **Responsiveness.** Groups come from what is already known; nothing is read. A measurement
   (`a_big_folder_stays_smooth`, 4,000 photos in 500 bursts) showed that finding a burst's frames searched
   the whole folder each time. They are now kept ready. In an unoptimised build the strip takes about 3 ms
   a frame, before 11.
4. **Network and privacy.** Nothing new.
5. **Interface.** Same tokens and grid; the question works by keyboard (Esc keeps all photos), and no photo is
   decided while it is open.

## Risks

- Until the capture times are read, and the frames measured, groups can still change and there is no star. The
  next group then opens at its first undecided frame.
- With a filter on, a group is what the filter shows of it.

## Not tested

- The owner's own bursts; the burst gap (0.7 s, in Settings) may want another value for them.
