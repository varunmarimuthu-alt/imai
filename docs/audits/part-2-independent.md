<!-- SPDX-FileCopyrightText: 2026 Varun Marimuthu -->
<!-- SPDX-License-Identifier: GPL-3.0-or-later -->
# Part 2 independent audit: imai-raw

PR #13 (`rs/part-2-raw` into `next`), audited cold in a fresh session against the Part 2
brief, the owner's later additions (every RAW format, no OS dependence, macOS CI set aside,
Rust 1.100.1) and docs/AUDIT-CHECKLIST.md. Every claim in the self-audit and PR body was
checked against the code and the CI logs. Fixes are separate commits on the same branch.

Line numbers refer to the files after the fixes.

## Findings, by severity

### High

1. **CRW: exponential heap walk (hang), fixed.** `crates/imai-raw/src/crw.rs:68` (`heap`).
   Each CIFF heap could hold 512 entries and recursion was cut only at depth 4, with no
   global limit. A sub-heap entry may point at its own parent, so a 5 KB file with one
   512-entry directory whose entries all name the root heap made the walk visit 512^5
   (3.5 × 10^13) entries: `RawFile::open` never returned. The 60-second fuzz run did not
   find it. Fix: one budget of 4096 directory entries shared by all heaps (`crw.rs:25`).
   Test: `tests/adversarial.rs::crw_heap_cycles_finish_quickly` (it hung before the fix).

2. **JPEG decode: multi-gigabyte allocation from a 1 KB header (process abort), fixed.**
   `crates/imai-raw/src/decode.rs:190` allocates `width × height × 3` bytes from the frame
   header, and each side was allowed up to 32768. A real 16 × 16 JPEG patched to claim
   30000 × 30000 asked for 2.7 GB; under a 1.5 GB address-space limit the test process died
   with "memory allocation of 2700000000 bytes failed". An allocation failure aborts, which
   `catch_unwind` cannot stop, so on Windows (commit limit), 32-bit or a busy machine it
   kills Imai. Such a frame also won "largest preview" selection, so it would be the one
   decoded. Fix: frames over 250 MP (`jpeg.rs:17`, `MAX_PIXELS`) are not displayable, so
   never chosen, and `decode_jpeg` refuses them (`decode.rs:98`); zune-jpeg's own output
   size is checked again before allocating (`decode.rs:187`). Test:
   `tests/adversarial.rs::huge_jpeg_headers_are_refused_before_allocating`.

3. **Canon focus point lost or wrong for any point left of or below centre, fixed.**
   `crates/imai-raw/src/makernote.rs:279` (`canon_af2`). Canon writes AFInfo2 (0x0026) as
   unsigned SHORTs (TIFF type 3); the X/Y positions are signed offsets from the centre
   (ExifTool reads them as int16s). They were read through `Tiff::int`, which treats type 3
   as unsigned, so x = −1500 became 64036: the point was dropped as "out of range", or, with
   several points in focus, the bounding box was stretched across the frame. The fixture
   wrote type 8 (SSHORT), which hid the bug. Fix: positions are reinterpreted as `i16`;
   the fixture now writes SHORT as cameras do; unit test
   `makernote::tests::canon_af_positions_are_signed_in_unsigned_records` (fails before the
   fix).

### Medium

4. **Damaged preview gave no picture although a smaller valid image existed, fixed.**
   `crates/imai-raw/src/lib.rs:149` (`decode_preview`). Selection trusts the frame header;
   a JPEG whose header reads but whose Huffman tables are damaged (a bit flip on a card) was
   chosen and failed, with no fallback. Now the embedded images are tried largest first.
   Test: `tests/adversarial.rs::a_damaged_preview_falls_back_to_the_next_image`. Note:
   zune-jpeg is lenient with damaged scan data (it decoded a scan cut short by EOI without
   error), so damage inside the scan still shows as grey, not as a fallback.

5. **The raw.pixls.us check let the rawler fallback hide fast-path regressions, fixed.**
   `crates/imai-raw/examples/check_samples.rs` ran `decode_thumbnail`, which with
   `full-decode` develops a preview from raw data when no embedded JPEG is found. A parser
   regression that lost every preview of a format would still pass. A missing embedded
   preview is now a problem; the Kodak DCS760C (no embedded preview) is listed in
   `known-gaps.txt` with its reason, next to the GoPro GPR. The known-gaps mechanism itself
   is honest and narrow: exact paths, a reason each, applied only to files that do fail, and
   reported in every summary.

6. **Fuzz smoke could not fail fast on a hang, fixed.** `.github/workflows/rust.yml:109`.
   libFuzzer's default per-input timeout is 1200 s, so an input like finding 1 would have
   kept a "60 s" job running 20 minutes. Added `-timeout=10`.

7. **The < 15 ms benchmark did not touch the preview bytes, fixed.**
   `crates/imai-raw/benches/preview.rs`: `extract` returned only the slice length, so the
   mapped JPEG pages were never read. It now copies the JPEG out (what a caller passing it
   to a decoder thread does). CI after the fix: **0.210 ms** (was reported as 0.031 ms),
   still far under 15 ms. Still measured with the file in the page cache; a cold card read
   is not measured, and the synthetic JPEG is a smooth gradient, smaller than a real Z8
   preview.

8. **Real-file coverage is thinner than the brief implies, not fixed (needs files).** The
   masterset run is 40 files. None is a CR3, Z8/Z9 or any Nikon Z body, an HE/HE* NEF, a
   standalone camera JPEG, a pre-release capture frame, NRW, MOS, MEF, ERF, MRW, X3F or
   RWL. Focus was found in only 2 of 40 files (one CR2, one ARW). CR3 box layout, Nikon
   AFInfo2 0300/0400 and the pre-release flag are verified only on synthetic files written
   by the same author who wrote the parsers, so a shared misreading would pass. The owner's
   Z8 files (including a pre-release burst) should be run through `imai-cli inspect` before
   merge or early in Part 3.

9. **With `full-decode`, every unrecognised file goes through rawler inside `open`, not
   fixed (design choice for the owner).** `lib.rs:101`. `RawFile::open` is documented as
   fast, but for any file the fast parsers reject (a `.mov`, `.xmp`, a truncated file) it
   calls `full::probe`, which memory-maps the whole file with `MAP_POPULATE` (reads all of
   it) and runs rawler's detection and metadata parsers. rawler allocates from header
   dimensions in places; an allocation failure there aborts, which `catch_unwind` cannot
   stop. Suggest: probe only files with a RAW extension, or make the probe an explicit
   worker-side call.

### Low

10. **One bad IFD entry dropped the whole IFD on 32-bit targets, fixed.** `tiff.rs:145-156`:
    a size or offset overflow in one entry returned `None` from `ifd_at`. Now that entry is
    skipped. (Cannot happen on 64-bit.)

11. **`orient` could index past an inconsistent `RgbImage`, fixed.** `decode.rs:249` `orient`:
    `RgbImage` has public fields; a caller-built image with too few pixels would panic. It
    is now returned unrotated. Not reachable from file input.

12. **`cargo deny check` without flags skipped rawler, fixed.** `deny.toml` had
    `all-features = false`; CI passed `--all-features` but the command in CLAUDE.md did not,
    so a local run never checked the optional LGPL dependency tree. Now `true`.

13. **Dev-tool writes not listed in SECURITY.md, fixed.** The `gen_fixtures` and
    `check_samples` examples write (to paths on their command line). Not shipped, but
    CLAUDE.md rule 2 asks for every writer outside `GuardedWriter` to be listed; added.

14. **The mmap SAFETY contract is not what the callers do, not fixed.** `mmap.rs:61` says
    callers "copy a region out once before parsing it"; `inspect` and `decode_*` parse the
    mapping in place. In practice every read goes through `Bytes::slice`/`get` against a
    fixed length, so a concurrent writer gives garbage values, not out-of-bounds reads; the
    real exposure is SIGBUS / `EXCEPTION_IN_PAGE_ERROR` on a removed card, which the
    self-audit lists. The comment should be reworded, or removable media read with plain
    reads as Part 1 suggested. Owner's call.

15. **Unverified layout details, not fixed (no reference file).**
    - Canon Y direction: ExifTool documents "positive Y upwards" for the older AFInfo record
      on EOS bodies (downwards on PowerShots) and states nothing for AFInfo2. The code
      assumes upwards for all; a PowerShot CR2/CR3 with AFInfo2 may be mirrored vertically.
    - Sony FocusFrameSize (0x2037): its third value appears to be a validity flag that is
      not checked; a stale frame size could be drawn.
    - Olympus CameraSettings (0x2020) stored as an UNDEFINED inline IFD (older bodies) is
      not followed; those ORFs fall back to the IFD1 preview.
    - The sample check's "sane metadata" requires only make or model; ISO, exposure and
      capture time may be missing without a failure.

16. **Self-audit overstates robustness.** It says "Panics: none possible" and that hard
    limits cover every container; findings 1 and 2 were a hang and an abort, both outside
    what `catch_unwind` and the fuzz smoke could catch. The rest of the self-audit checked
    out (see below).

## Verified correct

- **Bounds:** every read in `bytes.rs` is checked (`checked_add` + `get`); all `[a..b]`
  slices in `raf.rs`, `x3f.rs`, `crw.rs`, `inspect.rs` and `decode.rs` follow a check that
  proves them in range; no arithmetic on file values can overflow on 64-bit, and on 32-bit
  only the cases fixed in finding 10 could misbehave (never panic). Loops are bounded:
  IFD entries 1024, IFD chain 16 with loop detection, SubIFDs 16 × depth 2, BMFF 4096 boxes
  shared, JPEG 512 markers, MRW 64 blocks, X3F 256 sections and 1024 × 512-unit properties,
  CRW now 4096 entries. Allocations from file data are bounded by those limits or by the
  file length (RGB previews need `w × h × 3 ≤ bytes`); the JPEG decode is now bounded too.
  Recursion: SubIFDs (depth 2) and CRW (depth 4) only.
- **Formats against published descriptions:** Nikon AFInfo2 offsets for 0100 (16–26, in
  focus 28), 0101 (70–80, 82), 0300 (42–52) and 0400 (62–72, FocusResult 74) and the
  "contrast-detect only" rule for 0100/0101 match ExifTool; AFCoordinatesAvailable at 7 for
  0300/0400 matches. ShootingMode bit 11 is ExifTool's "Pre-capture". NEFCompression values
  1–10, 13, 14 match. Canon AFInfo2 word layout matches. RAF header (name at 28, JPEG offset
  and length at 84) matches dcraw. CR3 `stsz`/`stco`/`co64` offsets and the THMB/PRVW boxes
  match the community descriptions. CIFF sub-heap type bits (0x2800/0x3000), X3F `SECi`
  format 18 at +12 and the 28-byte header, MRW blocks: as described.
- **Orientation:** `Orientation::map_unit` and `decode::orient` agree for all 8 values
  (unit test), and focus areas swap width/height for 5–8.
- **Preview selection:** SOF3 lossless strips (DNG, CR2 raw) and arithmetic frames are
  excluded; the largest by pixels wins; the thumbnail is the smallest image of at least
  120 px; `JpegBadSoi` is corrected in a copy; `Rgb8` needs contiguous strips and enough
  bytes. `decode_thumbnail` picks the smallest image that still covers the requested box.
- **rawler:** all rawler calls are inside `catch_unwind` (`full.rs:65`, `guarded`); the
  histogram loop's `cfa.color_at` cannot panic (fixed 48 × 48 table); rawler opens files
  with `File::open` and a read-only map; HE/HE* are refused before rawler is called. Its
  `devtools` module contains writers but nothing calls them. Release profile keeps
  `panic = unwind`, so `catch_unwind` works. LGPL-2.1 → GPL via its section 3: correct.
- **Advisories:** the four ignores in deny.toml and .cargo/audit.toml are "unmaintained"
  notices with no vulnerability, each with a reason and date; chrono comes only via rawler.
- **Data safety:** nothing in `imai-raw` or `imai-cli` writes outside tests and the two dev
  examples; files are opened with `File::open` only. No new network calls in the app; the
  sample download is CI-only, over HTTPS, checksum-verified, and listed in SECURITY.md.
- **Threading:** `decode_*` and everything in `full` are documented as worker-only; nothing
  is wired to the UI yet.
- **Platform:** no OS-specific code in `imai-raw` beyond what memmap2 abstracts.

## Checklist walk

| Item | Result |
| --- | --- |
| fmt, clippy (`--all-features -D warnings`), tests on Windows and Linux | Pass locally (1.97) and in CI (1.100.1) after the fixes |
| Fuzz smoke 60 s × 10 targets, benchmarks | Pass; fuzz now fails slow inputs at 10 s. Local extra runs after the fixes: crw 41 s (740 k runs), inspect 91 s (690 k runs), clean |
| cargo-deny, cargo-audit, reuse | Pass |
| Screenshots, release builds | Pass in CI (unchanged by this part) |
| Audit file | `part-2.md` present; this file added |
| Data safety (no writes to input; GuardedWriter; input_untouched) | Pass: no write path added; dev-tool writes now listed |
| Paths validated | Not applicable (no output paths in this part) |
| Responsiveness | Not applicable yet (no UI wiring); see finding 9 for `open` with full-decode |
| Network and privacy | Pass |
| unsafe only in mmap with SAFETY | Pass; see finding 14 on the comment's contract |
| No unwrap/expect/panic outside tests | Pass (workspace lints) |
| Dependencies justified and licensed | Pass |
| SPDX headers | Pass |
| Originality | No copied code seen; parsers are written from the format descriptions |
| Process (branch, PR, labels, CHANGELOG, risks listed) | Pass; Project board still the owner's to create |

## Not tested by this audit

- Real camera files: none could be downloaded here; the raw.pixls.us workflow ran in CI.
- A real Z8/Z9 NEF, HE* NEF, CR3, or pre-release JPEG (see finding 8).
- rawler on hostile input (memory exhaustion inside rawler is outside Imai's limits).
- 32-bit builds (reviewed by reading only).
