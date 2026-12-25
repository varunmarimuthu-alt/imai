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

# 7b: sorting into species folders

Its own PR, on top of 7a.

| Requirement | How | Tests |
| --- | --- | --- |
| Named picks into species folders inside Picks, unsure ones into one folder | `Command::Sort` on the writer thread; `Ledger` records each photo's folder and reconciles as for any other move | `tests/naming.rs`, `named_picks_are_sorted_…` |
| Originals never touched; nothing overwritten; no copy lost | Imai's own copies are moved with `GuardedWriter::move_own` (approved by the owner on 2026-12-25; CLAUDE.md rule 4), or copied and verified first where that is not possible | `tests/input_untouched.rs`, `sorting_into_species_folders_…`; `tests/audit_sorting.rs` |
| Can be undone, stopped, resumed | Undo sorting; the save's own progress and Stop; the folder is in `imai-session.json` | same |

Checklist: the same as 7a, and:

- **Data safety.** Folder names come from the species lists or the user's text and are cleaned
  (`imai_id::workflow::safe_name`), then checked again by `GuardedWriter`.
- **Sessions.** One holding species folders is written as schema 2, so an older alpha refuses it
  instead of forgetting the folders; others stay at 1.

Risks and what was not tested:

- A pick not copied yet needs the card when it is sorted; the others do not.
- On Windows a move cut short between its two steps can leave a second copy under the old name.
- An emptied folder (say, `To name`) is left behind: Imai removes files, never folders.
- Two picks with the same file name in one species folder get `-2`, as elsewhere.
- Sorting on Windows and on exFAT drives: only through CI's tests, not by hand.

# 7c: the second opinion in Settings

Its own PR, on top of 7b. The place came with 7a. Names are
in English only: the owner dropped Tamil names on 25 December 2026.

| Requirement | How | Tests |
| --- | --- | --- |
| Any AI the user wants, open ones included | The services Part 6 knows, or any address that speaks the common form; model chosen or typed; "Check that it answers" lists the models | `ai::tests`, `tests/second_opinion.rs` |
| Off until turned on | `AiChoice::default().on == false`; the Names window says who will be asked | `the_ai_is_asked_only_when_on_…`: no request while off, one for the one unsure pick when on |
| The key is safe | System password store through `keyring-core`; on worker threads; emptied from the field when saved or when Settings closes; no key in errors or logs | same test reads every file Imai wrote; `an_error_never_shows_the_key` |
| A failing AI costs only its opinion | The offline names stay and the window says why | `a_wrong_or_missing_key_…` |

New libraries: `keyring-core`, and per system `windows-native-keyring-store` or
`zbus-secret-service-keyring-store` (MIT or Apache-2.0, all from the keyring project).

Risks and what was not tested:

- The real password stores are tried by `the_systems_own_store_keeps_and_forgets_a_key`: GNOME
  Keyring here on 25 December, Windows Credential Manager in CI. `KWallet` was not tried.
- A locked password store may ask the user to unlock it, and naming waits for the answer.
- No real AI was asked from the app (no key yet); a pretend one on this computer was.
- A crop around an animal can hold a person standing close to it. Only photos with a person and
  no animal are held back.

# 7d: learning from confirmed names

Its own PR, on top of 7c. `imai_id::learned` compares a photo with the moments the user has
confirmed (their embeddings) as well as with the species lists; the models never change.

| Requirement | How | Tests |
| --- | --- | --- |
| Confirmed names improve later guesses, measured | Closest reference per species adds to its score (the published Tip-Adapter form) | `how_much_learning_helps` (ignored: needs the pack): on 38 labelled photos, each named knowing the others, the first guess was right for 36 instead of 29, and photos sure but wrong went from 3 to 0 |
| A look-alike never sorts itself | A name learning put first against the models is always left to check; an unsure name becomes sure only when every species in the running has references | `a_confirmed_look_alike_never_…`, `a_sure_name_against_…` |
| At once in the same folder, later in others, typed names too | `Names::liken`; `learned.json` | `tests/learning.rs` |
| Nothing silent, all local, can be undone | Take back forgets; Settings lists what was learned; off switch | `a_typed_name_is_learned_and_taken_back`, `settings_shows_…` |

Risks and what was not tested:

- Those 38 photos have only two of each species, and clear pictures: the owner's own gain is
  not known yet.
- At most 30 moments of a species are kept, the newest.
- A new model pack with another image encoder cannot use what was learned with this one: it is
  kept but not compared.
- Learned places and seasons (issue #10) are left out: the place lists already do most of it.

## Audit of 7a to 7c, 25 December 2026

Every suspicion was first written as a failing test, then fixed.

| Found | Harm | Now |
| --- | --- | --- |
| "Tree frog" and "tree frog" are one folder on Windows and cards: the copy was found under its new name, then removed as the earlier one | **The copy in the output was lost** (the original was not) | One spelling is kept; and no file is removed that is another name of one that stays (`audit_sorting.rs`) |
| Lightroom's sidecar beside an unrated pick is unknown to Imai: sorting took the photo and left the edits behind | **Edits separated from the photo** | The photo stays with them |
| Two moments named differently and then joined by a larger burst gap got one name | Photos sorted into the wrong folder | Each name keeps its photos |
| After a crash in the middle of sorting, moved photos were taken for changed ones | They could never be sorted again | Recognised by their contents |
| 1 to 3 did nothing on photos without guesses while the Names window was open | A lost rating | They are stars |
| A pick made while the output folder was still opening asked for one again, and the chooser took the next key | A lost key | Fixed (#28) |
| Quit warned about picks already copied, after a change to saving on request | A false warning | Fixed (#28) |

Also looked at, and sound: 3,000 picks cost 2 ms a frame in the open Names window (release
build); nothing is sent while the second opinion is off. Settings worked out an AI connection on every frame only to say
whether anything leaves the computer; it now reads that from the address, with a test that both
agree.
