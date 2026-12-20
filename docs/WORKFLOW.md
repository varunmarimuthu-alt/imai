<!--
SPDX-FileCopyrightText: 2026 Varun Marimuthu
SPDX-License-Identifier: GPL-3.0-or-later
-->

# The culling workflow

How a session runs from the card to the scorecard, as the owner set it out on 2026-12-20. Each
part's prompt builds its piece of this; when a prompt and this page disagree, ask the owner and
update the page.

```
open folder / card ──▶ read every file ──▶ cull ──▶ copy keepers ──▶ scorecard
   (Part 3)            (imai-raw)        (Part 3-5)    (Part 3)       (Part 4, grows later)
```

## 1. Open a folder or a card (Part 3)

- File → Open folder or Import card. The input is read-only, always.
- **Where the files are from decides how they are read.** On a removable card
  (`imai_raw::media::is_removable`, once per folder): files are copied into memory before
  reading (`ReadMode::Copied`), and a banner says *Don't remove the card until the import
  finishes.* On a fixed disk: memory-mapped (`ReadMode::Mapped`).
- **Skipped files.** Videos, sidecars, broken and unsupported files (`RawError::NotRecognised`
  or an I/O error) are skipped, never decoded. When reading finishes, a pop-up says
  *N files were skipped* with the list and the reason for each.
- **What counts as one photo:**
  - a RAW file; a RAW + JPEG pair with the same name is one photo (the RAW is the original);
  - a **pre-capture JPEG** (a camera JPEG with no RAW partner, from Nikon Pre-Release Capture
    and similar) is a photo in its own right, shown in the filmstrip in capture order with the
    RAWs and culled exactly like them;
  - a plain JPEG folder is a set of photos.

## 2. Read every file fast (imai-raw, done in Part 2)

Per file, on worker threads, never on the UI thread: metadata, the embedded preview and
thumbnail, focus point, burst hints, AF-area mode and raw compression. Median on the owner's
Z 8 files: 1.4 ms per file to open, inspect and make a thumbnail.

- **Histogram.** `RawFile::histogram()` gives the true RAW histogram where the raw data decodes.
  Where it cannot (Nikon HE and HE*, whose licensed codec has no open decoder; a damaged file;
  a camera the decoder does not know yet), it gives the embedded JPEG's histogram instead and
  says why. The UI labels it: *RAW histogram* or *From the camera JPEG: reason*.
- **Unsupported raw data never blocks culling.** The embedded JPEG is shown and judged; the
  decision applies to the original file.

## 3. Cull (Part 3; bursts and sharpness in Part 4; aids in Part 5)

Pick, reject or clear, with auto-advance and undo. Bursts are grouped (Part 4); compare and
survey views, zoom on the focus point, focus peaking and the histogram help judge.

Focus boxes are shown only where Imai is sure of them: not in automatic AF-area modes (Nikon
Auto, Canon Auto / Face + Tracking / Whole Area, Sony Wide), not for Canon compacts.

## 4. Save (Part 3)

Keepers are **copied, never moved**, through `GuardedWriter`, into the chosen output folder:

- a RAW keeper copies the **RAW file**, even when only its JPEG could be shown (HE*, damaged
  raw data). Its JPEG partner is copied too, if there was one;
- a pre-capture JPEG keeper copies the JPEG;
- rejects go to a Rejects folder only if the user turns that on.

## 5. The scorecard (after culling; first version in Part 4)

When culling is done, a **Session scorecard** window opens (and can be reopened from File).
Everything is computed from the session record, which keeps each photo's decision and a
snapshot of its metadata. Nothing leaves the computer.

**Totals:** photos, bursts, keepers, rejects, keeper rate; skipped files; time span of the
shoot.

**Kept vs rejected, side by side** (bars or histograms, keepers in the accent colour, rejects
muted), so patterns show:

| Group by | Why it helps |
| --- | --- |
| Lens, camera body | Which kit produces keepers |
| Focal length (bands) | Hit rate at 180 mm vs 600 mm |
| Shutter speed (stops) | The slowest speed that still gives sharp keepers at each focal length |
| Aperture, ISO, exposure compensation | Whether high ISO or wide apertures cost keepers |
| AF-area mode | Hit rate of Single vs 3D-tracking vs Auto |
| Burst vs single frame; burst length | How many frames a keeper costs |
| Pre-capture frames | How often pre-capture saved the shot |
| Time of day | Light and fatigue |

Later parts add columns as they gain data: sharpness at the focus point (Part 4), clipping
(Part 5), species (Part 7).

**Findings:** a few plain-language lines, each with its numbers, only where the data supports
it (enough photos in each group), e.g. *At 600 mm, 31 % of frames slower than 1/1000 s were
kept, against 68 % at 1/2000 s or faster (212 photos).* Findings are observations, never
verdicts, and show the counts behind them.

**Over time:** each session's scorecard is saved in Imai's own data folder (never next to the
photos), so a later version can compare sessions: is the keeper rate rising, has the slowest
safe shutter speed moved? Export to CSV or JSON for anyone who wants their own charts.

## 6. How the workflow improves

1. **Real sessions are the test.** After each shoot the owner culls with Imai and, if
   something looks wrong (a missed burst, a finding that makes no sense, a slow folder), sends
   the scorecard export and the file names, not the photos. Problems become test cases built
   from synthetic files or the metadata alone, so they never come back.
2. **The scorecard grows by question.** Each new chart or finding starts from a question the
   owner asks of their shooting ("do I lose more keepers in the evening?"), is added when the
   data to answer it exists, and stays only if it proves useful over a few sessions.
3. **Findings are checked before they ship.** Each finding rule has tests on synthetic sessions
   with known answers, a minimum sample size, and is reviewed against the owner's own judgement
   on real sessions.
4. **Speed is measured, not guessed.** The benchmarks in CI and `imai-cli` timings on the
   owner's files catch slowdowns; targets: thumbnail under 15 ms, preview on screen under 150 ms,
   whole-folder read in the background while culling starts at once.
5. **Formats grow with real files.** Each new camera or codec the owner or a friend brings is
   run through `imai-cli inspect`; anything wrong becomes a fixture and a fix, and the camera
   joins the verified list.
