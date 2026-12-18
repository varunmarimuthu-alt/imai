<!-- SPDX-FileCopyrightText: 2026 Varun Marimuthu -->
<!-- SPDX-License-Identifier: GPL-3.0-or-later -->
# Part 1 independent audit

PR #12 (`rs/part-1-foundation` into `next`), reviewed cold at 9b78388 in a fresh session against
the Part 1 prompt and docs/AUDIT-CHECKLIST.md. The self-audit (docs/audits/part-1.md) was not
taken on trust: each claim was checked in the code, by running the gates locally (Linux,
Rust 1.97.0), by reading the CI job logs, and with new adversarial tests. File and line
references are to 9b78388 unless they say otherwise.

Findings are ranked by severity. **Fixed** means fixed in a follow-up commit on this branch.

## High

### H1. The input/output overlap check compares paths only, so a FAT/exFAT card on Linux or a bind mount gets written to (fixed)

`crates/imai-cull/src/writer.rs:80-90` (`GuardedWriter::new`), `:191-197` (`check_inside`),
`:250-259` (`check_no_overlap`).

Overlap was decided by `Path::starts_with` on canonical paths. On Linux, `canonicalize`
(`realpath`) resolves symlinks but keeps the case it was given. Memory cards are FAT32 or exFAT,
which ignore case.

Failure: input `/media/card/DCIM`, and the user picks (or types) `/media/card/dcim/Picks` as the
output. `starts_with` says the two do not overlap, `create_dir_all` creates `Picks` on the card,
and every copy lands in the input folder. A bind mount of the input (`/mnt/view` → the card) has
the same hole. I reproduced the bind-mount case: the new test
`refuses_output_through_a_bind_mount_of_the_input` failed on the old code (the writer was
created with the input as its output) and passes now. This Linux kernel has no case-folding file
system, so the case variant was not reproduced on Linux; it is the same class of bug, and
Windows CI runs the case-variant test on NTFS.

Fix (8938753): folders are also compared by identity (device and inode on Unix; on Windows the
canonical path, which already has the on-disk case and resolves junctions). This runs before
anything is created (on the nearest existing ancestor of the planned output), after creation,
and at every folder on the way to a write, so a bind mount of the input inside the output is
refused too. New tests: `refuses_a_case_variant_of_the_input_where_names_ignore_case` (all
systems; it asserts refusal wherever `CARD` and `card` are the same folder) and the bind-mount
test (needs root; CI now runs it with `sudo` on Linux).

### H2. On Windows a destination component like `C:evil.nef` escapes the output folder (fixed)

`crates/imai-cull/src/writer.rs:201-214` (`split_destination`), used at `:126-127` and `:173`.

`split_destination` accepted every `Component::Normal`. On Windows, only the first component
of a path is parsed for a prefix, so in `Picks/C:evil.nef` the part `C:evil.nef` is `Normal`.
But `PathBuf::join` re-parses its argument, sees the drive prefix, and replaces the whole path:
`out\Picks`.join(`C:evil.nef`) is the drive-relative `C:evil.nef`.

Failure: `imai-cli` started from `E:\DCIM` (the card), with a later feature that builds
destination names from metadata or user text (an album or species name containing `:`).
`target` becomes `E:evil.nef`, the temporary file is created inside the output, and the rename
moves it to the current folder of drive E, which is the card. As a folder part, `create_dir`
makes the folder before `check_inside` refuses it. `name:stream` writes an NTFS alternate data
stream, and `NUL`, `COM1.txt` or a trailing dot or space are not what they look like either.
`resolve_planned` was already safe because it re-parses each tail name.

Fix (cd8427f): every component must re-parse as exactly one plain name and avoid `< > : " / \ | ? *`,
control characters, trailing dots and spaces, and Windows device names, on every system (so Linux
and Windows behave and test the same, and output folders stay copyable to cards). Tests are in
`writer.rs` and `input_untouched.rs` (`refuses_escaping_destinations`).

## Medium

### M1. "Never overwrite" had a check-then-rename race (fixed, except on FAT/exFAT)

`crates/imai-cull/src/writer.rs:128-155`.

The writer checked that the target did not exist, then `rename`d over it. `rename` replaces on
Unix, and std's `rename` replaces on Windows too. The self-audit listed this as a risk.

Failure: a sync client (OneDrive, Syncthing) or a second Imai window writes `Picks/DSC_0001.NEF`
between the check and the rename, and its file is silently replaced.

Fix (b2bcf63): the final name is taken with `hard_link`, which fails with `AlreadyExists` if the
name exists, atomically, on NTFS, ext4, btrfs and others. Then the temporary name is removed.
File systems without hard links (FAT and exFAT drives, some shares) fall back to the old
check-then-rename, which still has the race there. New unit test:
`publishing_never_replaces_a_file_that_appeared_meanwhile`.

### M2. The error path deleted a temporary-named file the writer had not created (fixed)

`crates/imai-cull/src/writer.rs:141-163`.

The cleanup ran `remove_file(&tmp)` on any error, including when `create_new` failed because
the name already existed. The temporary name was `.{name}.imai-tmp-{pid}-{counter}`.

Failure: two sandboxed Imai copies (Flatpak: each sees itself as a low pid such as 2) write
`a.NEF` into one output. The second copy's `create_new` fails, and it deletes the first copy's
in-progress temporary file, so the first copy fails. A leftover temporary file from a crash,
with a reused pid, is deleted silently. Separately, a 250-byte file name pushed the temporary
name past the 255-byte limit.

Fix (b2bcf63): cleanup only runs once the file is ours. The temporary name adds the time, and no
longer repeats the file name.

### M3. The mmap `SAFETY:` comment was incomplete (fixed)

`crates/imai-raw/src/mmap.rs:48-56`.

The block is as sound as any read-only `memmap2` use, and it really is the only `unsafe` block.
But the comment was not fully honest:

- It treated a file changed under the map as "the accepted residual risk". In fact an in-place
  write by another program while a `&[u8]` is live is undefined behaviour in Rust's model, not
  only "different bytes". A parser that checks an offset and then reads it again can see two
  values.
- It named truncation as the cause of an access violation on Windows. Windows refuses to
  truncate a file that has a mapped view. The realistic crash on both systems is a card pulled
  out mid-cull (SIGBUS, or `EXCEPTION_IN_PAGE_ERROR`). For a culling app that is the likeliest
  case.
- `bytes()` is a safe public function with that caveat, and it was not documented.

The crate-level `#![deny(unsafe_code)]` can be lifted by any module, so "unsafe only in mmap" was
a convention with nothing enforcing it.

Fix (777d98e, 9db037c): the comment states what holds and what does not, plus the rules callers
must follow (copy out once, bounds-check, prefer plain reads on removable media). `bytes()` and
SECURITY.md say the same. A new test, `crates/imai-raw/tests/unsafe_only_in_mmap.rs`, fails if
`unsafe` or `allow(unsafe_code)` appears in imai-raw outside `mmap.rs`.

### M4. Dependabot, the weekly audit and the issue forms do nothing until they are on `main` (not fixed: owner)

`.github/dependabot.yml`, `.github/workflows/audit-weekly.yml:6-8`, `.github/ISSUE_TEMPLATE/`.

GitHub reads `dependabot.yml`, scheduled workflows and issue forms from the **default branch**
only. `origin/main` has none of them (checked with `git ls-tree origin/main .github`). With this
PR merged into `next` only, there are no Dependabot PRs, no weekly `cargo audit` issue and no
issue forms until 2.0 reaches `main`, possibly months away. The prompt asks for all three now.

Owner action: put `dependabot.yml` (it already targets `next`), `audit-weekly.yml` (it already
checks out `next`) and `ISSUE_TEMPLATE/` on `main` in a small PR.

### M5. Branch protection is not in force (not fixed: owner)

`gh api repos/varunmarimuthu-alt/imai/rulesets` returns `[]`. Until the owner imports
`.github/rulesets/main-and-next.json`, nothing requires CI or the audit-file check, and `next`
and `main` accept direct and force pushes. The Project board does not exist either. Both are
already on the PR's owner checklist; this is a reminder that "CI required" is not true yet.

## Low

### L1. Only the input *folder* is protected, not the card (not fixed: needs card detection)

`crates/imai-cull/src/writer.rs:250-259`. With input `/media/card/DCIM/100NZ8__` and output
`/media/card/Culled`, the writer allows it: they do not overlap, but the output is on the card,
which CLAUDE.md rule 1 says is never written to. Telling a card from a folder on a fixed disk
needs removable-media detection. That belongs in Part 2, which opens folders and cards: refuse
an output on the same volume as an input that is on removable media.

### L2. Folder checks and writes are separate steps (not fixed)

`crates/imai-cull/src/writer.rs:170-189`. Each folder is canonicalized and checked, then used
later by path. Another local process that swaps a checked folder for a symlink in between can
redirect a write. Closing this needs directory-handle based walking (`openat` with
`O_NOFOLLOW`, e.g. via `cap-std`). Imai is the only writer to its output folder, so this is
recorded rather than fixed.

### L3. Reading the card updates access times (not fixed)

`copy_file` and `MappedFile::open` use `File::open`. On Linux with `relatime`, the first read
after a change writes a new atime to the card. That is a metadata write by the kernel, not by
Imai, and the tests check mtime, not atime. `O_NOATIME` (only allowed for the file's owner)
or mounting cards `noatime` would avoid it. Worth a decision when card import arrives.

### L4. SVG icons are rasterized on the UI thread (not fixed)

`crates/imai-app/src/app.rs:36-42, 89`. egui_extras' `SvgLoader` (0.38.1,
`loaders/svg_loader.rs:58-100`) parses and rasterizes synchronously inside `load`, on the UI
thread, on the first paint and again for every new size (a DPI change). The self-audit says no
decode work happens on the UI thread. For nine 24-px icons this costs well under a frame, so it
was left alone. Photos and thumbnails must not use this path. Pre-rasterize on a worker if more
SVG art is added.

### L5. The log folder could be relative to the current folder (fixed)

`crates/imai-app/src/logging.rs:24, 31`. `XDG_STATE_HOME` was checked for an absolute path, but
`HOME` and `LOCALAPPDATA` were not. With `HOME=""` or a relative value, starting Imai from a
card created `.local/state/imai/logs` on the card, outside the guarded writer. Fixed in e1d3b98,
with unit tests.

### L6. The audit-file check can be sidestepped by naming (not fixed)

`.github/workflows/audit-file.yml:24-35`. Its logic is right (I ran it locally against five
branch/label combinations). But a part PR from a branch that does not match `rs/part-N-…` (e.g.
`rs/part3-x`) and has no `part-N` label passes without its file. The label rule in CLAUDE.md
covers this, so I did not change the check.

### L7. The weekly audit job reported a check named `audit` (fixed)

`.github/workflows/audit-weekly.yml:16`. That is the same name as the required audit-file check.
A manually dispatched run on a PR's commit would report a second `audit` check. The job is now
named "Weekly cargo-audit" (62a7892).

### L8. A hard-coded colour in theme.rs (fixed)

`crates/imai-app/src/theme.rs:133`. `on_accent` returned `Color32::WHITE`. It now uses the light
surface token (`#FFFFFF`), so the pixels are unchanged (54344f4). The other values in theme.rs
not taken from tokens (shadow alpha, hover/press mixes) are documented in the self-audit.

### L9. Small departures from the design spec (not fixed: owner's call)

`crates/imai-app/src/app.rs:252, 374, 390-391`. The spec says 8-px corners and an 8-pt grid.
The empty-state tile uses 16 px, the keycaps and close-button hover use 4 px, and the keycap has
2-px vertical padding. The tokens' `easing: ease-out` and `stateOpacity` are unused (egui has
its own easing). These read as deliberate nesting choices, but they are not in the self-audit.

### L10. Reduced-motion detection (not fixed; disclosed in the self-audit)

`crates/imai-app/src/motion.rs:24-41`. On Windows this reads `MinAnimate`, the "animate windows
when minimizing" value, not the client-area animation setting (`SPI_GETCLIENTAREAANIMATION`).
On Linux, `gsettings` runs before the window opens, so a hung D-Bus session delays start-up.

## Informational

- **Licences: no problems.** `cargo deny check` passes. Dual-licensed crates are taken under a
  compatible option (`self_cell`: Apache-2.0 OR GPL-2.0-only; `r-efi`: MIT/Apache/LGPL). Inter
  is OFL-1.1 with its licence file in `assets/fonts/inter/OFL.txt`, `LICENSES/OFL-1.1.txt` and
  REUSE.toml. Bundling an OFL font with GPL software is fine. The brand pack is GPL-3.0-or-later
  and drawn for Imai. egui's Ubuntu-Light really is excluded (`default_fonts` off). deny.toml
  allows `OFL-1.1` although no crate uses it. That is acceptable for font crates, but it could
  be dropped until one is needed.
- **Advisory exceptions: justified.** RUSTSEC-2026-0370/0371/0372 are `informational =
  "unmaintained"` notices for zvariant, zbus_names and zvariant_derive, with no vulnerability.
  `cargo tree -i` shows they come only through accesskit_unix, from eframe. Re-check each part.
- **CI does run on both systems.** The Windows job log shows the 1.97.0 toolchain installed from
  rust-toolchain.toml and every test binary run (the Unix-only symlink tests are skipped there).
  Release builds and screenshots are uploaded. Actions are pinned by tag, not by commit SHA.
- **Accessible names: the claim holds.** Image-only toolbar buttons have no text, but egui 0.38
  names them from their tooltip. A new test pins this (f1daa8c).
- **CLAUDE.md rule 4** still says "fsync, then rename". The writer now takes the final name with
  a hard link (falling back to rename), which keeps the rule's intent. I left CLAUDE.md alone,
  because the standing rules are the owner's; suggested wording: "fsync, then give it its final
  name without ever replacing a file".
- **Not reproduced here:** a real FAT/exFAT or case-folding mount (this kernel has neither), and
  Windows (covered only by CI). The bind-mount test stands in for the Linux case.

## Checklist walk (differences from the self-audit only)

| Item | Self-audit | Independent |
| --- | --- | --- |
| 2. Nothing writes into the input | Done | Failed at 9b78388 (H1, H2, L5); done after fixes, except L1 (card vs folder) |
| 2. Copies never overwrite | Done | Race at 9b78388 (M1); fixed, except FAT/exFAT |
| 2. Paths validated, symlinks resolved | Done | Windows prefix components missed (H2); fixed |
| 3. No decode on the UI thread | Done | SVG rasterization is synchronous (L4); accepted for icons |
| 5. `SAFETY:` comment holds up | Done | Incomplete (M3); rewritten |
| 6. No hard-coded colours | Done | One (L8); fixed |
| 7. Process | Partly | Ruleset and board not in place (M5); Dependabot, weekly audit and issue forms inert until on `main` (M4) |
