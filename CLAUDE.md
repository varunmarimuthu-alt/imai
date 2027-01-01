<!-- SPDX-FileCopyrightText: 2026 Varun Marimuthu -->
<!-- SPDX-License-Identifier: GPL-3.0-or-later -->
# CLAUDE.md: standing rules for every session

Imai 2 is a Rust rewrite of Imai, a GPL-3.0-or-later RAW culling app for wildlife photographers,
for Windows only for now (the owner, 2026-12-28): only Windows is built and released. The code is
still tested on Linux, and macOS is set aside, but nothing may depend on one operating system except behind a `cfg` with an
equivalent for the others, so they can return. These rules hold for every session and every
part. If a task seems to need breaking one, stop and ask the owner.

## Data safety (never negotiable)

1. **Never write to, rename, move or delete anything in the input folder or card.** The input
   is opened read-only, always.
2. **All writes go through one guarded writer:** `imai_cull::GuardedWriter`
   (`crates/imai-cull/src/writer.rs`). No other code calls `std::fs::write`, `File::create`,
   `OpenOptions::write`, `rename`, `remove_*` or `create_dir*`, except Imai's own settings,
   log and cache folders through a helper that is reviewed and listed in SECURITY.md.
3. **Tests prove the input is byte-identical after every operation**, successful or refused
   (`crates/imai-cull/tests/input_untouched.rs`: same files, bytes, sizes and modification
   times). Every new write path adds a case there.
4. **Copy, never move.** Write to a temporary name in the destination folder, `fsync`, then
   rename. Never overwrite an existing file. The one exception (approved by the owner in Part
   4): a file Imai created and recorded with its hash may be replaced or removed through
   `GuardedWriter::replace_own` / `remove_own`, and only while it still has that hash. Photos
   copied from the card, and any file Imai did not create, are never overwritten or removed.
   Sorting into species folders may also move Imai's own copy inside the output folder
   (approved by the owner on 2026-12-25), only through `GuardedWriter::move_own`: never over an
   existing file, never anything in the input, and not when the user has worked on the photo.

## Responsiveness and privacy

5. **Never block the UI thread** with disk, decode, analysis or network work. Do it on a worker
   and send results back; the UI only reads state and paints. Small OS queries happen before
   the window opens (see `motion.rs`).
6. **No network unless a feature says so.** Every network call is opt-in, listed in
   SECURITY.md (what, where, what is sent, how it is checked) before it ships.

## Every pull request

7. Green: `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`
   (pedantic is on as warnings; allow a pedantic lint only with a comment saying why), tests on
   Windows and Linux, `cargo deny check`, `cargo audit`, `reuse lint`.
8. CHANGELOG.md updated under *Unreleased*, in user terms.
9. SPDX header on every file that can hold a comment, as its first two lines (copy them from
   any existing file, e.g. Cargo.toml). Files that cannot hold one (JSON, images, fonts) are
   covered in REUSE.toml. `reuse lint` checks this in CI.
10. Branch `rs/part-N-topic`, PR into `next`. Never push to `main`. Small, reviewable commits.
    Commit messages: a short subject, a body that says why, and the trailer lines the repo
    already uses:
    ```
    Co-Authored-By: Claude <model> <noreply@anthropic.com>
    Claude-Session: <session link, when there is one>
    ```
11. The PR body says `Closes #<part issue>`, carries the `part-N` label and the part's
    milestone, and the issue moves on the Project board (In progress, then In review).
12. **Never merge your own PR.** The owner merges.

## Audit every step

13. Each part ends with a self-audit in `docs/audits/part-N.md`: the checklist in
    docs/AUDIT-CHECKLIST.md walked item by item, the risks, and what was not tested. CI fails a
    `part-N` PR without it.
14. The owner then runs an independent audit in a fresh session. Its findings are fixed in
    follow-up commits on the same PR before merge.

## Style

15. Errors: `thiserror` in library crates, `anyhow` in binaries.
16. Logging: `tracing`, to the app log folder (`imai_app::logging`), never `println!` in the app.
17. No `unwrap`, `expect`, `panic!`, `todo!` or `dbg!` outside tests (enforced by workspace
    lints). Library crates `#![forbid(unsafe_code)]`; the one exception is `imai-raw`'s `mmap`
    module, where every `unsafe` block has a `SAFETY:` comment.
18. Imai is an original design. Never copy code, assets or screen layouts from other culling
    or bird-ID apps. The Python app in `legacy/` is reference for behaviour only; do not port it
    line by line.

## Where things are

| Path | What |
| --- | --- |
| `crates/imai-raw` | Read-only RAW access (mmap; later embedded JPEG, EXIF, maker notes) |
| `crates/imai-cull` | Decisions and the guarded writer |
| `crates/imai-vision` | Sharpness, focus peaking, histograms, bursts |
| `crates/imai-id` | Offline species identification (suggestions only) |
| `crates/imai-app` | The `imai` window (eframe/egui); design system in `src/theme.rs` |
| `crates/imai-cli` | `imai-cli` for scripting and diagnostics |
| `assets/brand` | Brand pack: logo, icons, installer art, `tokens.json` (the colours) |
| `assets/fonts/inter` | Inter (OFL) |
| `legacy/` | Imai 1.x (Python), kept building until 2.0 ships |
| `docs/ARCHITECTURE.md` | Crate map and threading model |
| `docs/AUDIT-CHECKLIST.md` | The checklist every part walks |

## Commands

```
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo test -p imai-app --test screenshots -- --ignored   # needs a GPU or Mesa lavapipe
cargo deny check && cargo audit
cargo run -p imai-app --bin imai
```

The toolchain is pinned in `rust-toolchain.toml`; the MSRV is `rust-version` in Cargo.toml.
