<!--
SPDX-FileCopyrightText: 2026 Varun Marimuthu
SPDX-License-Identifier: GPL-3.0-or-later
-->

# Part 13 self-audit: the eye, searching by words, behaviour, progress

Issue #42; asked for by the owner on 26 December 2026. Built on Part 8 (#41).

## What was built, and how it is tested

| Requirement | How | Tests |
| --- | --- | --- |
| Is the eye itself sharp, or not seen? | `imai_id::head::find_eye` (a second probe on the species model's fields), `clarity::eye` at full size; the best frames of each moment and every pick; Info, Close-up, score, best in focus, last pass, culling log | `a_soft_eye_in_a_sharp_face_is_told`, the head and report tests |
| Search the library by words | `imai_id::search` (OpenCLIP ViT-B/32), `imai_app::finder`, Ctrl+J | `tests/search.rs`: found, opened at the photo, kept between runs, new and removed photos, a drive that is away, a folder taken out, no model; the library is byte-identical afterwards |
| What the animal does | Weights on the search model's numbers (`tools/behaviour.json`); Info, Filters, Search, culling log | `what_animals_do_is_shown_and_filtered_while_culling` |
| Progress over the months | `notes::progress`, File → Progress; sessions are kept without opening Field Notes | `progress_is_kept_without_opening_field_notes_and_needs_no_folder`, the progress tests |

### Measured

- **Eye finder:** the eye was hit in 377 of 378 crops of faces kept out of learning.
- **Eye sharpness**, on 22 photos, some blurred on purpose: every sharp eye was called sharp. Every eye blurred by
  1.7 pixels was called soft, but for a photo of two birds, where the other bird's sharp eye was judged. Some
  blurred by 3 pixels were "not seen".
- **Search model:** Rust and the original agree within 0.003 on the likeness of photo and words.
- **Behaviour**, on photos of photographers kept out of learning, with the limit set so that 3 % of the photos
  of anything else are wrongly named: in flight 94 % found, fighting 81 %, with young 58 %. Plain portraits
  wrongly named: 2.8 %, 0 % and 0.9 %.
- **Feeding is not offered.** Only 32 % were found, with 10 % of plain photos wrongly named. Neither more
  photos (105, then 273) nor looking at the animal alone helped: a fish in a beak is a few pixels of the
  model's small picture.

## Checklist

1. **Automatic.** fmt, clippy, tests, deny, audit, reuse, notices.
2. **Data safety.** No new write to an input or an output. The library folders are only read
   (byte-identical test). What is kept of them goes through `imai_app::storage`, which now also
   writes `.bin` files, listed in SECURITY.md. A folder taken out of the library is forgotten.
3. **Responsiveness.** Listing, reading, searching and decoding run on their own threads. The library
   waits while a photo is decoded, scores or names are worked out, or keepers are saved. Nothing of it
   is loaded until the Search window is opened. No frame is drawn for it while the window is closed.
4. **Network and privacy.** Nothing sent. The library's record holds the folder's path and the photos'
   paths in it, as it must to open them; no pixels, no GPS. What is typed is not kept or logged.
5. **Code.** No new library. No `unsafe`.
6. **Licences.** CLIP's vocabulary and OpenCLIP's model are MIT; both are credited in the notices and in
   About. The photos the weights were learned from are not part of Imai.
7. **Supply.** The model is fetched while the installer is built, pinned by revision and SHA-256.

## Not tested, and what is left

- The owner's own photos: how soft is soft for an eye on a Z8 file, and whether the tags hold on his
  species.
- A search always shows the nearest 60; it cannot say that there is no such photo.
- An eye shut on purpose, or by a blink, is "not seen", the same as an eye turned away.
- Tags of photos measured before the search model was installed stay empty.
- Speed of the library on a slow drive.
