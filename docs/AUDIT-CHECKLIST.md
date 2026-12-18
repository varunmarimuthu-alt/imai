<!-- SPDX-FileCopyrightText: 2026 Varun Marimuthu -->
<!-- SPDX-License-Identifier: GPL-3.0-or-later -->
# Audit checklist

Every part walks this list in `docs/audits/part-N.md` (self-audit), and the owner's independent
audit walks it again in a fresh session. Mark each item done, not applicable (say why), or
failed (say what follows). Adapted from the 1.x checklist (legacy/docs/AUDIT-CHECKLIST.md).

## 1. Automatic (CI must be green)

- [ ] `cargo fmt --all --check`
- [ ] `cargo clippy --workspace --all-targets -- -D warnings` (pedantic allows have a reason)
- [ ] Tests pass on windows-latest and ubuntu-22.04 (all features; macOS set aside for now)
- [ ] Fuzz smoke (60 s per target) and benchmarks pass
- [ ] `cargo deny check` (licences GPL-3-compatible, advisories, sources, duplicates reviewed)
- [ ] `cargo audit`
- [ ] `reuse lint` (SPDX on every file)
- [ ] Screenshots uploaded for both themes; looked at
- [ ] Release builds of `imai` uploaded for both systems
- [ ] `docs/audits/part-N.md` exists (the audit-file check)

## 2. Data safety

- [ ] Nothing writes to, renames, moves or deletes anything in the input folder or card.
- [ ] Every new write goes through `GuardedWriter`, or through a reviewed helper for Imai's own
      settings/log/cache folders that is listed in SECURITY.md.
- [ ] `input_untouched.rs` covers every new write path, including refused ones.
- [ ] Copies use temp name → `fsync` → rename; nothing is overwritten.
- [ ] Paths from files, settings or the user are validated (no `..`, no absolute paths into the
      output, symlinks resolved).

## 3. Responsiveness

- [ ] No disk, decode, analysis or network work on the UI thread (look at every new call in
      `imai-app`).
- [ ] Long work can be cancelled and reports progress.
- [ ] Errors reach the user (status bar or dialog) and the log; nothing is swallowed.

## 4. Network and privacy

- [ ] No new network calls, or each one is opt-in and listed in SECURITY.md (what, where, what is
      sent, how the reply is checked).
- [ ] No photo, file name or location leaves the computer without an explicit opt-in.

## 5. Code

- [ ] Library crates `#![forbid(unsafe_code)]`; any `unsafe` in `imai-raw::mmap` has a
      `SAFETY:` comment that holds up.
- [ ] No `unwrap`/`expect`/`panic!` outside tests; errors use `thiserror` (libs) / `anyhow` (bins).
- [ ] Logs use `tracing`; nothing sensitive is logged.
- [ ] New dependencies are justified, maintained, and licence-compatible.
- [ ] Each new file has the SPDX header.
- [ ] Nothing copied from other culling or bird-ID apps (code, assets or layouts); legacy Python
      used for behaviour only.
- [ ] No secrets in code, tests or history.

## 6. UI (when the part touches it)

- [ ] Uses `theme.rs` (tokens, 8-pt grid, 8-px radius, hairlines); no hard-coded colours.
- [ ] Works in dark and light, follows the OS, and respects reduced motion.
- [ ] Keyboard reachable; shortcuts shown; accessible labels present.

## 7. Process

- [ ] Branch `rs/part-N-topic`, PR into `next`, small commits with the repo's trailer lines.
- [ ] PR says `Closes #<issue>`, has the `part-N` label and milestone; the issue is on the board.
- [ ] CHANGELOG.md updated under *Unreleased*.
- [ ] The self-audit lists risks and what was not tested.
