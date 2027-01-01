<!--
SPDX-FileCopyrightText: 2026 Varun Marimuthu
SPDX-License-Identifier: GPL-3.0-or-later
-->

# Part 17 self-audit: the mouse, learning how you cull, panels that fit, online AIs only

Issue #50; asked for by the owner on 27 December 2026. Built on Part 16 (#49).

| Requirement | Tests |
| --- | --- |
| Left click picks, right click rejects, the next photo comes; only when turned on, only on the photo | `mouse.rs`: `left_picks_right_rejects_and_the_next_photo_comes`, `outside_the_photo_the_mouse_works_as_always` |
| A click decides only the photo the user saw | `a_click_meant_for_something_else_decides_nothing` (closing a menu, a window open, coming to the front, the photo changing under the button) |
| Learning from every pick and reject | `every_decision_of_the_users_is_learned_from_and_only_theirs`, `decisions_add_up_over_folders_and_runs_and_can_be_forgotten`, `it_learns_what_this_photographer_likes` |
| It does not act on what it cannot tell | `decisions_without_a_pattern_teach_it_to_leave_photos_alone`, `it_waits_for_enough_and_never_throws_a_moment_away` |
| Panels keep their share of the window and show everything | `everything_in_the_right_panel_is_shown_at_every_window_size` (960 × 600 to 1920 × 1080), `the_filmstrip_and_the_right_panel_resize_by_their_edges_and_remember_it`; looked at in the pictures of `showcase_window_sizes` |
| Every key shown at the start and from Settings (asked for on 28 December) | `the_keys_are_shown_at_the_start_until_turned_off_and_are_in_settings` (also: nothing cut off at 960 × 600), `the_first_folder_asks_how_to_cull_once` |
| Ollama removed | `a_service_no_longer_offered_turns_the_asking_off` |
| The online AI is robust | `the_next_ai_takes_over_when_one_gives_no_answer`, `the_second_ai_is_asked_when_the_first_gives_no_answer`, `a_reply_that_makes_no_sense_is_asked_for_once_more` |

## Checklist

1. **Automatic.** fmt, clippy, tests, deny, audit and reuse. RUSTSEC-2026-0724 (26 December 2026, `zbus` 5: another program on
   the same Linux computer can cut a program off from D-Bus) is not in the Windows app. The owner decided on 28 December that Imai
   is for Windows only for now, so cargo-deny checks the Windows build, without an exception for it. cargo-audit reads the whole lock
   file and has a noted one, which must be gone before a Linux version ships. The password store uses the corrected `zbus`
   6.9 already.
2. **Data safety.** One new file of Imai's own, `learned/culling.json`, through `imai_app::storage` and listed in SECURITY.md. A
   click takes the same way as P and X. Nothing new touches the input or the output.
3. **Responsiveness.** Learning runs on a thread of its own. Collecting the decisions happens on the UI thread, in a pause of
   at least half a second and at most every five. The Info text was first laid out several times a frame and slowed the
   window; it is laid out once now. Measured in an unoptimised build: 6 ms a frame at rest (9 before this part), 26 to 31 ms on
   the frame that shows a new photo (30 to 34 before).
   Two CI runs timed out waiting for the scores. The cause was older than this part: when the photo measured last was also
   the only one that needed a closer look, that look was dropped as "in hand" and the worker waited for ever. Field Notes
   would then never have been ready. Fixed; `the_photo_last_in_hand_is_measured_again_for_something_else`.
4. **Network and privacy.** Fewer addresses: Ollama, LM Studio and llama.cpp are gone. New: a second AI, off until
   chosen, asked only when the first gives no answer. Someone who had a removed service chosen gets the asking turned **off**,
   not another service in its place.
5. **Interface.** The mouse has a key (M), a toolbar button, a menu entry and a setting. The toolbar's buttons
   overlapped in a 960-pixel window; they stand closer now. The smallest window is 960 × 600 (was 720 × 480).

## Whole-app audit before the first big cull (28 December)

| Found | Now | Test |
| --- | --- | --- |
| **P, X, U, Delete or K held down decided some 30 photos a second, unseen.** Undo could take it back, but only if noticed. Old: from the first parts | A held key decides once; the arrows still repeat | `a_key_held_down_decides_one_photo` |
| The second click of a double click decided the next photo | Clicks in a photo's first 150 ms are ignored | `a_double_click_decides_one_photo` |
| K rejected frames of the group that a filter hid | Only the frames shown | `suggested_rejects_stay_in_their_group_and_hidden_frames_are_not_rejected` |
| With "first pass puts rejects last" on (off by default), bursts broke apart in group mode once everything was measured | They stay whole | the same; fails without the fix |
| A panic on one photo ended the worker for times, sharpness or Field Notes: the rest was never measured | The photo is given up with an error line, the worker goes on | `one_photo_that_breaks_a_worker_is_given_up_not_the_worker` |
| If the thread that writes ended by itself, "Saving…" never did | Decisions kept, the user is told to choose the folder again | `a_writer_that_ended_by_itself_is_not_waited_for` |

Read again without a finding: every path that writes, renames or removes; the steps after culling; the decoder; naming and
the online AI; the panels. The writer ending by itself was tested on its state only, not by breaking a real one.

### The rest of the code (28 December, afternoon)

Read: the card import, folder listing, file parsers, sidecars, naming, search, Field Notes' arithmetic, scoring, Autopick,
bursts, the decode pipeline and the frame loop.

| Found | Now | Test |
| --- | --- | --- |
| **An import that could not read one of the card's folders left it out and still said "Verified".** Someone could have emptied the card. Old: from Part 4 | The folder is named among the failures and the import is not called complete; opening a folder lists it under the skipped files | `a_card_that_could_not_be_read_to_the_end_is_never_called_verified`, `a_folder_that_cannot_be_read_is_told_not_left_out` |
| The same for a listing that broke off in the middle | The same | read only: no way to make a real one fail here |
| The search library forgot the photos of a folder that could not be read just then | They stay known | read only |
| Import, opening a folder and opening the output folder were waited for for ever if their thread ended by itself | Said, and can be tried again | `an_import_that_ended_by_itself_is_not_waited_for`, `an_output_folder_that_never_opens_is_said` |
| One damaged photo could end the search library's worker | The photo is given up | as `one_photo_that_breaks_a_worker_…` |

Measured (optimised build, 2 slow cores, a made-up 8256 × 5504 preview, easier to decode than a real one): the Close-up decodes and
scales the whole preview (313 ms), converts it (150 ms) and hands 180 MB to the graphics card on the window's thread (at least
104 ms here) for each photo looked at for 250 ms, to show a small part of it. Each photo's preview is decoded three times over (screen,
sharpness, score; about 110 ms each). Neither is an error; both are the first things to make faster.

### The Close-up, wider and faster (28 December, evening; asked for by the owner)

| Asked for | Test |
| --- | --- |
| Face sharp: close, wherever the camera focused | `a_sharp_face_is_shown_tight_wherever_the_camera_focused` |
| Face or eye soft and the focus elsewhere: both in view, marked, with a warning | `a_soft_face_with_the_focus_elsewhere_is_shown_with_the_focus_point` (upright and level photos, flat and tall panels), `a_soft_face_is_shown_together_with_the_focus_point` (the whole app, pretend NEFs) |
| No face: the whole animal | `without_a_face_the_whole_animal_is_shown` |
| Only the part shown is made | `only_the_part_asked_for_is_made_and_the_preview_is_kept`, `a_part_is_the_same_as_cut_from_the_upright_photo` (all 8 orientations) |
| A photo that cannot be read | `a_photo_that_cannot_be_read_is_not_tried_for_ever` |

Same machine and preview as above: 412 ms before, 114 ms now, 0.4 ms for another part of the same photo; 179 MB to the graphics card
before, 0.2 MB now. The panel was also looked at with the released models on two real photos, one of them blurred on purpose, with a
made-up focus point.

- An eye is measured only in the best frames and the picks; for the others the face decides.
- Imai knows the focus is not on the head, not what it is on, so it says "off the head", never "on the wing".
- Zooming in within the first second on a photo now makes the full preview then (before, it was often there after a quarter of a second);
  the photo is seen a little softer until it arrives.
- Not tested: a real NEF with its focus point off the head, and the time on the owner's computer.

#### Audit of it, the same evening

| Found | Now | Test |
| --- | --- | --- |
| **Zooming into a photo wider than 8192 pixels (Nikon Z 8: 8256) that the Close-up had shown ended Imai.** The preview kept for the Close-up was let through 2 % too big for the graphics card. In one installer (run 52299274964) for about two hours; the owner was told at once | The limit is strict; only the Close-up's own small parts have the 2 % | `zooming_a_photo_the_close_up_holds_fits_the_graphics_card` (failed before, at 8256 pixels), `no_part_is_bigger_than_the_graphics_card_takes` |
| With the card out, the Close-up emptied itself and tried again every second | Once, when the card goes and when it comes back | read only: no card here |
| Only the middle of the focus area counted, so a wide area over the head was "off the head"; the square was always small | The area counts, and is drawn as large as it is, amber if the camera missed | `a_focus_area_that_reaches_the_head_is_on_it` |
| The circle was green, as if sharp, when sharpness could not be told; and was drawn around an eye too small to judge | White then; around the face, which was judged | read |
| At 100 % without a face it looked between the animal and the focus point, and the words still named the wide view | At the eye, face or focus point, and says which | read |
| The last full preview (up to 136 MB) stayed in memory with the panel closed; a photo already left was still decoded | Both let go | read |
| Before the screen preview was there, an empty panel | The thumbnail | read |

Also tried: 300 random jumps, zooms, closings and pauses (`hurrying_through_photos_always_ends_with_the_close_up_of_the_one_on_screen`)
and places at and over the photo's edges in panels of any shape (`whatever_was_measured_there_is_something_to_show`): no finding.

### The first real import (29 December; reported by the owner, with his log)

His log: 8,180 files imported and checked in about 18 minutes, none failed; then `folder opened photos=0 skipped=2`.

| Reported or found | Now | Test |
| --- | --- | --- |
| **The imported photos could not be seen.** They are filed in a folder per day; the folder above was opened without its subfolders, and Imai's own two lists were called skipped | Photos in the folders inside are taken when there are none above them; Imai's lists, `desktop.ini`, `Thumbs.db` and Nikon's `NC_FLLST.DAT` are not mentioned; a folder without any says so and offers another | `a_folder_that_files_photos_by_day_opens_with_all_of_them`, `a_folder_with_no_photos_at_all_says_so` |
| Whole files were read from a card for a time and a focus point | Read in parts: about 0.5 MB instead of 30 for the headers, about 4 MB to show it. Same result as a whole read for 27 real Canon RAWs (CR2, CR3) and every made-up kind of file | `parts_say_what_the_whole_file_says`, `far_places_are_fetched_and_nothing_else`, `a_failed_read_is_tried_again`; `card_speed` example |
| For Nikon's HE and HE* files the whole file was read only to learn that its RAW data cannot be decoded | Not read | read |
| Culling waited for the import | It can start at once from the card | `culling_starts_while_the_card_is_imported`, `background_work_waits_but_never_for_ever` |
| No folder could be made or renamed; the selected folder was not the one taken | Both | `folders_are_made_renamed_and_taken_in_the_chooser`, `the_folder_chooser_changes_nothing_on_the_card`, `folders_are_made_and_renamed_never_over_another`, `bad_names_are_refused`, `a_folder_imai_writes_to_keeps_its_name`, `the_card_is_only_ever_looked_at` |
| After a refused name the field had lost the keyboard if the disk was slow (found by the Windows build) | It takes it back | the chooser's test, on Windows and with a disk slowed on purpose |
| Settings small; no way to save or go back | A page over the window | `settings_fill_the_window_and_saving_asks_to_go_back` |
| Show all panels did only part of it, unseen behind Settings | All of it, and in the Options menu | `show_all_panels_brings_everything_back_at_its_usual_size` |
| Boxes of many sizes, two at once, no OK | One size and place, one at a time | `the_boxes_have_one_size_and_place`, `skipped_files_are_told_once_with_an_ok` |

- CLAUDE.md rule 2 stands: making and renaming folders is in `GuardedWriter`. Renaming a folder of the user's own is new,
  and happens only at his word, never in the input.
- Not tested: a real card in a real reader (the time gained is counted in bytes, not seconds); `Open in File Explorer` on Windows.
- If another program makes an empty folder of the same name in the instant between Imai's look and its rename, the system
  may put the renamed folder in its place. A folder with anything in it is never replaced.

### A card is imported, never culled (29 December, the owner's decision)

This takes back *Import and start culling* and *Open card*, made the same night.

| Asked | Now | Test |
| --- | --- | --- |
| Never cull from a card; import first | Told by `is_camera_card` on the opening worker; the import comes up with the card filled in | `a_card_is_imported_and_never_culled_itself`, `a_camera_s_card_is_told_from_other_places` |
| A card put in starts the import | Noticed within two seconds; not in the middle of a cull | `a_card_put_in_opens_the_import`, `a_card_is_told_of_when_it_comes_and_when_it_goes` |
| Everything copied, videos and others apart | `Videos`, `Others`, each verified and in the backup | `videos_and_other_files_go_to_their_own_folders`, `culling_and_importing_leave_the_card_byte_identical` |
| The imported folder is offered, then culling | *Your photos are here*, *Start culling* | `a_card_is_imported_and_never_culled_itself` |
| A folder is read first, then shown | A bar until every photo is read; keys wait | `photos_are_shown_once_the_folder_is_read` |
| Other files not mentioned | Only unreadable photos and folders are | `opens_a_folder_lists_photos_and_reports_skipped_files` |

- Risk: a card without a `DCIM` folder is not taken for a camera's card and opens as a folder. Cameras always make one.
- Not tested: noticing a real card on Windows, and readers that show a card as a fixed drive.

### "Only the JPEGs are being picked" (29 December, reported by the owner while culling)

His keepers folder was read, with his leave: 175 picks, 175 NEFs of the full size, and 175 JPEGs. Every pick was a NEF, but the
camera's JPEG was copied after each, so its name was the last on the status line, and a viewer of pictures shows only the
JPEGs. The histogram also said *Embedded JPEG (RAW could not be read)* for every one of his High Efficiency files (seen on
12 of his NEFs). His decision: RAW files only.

| Now | Test |
| --- | --- |
| A JPEG is never a photo to cull, with a RAW or without | `only_raw_files_are_culled` |
| Only the RAW is copied; Imai's JPEG copies are taken out, never one that was changed or whose original is gone | `only_the_raw_of_a_pick_is_copied`, the viewer's and the end-to-end test |
| The histogram names the RAW file, in a quiet colour | read, and on his NEFs |
| A key pressed as the reading of a folder ends decides nothing (found by the Windows build) | `photos_are_shown_once_the_folder_is_read` |
| Splash and maker's name | `the_splash_names_its_maker_and_goes` |

- CLAUDE.md rule 4 holds: only `GuardedWriter::remove_own` removes, only what Imai copied, only with the recorded hash.
- Pre-capture bursts are JPEG only and so are not shown any more unless Settings says so. The owner was told.

### Audit of the night's and morning's work (29 December, asked for by the owner)

Walked again: everything written or removed on disk, the import, the partial card reads, the folder chooser, Settings, the
splash, his logs (no error, no failed copy), and the dependency, licence and privacy scans. Then his own cull was replayed in
the new version: his 629 decisions and the records of his keepers folder as the version before left them, on made-up files of the
same names. Result: 175 picks, 454 rejects, opened at the first undecided photo, 175 NEFs untouched, Imai's JPEG copies taken
out, and a JPEG changed since, one Imai did not make and Lightroom's XMP all left alone; the input byte-identical. His 12 NEFs
read in parts give the same headers and pictures as read whole (1.2 to 2.1 MB of 30).

| Found | Fixed | Test |
| --- | --- | --- |
| **Serious, and older than this part.** Two photos of the same name *and* size, taken at different times, culled into one keepers folder: opening the second emptied the record of the first, and its copy was removed from the keepers | The earlier record is set aside with its copies; a photo without marks changes nothing; a capture time once known is not forgotten | `photos_of_the_same_name_and_size_never_cost_each_other_their_copies` |
| The keepers folder could be brought up to date before the capture times were read, which is what tells such photos apart | It waits for them | the replay |
| Tests that count frames failed on a busy Linux machine | They allow for a worker asking for a frame | `ui`, `screenshots` |

### The update after the first real cull (30 December, the owner's list of ten and one more)

Measured on his 629 decisions. Before: the frame called best was one he had rejected in 12 of 23 bursts, and 272 of 454 rejects
were called sharp. The cause, seen on 74 of his frames: the measure took in the ground around the head, and a small head was judged
on a picture a quarter of the size.

| Asked | Now | Test |
| --- | --- | --- |
| Sharpness and best of burst are wrong; say nothing if unsure | `clarity::head`: full size, the head alone, told from its surroundings by colour. On 17 frames kept aside, the 6 he kept read 0.36 and more, 10 of his 11 rejects 0.32 and less; the other one is sharp. A star needs a sharp face and a lead of 0.03 | `a_soft_head_on_sharp_ground_is_soft`, `every_photo_is_scored_while_culling_and_the_best_in_focus_is_marked` |
| Close-up on the face; drag; click to zoom there; kept for the burst | Done | `the_close_up_shows_the_face_wherever_the_camera_focused`, `the_close_up_is_moved_by_hand_for_the_whole_burst` |
| Thin yellow circles, with a switch | Done; not where the finder is unsure and saw no eye | looked at on his burst |
| Wheel zoom | Done | `the_wheel_zooms_where_the_pointer_is` |
| A way back; skipped photos | Done | `the_way_back_leads_to_the_photo_being_culled`, `what_was_passed_over_is_told_at_the_end_and_comes_up_on_request` |
| Clearer bursts; the photo in view bigger | Every photo in the filmstrip, headings, no stacks | `a_group_is_decided_and_the_next_begins_at_its_first`, looked at |

- Decisions learned from before are measured anew: the old numbers mean something else (`taste.rs`, `MEASURE`).
- "Learned as it goes" for the circles is not there yet. Where the user moves the Close-up is written to the culling log, on his
  computer only, so the finder can be taught from it.
- Risks: the limits were set on one eagle and looked at on five other birds (12 photos); other cameras and mammals were not tried.
  Every photo is now looked at in full size in the background, which takes longer: the burst in view comes first.
- A photo without a face has no score and no star. Autopick leaves it to the user.

### Faces, the star that learns, and sorting that can be resumed (30 December, asked for by the owner)

- The owner's 2,870 decisions with the old measurements: within the 55 moments with both a kept and a
  rejected frame, the sharpest face was kept in 19 (chance: 14), whether the eye is seen told most, and
  no combination was better than luck allows. So what is learned is tested on held-back moments and
  not used until it wins.
- Copy, paste and links never worked: `eframe` was built without its `clipboard` and `links` features,
  and the tests hand events in themselves. Now on, with a test that they stay on.
- Settings were drawn behind the floating windows; those now wait while Settings are open.
- What the grid decides goes through the same undoable edits as every other decision; it writes no file.

### Sorting that stands on its own, and an audit of the whole (30 December, asked for by the owner)

What his logs and records of the first real sort said:

| Seen | Cause | Now |
| --- | --- | --- |
| Peregrines named Laggar; guesses such as Taita and Gray Falcon, Socotra Buzzard | "little rann of kutch" is no town, so names were weighed against the birds of the whole world | Parks, reserves, states and countries are places; the place is asked first and shown as understood |
| "naming ended, ok=false" | The AI had no key, and none could be pasted | Clipboard on |
| JPEGs in the species folders | Copied by the version before `copy_jpegs` | Taken out with the next save or sort (Imai's own copies only, while the originals are there) |
| The detector loaded 24 times in five minutes | One run for every photo decided | Photos are looked at together, at most every 30 s |
| No error in the error log; no frame over 31 ms in 125,513 | | |

Found while going through the new flow, and fixed before it was released:

- The place typed was looked up again for every moment; once now.
- A look at photos only to learn from them made a naming asked for meanwhile do nothing.
- A name given while a save ran was not followed by its file until the next change.
- A photo taken out of a species was put back when names were found again and Imai was as sure as before.
- One species could show twice when one of its names came from an AI and the other from the list.
- With the drive away, the page said that copies were in their folders.

Whole code: no write to photos outside `GuardedWriter`; the other places that write are Imai's own
folders as listed in SECURITY.md, and tests; no new network call; no file access on the window's thread;
`unsafe` only in `imai-raw::mmap`. RUSTSEC-2026-0740 and -0741 (zbus, zvariant; Linux only): updated.

### Sanctuaries, misheard names and migrants (30 December, asked for by the owner)

- `wild_places.csv`: some 2,000 parks, sanctuaries and birding places by the names people use, put together by
  hand. Only the country (in India also the state) is taken from it. A mistake in it would weigh names by the
  wrong country, which is why the place understood is always shown.
- `protected_places.csv`: 39,344 protected areas from `GeoNames` (CC BY 4.0, credited in NOTICE.txt and
  REUSE.toml), made by `tools/build_protected_places.py` in its workflow and brought in by the owner. A look-up in
  all of it takes under 0.1 s, on a worker.
- Found while trying 60 names against the real lists: "Sathyamangalam forest" was taken for Forest, a parish in
  Guernsey. Words that only say what a place is (forest, lake, national park) are never taken for one.
- A name nearly like a place is only taken when nothing is called just so, and never for four letters or fewer.
- The countries around count for a quarter. They are those with a town within 800 km of the place; for places
  known only by their country, of its middle.

### A hostile audit of the whole (30 December, evening, asked for by the owner)

Read again with the aim of breaking it: the end of the cull, sorting, review, names, learning, the session, the
ledger and its writer thread, the face grid, the Close-up's workers, places, storage. `random_use.rs` now also
plays with sorting, the review and the face grid, in a folder that was culled and in one that is only sorted; it
checks besides that no decision changes while species are looked over, and that every copy is in the folder Imai
believes it is in. Random text in many scripts is thrown at the place look-up. Found and fixed, each with a test
that fails without its fix unless noted:

- **A photo no longer picked kept its copy in Picks** when saving is set to *When I save* (not the default).
  The save left out photos without marks, though they had copies. The writer now decides from its own record.
- **Sorting a folder without a cull taught Imai that the user keeps everything.** The photos were noted under another
  id than the one learning looks for. The old test looked before anything was measured, so it could not see it.
- **A photo picked, or picked again, after sorting** stayed outside its species folder until a name changed or
  Imai was started again. Found by the random runs, once they were made to stay in the review: the first ones
  rejected nearly everything and hardly saw it.
- **A save stopped while sorting** left the wish to name, so the next plain save went on to name by itself.
- **A double click in the review**, to see a photo large, also marked it as wrong.
- **Folder names of species typed in Tamil, Kannada and other Indian scripts** lost the pulli or virama, so they were
  misspelt. "Con", "Aux" and the like, which Windows refuses, get "(name)" after them. "???" is no name.
- **Looking at photos again to learn from them** replaced what had been found with the place known by guesses made
  without it. They showed only if the user took a name back. (By reading; no test.)
- A Mac's `._DSC_0001.NEF` files were listed as photos that could not be read.

Suspected and cleared, by reading: a folder for sorting that cannot be opened, the face grid when undo leads to another
burst, a second window, a writer that ends in the middle of a save.

### Season, faces, mammals and regions (31 December, asked for by the owner)

- **Field test** (`crates/imai-id/tests/field.rs`, `.github/workflows/regions.yml`): 252 mammals and 388 birds from
  iNaturalist, taken in 2026 (after the model was made), with their own place and date. Whole run, with
  the country's list alone: first guess right 77 % and 82 %, 26 filed as sure under a wrong species. By region
  (`regions.csv`): 85 % and 86 %, 18 under a wrong species. (Commit 3508e51 says 79 → 87 % and 86 → 91 %. Those figures
  were worked out from the scores within the right list, and left out photos taken for another kind of animal.) The
  numbers were chosen on half of the photos; the other half did as well. Some of the 20 show several species, or are
  splits of one (giraffes). The photos come from the same source as the records, which favours common species.
- **The lists** are the ones the Regions job made (run 52862513330), handed over by the owner; the checksum of the file is
  the one the job printed. Checked: every species of India's lists has its key; the most recorded around Pollachi are
  House Crow, Red-vented Bulbul, Bonnet Macaque, Gaur and Asian Elephant; the Pintail is away from April to September.
- **Taken for another kind of animal**: 30 of the 636 get no species, mostly birds taken for reptiles; 17 of them go to
  *Others* as sure. It was so before (29 and 18). Not changed here: there are no reptile photos in the test to show what
  a stricter rule would cost.
- The season (`seasons.csv`) changed almost nothing on these photos: few were of birds out of season. It once left a
  Blue-cheeked Bee-eater in January to be checked that was right. It is a guard, not a gain that could be measured.
- **Indian Flying Fox**: none of six right at first guess. The model hardly knows its present name; place does not help
  enough. Most go to *check*; one confirmed name teaches it.
- **Faces shown by the user**: tried on 35 real photos with the real models by "showing" feet as faces 34 times. The
  pattern was learned, would have spoiled 7 good faces, and so was not used. No real correction by the user exists yet:
  in 2,870 logged decisions the Close-up was never moved.
- A told face is trusted without question for its own burst: a wrong one makes the scores of that burst wrong until it
  is taken back with a double click. After the folder is closed it can only be shown again, not taken back.

## Risks

- What is learned rests on what Imai measures. Someone who keeps photos for pose or rarity will see it stay unsure, which it says.
- The limits (80% and 4%) are chosen and reported on the same held-back decisions, so the shown agreement is slightly kind.
- Below 9 points the Info text is small. It gets there only in small windows with many rows.

## Not tested

- The learning on real culls: only on made-up decisions so far.
- The online AIs with real keys.
- A real mouse on Windows; the tests send the same events the system would.
- Pasting into the released Windows program: it needs the real clipboard. That the window is built with it is
  tested.
- How many more names are right with the place known: the first real sort after this will show it.

### Three folders, and a stress test (31 December, asked for by the owner)

**Three folders.** `Picks` holds `Birds`, `Mammals` and `Others`, with the species inside; what still needs a name is in
`To name` inside one of them. Folders Imai's copies have left are removed if empty (`GuardedWriter::tidy_empty`): only
inside `Picks/` or `Rejects/`, only by a call the system refuses for a folder with anything in it. An `.xmp` still goes
beside a photo with stars or a label, as that is how an editor hears of them. *Part 7's note that emptied folders stay
is no longer so.*

**New tests**: `imai-app/tests/killed.rs` (Imai killed again and again, in CI), `imai-app/tests/stress.rs` (by hand:
10,000 photos; a full drive; a drive pulled out), four in `imai-cull/tests/audit_sorting.rs`, one in `cull_e2e.rs`.

| Found | How | Now |
| --- | --- | --- |
| Killed after a copy was removed or moved and before that was written down, the record said a copy was there: a photo picked again was **never copied, and nothing was said** | killed at random | The session file says when Imai is at work (`open_since`); left there, folder and record are compared (`Ledger::recover`) |
| A save is recorded every 25 photos: copies made since were taken for the user's own, so sorting made second ones | read | Known by the checksum list, which now tells "found" from made |
| Killed in the middle of a move, a copy kept both names, and later got a third, `-2` | killed at random | One name goes, only if both are proven to be one file |
| Two windows: the folder let go of was refused for an instant | a test that failed 15 times in 60 | Let go of before the answer |
| Counting all photos several times a frame: over 60 ms a decision with 10,000 | 10,000 photos | 28 ms; with 2,000, 13 ms before and less now |
| A full drive was told as `write .imai-tmp-…: os error 28`; a pulled one as a session "changed since" | small disk | In plain words |
| *Made and mended during this work*: the output folder chosen again while open had two writers for an instant, and later saves were refused | the drive test | The first ends before the second begins, also when it is chosen twice at once (found on Windows by the build); only the writer in charge closes the record; test (failed 13 times in 60 before, 0 now) |

**Result**: 400 kills in 16 sequences. No original changed, no file under its own name was ever incomplete, no keeper was missing, and what
was lost of the decisions was at most 0.4 seconds old. Forty random sequences of 900 keys and clicks, each for culling and for
sorting: no failure.

**Left as it is**

- Killed in the moment between a copy getting its name and the line in the checksum list, that one photo may keep a second
  copy: Imai cannot prove it is its own, so it does not touch it. Seen 4 times in 400.
- After a crash, a keeper the user has taken out of the folder in the meantime is copied again. After a normal end it is not.
- Not tested: a real power cut on a real drive (the system's own cache is not lost when a program is killed), and large
  folders of full-size RAW files (the 10,000 were small ones).

### After the owner's cull (1 January)

His log of 31 December: the folder was opened at 17:47:08, faces were first looked for at 17:49:07, at 281 ms a photo,
while he decided 1,220 photos in ten and a half minutes. Three causes, all of them ours: nothing was looked for until
the sharpness of the whole folder was known; nothing was looked for while he was moving; photos behind counted as much as
those ahead.

| Asked for | How |
| --- | --- |
| The Close-up is centred when the photo appears | The next 24 photos' faces come before anything else (`score_jobs`, `faces_wanted_soon`) and wait only for the photo on screen; what the animal does is worked out later. The Close-ups of the next 3 to 11, by the time one takes on this computer, are made ahead, one at a time (`CloseUp::ask_ahead`) |
| His own place goes with him | `Viewer::hand_in`: moved with the face or the animal in the burst; in later ones, within ten minutes, only where no sure face is found |
| New picks | `Names::settle`: the keepers when sorting last ended; others are new. In the names record, so it outlives Imai |

**Risks and what is not tested**

- Looking for faces while he moves takes processor time from decoding. It waits while the photo on screen is not there
  yet; how this feels on his computer only he can say. Not measured there.
- Found by the full test run before this went up: with behaviour moved to the second look, a photo without a face (a bird
  far off in flight) got none. Mended in `closer`. The test that nothing is measured while the user moves now holds the
  new rule: only the coming faces, neither the slower look nor photos far off.
- The same place on another animal: a burst after the first may be of something else. It then shows that part of it until
  a face is found or he double-clicks.
- A folder sorted with an earlier Imai: everything that has a name counts as sorted.
- The steps to get a key are those of the companies' own pages of December 2026, and may change.

### Views for bursts, RAW or JPEG, and updates (1 January, asked for by the owner)

| Asked for | How |
| --- | --- |
| Four views for bursts, chosen at the start with photos | `settings::BurstView`; `viewer/bursts.rs` (before, now, next; the row of faces), `viewer/winner.rs` (the better one stays), `viewer/faces.rs` (all, then a shortlist). Only where a burst of two or more is on screen; the owner chose them from mock-ups of 1 January |
| The start: keys, AI key, basic settings, bursts | `app/start.rs`, one window after the other. Nothing can be decided behind them |
| RAW → RAW, RAW → RAW and JPEG, JPEG → JPEG | `settings::Files`; the new `StandaloneJpegs::Only` leaves RAW files out and takes JPEGs beside a RAW as photos |
| A newer Imai at every start | `imai_id::updates`, `app/updates.rs`. **This departs from rule 6 of CLAUDE.md** (every call opt-in) because the owner asked for it; the switch is shown before the first call |

The raccoon in the window for bursts is a public-domain photo; none of the owner's photos are in Imai.

**Found by the hostile audit of this, and mended**

| Found | Now |
| --- | --- |
| **JPEG keepers taken away**: with RAW and JPEG kept, choosing *Cull JPEG* was taken for "no JPEGs beside RAW files", and Imai's copies of them went from the keepers folder. Originals were never touched. Shown by a test before it was mended | They stay (`Settings::set_files`; `choosing_jpegs_takes_no_keeper_away`) |
| Ctrl+, over the first windows counted as having answered the basic settings, so updates would have been looked for by someone never shown the switch | Put away without an answer |
| X (reject all) asked for its second press at one pair and took it at another | Asks again at each photo; says *the rest* when some are kept |
| A burst undone with Ctrl+Z did not open in its view again | It does |
| *No face to compare* while faces were still being measured; names over each other in the shortlist | In words, and cut to their place |
| Dragging the edge of the row of faces ran ahead of the pointer | Stays under it |

**Checked**: `tests/bursts.rs`, `tests/files.rs` (every file in, every file out, and the folder byte for byte and time for
time as it was), `ui.rs` (each window in the smallest size; updates with a pretend list, without internet, skipped and
turned off), random use with the new keys and buttons, and all views looked at with the owner's photos.

**Risks and what is not tested**

- In a burst, *before, now, next* takes the place of Histogram and Info; they are back at the next single photo.
- The row of faces and the better one stays cut faces out of the full preview on three workers: on a slow computer a face is
  blurred for an instant. Not measured on the owner's.
- Nothing newer than this Imai is published yet, so the look-up has only met the real list in a test with a copy of its form.
- A folder culled as RAW and as JPEG keeps one record and one keepers folder for both.

### A suggested keeper, backing up a card, and faces while it copies (1 January, asked for by the owner)

| Asked for | How |
| --- | --- |
| A suggested keeper in each burst, switched on where the burst views are chosen | `viewer/keep.rs`, `Settings::suggest_keepers`. Only a frame with a sure face, clearly sharp at full size (0.36), and an eye that is seen and sharp (0.50) can be suggested (`is_sound`); without one, Imai says so. Not before the last frame of the burst was looked at |
| It stays small beside Info until the burst is over | `keeper_panel`, in every view, also with all panels closed. Enter or its button keeps it and rejects the rest in one step; frames he picked stay picked; what he rejects is not suggested again |
| It learns | Among the frames that pass, the learner of 27 December chooses once it is proven better than the sharpest (`liked_best`). The culling log says what was suggested and whether it was taken |
| A card import purely as backup | `imai_cull::backup`: everything under its own name and folder in `Card <first day>`, through `GuardedWriter`, each copy read back; again, only what is new. Then where it is, and whether to cull it |
| Culling from the card too | *Cull from the card, without a copy*. **This loosens the owner's rule of 29 December** (never cull from a card), by his words of 1 January; it is never the default |
| Faces while the card is copying | `app/ahead.rs`: each checked copy is looked at while no folder is open, or the open one is done with. What is found is kept in `notes/ahead.json` until the folder is opened |

**How good the suggestion is**, tried on his own decisions of 26 and 27 December before it was built (40 bursts in which
he kept some frames and rejected others): the frame he kept was named exactly in about one burst of three, whatever the
rule (luck: 23 in 100); within two frames of it in 75 of 100 (luck: 58). So sharpness does not say which of several sharp
frames he likes. What the rule does do is never offer a soft face or eye, which the earlier ones did. Of 70 bursts, 44 had a
frame to suggest. That is why nothing is decided by itself.

**Found by the hostile audit of this, and mended**

| Found | Now |
| --- | --- |
| Enter in the face grid decided that burst and, by the same press, would have taken the suggestion of the next | One press, one burst |
| A backup on a USB stick holds a `DCIM` folder and was taken for a card: *Start culling* would have brought up the card window again | `is_camera_card` knows Imai's own backups |
| After an import the form could still be changed, and *Start culling* then led to a folder the photos were not in | The form rests until the next card, and the place is remembered from the start |
| J, Info and the star could each call another frame the best | With suggestions on, all mean the one suggested |
| The first photo was measured again although it was known | What is known is taken in before measuring starts |
| Counting what was looked at ran through every photo in every frame | Only when something changed |
| Names and *Soft* over each other in the face grid | Cut to their place |

**Checked**: `imai-cull/tests/import.rs` (the card byte for byte as it was after a stopped, a full and a repeated backup, and
with other photos of the same names there), `bursts.rs`, `windows.rs`, random use with suggestions on, and every view looked
at with the owner's photos.

**Risks and what is not tested**

- The speed of copying while faces are looked for is not measured on his computer. Copying waits for nothing but the photo on
  screen; both use the same disk.
- A card whose first day was deleted since the last backup goes to a new folder, all of it: twice the room, nothing lost.
- An animal that is small in the frame, turned away or asleep has no clear eye, so Imai suggests nothing there.

### Backup only if it fits, of any folder or drive, and an audit of the whole code (1 January, later; asked for by the owner)

| Asked for | How |
| --- | --- |
| A backup only if there is enough room | `imai_cull::space`: what is not there yet is added up, in whole blocks with 64 MB to spare, and compared with what the drive has free (`fs4`). Too little, or a drive that does not say: nothing at all is copied, and the numbers are told. The same for an import and its backup |
| Of a laptop's drive, an SSD and so on | *Only back up* takes any folder or drive. Its copy is called as it is (a card's, by its first day). Nothing in it is looked at, and culling is not offered |
| Culled only once it is safe | The window comes up with *Only back up* chosen, and culling is offered only when every file was copied and read back |

**The whole code was read again, as a hostile reader would**: the writer, the record of copies and its worker, import, backup,
settings and session files, everything that uses the network, the keys, the folder chooser, the viewer, the pipeline, measuring,
naming, search, sorting and the review of species. The writer, the record, the network and the pipeline needed nothing.
Found and mended:

| Found | Now |
| --- | --- |
| With the window of the card (or the quit, skipped-files or About box) over the photo, P, X, K and Enter still decided the photo behind it | They wait until it is closed; Escape closes the card's window, and the copying goes on |
| The folder a backup was being written into could be renamed in the chooser | In use, as for keepers and imports; a renamed backup folder is followed |
| Stop, and quitting, waited for the file in hand: minutes for a large video | Within the file, and nothing of it is left behind |
| A card or a drive pulled out was told as one error for each of thousands of files, in a box of any length | It ends there; eight are named, and the rest counted |
| Copies had the day they were made as their date, which for videos and documents is the only date there is | Backups and imports keep each file's date |
| Names beginning with a dot were left out of a folder's backup without a word, and so were links | The files are copied; links are counted and told |
| Looking for leftovers went through the whole drive a backup is on | Only the folder of that backup |
| An edited XMP gave the photo's JPEG a second copy | Only the XMP gets a number |
| The chooser went to the card even where another folder had been chosen | It begins where the user was |
| Two Imai windows could each write `notes/ahead.json` over the other's | The first window keeps it, as with what is learned |
| Quitting during a backup spoke of an import | Its own words |

**Risks and what is not tested**: Windows' own answer for free space on a network drive (only its error is); a backup of a whole
system drive, where files in use cannot be read and are told as not copied; the speed of backing up again, which reads every file
on both sides to be sure they are the same.

### Cull or sort, and nothing else (1 January, evening; asked for by the owner)

Importing, backing up and looking for faces while a card copies are gone, with all that the two sections above say of them
(`imai_cull::{import, backup, space}`, `app/ahead.rs`, `fs4`, and the writer's dates, pace and stop). `GuardedWriter` writes only
keepers again. The suggested keeper stays: it has nothing to do with backing up.

| Asked for | How |
| --- | --- |
| Two things from the start: cull, or sort | The first page and the File menu: *Cull a folder*, *Cull from a card*, *Sort a folder* |
| Cull a folder on the computer, into a folder of his choice | As before |
| Cull straight from the card, SD or CFexpress, with a warning before and the promise that nothing on it is touched | `app/card.rs`: one window, however a folder on a card is opened. What to cull and keep, and where the keepers go, are in it |
| Only the keepers are saved, rejects are untouched | As for a folder; the card is the writer's input |

**This replaces the owner's rule of 29 December** (a card is always copied first), by his words of 1 January.

**A forensic audit: what goes wrong when the card itself is culled, and no copy of it.** Found and mended:

| Found | Now |
| --- | --- |
| **Every card is `E:\`.** The second card of an evening found the marks record of the first, and its keepers would have gone into the first one's folder; sorting would have taken them for new picks of that shoot | The photos on it tell whose record it is; each card has its own marks and folder, 20 are remembered, and one put in again goes on where it was (`Pointer::for_card`, `a_second_card_at_the_same_place_is_another_shoot`) |
| **Keepers could be put on the card.** The writer refuses a folder inside the opened one, but with `E:\DCIM\100NZ8__` open, `E:\Keepers` was allowed: Imai would have written to the card | Anywhere on a card is refused, before a folder is made there (`keepers_cannot_go_to_the_card`, byte for byte) |
| **On Windows no drive was ever seen as removable.** The path is made canonical (`\\?\E:\`), the system's list says `E:\`, and to Rust the one is never inside the other. Files on a card were memory-mapped, and pulling the card out while one is read ends the program | The form is taken off first (`without_verbatim`); a card the user agreed to cull from is always read into memory, also in readers that call it a fixed drive |
| Sorting a folder of keepers opened whatever card was in now, if theirs had had the same letter | Only the card they came from; otherwise the folder itself |
| The next *Cull a folder* began on the card, which may be gone | It begins at the last folder on the computer |
| The question about a card stayed open over the folder opened instead, and after the card was taken out | It goes |

**Checked**: `tests/windows.rs` (a card culled, one kept and one rejected, every byte and every time on it as before), the
writer's own `input_untouched.rs`, random use, and both themes looked at.

**Risks and what is not tested**

- No card reader was used: how fast and how warm is for the owner to say. The Windows mending is tested on the paths, not with a card.
- A drive whose top folder holds a `DCIM` is taken for a card, as some readers call cards fixed drives. A backup drive filed that
  way is asked about too, and keepers cannot go to it while it is culled.
- A card found under another drive letter than last time starts with no marks; its keepers folder stays, and a new one is made.
- Sorting after a cull looks at the photos on the card: it has to stay in until then, and the window says so.
- `notes/ahead.json` from the builds of today stays in Imai's settings folder, unused; it can be deleted.

#### The audit run again, over everything (1 January, night; asked for by the owner)

Read once more as a hostile reader would: the guarded writer, the record of copies and its worker, the chooser, reading and
decoding, measuring, the burst views, the suggested keeper, naming, sorting and the review, the settings store, the network and the
keys. The writer never touched a card, and no keeper was lost or doubled. What was found has one cause: a card is a folder that can go away,
come back, or be another one, in the middle of anything. Mended:

| Found | Now |
| --- | --- |
| **RAW or JPEG, chosen in the card's window, acted at once on the folder still open**: its JPEG keepers were taken out again, even if the user then pressed Cancel | It counts from *Start culling* on, and the open folder is closed first (`the_choice_for_a_card_leaves_the_open_folder_alone`) |
| **Photos not read yet when the card went out were left out for good**, as "skipped", also once it was back | They are read when it is back |
| **The first keeper chosen while the card was out was never copied**: no keepers folder could be opened, and nothing tried again. Later ones failed until the next save | Both are copied when the card is back, or the next time it is opened |
| **Another card in the same reader was taken for the one being culled** | Not unless one of its photos is there as it was; the banner stays until then |
| On Windows a reader without a card answers "not ready": with the card out, marks could not be saved nor keepers sorted, as the writer asked the card who it was | It need not ask there |
| Naming and the searchable library still memory-mapped files in readers that call a card a fixed drive: pulled out, that ends the program | Read into memory |
| Sharpness, RAW histogram and faces that could not be had while the card was out stayed missing | Looked for again |
| A card out and in again within a second left *Card removed* on a photo for good | Noticed by the photo that is missing |
| Another choice of RAW or JPEG in Settings while culling a card brought up the warning again, and no photos | Opens it anew |
| A card culled as JPEG and then as RAW was taken for two | One: its photos are looked for on the card, not only among those shown |
| Choosing where keepers go made an empty folder there for a shoot of which nothing was kept | Only when something is |
| With mouse culling on, a click on the photo beside an open box decided it | It waits until the box is closed |
| Escape with the card's window over Settings closed Settings; the window came up between those of the start; the chooser jumped to a card after the user had gone elsewhere | In order |

**Checked**: eight more tests in `tests/windows.rs`, one in `tests/mouse.rs`, and a new kind of random use, of a card
(`random_use_of_a_card_never_harms_it_or_loses_a_pick`): pulled out and put back in the middle of anything, its window opened and
closed, the files changed. Afterwards every byte and time on it is as before, and every keeper is there exactly once, in one folder.

**Still not tested**: a real reader on Windows ("not ready" is reasoned from what Windows documents, not seen); a card pulled out in the middle of
Windows writing to the computer's own drive.

#### A third time, by machine (1 January, night; asked for by the owner)

After two readings, the searching was left to machines.

| Attack | Result |
| --- | --- |
| Every index, slice and subtraction that could end the program, listed by Clippy's strictest lints; those without an evident guard looked at by hand | Each has its guard |
| The ten fuzzers of the RAW readers, four minutes each: over 400 million damaged files | No crash |
| Imai's own files damaged at random, 280 times over (settings, marks, names, learning, notes, measurements, locks, the output's record, sidecars): cut short, zeros, a bit turned, values of the wrong kind, paths leading outside | Imai opens and every page draws; nothing on the card changes; nothing is written outside; no photo in the output is altered |
| An output drive that runs full | Told; goes on when there is room |
| 8,000 photos culled from the first to the last | 0.4 s to list them, 32 ms a decision on two cores, 573 MB at the end |
| The start page and the card's window in the smallest window (960 x 600) | All of it fits |

Mended: one unreadable value in `settings.json` set every choice back, the keepers folder included; now only that one
(`settings.rs::mended`). Two labels in the card's window stood higher than their buttons.

Left as it is: if a single photo's entry in Imai's own record of marks is altered and the file is otherwise whole, which a
power cut does not do, that photo is no longer a keeper and its copy is taken out of the output. The original is untouched, as it has to be
there for the folder to open. A record cut short or emptied is made good from the output's own.

**New**: `imai-app/tests/damaged.rs`, in CI.
