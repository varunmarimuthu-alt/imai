<!-- SPDX-FileCopyrightText: 2026 Varun Marimuthu -->
<!-- SPDX-License-Identifier: GPL-3.0-or-later -->
# Identification: running it yourself

How to run Imai 2's wildlife identification from the command line, and how the Part 6 gate
is measured. Photos are only ever read.

**What is named.** Birds and mammals (since 26 December 2026). Every other animal is "Others". The package still
holds the lists of reptiles, butterflies and amphibians, and the insect orders: `--groups
birds,mammals,reptiles,butterflies,amphibians` uses them, and a later version of the app may.

## The offline package: nothing to install or download

The models workflow ends with one folder for Windows and one for Linux (`Imai-offline-Windows`,
`Imai-offline-Linux`, on the run's page). Each holds the program, ONNX Runtime, every model and every species
list. Unpack it anywhere:

- **Windows:** drag your folder of sorted photos onto `Check my photos.bat`.
- **Linux:** `./check-my-photos.sh <folder>`.

It asks where the photos were taken (for those without GPS), shows the report and saves it beside the program as
`report.txt`. The program finds its models in the `models` folder beside it; a pack downloaded later into Imai's
own model folder comes first.

## Or build it yourself

1. **imai-cli**: `cargo build --release -p imai-cli`. The program is `target/release/imai-cli`.
2. **ONNX Runtime 1.24.4**, beside the program or at the file `ORT_DYLIB_PATH` names. The simplest source
   is Python's package: `pip install onnxruntime-directml==1.24.4` (Windows; copy `onnxruntime.dll` and `DirectML.dll` from
   `site-packages\onnxruntime\capi`) or `pip install onnxruntime==1.24.4` (Linux; `libonnxruntime.so.1.24.4` in the same place). Later official builds
   for Linux keep usage records for Microsoft; if you use one, set `ORT_DISABLE_TELEMETRY=1`.
3. **The model pack**: `imai-cli models --download birds,mammals` fetches it from Imai's GitHub
   release, checking every file. `imai-cli models` shows what is installed, and names anything missing or damaged.

## Identify a few photos

```
imai-cli identify DSC_1234.NEF DSC_1235.NEF
imai-cli identify --place DSC_1234.NEF            # use the photo's GPS for the place list
imai-cli identify --place=Valparai *.NEF          # a town, for photos without GPS
imai-cli identify --place --online *.NEF          # GBIF records within 100 km (network, cached)
imai-cli identify --json --groups birds,amphibians DSC_1234.NEF
```

`--cpu` keeps the models off the GPU (slower, but the same answers).

## A second opinion from an AI you choose

Off unless you ask for it. `--ai=<name>` (for `identify` and `accuracy`) puts the photos Imai is unsure of, and only
those, to an AI. `imai-cli ai` lists them and `imai-cli ai <name>` lists the models one offers.

| Name | What | Key | Usual model |
| --- | --- | --- | --- |
| `gemini`, `claude`, `openai`, `mistral`, `grok` | the companies' own services | `GEMINI_API_KEY`, `ANTHROPIC_API_KEY`, `OPENAI_API_KEY`, `MISTRAL_API_KEY`, `XAI_API_KEY` | set for all but `grok` |
| `openrouter` | one key for hundreds of models, open ones included | `OPENROUTER_API_KEY` | an open model, Qwen3-VL |
| `deepinfra`, `together`, `groq` | open models, hosted | `DEEPINFRA_API_KEY`, `TOGETHER_API_KEY`, `GROQ_API_KEY` | `deepinfra`: Qwen3-VL |
| `ollama`, `lmstudio`, `llamacpp` | open models on this computer; nothing leaves it | none | `ollama`: `qwen3-vl:8b-instruct` (first `ollama pull qwen3-vl:8b-instruct`) |

`--ai-model <model>` picks another model; it must be one that sees pictures. Any other service that speaks OpenAI's
`chat/completions` form works with `--ai-url <address> --ai-model <model>`. Keys are read from the environment
(`IMAI_AI_KEY` serves whichever AI is chosen) and never stored. With one key set, plain `--ai` uses its owner.

An AI elsewhere is sent a crop of the animal at most 1,024 pixels long without any metadata, the region and country,
the month and Imai's guesses; never the photo, its name, its coordinates or the town. What it may do with them is
up to its own terms. A photo that may show a person and no animal is never sent. Ollama passes models whose name ends in `cloud` on to its own servers; Imai says so before asking.

An answer settles a photo only if the species is in the installed lists, is not unusual for the place, and either is
one of Imai's own guesses (with at least 60% confidence) or is given with at least 90%. Otherwise the photo stays
*check*, with the suggestion shown first. If the key is refused, the quota runs out or the AI cannot be reached, Imai
says so and the offline answers stand.

An AI on your own computer never settles a photo. On six clear bird photos, Ollama with Qwen3-VL 8B named two right
and one more as its second choice; 4B named none right (one with the right scientific name but another bird's English
name); 2B, on two photos, was far off. Nearly all said they were 95% sure or more. So what it says is shown second,
after Imai's own guess, and the photo stays *check*.

In the app the same AI can be asked about one photo, with the Ask button in the Names window, whether or not it is asked by
itself. Its answer is then only a suggestion, however sure it is. Settings downloads a model for Ollama; the 8B one
(6.1 GB) names better, the 4B one (3.3 GB) is for computers with less memory.

## The Part 6 gate: 100 sorted NEFs

Put the photos in folders named by species, by English name, scientific name or eBird code:

```
gate/
  Indian Pitta/DSC_0001.NEF …
  Oriental Magpie-Robin/…
  mammals/Bonnet Macaque/…        (a group folder, then species)
  others/…                        (any other animal)
  insects/Odonata/…               (other insects, by order; only with more groups asked for)
  no animal/…                     (frames with nothing in them)
```

Then drag `gate` onto `Check my photos.bat` in the offline package, or run, on Windows and on Linux:

```
imai-cli accuracy --place gate
```

Add `--place=<town>` instead of `--place` if the NEFs have no GPS, and `--online` to try GBIF's
nearby records. The report gives, per group and overall, with and without the place list:

| Column | Meaning |
| --- | --- |
| first | the first guess is the right species |
| top3 | the right species is among the three guesses |
| sorted | identified without asking (sure, found by the detector, usual for the place) |
| precision | of those sorted without asking, how many were right |
| check | left for you to check |
| missed | an animal named wrongly (the right species not in the top 3) |
| no animal | an animal photo that came back with no animal |

Folders whose names match no installed species are listed and skipped. `--json` prints every
photo's answer as well.

**Birds pass** when, with the place list, *first* is at least 85% and *precision* at least
97%. Other groups are reported this round; they get their own targets once there are test
photos.

## Building the model pack

Imai's users never need this: identification is offline once a pack is installed. The pack is built by
hand with the models workflow (`.github/workflows/models.yml`), in two tasks.

**1. Snapshot (rare).** `task: snapshot`, `tag: models-sources-N` (a new number). Fetches every outside source once
(the models, AviList, GBIF's species and species per country, GeoNames' towns, the test photos), checks counts and
checksums, and publishes them as a release of Imai's own. If a service is down, run it again: it carries on from what
it has. `only: birdlist`, `detector` or `names` fetches just that part, to go with the earlier snapshot. Then add the line
the run prints to `tools/sources.lock.json`.

**2. Build.** `task: build`. Downloads the pinned snapshot, closes the network, and builds. The lists, the
encoder and the router are checked on the test photos within the first minutes; the slow part (embedding about
65,000 names) is saved in pieces, so a stopped build carries on. The Rust engine is then checked on the pack on
Linux and Windows: against Imai 1.x's Python engine on the four Wikimedia bird photos (within 1%), and
`imai-cli accuracy` on one photo per group. Publishing the pack is a separate tick box.

What a build still needs: GitHub itself, and PyPI, PyTorch's and crates.io's package servers, all at pinned
versions.

The same build on your own computer:

```
pip install -r tools/requirements-pack.txt
python tools/get_sources.py --out sources
python tools/build_model_pack.py --sources sources --out modelpack --version models-v3 [--check-only]
```

**The router** picks a photo's group by its best match among taxonomic family names. It is checked on 69 photos
from Wikimedia Commons in every build, before the slow part.

**The head.** The build also gives the encoder a second output, `patches`: what its 14th block saw in each of
16 × 16 fields (`tools/add_patches.py`; the first output is checked to be unchanged). Imai points at the animal's head
with it (`crates/imai-id/src/head.rs`). A pack without it still works: the animal is measured instead of its face.

**ONNX Runtime's version matters a little:** the compressed encoder gives slightly different numbers in different
versions (up to 4% in probability between 1.29 and 1.32). Compare results only between runs with the same version;
the offline package ships 1.24.4 on both systems.

**Birds** come from AviList v2025 (AviList Core Team, CC BY 4.0), the checklist that eBird, IOC and BirdLife now
share. It carries eBird's English names and species codes, so folders named either way are understood, and other
English names count as well. Checklists move birds between genera more often than GBIF does; the build links the old
and new names (same family, same species name), or a Shikra would look unusual in India.

**The detector** is MegaDetector v5a, the one Vaanam uses. On the 73 test photos it finds the animal in 57; V6 found
36, and v5a's successor (MDv1000 redwood) 46.

**Licences.** `sources.json` in each snapshot lists every file's origin and licence.
