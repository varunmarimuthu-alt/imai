<!--
SPDX-FileCopyrightText: 2026 Varun Marimuthu
SPDX-License-Identifier: GPL-3.0-or-later
-->

# Part 6 self-audit: imai-id, offline wildlife identification

Branch `rs/part-6-id`, PR into `next`, closes #9. The engine and its test tool; the app's
identification view is Part 7 and the installer's group choice Part 8. This part stops at the
owner's gate: `imai-cli accuracy` on 100 sorted NEFs (see `docs/IDENTIFICATION.md`).

## What was built, and how it is tested

| Requirement | How | Tests |
| --- | --- | --- |
| Species for birds, mammals, reptiles, butterflies; other insects to one Insects group with the order; amphibians ready but off; no cap on species | `engine`: one image embedding; the router names the group, the group pack the species (top 3); "moth" and "other insect" (and butterflies without their pack) score the insect orders; `GroupState::Off` for amphibians unless chosen. Species lists are whatever the pack holds. | `tests/engine.rs`: `a_sure_bird_is_identified_with_its_top_three`, `moths_and_other_insects_stop_at_their_order`, `a_group_that_is_off_says_so` |
| Pack v3: shared part (MegaDetector V6 MIT, BioCLIP 2 int8 checked against open_clip, gazetteer); one pack per group with species list, float16 text embeddings, GBIF country lists; birds from eBird, the rest from the GBIF backbone (accepted species, English names where they exist); router with class prompts; source, licence, count, build date per group; build fails on counts out of range; manifest backward-compatible | `tools/build_model_pack.py` (CI only): the format 1 sections stay (birds, so Imai 1.x reads the pack, checked with 1.x's own `Pack.load` at the end); `pack_format: 3` and `packs` added. Group species from `/species/search` (backbone, `status=ACCEPTED`, extinct left out), country lists from occurrence facets (≥ 2 records). Range checks: species per group and one country's list per group. | The build itself (models workflow). Rust: `pack::tests::reads_a_format_1_pack_as_birds_only`, `tests/pack.rs` (a v3 pack on disk) |
| Read what is installed; verify SHA-256; report missing groups; offer a re-download | `Pack::open(folder, verify, chosen)`: shared part must be whole (else an error), each group `Ready` / `Off` / `Unusable(NotInstalled | Incomplete | Damaged)`; `problems()`, `download_plan()`. `imai-cli models` prints them and the `--download` command; `download::install` fetches, checks and renames (manifest last). | `reports_each_group_and_loads_the_ready_ones` (missing, damaged, incomplete, off, chosen), `the_shared_part_must_be_whole`, `own_files` (no temporary left on refusal) |
| Runtime: ort; Windows DirectML then CPU; Linux CUDA then CPU; CPU if a GPU session fails | `onnx` (feature `onnx`): ort 2.0.0-rc.15 with `load-dynamic` (no build-time download); GPU provider registered with `error_on_failure`, so a failed GPU session is rebuilt on CPU; a GPU run that fails moves that model to CPU for good. | Local: CPU with ONNX Runtime 1.29 (Linux). CI models workflow: Linux CPU, Windows with the DirectML build (the runner has no GPU, so DirectML falls back or uses WARP; the log says which). |
| Subject: MegaDetector boxes, the one under the focus point; when none, crops at two sizes around the focus point | `detector::choose_subject`; `EngineConfig::focus_crops` = 30 % and 12 % of the short side, both embedded in one batch, the better kept (an animal beats "no animal"); always "check". | `small_subjects_missed_by_the_detector_are_found_at_the_focus_point`, `the_subject_is_under_the_focus_point`, `nothing_found_and_no_focus_point_is_no_animal` |
| Two steps on one embedding; unsure router → score both groups, keep the better | Router unsure when its first label is below 0.60 or within 0.20 of the second (the species thresholds). Both candidates scored; the better is the larger product of route and species probability (a group with no list to compare counts as 0.60). A detected animal is never "no animal". | `unsure_between_two_groups_scores_both_and_keeps_the_better`, `a_detected_animal_is_never_no_animal` |
| Places: gazetteer search and nearest town; soft priors from each group's country lists (offline) or GBIF within 100 km (online, opt-in, cached); never rule out; unusual best guess → check | `places::Gazetteer` (as 1.x: exact, prefix, contains, "Kandy LK", coordinates); `locality::Locality` builds priors for every ready group; `lists::nearby_list` (0.1° cells, 180 days, ≥ 2 records, ≥ 20 species, else the country list). Prior = 0 or ln 0.05. | `an_unusual_best_guess_is_checked_never_ruled_out` (and re-scored without the place: identified), `search_and_nearest`, `nearby_is_fetched_once_then_cached`, `priors_are_soft` |
| Standalone JPEGs (pre-capture) like RAWs | `photo::load` takes the largest embedded JPEG, or the JPEG file itself, through the same path | `tests/input_untouched.rs` loads every fixture format, the Nikon pre-release JPEG included |
| Results: identified / check / no animal; one frame per moment shared; embeddings kept | `Status`; `moments::representatives` (best-ranked pick, else best-ranked frame); `embeddings::EmbeddingStore` (memory only, cosine search) | `best_ranked_pick_speaks_for_its_moment`, `finds_the_closest` |
| `imai-cli accuracy <folder> [--place] [--online]`: per group and overall; first, top 3, sorted without asking and its precision, check, missed, no animal, speed; with and without the place list | `crates/imai-cli/src/id.rs`: labels from folder names (species, group/species, `insects/<order>`, `no animal`), one embedding per photo re-scored for the place (`Engine::rescore`), text table or `--json`. | Run locally on a small labelled folder (birds, no animal, an unknown folder); CI models workflow on Linux and Windows |
| Parity with the Python engine for birds on the four Wikimedia photos within 1% | Image preparation matches Pillow exactly (resampling with its fixed-point weights; draft and thumbnail rounding), and zune-jpeg decodes byte-identically to libjpeg-turbo (checked on 4:4:4 and 4:2:0, full and half scale). | `tests/parity.rs` (ignored; CI models workflow). Locally on 12 of the owner's photos: largest difference 1.1e-5, same names, same boxes. Resize compared with Pillow on 8 sizes, both filters: identical. |
| One public-domain test photo per group | `tools/test_photos.json`, fetched by `tools/fetch_test_photos.py`, which checks each licence through the Commons API (public domain or CC0) and fails otherwise | CI models workflow |

## Checklist

### 1. Automatic
- [x] `cargo fmt --all --check`
- [x] `cargo clippy` with `-D warnings` on the changed crates, all features and none, locally
      (1.97); CI runs the workspace on the pinned 1.100. New pedantic allows carry reasons
      (Pillow's integer arithmetic on image sizes, `implicit_hasher` for maps this module
      makes, `unnecessary_wraps` for the GPU provider on other systems, CLI switches).
- [ ] Tests on windows-latest and ubuntu-22.04 (CI on the PR)
- [ ] Fuzz smoke and benchmarks (CI; nothing in them changed)
- [x] `cargo deny check`: licences, bans, sources, advisories ok. `deny.toml` now names the
      desktop targets, so `webpki-root-certs` (CDLA-Permissive-2.0, used by
      `rustls-platform-verifier` only on wasm32) is not counted.
- [x] `cargo audit`
- [x] `reuse lint`
- [x] Screenshots: not applicable (no UI change).
- [ ] Release builds uploaded (CI)
- [x] This file
- [x] `THIRD-PARTY-NOTICES.txt` regenerated (cargo-about 0.9.3)

### 2. Data safety
- [x] Nothing writes to the input. Photos are opened by `imai-raw` (read-only). `tests/input_untouched.rs`
      (imai-id) loads and identifies every fixture and checks the folder is byte-identical,
      and that an unsafe cache name aimed at it is refused.
- [x] imai-id's only writes are Imai's own model folder and GBIF cache, through
      `imai_id::own_files` (Imai-built ASCII names, temporary file + `fsync` + rename, nothing
      left on failure), listed in SECURITY.md.
- [x] `crates/imai-cull/tests/input_untouched.rs`: no new output-folder write path, so no new
      case there; the new case lives with the code (imai-id) as above.
- [x] Copies unchanged.
- [x] Paths: manifest file names are plain names (no folders, `..`, dots first, colons or NULs)
      before any file is opened or written; downloads go only to listed names.

### 3. Responsiveness
- [x] imai-id runs no work on its own threads and is not called from the UI yet; Part 7 must
      run it on a worker (ARCHITECTURE.md says so).
- [x] Downloads report progress (the CLI prints it); cancelling is Part 8's (the installer).
- [x] Errors: every failure is an `IdError` with a reason; the CLI reports unreadable photos,
      unknown folders, missing or damaged groups and the command to fix them.

### 4. Network and privacy
- [x] Two opt-in uses, both in SECURITY.md before they ship: GBIF nearby records (`--online`
      with `--place`; the group's taxa and a point rounded to 0.1° are sent) and model downloads
      from Imai's GitHub releases (`models --download`). `Https` refuses any other URL, HTTPS
      only, system certificates.
- [x] No photo, embedding, file name or location leaves the computer otherwise.

### 5. Code
- [x] `imai-id` forbids unsafe. ort contains unsafe code inside its own crate.
- [x] No unwrap/expect/panic outside tests.
- [x] Logs: `tracing` only; file names, never paths or GPS (the GPU fallback and cache warnings).
- [x] New dependencies: `ort` 2.0.0-rc.15 (MIT/Apache, `load-dynamic`, API 24, so ONNX Runtime
      1.24 or later), `sha2` (RustCrypto), `ureq` 3 with rustls on ring and
      `rustls-platform-verifier` (no bundled roots). All pass `cargo deny`.
- [x] SPDX on every new file (`tools/test_photos.json` is covered by REUSE.toml's `tools/**`).
- [x] Nothing copied from other apps. The 1.x Python was read for behaviour; the thresholds
      (0.2, 0.60, 0.20, 0.05) are kept so answers match 1.x.
- [x] No secrets.

### 6. UI
- [x] Not applicable.

### 7. Process
- [x] Branch, commits with trailers, PR into `next`.
- [ ] PR: `Closes #9`, `part-6` label, milestone 6; the owner moves #9 on the board (the API
      cannot reach the Project board from here).
- [x] CHANGELOG under *Unreleased* (alpha.6).
- [x] Risks and what was not tested: below.

## Risks

- **GBIF counts.** The species ranges (mammals 5,000–9,000, reptiles 9,000–14,000, butterflies
  14,000–25,000, amphibians 7,000–10,000) and the India checks are estimates; the first CI build
  may fail on them, by design, and they will be set from its log. The backbone holds fossil
  species; those GBIF marks extinct are left out, but not every fossil is marked.
- **English names.** GBIF's first English name is used; some are odd or regional. Species with
  none show the scientific name.
- **Router prompts.** The class prompts are untested on real photos beyond one per group; the
  CI check requires each test photo to route correctly, but moths versus butterflies and
  "other animal" are the weak spots.
- **Two-group rule.** "Keep the better" compares route × species probability across groups of
  very different sizes; a large group spreads probability thinner. To be checked on the gate.
- **Insects.** Butterflies found only by the focus point are always "check", as in 1.x.
- **ONNX Runtime versions.** API 24 needs ONNX Runtime 1.24 or later beside the program; an
  older library fails with a clear message. Part 8 ships the library.

## Not tested

- Real NEFs: the gate (100 sorted NEFs) is the owner's, on Windows and Linux.
- DirectML on a real GPU, and CUDA (CI runners have no GPU).
- GBIF online lists against the live service from the app (the CI accuracy run uses `--online`).
- Model downloads end to end until a v3 release is published (`models --download`).

## Follow-up: audit on the owner's request (2026-12-24)

The code was read again against the prompt, CLAUDE.md and the checklist. Found and fixed:

| Finding | Fix |
| --- | --- |
| Model downloads had a 10-minute limit on the whole transfer, so a 300 MB encoder over a slow line would fail. | Only connecting (30 s) and the first reply (1 min) are timed. |
| The release tag (from the command line or a downloaded manifest) went into the download URL unchecked, so `../` could point it at another path on github.com. | Tags must be letters, digits, `.`, `_`, `-`; a manifest whose version is not one is refused, and the downloaded manifest must carry the tag asked for. |
| Downloading one group from a newer release replaced the manifest, leaving groups already installed out of step (they would show as damaged). | `models --download` also fetches the installed groups (files already whole are kept). |
| Manifest file names were not checked for names Windows cannot write (`CON`, `COM1`, `*`, a trailing dot). | Refused, with a test. |
| DirectML needs memory patterns and parallel execution off; that was left to ONNX Runtime to correct. | Set explicitly for the GPU session on Windows. |
| A damaged embedded JPEG failed the photo, where the viewer falls back to the next largest preview. | The same fallback. |
| `--groups` naming a group that is not installed was silent. | A warning with the download command. |
| The pack builder stopped if GBIF ranks a reptile group differently (for example Testudines). | Each name is matched at the given rank, then at any rank; only the first taxon of a group is required. |

Checked and left as is: thresholds and routing against Imai 1.x; status rules; priors never
removing a species; the input staying byte-identical (every fixture format); logs without paths
or GPS; the only writes going to Imai's own folders through `own_files`; network only with
`--online` or `models --download`.

Known gaps, unchanged: Pillow's extra reduction step for very wide panoramas (a long side more
than four times the 3000-pixel target after its draft) is not copied, so such panoramas may
differ slightly from 1.x; `Pack::open` re-checks every checksum each time (fine for the CLI;
Part 7 should check once per session).

## Follow-up: a build that does not depend on others (2026-12-24)

Builds that day stopped on Wikimedia's rate limit, a GBIF name, and two GBIF outages. The build now reads only
a pinned snapshot of its sources, published as a release of Imai's own, with the network closed (see
`docs/IDENTIFICATION.md`, "Building the model pack"). `tools/test_pack_tools.py` covers an outage and
restart, a wrong count, a changed file, a wrong checksum, resuming the embeddings, and that going online
during a build is an error.

*(The question this section put to the owner, about eBird's terms, is closed by the move to AviList below.)*

**The router was too weak, and one photo per group hid it.** With class prompts ("a photo of an insect") it
sent 49 of 69 Commons photos to the right group, most insects to the wrong one, 7 of them surely. With family
names in BioCLIP's taxonomic form it sends 62 of 69, 2 of them surely wrong (a caterpillar called an insect; a
sunflower field with a small butterfly). Insect orders: 17 of 22 before, 21 of 22 now. The prompts were chosen on
these same photos, so expect somewhat less on new ones. The build now stops if fewer than 80% are right. Of the
six group photos one may be wrong: the public-domain monarch photo is a tree full of butterflies.

**The detector misses most small animals:** it found an animal in 32 of the 69 photos. The engine then
depends on the camera's focus point; a photo without one (such as these) comes back as "no animal". NEFs from
the camera have one, but the gate should watch the "no animal" column.

## Follow-up: the owner's direction of 2026-12-24

"Vaanam does it this way. … I want an offline full package. For the ones not identified use the cloud API. …
Workflow needs to be seamless. The identification is on a culled list." Vaanam's design was followed (its own
author's GPL code, read for behaviour), and Project Kestrel's public documentation and code were looked at for how it
does the same; nothing was copied from it.

| Change | Why | Tests |
| --- | --- | --- |
| Detector: MegaDetector v5a, exported to ONNX (`tools/export_detector.py`) | Found an animal in 57 of 73 photos at confidence 0.2; V6 36, MDv1000 cedar 42, MDv1000 redwood 46 (all at 640 px; 960 px adds two for v5a at twice the time). 281 MB instead of 29. | The export compares itself with the original (boxes within 0.1 px); build and parity checks |
| Birds: AviList v2025 (CC BY 4.0) instead of the eBird-derived list | Settles the licence question. avilist.org refuses automated downloads, so the copy in CRAN's `avilistr` is pinned. The June 2026 revision changes no taxonomy. | `test_the_bird_list_is_read_from_avilist`; aliases in `taxonomy` |
| Old and new genera linked (`link_birds`) | By name alone dozens of India's birds had lost their country records, the Shikra, Besra, Little Ringed Plover and Jerdon's Bushlark among them, and would have been "not usually seen here". Checked against the old eBird list through its codes for seven countries: none missing for India, Sri Lanka, Kenya, Australia and Brazil; one escaped or captive bird each for Britain and the US. A few links are wrong (a Somali Starling for India); the effect is only that such a bird is not marked unusual. | `test_birds_moved_to_another_genus_keep_their_countries`; the build stops if nine such birds are missing for India |
| More context around the subject: 0.4 instead of 0.2 | Tested at 0, 0.1, 0.2, 0.4, 0.8 and the whole frame on the 73 photos: 0.4 routes 69 right (0.2: 66) and names the 11 birds as well as any. | Parity uses 0.4 on both sides |
| Names nobody has recorded are left out | GBIF's backbone accepts thousands of misspelt, doubtful and extinct names ("Alligator missisipensis" took 7% from the American Alligator). Those with no English name and no record in any country go: about 1,200 mammals, 900 reptiles, 7,400 butterflies, 400 amphibians. A few real but very rare species go with them. | `test_the_builder_reads_the_snapshot_and_notices_a_changed_file` |
| Two groups in doubt compete species by species (`Engine::settle`) | Good photos ended as "check" although the species was clear. On the 45 test photos with a species label (no place list) 27 are now sorted instead of 22, the five more all right; the 4 wrong ones are the same as before. | `a_clear_species_settles_a_doubt_between_two_groups`, `a_doubt_no_species_settles_is_left_to_check` |
| `workflow::run`: picks in, names out | One call for the app; frames of a moment decide together, since picks are few and in focus | `tests/workflow.rs`, `tests/input_untouched.rs` (the workflow leaves the input byte-identical) |
| Second opinion (`second`, `ai`) | As Vaanam's Smart Hybrid: only unsure photos, the crop, hints. Stricter than Vaanam (which sorts at 50%): 60% when it agrees with an offline guess, 90% alone, never when unusual for the place, because sorted-without-asking must be right 97% of the time. | `an_answer_is_worth_what_the_lists_and_the_place_say`, `a_cloud_that_fails_changes_nothing_and_is_not_asked_for_ever`, `ai::tests` (every request form over a real connection to a pretend service) |
| Offline package (`tools/make_offline_package.py`, job `package`) | One folder, nothing to download | Run in CI from the folder alone: on Linux in a network namespace with no way out, and it writes nothing outside the folder; on Windows through the batch file |

**Found by running the package in an empty home folder:** ONNX Runtime 1.32 for Linux writes a device ID and a
usage record for Microsoft as soon as it starts, even when the program turns telemetry off. That breaks the rule of
no network unless asked. Fixed: telemetry off in `onnx.rs`, version 1.24.4 (which writes nothing) on both systems,
the variable set in the package's scripts, and the check kept in CI.

**Any AI, on the owner's request ("options for all ai agents … including open source").** Twelve services by name and
any other by address, in three request forms. Fixed on the way: the first version, for Gemini alone, would have
retried a refused key as if the network were down, because the HTTP library turns refusals into errors; the tests now
use a real local server. With a made-up key, Anthropic's real service refuses (401) and Imai stops after the four
requests already on their way; Google's refuses too (403).

**Two faults the same trial showed, fixed:** GBIF's first English name was used, whatever it was ("diluta" for the
Bonnet Macaque; six names in one for the Oriental Garden Lizard), and photos with no detection and no focus point came
back as "no animal" although a pick always shows something. On the 45 labelled photos the right species is now in the
top three for 87% instead of 78%, and none comes back empty.

**Not tested:** a real answer from any AI (no key here); the `ai` task of the models workflow does it once a key is in
the repository's secrets. OpenAI, Mistral and OpenRouter cannot be reached from the workspace at all. Whether it raises the figures is for the gate (`--ai` adds its own table). The 0.70 similarity that ties
frames of a moment together, and the 60% and 90% limits, are judgement, not measurement.

**For Part 8:** the Windows package includes Microsoft's `DirectML.dll` from the ONNX Runtime package, which has
Microsoft's own licence, not an open one. Before a public release, decide between shipping it, relying on the
copy Windows has, or ONNX Runtime without it. The package is a CI artifact for now, not a release.

## Final pack and packages (models workflow run 51634396479, 2026-12-24)

| Check | Linux | Windows |
| --- | --- | --- |
| Rust against the Python engine, largest difference in probability (limit 0.01) | 0.000051 | 0.000052 |
| One photo per group, right first guess, with the place list | 6 of 6 | 6 of 6 |
| … sorted without asking, and right | 3 of 3 | 3 of 3 |
| Identifying one photo on the runner's processor | 1.5 s | 3.2 s |
| Offline package | 749 MB (566 MB to download) | 765 MB (573 MB) |
| Run from its folder alone | yes, with no network, nothing written outside it | yes, through `Check my photos.bat` |

Pack: 10,985 birds, 6,891 mammals, 11,863 reptiles, 14,011 butterflies, 8,266 amphibians, 687 MB. The router
sends 56 of 63 more photos to the right group, 3 surely to the wrong one.

**The test with a real AI has not run:** the `ai` task was started for Claude and stopped, as it should, because the
repository has no `ANTHROPIC_API_KEY` secret yet. The 45-photo figures above were measured on a pack built in the
workspace before the names were improved and pruned, not on this final one.

## Audit on the owner's request, 2026-12-25

Everything written since the last audit was read again and tried with wrong input. Found and fixed:

| Finding | How it showed | Fix |
| --- | --- | --- |
| **The naming model would have run on the graphics card**, where its compressed (int8) form is reported to take about 13 seconds for each crop on DirectML, against about one on the processor (Project Kestrel's notes; no GPU here to measure) | reading | `EncoderSpec::int8`: it always runs on the processor; only the detector uses the graphics card. The report names both. A form made for graphics cards needs a machine with one to test: Part 8 |
| A photo of a person could be sent to an AI, since photos with no animal found are now looked at whole | reading; the detector takes a Bonnet Macaque for a person at 85%, so such photos cannot just be skipped | `perhaps_person`: named offline as usual, never sent |
| With a service that is down, `accuracy --ai` waited minutes for every photo | a pretend service that always answers 500: no end after 150 s | three tries instead of five when it is down; given up after six photos without one answer, as the workflow does |
| Stopping a run could wait two minutes for a pause to end | reading | pauses end within a tenth of a second of a stop. A request already sent is still waited for |
| About 600 English names in GBIF belong to two or more species ("Slate Flash"), which would share a folder | counted | the folder carries the scientific name too when the English one is shared |
| A butterfly's own name could be taken for a bird's other name ("Common Raven") | counted: 5 names | every group's own names are tried before anyone's other names |
| The Windows report would garble accented names | reading | the script sets UTF-8 |

Checked and in order: the input stays byte-identical through the whole workflow; no path, GPS or key in any log or
message; keys are only read from the environment, sent only to the address chosen and never follow a redirect; model
names and addresses cannot change where a request goes; no `unwrap`, `expect` or `panic` outside tests; every file of
a pack is checked before use; the build reads only pinned sources; `cargo deny`, `cargo audit`, `reuse lint` clean.

**Known and left:** GBIF lists some species twice under two scientific names, which splits their probability, so those
are left to check more often. `Pack::open` checks every file at each start (about two seconds). A crop around an animal
can still show a person beside it.
