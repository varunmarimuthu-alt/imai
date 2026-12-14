<!-- Imai (c) 2026 Varun Marimuthu. SPDX-License-Identifier: GPL-3.0-or-later -->
# Changelog

All notable changes. Versions follow `major.minor.patch`.

## 1.4.0 — Groundwork (2026-12-14)

No change to how Imai looks or works. This release prepares the code for bird identification
and for outside review.

- The main window code is split into seven files by concern; every function moved unchanged.
- Lint (ruff) and type checks (mypy) set up in `pyproject.toml`, and the code now passes both.
- New automated tests for sessions, copies, undo, ratings, the write guard, card import and bursts.
- Every pull request now runs lint, type checks, tests with coverage and the GUI test on
  Windows, macOS and Linux, with screenshots.
- New documents: ARCHITECTURE.md, SECURITY.md (every place Imai writes), docs/AUDIT-CHECKLIST.md,
  CONTRIBUTING.md and this changelog. Licence header on every source file.

## 1.3.0

- Licensed under GPL v3 or later; repository made public; README rewritten.
- macOS build (.dmg) added alongside Windows and Linux.

## 1.2.x

- Close-up panel, hold-Space peek, focus peaking, RAW histogram (LibRaw), survey view.
- Card import with backup, date folders, renaming and optional checksum check.
- Automatic first pass and last pass, with options in Settings; auto-culled frames move to the
  end of the filmstrip; green / red / amber borders.
- Slimmer toolbar and compact side panel.

## 1.1.x

- Burst grouping, sharpness score, Nikon focus point, clipping overlay.
- Compare view with the sharpest frame pinned; star ratings and colour labels as XMP; filters;
  card cache.

## 1.0.x

- First release: embedded-preview viewer, P / X to copy into Picks / Rejects with auto-advance,
  zoom, metadata panel, filmstrip, Windows installer.
