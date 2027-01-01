<!-- SPDX-FileCopyrightText: 2026 Varun Marimuthu -->
<!-- SPDX-License-Identifier: GPL-3.0-or-later -->
# Architecture

Imai 2 is a Cargo workspace. Arrows point from a crate to what it uses.

```
            imai-app (bin: imai)          imai-cli (bin: imai-cli)
               │   │   │   │                  │
     ┌─────────┘   │   │   └───────┐          │ (later parts)
     ▼             ▼   ▼           ▼          ▼
  imai-cull    imai-vision    imai-id     same libraries
     │             │             │
     └──────┬──────┴─────────────┘
            ▼
         imai-raw
```

| Crate | Kind | Responsibility | Unsafe |
| --- | --- | --- | --- |
| `imai-raw` | lib | Read-only RAW engine: format detection, embedded previews, EXIF and maker notes (focus, burst, pre-release), preview decode and resize; optional rawler full decode (true histogram, developed previews, other formats) | only in `mmap`, documented |
| `imai-cull` | lib | Marks and undo (`book`), the session scorecard (`scorecard`, pure arithmetic), the output folder's ledger and reconciler (`ledger`), its writer thread (`worker`), XMP merge (`xmp`), card import (`import`) and backup (`backup`), and `GuardedWriter`, the only code that writes files | forbidden |
| `imai-vision` | lib | Sharpness (Tenengrad at the focus point and across the frame, normalised per camera), bursts and moments, ranking, the first and last pass, the peaking and clipping rules | forbidden |
| `imai-id` | lib | Offline wildlife identification, suggestions only: model packs (`pack`, SHA-256 checked), Pillow-exact image preparation (`image`), the detector, the router and group scoring (`engine`), places and soft priors (`places`, `lists`, `locality`), the workflow for a culled list (`workflow`: moments in, names out, frames of a moment deciding together), what a second opinion is worth (`second`) and the opt-in one from an AI the user chooses (`ai`: Google's, Anthropic's and the common `chat/completions` form, hosted or on this computer), session embeddings (`embeddings`); ONNX Runtime behind the `onnx` feature, the opt-in network behind `online` | forbidden |
| `imai-app` | lib + bin `imai` | The window: eframe/egui, design system (`theme.rs`), logging, OS settings | forbidden |
| `imai-cli` | bin `imai-cli` | Scripting and diagnostics on the same libraries: `inspect`, and `models`, `identify` and `accuracy` for identification | forbidden |

Only `imai-app` depends on the GUI stack. The libraries have no knowledge of egui, so they can
be tested and scripted on their own.

## imai-raw

```
path ─▶ MappedFile (read-only mmap) ─▶ inspect(&[u8])
                                         ├─ JPEG / RAF / CR3 (BMFF) / CRW (CIFF) / MRW / X3F
                                         └─ TIFF family (NEF, CR2, ARW, DNG, ORF, RW2, PEF, …)
                                              ├─ IFD chain + SubIFDs ─▶ embedded images
                                              ├─ EXIF + GPS
                                              └─ maker notes ─▶ focus, burst, extra previews
                          ─▶ Inspection { format, metadata, preview, thumbnail, images }
RawFile::decode_preview ─▶ zune-jpeg (DCT-scaled) ─▶ fast_image_resize ─▶ orientation
            (no preview, full-decode) ─▶ rawler develop
```

Every read goes through `bytes::Bytes` (bounds-checked); every walk has a hard limit. Fuzz
targets live in `crates/imai-raw/fuzz`.

## Panels

Histogram, Info and Close-up are drawn in one `egui::Panel::right` (`app.rs`, `SIDE_ORDER`),
so the loupe gets the space left of it and nothing is drawn over the photo.
The right panel is laid out before the filmstrip (`egui::Panel::bottom`), so the strip spans
only the photo's column and its middle cell, the shown photo, sits under the photo. Both panels
are resizable by their edges; their sizes are kept in `Settings::side_width` and
`filmstrip_height`. The loupe and filmstrip leave the grab radius at those edges unclaimed so
the drag reaches the panel's resize handle.

## imai-cull

```
UI thread                           writer thread (one per output folder)
─────────                           ──────────────────────────────────────
Book: marks + undo/redo             Ledger: marks + every file Imai wrote (path, size, hash)
  │  key press ─▶ Change               │
  └── Command::Marks ───────────────▶  reconcile(photo):
                                         copy into Picks/ or Rejects/ (verified)
                                         write the XMP (merge, replace_own)
                                         remove Imai's earlier copy (remove_own, hash checked)
                                       save imai-session.json (replace_own)
      Report::Event / Idle ◀───────────┘   every write reported
```

`GuardedWriter` is the only writer: `copy_file` (verified, never overwrites), `replace_own`
and `remove_own` (Imai's recorded files only, refused if changed since), `append_checksums`,
`clean_stale_temps`. `import` is the same writer with the card as its input.

## Threads

- **UI thread** (eframe's): handles input, reads state and paints. It never does disk, decode,
  analysis or network work. The only file reads before the window opens are the settings file
  and the OS queries in `main.rs` (reduced motion, free memory).
- **Folder listing** (`imai-open`): lists the opened folder and asks whether it is on a card.
- **Metadata** (`imai-meta-N`, up to 4): read every photo's metadata once; the filmstrip is then
  sorted by capture time. On a card, every reader shares one open photo
  (`decoder::CardBytes`, a quarter of the image cache), which is read in parts (`imai-raw`'s `parts`: the parsers run
  on the parts read so far and note what they miss, until nothing is missing). Reading metadata and importing wait
  on `pace::Pace` while a photo to look at is being decoded.
- **Decoding** (`imai-decode-N`, cores − 1, 2–6): the image pipeline (`imai_app::pipeline`).
  Each frame the UI states what it wants, most urgent first: the current photo's screen
  preview, its thumbnail, read-ahead (next 3, previous 1), the full preview when zoomed (or made
  ready, but not uploaded, once a photo was looked at for a second with the Close-up open), then the visible thumbnails. Workers take the most urgent job; anything no
  longer wanted is dropped or cancelled. Results wait in least-recently-used caches per level
  (thumb 15 %, screen 55 %, full 30 % of the cache size) until the UI uploads them, a few per
  frame, current photo first.
- **RAW histogram** (`imai-raw-histogram`): one at a time, for the photo shown for 300 ms.
- **Close-up** (`imai-closeup-N`, 2, `imai_app::closeup`): cuts the part in view out of the full
  preview, at the panel's size, for the photo shown for 250 ms. Only the last request counts; the last
  preview is kept for other parts of the same photo and for zooming.
- **Card watcher** (`imai-watch-card`): for a card, checks once a second that its folder is
  still there.
- **Cull writer** (`imai-cull-writer`): `imai_cull::worker`, one per output folder; handles the
  UI's commands in order. When another folder is opened it finishes what it was sent on a
  closing thread (`imai-cull-close`), so the window never waits.
- **Sharpness** (`imai-sharpness`, `imai_app::sharpness`): measures each photo on its screen
  preview (1600 px): Tenengrad at the focus point and across the frame, and the share of
  blown and blocked pixels. `imai_app::analysis` asks for the current moment first, then the
  nearest photos; it turns the results into bursts, moments, scores normalised per camera,
  ranks and the first pass's marks, and keeps the measurements in Imai's data folder
  (`analysis/`, keyed by path within the folder, size and capture time; failures are tried
  again next time), saved every few seconds and when the folder closes.
- **Naming** (`imai-naming`, `imai_app::naming`): loads the species models, runs
  `imai_id::workflow::run` over the picks, a moment at a time, and sends each result to the
  Names window; Stop ends it after the moment in hand. The models are let go when it ends.
  Names are kept in Imai's settings folder (`names/`). `imai-species` reads the species lists
  for the search field.
- **Field Notes** (`imai-notes`, `imai_app::notes`): finds the animal (`imai_id::detector::Finder`)
  and measures it (`imai_vision::clarity`) in at most 400 decided photos, drawn by lot from the
  session; `notes::report` turns that into charts and lessons with plain arithmetic.
  `imai-notes-pictures` decodes the example pictures. Stop ends it after the photo in hand.
- **The head** (`imai_id::head`): the species encoder also gives what it saw in each of 16 × 16
  fields (the pack's output `patches`); one linear probe (`head_weights.csv`, 1,025 numbers) says
  which fields look like a head. Within a burst `Finder::look` follows the animal by its head from
  frame to frame and runs the slow detector again every eighth frame, or when it is lost.
- **Quality scores** (`app/score.rs`, on the same `imai-notes` thread): once the sharpness is
  measured, every photo is measured for its score (`imai_vision::quality`), nearest to the photo
  shown first. The window tells the worker once a second what comes next, and makes it wait while
  a photo is decoded and until the photo on screen has been shown for half a second. The best frames of each moment are compared again at full size,
  and the result ranks the moment (`Analysis::set_animal`). `imai_vision::autopick` turns scores
  into picks and rejects; it runs only when the user asks, through the same undoable marks as a
  key press.
- **The eye** (`imai_id::head`, `imai_vision::clarity::eye`): a second probe on the same `patches`
  (`eye_weights.csv`) finds the eye in a crop of the face at full size, and its edges are measured
  against the face's.
- **The library** (`imai-library`, `imai_app::finder`): starts when the Search window is first
  opened. Lists the user's library folders, reads what is new, one photo at a time, and answers
  searches in between; it waits while a photo is decoded, scores or names are worked out, or
  keepers are saved. `imai_id::search` holds the model (OpenCLIP ViT-B/32, `models/search`), its
  tokenizer and the behaviour weights; the `imai-notes` thread uses its photo half for the
  behaviour shown while culling. `imai-library-pictures` decodes the found photos' thumbnails.
- **RAW render** (`imai-raw-render`): R renders the current frame from its raw data (rawler's
  develop), one at a time.
- **File manager** (`imai-show-output`): Ctrl+E starts the system's file manager on the output
  folder (`explorer`, `xdg-open`, or `open` on macOS).
- **Import** (`imai-import`): `imai_cull::import`, with progress sent to the Import window.
- `imai_cull::save_keepers` (Part 3's pipelined saver, verifying keeper *k* while *k + 1* is
  written) stays in the library for scripting.
- **Folder chooser** (`imai-list`, `imai-places`): folder listings and the list of drives.
- **Settings and session writer** (`imai-store`): `imai_app::storage`.
- **Log writer**: `tracing_appender::non_blocking` writes log lines on its own thread.

## Moments and overlays

A burst is a run of frames from one body, each within the burst gap (0.7 s by default, a
setting) of that body's frame before; pre-capture frames join the frames after the full press
across up to 2 s, and that gap never splits a moment, so one moment can mix pre-capture JPEGs
and RAW frames. A burst splits into moments at a pause (at least 0.25 s and 3 × the spacing
of the frames around it) or where the focus point moves more than a quarter of the frame
(`imai_vision::bursts`; golden tests in `crates/imai-vision/tests/moments.rs`). In each moment
the frames are ranked by sharpness; the first pass suggests the sharpest (amber) unless it is
soft, and marks frames under 60 % of the moment's best, or under 25 % of the camera's median,
as soft. Nothing is decided for the user.

The moment views (`viewer::views`: Compare, Survey, Burst) draw tiles in the photo's place;
their frames are queued for decoding right after the current photo. Focus peaking and the
clipping view (`imai_app::gpu`) are a wgpu paint callback: a WGSL shader reads the photo's own
pixels (uploaded once per photo and level, as plain RGBA) and applies
`imai_vision::overlay`'s rules; `tests/gpu_overlays.rs` checks every pixel against them.

## Identification

```
photo ──imai-raw (read-only)──▶ photo::load: largest embedded JPEG, Pillow draft + bilinear
                                 thumbnail to 3000 px, EXIF orientation, focus point, GPS
   │
   ▼
detector (MegaDetector v5a) ── animal under the focus point ── or two crops at the focus point
   │
   ▼
image encoder (BioCLIP 2, int8): crop + mirror → one normalised embedding (kept per photo)
   │
   ├──▶ router (class prompts): bird, mammal, reptile, amphibian, butterfly, moth, other
   │    insect, other animal, no animal; unsure between two → score both, keep the better.
   │    All but bird, mammal and no animal count as one, "Others", unless more groups are on
   │    (`EngineConfig::others`)
   │
   ├──▶ group pack: softmax over its species (+ soft place prior) → top 3
   └──▶ insects: softmax over insect orders → the order
   │
   ▼
identified / check / no animal (thresholds as Imai 1.x; unusual for the place → check)
```

Models run through the `Model` trait: ONNX Runtime in the app (`onnx`: `DirectML` on Windows,
CUDA on Linux, then CPU, falling back to CPU if a GPU session fails), plain functions in tests.
ONNX Runtime is loaded at run time from the library shipped beside the program (or
`ORT_DYLIB_PATH`), so nothing is downloaded at build time. The pack's manifest (format 1,
`pack_format` 3) keeps Imai 1.x's bird sections so 1.x still reads it; `packs` holds the shared
part, the router and one entry per group. Resizing matches Pillow and JPEG decoding matches
libjpeg-turbo byte for byte, so the Rust engine agrees with the Python one (see
`crates/imai-id/tests/parity.rs`). Engine work runs on a worker thread; it is never called from
the UI thread.

`workflow::run` is the one call Part 7 needs: it takes the picks grouped into moments, decodes ahead
on a second thread, reports each moment as it is done, and can be stopped from its callback. The
opt-in second opinion runs after everything offline is done, four requests at a time.

## Data flow (target)

```
card / folder ──read-only──▶ imai-raw ──▶ imai-vision / imai-id ──▶ suggestions
                                 │
                                 ▼
                 imai-app (you decide: P / X / stars / labels)
                                 │
                                 ▼
          imai-cull worker ─▶ GuardedWriter ──copy, XMP──▶ output folder (Picks/, Rejects/)
```

## Design system

`crates/imai-app/src/theme.rs`: Inter at 11/13/15 pt, graphite dark and light palettes and the
accent generated by `build.rs` from `assets/brand/tokens.json`, an 8-pt grid, 8-px corners,
hairline borders, a soft shadow on floating windows only. The theme follows the OS; motion is
off when the OS asks for reduced motion.

## Legacy

`legacy/` holds Imai 1.x (Python, PySide6) unchanged and building. `tools/build_model_pack.py`
still builds the bird-ID model pack from it.

The user-facing culling workflow, from opening a card to the session scorecard, is in
[WORKFLOW.md](WORKFLOW.md).
