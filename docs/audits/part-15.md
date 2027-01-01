<!--
SPDX-FileCopyrightText: 2026 Varun Marimuthu
SPDX-License-Identifier: GPL-3.0-or-later
-->

# Part 15 self-audit: help with one photo

Issue #46; asked for by the owner on 27 December 2026: "Add both and add ollama as well". Built on Part 14 (#45).

| Requirement | Tests |
| --- | --- |
| Ask the chosen AI about the photo shown; up to three suggestions, the user chooses | `one_photo_is_asked_about_when_the_user_presses_ask`, `an_ais_answer_goes_first_and_the_user_chooses` |
| Copy the picture and a question for any AI app; find the species in the answer pasted back | `a_picture_and_a_question_are_copied_and_the_answer_is_pasted_back`, `species_are_found_in_what_an_ai_says` |
| Set Ollama up from Settings: is it there, which model, download | `ollama_downloads_a_model_and_says_how_far_it_is`, `settings_says_when_ollama_is_not_there`, and `a_real_ollama_answers` against a real one |

## A real Ollama

Tried on a build machine with Ollama 0.40.26, through Imai's own code: finding it, downloading a model, asking.
All worked. The answers on clear bird photos from Wikimedia Commons:

| Model | First guess right | Right among its guesses | Time a photo, no graphics card |
| --- | --- | --- | --- |
| Qwen3-VL 8B | 2 of 6 | 3 of 6 | 2.5 to 3 min |
| Qwen3-VL 4B | 0 of 6 (one with the right scientific name) | 1 of 6 more | 1.7 to 2 min |
| Qwen3-VL 2B | 0 of 2 | 0 of 2 | about 1 min |

Two of the six are African species. Nearly every first guess came with 95% certainty or more, right or wrong. What followed:

- An AI on this computer no longer settles a photo, not even when it agrees: it was shown Imai's guesses, so agreeing says
  little. Before this, 90% was enough to sort a bird by its word alone.
  `an_ai_on_this_computer_only_suggests`.
- The 2B model is no longer offered, and Settings says what to expect.

## Checklist

1. **Automatic.** fmt, clippy, tests, deny, audit, reuse.
2. **Data safety.** No new write. Photos are only read.
3. **Responsiveness.** Asking, cutting out and downloading run on their own threads and can be cancelled.
4. **Network and privacy.** Asked only on a press. The request holds what the second opinion already sent, and a test
   checks that neither the photo's nor the folder's name is in it. The download goes through Ollama on this
   computer. All in SECURITY.md.
5. **Trust.** What an AI says is untrusted text: it is only matched with the species lists, or shown as a name to
   choose. Folder names made from it go through `safe_name`. It never sorts a photo by itself here.

## Not tested

- Pasting a picture into each AI app, which is up to the app and the system's clipboard.
- More than eight photos, a graphics card, or the owner's own photos with Ollama.
