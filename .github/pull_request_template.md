<!-- SPDX-FileCopyrightText: 2026 Varun Marimuthu -->
<!-- SPDX-License-Identifier: GPL-3.0-or-later -->
Closes #<!-- part issue -->

## What this changes

<!-- One or two sentences, in user terms. -->

## Why

## How it was tested

- [ ] `cargo fmt`, `cargo clippy -D warnings`, `cargo test` pass locally
- [ ] CI green on Windows and Linux (tests, deny, audit, reuse, builds, screenshots)
- [ ] Screenshots looked at (both themes), if the UI changed
- [ ] Tried by hand (describe):

## Audit (docs/AUDIT-CHECKLIST.md)

- [ ] `docs/audits/part-N.md` written: checklist walked, risks, what was not tested
- [ ] Nothing writes to, renames, moves or deletes anything in the input folder or card
- [ ] Every new write goes through `GuardedWriter`; `input_untouched.rs` covers it
- [ ] Nothing new blocks the UI thread
- [ ] No new network use, or it is opt-in and listed in SECURITY.md
- [ ] No `unwrap`/`expect` outside tests; `unsafe` only in `imai-raw::mmap`, documented
- [ ] SPDX header on every new file; CHANGELOG.md updated
- [ ] Label `part-N` and milestone set; issue moved on the board
- [ ] Independent audit run by the owner; findings fixed in this PR
