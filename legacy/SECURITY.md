<!-- Imai (c) 2026 Varun Marimuthu. SPDX-License-Identifier: GPL-3.0-or-later -->
# Security and data safety

## Reporting a problem

Please open a private security advisory on GitHub (Security → Report a vulnerability) rather
than a public issue. Include the Imai version, your operating system and the steps to reproduce.

## What Imai reads

- The folder or card you open (RAW files and their `.xmp` sidecars). JPEGs are ignored.
- Its own session file and settings.

## What Imai writes, and where

Imai writes **only** to the places below. Nothing is ever written into the folder you are culling.

| What | Where | Code |
|---|---|---|
| Copies of picked / rejected RAWs and sidecars | `<output>/Picks`, `<output>/Rejects` | `session.CopyWorker` |
| Ratings and labels | `.xmp` next to those copies | `xmp.write` via `CopyWorker` |
| Progress | `<output>/.imai-session.json` | `Session.save` |
| Settings | Qt `QSettings` (registry on Windows, `~/Library/Preferences` on macOS, `~/.config` on Linux) | `MainWindow` |
| Card cache (by default only for removable cards; can be set to Always or Off) | the cache folder in Settings; deleted when the folder is closed | `background.CardCache` |
| Card import | the working and backup folders you choose in Import | `importer.ImportWorker` |

Safeguards:

- `CopyWorker._guard` refuses any write outside the output folder or inside the input folder,
  and `Session` refuses an output folder inside the input folder. Both are covered by tests.
- Files are written to a temporary name and renamed into place, so a crash never leaves a
  half-written copy with the real name.
- The only deletion of photos Imai does is of **its own copy** in the output folder, when you
  change or undo a decision. The card cache is deleted only if it lies inside the configured
  cache folder.
- CI checks, after a full simulated culling session, that every file in the input folder still
  has the same size, time stamp and hash.

## Network

The culling app makes **no network connections**. The only link is the project's web address in
*About*, opened by your browser if you click it.

Bird identification (being built from 1.5.0) needs one download, once: the model pack.

| What | From | Checked by |
|---|---|---|
| Model pack (about 0.4 GB) | this project's GitHub release `models-v2`, HTTPS only | SHA-256 of every file against the pack's manifest; a file that fails is deleted |
| Birds recorded near a place (optional, off by default) | `api.gbif.org` only, HTTPS; sends a rounded position (0.1°, about 10 km) and nothing else | cached for 6 months in `lists-cache` inside the model folder; offline, the country list in the pack is used |

The pack goes into Imai's own model folder (`%LOCALAPPDATA%\Imai\models`, `~/Library/Caches/Imai/models`
or `~/.cache/imai/models`). File names in the manifest may not contain folders or `..`, so a pack can
never write outside that folder. After the download, identification runs offline; photos never leave
the computer. So far only the accuracy-test tool uses these downloads; the app itself downloads nothing
yet. The optional online second opinion (1.8.0) will be listed here before it ships.

## Dependencies

PySide6 (LGPL), rawpy/LibRaw (MIT / LGPL), numpy (BSD). Builds are made by GitHub Actions from
the tagged source; the installers are not code-signed yet.
