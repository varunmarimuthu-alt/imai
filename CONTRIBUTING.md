<!-- SPDX-FileCopyrightText: 2026 Varun Marimuthu -->
<!-- SPDX-License-Identifier: GPL-3.0-or-later -->
# Contributing

Thank you for helping. Imai is GPL v3 or later; by contributing you agree your work is
released under the same licence. Imai 1.x (Python) has its own guide in
[legacy/CONTRIBUTING.md](legacy/CONTRIBUTING.md).

The standing rules for every change, by a person or an AI assistant, are in
[CLAUDE.md](CLAUDE.md). The short version: never touch the input folder, copy never move,
never block the UI thread, no network without opt-in.

## Set up

Install Rust with [rustup](https://rustup.rs); the pinned toolchain installs itself. Then:

```
cargo run -p imai-app --bin imai
```

## Before you open a pull request

```
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo deny check
cargo audit
```

## How changes land

- Branch from `next` (`rs/part-N-topic` for planned parts) and open a pull request into `next`.
  Nothing is pushed to `main` or `next` directly; `next` is merged into `main` at releases.
- Fill in the pull request template and walk [docs/AUDIT-CHECKLIST.md](docs/AUDIT-CHECKLIST.md).
  Part PRs add `docs/audits/part-N.md`; CI fails without it.
- Keep a change to one purpose, in small commits.
- Add a line to CHANGELOG.md under *Unreleased*, in user terms.
- Only the owner merges.

## Releases

release-please watches `main` and opens a release pull request that bumps the version in
Cargo.toml. When the owner merges it, release-please tags `v<version>` and creates the GitHub
release, and the Rust workflow attaches the builds. CHANGELOG.md stays hand-written: the release
PR renames *Unreleased* to the version.

Imai's commit subjects are plain sentences, not Conventional Commits, so release-please does not
guess versions. To cut a release, the merge commit into `main` carries a footer line such as
`Release-As: 2.0.0-alpha.1`.

## Style

- `rustfmt.toml` sets the format; clippy pedantic is on.
- Errors with `thiserror` in libraries and `anyhow` in binaries; logs with `tracing`.
- No `unwrap`/`expect` outside tests.
- Every file starts with the SPDX licence header.
