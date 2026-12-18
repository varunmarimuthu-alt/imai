<!-- Imai (c) 2026 Varun Marimuthu. SPDX-License-Identifier: GPL-3.0-or-later -->
# Review checklist

Use this for every pull request. CI covers the first section automatically; the rest needs a
person (or an AI reviewer) to read the change.

## Automatic (must be green before merge)

- [ ] `ruff check .` passes.
- [ ] `mypy imai` passes (see the baseline below).
- [ ] `pytest` passes on Linux with coverage uploaded.
- [ ] The GUI smoke test passes on Windows, macOS and Linux; look at the uploaded screenshots.

## Data safety

- [ ] No new code writes to the input folder or card. Any new write goes through
      `CopyWorker` or has its own guard and a test.
- [ ] No file is moved; anything deleted is Imai's own file in Imai's own folder.
- [ ] Writes use a temporary name and `os.replace`.
- [ ] SECURITY.md is updated if a new place is written to or a network call is added.

## Behaviour

- [ ] The UI thread is never blocked by disk, decode, analysis or network work.
- [ ] Errors are shown to the user (status bar or dialog), not swallowed silently.
- [ ] New settings have safe defaults and appear in Settings.
- [ ] CHANGELOG.md describes the change in user terms.

## Code

- [ ] Each new file starts with the licence header (SPDX GPL-3.0-or-later).
- [ ] No code was copied from projects with incompatible licences, and nothing from other bird-ID
      apps. Imai's design is its own; third-party models and data are used under their licences
      and credited in NOTICE.txt.
- [ ] No secrets (API keys, tokens) in code, tests or history.

## Known baseline (1.4.0)

- The main-window mixins (`mainwindow.py`, `mw_*.py`) are excluded from mypy, because they share
  state through `MainWindow` in a way mypy cannot follow. All other modules are checked, and new
  bird-ID code (`imai/birdid`) will be checked in strict mode.
- Some long user-facing strings run past 120 characters; the hard limit is 160.
