<!-- SPDX-FileCopyrightText: 2026 Varun Marimuthu -->
<!-- SPDX-License-Identifier: GPL-3.0-or-later -->
# Part 1 self-audit: foundation

PR #12 into `next`, closes #4. Written by the session that did the work; the owner's independent
audit follows in a fresh session.

## 1. Automatic

| Item | Result |
| --- | --- |
| `cargo fmt --all --check` | Pass (local and CI) |
| `cargo clippy --workspace --all-targets -- -D warnings` | Pass locally on Linux. Pedantic allows, each with a reason: `module_name_repetitions`, `must_use_candidate` (workspace); `many_single_char_names` on `theme::style`; casts in `theme.rs` and `app.rs` with range comments; `struct_field_names` in build.rs (mirrors JSON) |
| Tests on Windows and Linux | 22 tests pass locally on Linux; CI runs both systems (see PR checks) |
| `cargo deny check` | Pass: advisories, bans, licences, sources. Duplicate versions are warnings (see risks) |
| `cargo audit` | Pass with three reviewed exceptions (see risks) |
| `reuse lint` | Compliant with REUSE 3.3 |
| Screenshots | Rendered locally (Mesa lavapipe) and in CI; both themes looked at |
| Release builds of `imai` | Uploaded by CI for Linux and Windows |
| Audit-file check | This file |

## 2. Data safety

- **Input never written:** nothing in Part 1 opens the input for writing. `MappedFile::open`
  uses `File::open` (read-only) and maps read-only. Done.
- **One writer:** `GuardedWriter` is the only code that creates files. The logger creates its own
  folder through `tracing_appender` (listed in SECURITY.md). The screenshot test writes PNGs
  under `target/`, which is test-only. Done.
- **Byte-identical tests:** `input_untouched.rs` snapshots every file and folder (bytes, sizes,
  modification times). It covers successful copies and writes, overwrite refusal, overlapping
  output folders (same folder, inside, parent), `..`/absolute/empty destinations, a missing
  source, and symlinks into the input (Unix). Done.
- **Copy, never move:** temp name in the destination folder, `sync_all`, existence re-check,
  `rename`, then `fsync` of the folder (Unix). The temp file is removed on any error, and a test
  checks no temp file is left. Done.
- **Path validation:** destinations accept only plain names; every folder on the way is
  canonicalized and re-checked; the output root is resolved before and after creation. Done.

## 3. Responsiveness

- The UI thread does no disk, decode, analysis or network work. Icons and fonts are compiled
  into the binary (`include_bytes!`/`include_str!`). The reduced-motion query (registry read or
  `gsettings`) runs in `main` before the window exists. Log lines are written by the
  non-blocking appender's thread. Done.
- Cancellation and progress: not applicable; there is no long work yet.
- Errors reach the user: not applicable yet (no failing user actions). Start-up errors go to the
  log and the process exit code.

## 4. Network and privacy

- No network calls. `egui_extras` is built without its `http` feature; eframe has no network
  features. Done.

## 5. Code

- `#![forbid(unsafe_code)]` in imai-cull, imai-vision, imai-id, imai-app (lib and bin) and
  imai-cli. imai-raw has `#![deny(unsafe_code)]`, and only `mmap.rs` allows it: one block, with a
  `SAFETY:` comment. The workspace denies `undocumented_unsafe_blocks`. Done.
- No `unwrap`/`expect`/`panic!` outside tests (workspace lints deny them; the integration-test
  file allows them in its helpers). Done.
- thiserror in libraries (`RawError`, `CullError`), anyhow in both binaries. Done.
- Dependencies: eframe/egui 0.38 (MIT/Apache), egui_extras (SVG via resvg), tracing family,
  memmap2, thiserror, anyhow, serde/serde_json (build only), winreg (Windows only),
  winresource (Windows build only); egui_kittest and image are dev-only. All are within the
  licences allowed in deny.toml. egui's default fonts were removed because Ubuntu-Light is
  under the Ubuntu Font Licence. Done.
- SPDX headers: `reuse lint` passes. Done.
- Originality: the window layout, empty state and panel are designed for Imai from the brand
  pack; no code or assets from other culling or bird-ID apps; the legacy Python was not ported.
  Done.
- No secrets. Done.

## 6. UI

- All colours come from `theme.rs`, generated from `tokens.json`, except shadow alpha and the
  hover/press mixes, which are derived in `theme.rs`. Spacing is checked on the 8-pt grid by a
  unit test. Corners are 8 px. Borders are hairlines. The shadow is on windows and popups only.
  Done.
- Dark and light follow the OS by default, with a System/Dark/Light switch in the top bar.
  Reduced motion turns animation and scroll animation off (unit-tested). Done.
- Keyboard: Ctrl+O, Ctrl+I and F1 work, and are shown in the panel and on the buttons. The tests
  reach the buttons through accessible labels, including the painted close button. Done.

## 7. Process

- Branch `rs/part-1-foundation` from `next` (created from `main`; the brand pack was committed on
  `next` first). Small commits with the repo's trailer. Done.
- PR has `Closes #4`, label `part-1`, milestone `2.0.0-alpha.1`. The Project board could not be
  created from this session (GraphQL is blocked); it is on the owner checklist in the PR. Partly
  done.
- CHANGELOG updated. Done.

## Risks

1. **mmap and changing files.** If another program truncates a RAW while Imai has it mapped,
   reading past the new end crashes Imai (SIGBUS, or an access violation on Windows). Imai
   cannot corrupt the file through the read-only map. Later parts should copy small headers out
   and consider plain reads for cards that may be pulled out mid-cull.
2. **Overwrite race.** `GuardedWriter` checks that the destination does not exist, then
   renames. Another process creating the same name in between would be overwritten (on Unix
   `rename` replaces). Imai is meant to be the only writer to its output folder. A later part
   can use a no-replace rename (`renameat2(RENAME_NOREPLACE)` / `MoveFileExW` without
   `REPLACE_EXISTING`), which needs platform code.
3. **Case-insensitive and odd file systems.** The overlap check compares canonical paths.
   Windows canonicalization returns the on-disk case, so `D:\Card` and `d:\card` compare
   equal, but exFAT/FAT cards and network shares were not tested.
4. **Windows folder fsync.** Folders cannot be fsynced on Windows; a rename may be lost on
   power failure right after the copy. The data in the temp file is flushed.
5. **Reduced motion detection is approximate.** Windows reads `MinAnimate`, which the
   "Animation effects" switch also turns off. Linux reads GNOME only (KDE and others fall back
   to animations on; `IMAI_REDUCED_MOTION=1` overrides).
6. **Unmaintained D-Bus crates.** `zvariant`, `zbus_names` and `zvariant_derive` are flagged as
   unmaintained (RUSTSEC-2026-0370/0371/0372; not vulnerabilities). They come only from
   accesskit's Linux screen-reader support. They are ignored with reasons in
   `.cargo/audit.toml` and deny.toml; re-check every part.
7. **Duplicate crate versions** (windows-sys, objc2, bitflags, thiserror 1/2, syn, …) come from
   the GUI stack and cannot be fixed from here; cargo-deny reports them as warnings.
8. **Missing glyphs.** With only Inter bundled, scripts Inter lacks (Tamil, CJK, emoji) draw as
   boxes. That matters for file and folder names later; add Noto fallbacks (OFL) when names
   are shown.
9. **release-please** needs a token that triggers CI, or its release PRs will wait on required
   checks (owner checklist).
10. **Toolchain pin** is 1.97.0, the newest this session could see; there may be a newer stable.

## Not tested

- Opening the real window on a desktop (Windows or Linux); only the headless harness and wgpu
  offscreen rendering were run here. The Windows `.exe` icon resource and the window/taskbar
  icon were not seen.
- The reduced-motion OS detection on real Windows and GNOME settings (only the env override
  and the style effect are tested).
- Symlink tests on Windows (they need privileges; the Unix tests cover the logic).
- `GuardedWriter` on exFAT/FAT cards, network shares, or under power loss.
- The weekly audit issue creation, release-please and the v2 tag release job (they only run
  on schedule, on main, or on tags).
- Ruleset, Project board and social preview (owner actions).
