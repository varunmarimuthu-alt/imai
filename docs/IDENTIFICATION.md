<!-- SPDX-FileCopyrightText: 2026 Varun Marimuthu -->
<!-- SPDX-License-Identifier: GPL-3.0-or-later -->
# Identification: running it yourself

How to run Imai 2's wildlife identification from the command line, and how the Part 6 gate
is measured. Photos are only ever read.

## What you need

1. **imai-cli**: `cargo build --release -p imai-cli` (identification and the opt-in network
   are on by default). The program is `target/release/imai-cli` (`imai-cli.exe` on Windows).
2. **ONNX Runtime**, the library that runs the models. Imai loads it when it starts, from
   beside the program or from the file `ORT_DYLIB_PATH` names. The simplest source is
   Python's package:
   - Windows (DirectML, uses the GPU): `pip install onnxruntime-directml`, then copy
     `onnxruntime.dll` and `DirectML.dll` from `site-packages\onnxruntime\capi` next to
     `imai-cli.exe`.
   - Linux: `pip install onnxruntime` (or `onnxruntime-gpu` for CUDA), then
     `export ORT_DYLIB_PATH=$(python -c "import onnxruntime, os; print(os.path.join(os.path.dirname(onnxruntime.__file__), 'capi', 'libonnxruntime.so'))")`
     (the file may end in a version number, e.g. `.so.1.29.0`).
3. **The model pack**: `imai-cli models --download birds,mammals,reptiles,butterflies`
   fetches the shared part, the router and those groups from Imai's GitHub release into
   Imai's model folder (`%LOCALAPPDATA%\Imai\models` or `~/.cache/imai/models`), checking every
   file. Add `amphibians` if you want them. `imai-cli models` then shows what is installed,
   with each group's source, licence, species count and build date, and names anything
   missing or damaged.

## Identify a few photos

```
imai-cli identify DSC_1234.NEF DSC_1235.NEF
imai-cli identify --place DSC_1234.NEF            # use the photo's GPS for the place list
imai-cli identify --place=Valparai *.NEF          # a town, for photos without GPS
imai-cli identify --place --online *.NEF          # GBIF records within 100 km (network, cached)
imai-cli identify --json --groups birds,amphibians DSC_1234.NEF
```

`--cpu` keeps the models off the GPU (slower, but the same answers).

## The Part 6 gate: 100 sorted NEFs

Put the photos in folders named by species, by English name, scientific name or eBird code:

```
gate/
  Indian Pitta/DSC_0001.NEF …
  Oriental Magpie-Robin/…
  mammals/Bonnet Macaque/…        (a group folder, then species)
  insects/Odonata/…               (other insects, by order)
  no animal/…                     (frames with nothing in them)
```

Then run, on Windows and on Linux:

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

**1. Snapshot (rare).** `task: snapshot`, `tag: models-sources-N` (a new number). Fetches every outside
source once (the two models and the text encoder, GBIF's species and species per country, GeoNames' towns,
the test photos), checks counts and checksums, and publishes them as a release of Imai's own. If a service is
down, run it again: it carries on from what it has. Then pin it in `tools/sources.lock.json` with the line the
run prints. Do this only to refresh the species lists.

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

**ONNX Runtime's version matters a little:** the compressed encoder gives slightly different numbers in different
versions (up to 4% in probability between 1.29 and 1.32). Compare results only between runs with the same version;
the installer will ship one fixed version.

**Licences.** `sources.json` in the snapshot lists each file's origin and licence. The eBird taxonomy is not in
it: eBird's terms do not allow publishing its data in its original form, and they limit use to non-commercial
purposes. Birds use the list already in `models-v2`, which is made from that taxonomy.
