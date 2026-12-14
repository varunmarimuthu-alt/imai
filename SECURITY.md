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

Imai 1.4.0 makes **no network connections**. The only link is the project's web address in
*About*, opened by your browser if you click it.

Bird identification (from 1.5.0) will add optional network use. It will be listed here before
it ships, will be off until you turn it on, and the offline engine will not need it.

## Dependencies

PySide6 (LGPL), rawpy/LibRaw (MIT / LGPL), numpy (BSD). Builds are made by GitHub Actions from
the tagged source; the installers are not code-signed yet.
