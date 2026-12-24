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

## In CI

The models workflow (`.github/workflows/models.yml`, run by hand) builds pack v3, checks it
against the original models, then on Linux and Windows checks the Rust engine against Imai
1.x's Python engine on the four Wikimedia bird photos (within 1%) and runs `imai-cli accuracy`
on one public-domain photo per group (`tools/test_photos.json`). The pack is published only
when asked.
