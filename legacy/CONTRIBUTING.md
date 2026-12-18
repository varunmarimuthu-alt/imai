<!-- Imai (c) 2026 Varun Marimuthu. SPDX-License-Identifier: GPL-3.0-or-later -->
# Contributing

Thank you for helping. Imai is GPL v3 or later; by contributing you agree your work is
released under the same licence.

## Set up

```
python -m pip install -r requirements-dev.txt
python run_imai.py
```

## Before you open a pull request

```
ruff check .
mypy imai
python -m pytest
QT_QPA_PLATFORM=offscreen python tests/smoke_gui.py
```

## How changes land

- Work on a branch and open a pull request into `main`; nothing is pushed to `main` directly.
- Fill in the pull request template and go through docs/AUDIT-CHECKLIST.md.
- Keep a change to one purpose. A refactor that moves code should not also change behaviour.
- Add a line to CHANGELOG.md under *Unreleased*.
- Releases are made by tagging `v<version>` on `main`; the Build workflow makes the installers.

## Style

- Line length 120 (160 hard limit for long strings).
- Every new file starts with the two-line licence header.
- Keep the UI responsive: slow work goes on a worker thread.
