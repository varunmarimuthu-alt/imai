<!--
SPDX-FileCopyrightText: 2026 Varun Marimuthu
SPDX-License-Identifier: GPL-3.0-or-later
-->

# Part 14 self-audit: the end of a cull

Issue #44; asked for by the owner on 27 December 2026: save by itself, say it is done, show the coaching, then ask
whether to sort. Built on Part 13 (#43).

| Requirement | Tests (`tests/finish.rs`) |
| --- | --- |
| Saved by itself once every photo is decided, not before, and not at once | `saved_told_and_sorted_without_asking_for_each_step` |
| "Done", Field Notes, then the question; sorting names and moves the copies | the same |
| Stopping there; not asked again; not started by opening a finished folder | `one_who_only_culls_stops_there_and_the_next_shoot_is_not_asked_about` |
| Each shoot a folder of its own, also when cards name theirs alike | the same |
| Save keepers ends a cull with photos left open; a drive that is away is not made up for | `save_keepers_finishes_a_cull_with_photos_left_open` |

## Checklist

1. **Automatic.** fmt, clippy, tests, deny, audit, reuse.
2. **Data safety.** No new way to write: saving and sorting are the ones there were, through
   `GuardedWriter`. The shoot's folder is a name that does not exist yet, looked for on the opening
   thread. The input is byte-identical after the whole flow.
3. **Responsiveness.** The flow only watches and starts what already runs on workers.
4. **Network and privacy.** Nothing new. If the user has turned on an AI second opinion, sorting asks it as
   naming always did.
5. **Failures.** A save with failures, or with files left alone, shows its summary first. A stopped save or a
   stopped naming ends the flow: nothing is sorted by itself after Stop.

## Not tested

- The owner's own shoots, and how long naming takes on his computer.
