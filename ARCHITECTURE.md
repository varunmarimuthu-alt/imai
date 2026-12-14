<!-- Imai (c) 2026 Varun Marimuthu. SPDX-License-Identifier: GPL-3.0-or-later -->
# How Imai is built

Imai is a single-window PySide6 (Qt 6) desktop app in plain Python. It has no server and no
network code. This page is the map for anyone reviewing or changing it.

## Principles

1. **The input is read-only.** A folder or card being culled is opened for reading only. Every
   write goes through a guard that refuses any path outside the chosen output folder or inside
   the input folder (see SECURITY.md).
2. **Copy, never move.** A decision copies the RAW (and its sidecars) into `Picks` or `Rejects`.
   Changing a decision copies to the new folder and deletes only Imai's own earlier copy.
3. **Never block the window.** Reading, decoding and analysis run on thread pools; the UI only
   ever shows what is ready and asks for the rest.
4. **No RAW processing to look at a photo.** The camera's embedded JPEG is shown. LibRaw (rawpy)
   is used only for the RAW histogram and the optional "R" decode.

## Modules

| Module | Role |
|---|---|
| `rawfile.py` | Dependency-free parser: finds the embedded JPEG in TIFF-style RAWs (NEF, ARW, DNG, ORF, RW2, PEF…), Canon CR3 (ISO BMFF) and Fuji RAF via `mmap`; reads EXIF and the Nikon makernote (including the AF area). |
| `loader.py` | `ImageStore`: thread-pool jobs at levels THUMB / SCREEN / FULL / RAW / ANALYZE / RAWSTATS, LRU caches per level, priority bumping, cancellation. |
| `analysis.py` | numpy: Laplacian-variance sharpness (around the focus point), focus peaking, clipping masks. Optional: the app runs without numpy. |
| `background.py` | Metadata scanner for bursts and filters; burst grouping; optional card cache (copies a slow card to a local cache, then deletes the cache). |
| `session.py` | `Session`: decisions, ratings, labels, undo stack, `.imai-session.json`; `CopyWorker`: the single serial writer for the output folder. |
| `xmp.py` | Reads and writes star ratings and colour labels in `.xmp` sidecars (output folder only). |
| `assist.py` | Pure functions: automatic first pass (keepers / soft frames) and last pass (review warnings). |
| `importer.py` | `ImportWorker`: copies a card to a working folder and an optional backup, with renaming and optional checksum verification. |
| `viewer.py`, `survey.py`, `widgets.py` | The zoomable view, the 2–4 frame survey, the side panel and filmstrip. |
| `dialogs.py`, `ui_common.py` | Output / Settings / Import dialogs; shared constants and folder scanning. |
| `mainwindow.py` + `mw_*.py` | `MainWindow`, built from six mixins, one per concern: actions, folders, display, cull, view aids, assist. |

### Why the main window is split into mixins

`mainwindow.py` had grown past 2,200 lines. In 1.4.0 it was split mechanically (each function
moved unchanged, verified by comparing syntax trees) so that each file can be reviewed on its own.
The mixins share state through `MainWindow` and are not meant to be used separately.

## Data flow

```
folder ─► scan_folder ─► MetaScanner (EXIF, bursts) ─► filters / filmstrip
                    └──► ImageStore jobs (THUMB → SCREEN → FULL, ANALYZE) ─► view, panel
keypress P / X ─► Session.set_state ─► CopyWorker queue ─► output/Picks | output/Rejects
```

## Tests

| Where | What |
|---|---|
| `tests/test_rawfile.py` | Synthetic NEFs: preview extraction, metadata, focus point. |
| `tests/test_session.py` | Copies, undo, resume, XMP, the write guard, input folder unchanged. |
| `tests/test_import_bursts.py` | Card import and burst grouping. |
| `tests/test_assist.py` | First and last pass logic. |
| `tests/smoke_gui.py` | Drives the whole window headless on Windows, macOS and Linux (CI). |
| `tests/test_real_raw.py` | Real camera files from raw.pixls.us (manual workflow). |

## Coming next

Bird identification (1.5.0 onwards) will live in its own package, `imai/birdid/`, type-checked
strictly, and will be offered only after culling, on the Picks.
