<!-- SPDX-FileCopyrightText: 2026 Varun Marimuthu -->
<!-- SPDX-License-Identifier: GPL-3.0-or-later -->
# Part 2 self-audit: imai-raw, the read-only RAW engine

PR #13 into `next`, closes #5. Written by the session that did the work; the owner's independent
audit follows in a fresh session.

Scope grew during the part, at the owner's request: every RAW format (not only the ten in the
brief), and portable code for macOS (whose CI is set aside for now, at the owner's request, as
its runners never started). The toolchain pin moved to Rust 1.100.1, the latest stable. The menu bar the owner asked for at the same time
is a separate PR (#14).

## 1. Automatic

| Item | Result |
| --- | --- |
| fmt | Pass |
| clippy, all features, `-D warnings` | Pass. New pedantic allows, each with a reason: `many_single_char_names` (imai-raw, parsers use spec-style names); casts in `decode.rs`, `full.rs`, `inspect.rs` with range comments; `struct_field_names` already in build.rs |
| Tests, all features, Windows/Linux | imai-raw: 24 unit, 16 format, 5 full-decode; imai-cli 3; all pass locally on Linux (1.97) and in CI on Windows and Linux (1.100.1) |
| Fuzz smoke | 10 targets (tiff, bmff, raf, crw, mrw, x3f, jpeg, makernote, inspect, decode), 60 s each on nightly in CI. Locally, the first seven ran 20 s each clean under AddressSanitizer (0.3–3.5 M runs) |
| Benchmarks | CI, 4 cores, synthetic Z8-sized NEF (8256 × 5504 preview, 45 MB file): open + locate preview **0.031 ms** (target < 15 ms; the job fails above it), decode to 1920 px 124 ms, 320-px thumbnail 0.69 ms |
| raw.pixls.us | Masterset (public-domain samples only): 40 files, 13 formats. Before the rawler fallback, 38/40 passed (GoPro GPR and Kodak DCS760C DCR had no usable embedded preview). See the PR for the final run |
| cargo-deny | Pass. rawler is LGPL-2.1 (declared with the deprecated id; clarified in deny.toml); LGPL-2.1 is GPL-3-compatible |
| cargo-audit | Pass, with one new reviewed exception: RUSTSEC-2026-0543 (chrono unmaintained, only via rawler) |
| reuse lint | Compliant |

## 2. Data safety

- imai-raw only reads. `MappedFile` maps read-only; rawler's `RawSource` opens read-only.
  Nothing in this part writes except the test fixtures (temp folders), the fixture example and
  the sample checker's optional JSON report (CI). Done.
- No write path added, so `input_untouched.rs` needs no new case. Done.

## 3. Responsiveness

- Inspection is microseconds; preview decode is ~120 ms for a 45 MP JPEG and rawler decodes are
  seconds. None of this is wired to the UI yet; Part 3 must call `decode_*` and anything in
  `full` from a worker thread (noted in the docs of those functions). Not applicable yet.

## 4. Network and privacy

- The app makes no network calls. The raw.pixls.us workflow downloads samples in CI only,
  verified by SHA-256, listed in SECURITY.md. Done.

## 5. Code

- Every parser reads through `bytes::Bytes` (checked arithmetic, `Option` on every read);
  IFD chains, sub-IFDs, BMFF boxes, CIFF heaps, MRW blocks, X3F sections and JPEG markers all
  have hard limits and loop detection. Done.
- Panics: none possible in Imai's code paths (workspace lints deny unwrap/expect/panic; slice
  indexing is only after bounds checks). zune-jpeg and rawler calls are wrapped in
  `catch_unwind`. Truncation (every fixture at ~300 lengths) and corruption sweeps
  (300 × 8 random byte changes per fixture) plus fuzzing found no panics. Done.
- Unsafe: unchanged; only `mmap.rs`. Done.
- Licences: zune-jpeg (MIT/Apache/Zlib), fast_image_resize (MIT/Apache), rawler (LGPL-2.1,
  optional), criterion and libfuzzer-sys (dev only). Done.
- Originality: parsers written from public format descriptions (ExifTool tag tables, LibRaw and
  dcraw notes, Sigma's X3F description). No code copied. Done.

## 6. UI

- Not applicable (engine only). macOS: log folder and reduced motion added and unit-tested;
  not run on a real Mac.

## 7. Process

- Branch, PR, labels (`part-2`, `raw`, `raw-samples`), milestone `2.0.0-alpha.2`: done.
  Project board: still the owner's to create.
- CHANGELOG, SECURITY, ARCHITECTURE, CLAUDE.md (now "every desktop platform") updated.

## Risks

1. **Focus points are only verified against synthetic files.** Offsets follow ExifTool's
   AFInfo2 tables; a mistake would place the point wrongly on real photos. The masterset run
   found focus data in only a few files (most cameras there are older). Canon's Y direction
   is my reading of ExifTool's note for the older AFInfo record and is unconfirmed for
   AFInfo2.
2. **Nikon pre-release flag** (ShootingMode bit 11, documented by ExifTool as "Pre-capture")
   is untested on real files, and it may mark every frame shot in pre-release mode rather than
   only the frames before the shutter press.
3. **Olympus "OM SYSTEM" maker-note header** layout is assumed by analogy with "OLYMPUS"; ORF
   previews also come from IFD1, so a mistake costs only the larger preview.
4. **DNG tiled previews** (TileOffsets) are not read; such files fall back to rawler.
5. **rawler fallback** is slow and only as good as rawler's camera support; HE/HE* NEFs are
   refused cleanly but still have their embedded JPEGs.
6. **Uncompressed RGB previews** must be in contiguous strips; scattered strips are skipped.
7. **mmap on removable media**: as Part 1 noted, a card pulled mid-read can crash the process.

## Not tested

- Real files for most of the newly named formats (NRW, SRW, IIQ, MOS, MEF, 3FR, ERF, MRW, X3F,
  RWL, CRW beyond the masterset's samples); they are covered by synthetic fixtures only.
- Any real Z8/Z9 pre-release capture JPEG.
- macOS app start-up on a real Mac (CI builds and tests only).
- Benchmarks with a cold disk cache (CI files are in the page cache).

## Owner decisions after the independent audit

Recorded from the owner's answers to the open questions in `part-2-independent.md`:

- **rawler fallback (finding 9):** only files with a RAW extension (`imai_raw::RAW_EXTENSIONS`)
  reach rawler. Videos, sidecars and broken files return `NotRecognised`; the importer counts
  them and tells the user how many were skipped (the count and the message arrive with folder
  opening).
- **Removable media (finding 14):** `RawFile::open` copies files on removable media into
  memory (`ReadMode::Copied`) and maps files on fixed disks. Detection: sysfs on Linux (USB and
  MMC buses count, as card readers often report `removable = 0`), `sysinfo` disks elsewhere.
  The importer will warn the user not to pull the card while an import runs. Copies are capped
  at 1 GiB; anything larger is not a photo and is skipped unread.
- **Unverified layouts (finding 15):** when unsure, no focus box. Canon AFInfo2 is used only on
  EOS bodies; Sony's FocusFrameSize counts only with its validity flag set (otherwise the point
  is reported with no box). Olympus inline CameraSettings and the "sane metadata" bar stay as
  they are until real files show a problem.
- **Real files (finding 8):** the owner will supply Z8 NEFs (HE* included); pre-release bursts
  later.

Not tested: removable-media detection on a real card (Linux and Windows); the Windows path
compiles in CI but has no test of a removable drive.

## Owner's Z 8 files (2026-12-20)

12 NEFs from the owner's Z 8 (NIKKOR Z 180-600mm, all High Efficiency*), checked with
`imai-cli inspect` and `check_samples`; the photos are not committed.

- All 12 open, give the full-size 8256 × 5504 preview and decode; open + inspect + 256 px
  thumbnail: median 1.4 ms.
- Camera, lens, exposure, time with hundredths and orientation are right.
- Focus: 11 of 12 have a box. Checked by eye on the previews: on the bird for single-point AF
  (centre) and the two larger-area shots. Auto-area: one file records no coordinates (correctly
  reported as none); three flight frames have a box beside the bird, matching the bytes in the
  file exactly, so it is what the camera recorded. Owner's decision: hide boxes in automatic
  AF-area modes on every brand (Nikon AFAreaMode 197; Canon AFAreaMode 4, 6, 22; Sony
  AFAreaModeSetting 0 Wide), mode values from ExifTool's tables.
- Found and fixed: the Z 8 keeps NEFCompression in tag 0x0051, not 0x0093, so HE* went
  undetected and the histogram error was rawler's raw message. Now "High Efficiency*" and the
  clean "not supported" message.
- Not present in these files: image count (0x00A5) and a sequence number; bursts will be grouped
  from capture time and shutter count. No pre-release frames yet.

