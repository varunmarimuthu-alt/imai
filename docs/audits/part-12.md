<!--
SPDX-FileCopyrightText: 2026 Varun Marimuthu
SPDX-License-Identifier: GPL-3.0-or-later
-->

# Part 12 self-audit: birds and mammals, a culling log, tidier code

Asked for by the owner on 26 December 2026. Built on Part 11 (#38).

## What was built, and how it is tested

| Requirement | How | Tests |
| --- | --- | --- |
| Name birds and mammals only; insects, reptiles and the rest are "Others" | `Group::NAMED`, `EngineConfig::others`; one folder `Others`, or `Others/<typed name>`; can be chosen by hand too | `neither_bird_nor_mammal_is_others_for_now`, `reports_each_group_and_loads_the_ready_ones`, `folders_follow_the_name_and_are_safe` |
| Kept for a later version | Lists, router and insect orders stay in the pack; `--groups` still uses them | the earlier engine tests, unchanged; the models workflow |
| A log worth reading for improvements | `culling.*.jsonl`, File → Open log folder | `the_culling_log_says_what_imai_thought_and_what_the_user_did_and_nothing_private`, `the_culling_log_holds_its_lines_as_they_are_and_no_others` |
| Tidy the code | `viewer.rs` 2,220 lines to about 950, in seven new modules by what they do | Moved, not rewritten: every line compared with the old file |

### On real photos, with the real models

45 labelled photos kept out of tuning: all 25 reptiles, butterflies and amphibians are Others, 20 of
them without asking. Birds: first guess right in 10 of 11; mammals in 7 of 9 (with a place).

## Checklist

1. **Automatic.** fmt, clippy, tests, deny, audit, reuse, notices.
2. **Data safety.** No new write to the input or the output. The new log goes to the log folder
   through `imai_app::logging`, listed in SECURITY.md.
3. **Responsiveness.** The culling log's lines are made when a folder is closed and written on the
   log's own thread.
4. **Network and privacy.** Nothing sent. The log has file names, as the error log does, and the
   names of species; no folders, dates, serial numbers or GPS.
5. **Code.** No new library.
6. **Process.** Its own PR.

## Not tested, and what is left

- A name confirmed earlier for a reptile or a butterfly keeps its text, but is now sorted under
  `Others/<name>`. Copies already sorted move only when the user sorts again.
- Three of the 20 birds and mammals were not among the first three guesses, one bird and two
  mammals. This part does not change that.
- The log was not yet read from a real shoot.
