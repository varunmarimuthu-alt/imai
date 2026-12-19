<!-- SPDX-FileCopyrightText: 2026 Varun Marimuthu -->
<!-- SPDX-License-Identifier: GPL-3.0-or-later -->
# Independent audit: menu bar (PR #14, `rs/part-1-menus`)

Reviewed in a fresh session, starting from commit `c6ae881`, against CLAUDE.md, the owner's
request ("options should be neatly laid out in menus file, options, preferences, about on the
top") and the UI, code, responsiveness and process sections of docs/AUDIT-CHECKLIST.md.
Line numbers are for `crates/imai-app/src/app.rs` after the fixes below unless stated.

**Verdict.** The request is met: a menu bar along the top with File, Options, Preferences and
About, each with a clear job; no disk, decode or network work on the UI thread; no new
dependencies; no `unwrap`/`expect` outside tests. Four real defects and two weak tests were
found and fixed. Remaining items are low severity or need an owner decision.

## Findings, by severity

### Medium

1. **Full screen fell out of step with the window** (`toggle_fullscreen`, ~line 189; fix at
   `sync_fullscreen`, line 141). Imai kept full screen only in its own flag. Scenario: press F11,
   then leave full screen through the window manager (GNOME/KDE key, double-click restore,
   Windows snap). The Options tick stays on, and the next F11 sends `Fullscreen(false)`, which
   does nothing, so the user must press F11 twice. **Fixed** (`5c472b9`): the flag is read from
   the window each frame. Test `f11_follows_the_window_when_it_leaves_full_screen_by_itself`
   fails on the old code and passes now.

2. **About made a false claim** (About window, old line 575). It said "Every library and its
   licence is listed in NOTICE.txt". NOTICE.txt is Imai 1.x's file (Qt, LibRaw, NumPy, ONNX
   Runtime…) and names none of the Rust crates Imai 2 ships (eframe, egui_extras, wgpu, winit,
   resvg, …). **Fixed** (`58eee35`): the line now says other GPL-compatible Rust libraries
   (MIT, Apache-2.0) are used, without pointing at a list that does not exist; the About test
   checks the licence sentence and that NOTICE.txt is not cited.

3. **Third-party notices are not shipped** (repository-wide, not this PR's code). MIT and
   Apache-2.0 require their copyright and licence text to travel with binaries; CI's release
   builds of `imai` carry none for the Rust crates. **Not fixed**: it needs a generated notice
   file (for example from `cargo about` or `cargo deny list`) and an About entry that shows it,
   which is a tooling choice for the owner. The About text no longer claims otherwise.

4. **Toolbar names said "Ctrl" on macOS** (`toolbar`, ~line 334). Import and Preferences
   tooltips and screen-reader names were hard-coded "Ctrl+I" / "Ctrl+,", contradicting the PR's
   claim that shortcuts read "Cmd" on macOS. **Fixed** (`997bcd9`): built from `shortcut_text`.
   Test `shortcuts_read_cmd_on_macos_everywhere` sets the OS to macOS and asserts no "Ctrl"
   text is left; it fails on the old code.

### Low

5. **Preferences and About could not be closed from the keyboard except by tabbing to a 24-pt
   close button** (`floating`, ~line 665), and being anchored they cannot be moved off the empty
   state. **Fixed** (`960cd37`): Escape closes the front one (About, then Preferences); an open
   menu still takes Escape first. Test
   `escape_closes_the_front_window_but_only_the_menu_when_one_is_open`. CHANGELOG updated.

6. **The File-menu test could pass without the menu entry working** (`tests/ui.rs`
   `menu_bar_has_file_options_preferences_about`). It clicked whichever "Open folder" button
   came last and checked a status line the empty-state button also sets. **Fixed** (`da31ecc`):
   it picks the entry by position under the menu bar and checks the menu closes afterwards.

7. **Motion preference was untested.** **Fixed** (`da31ecc`):
   `motion_preference_turns_animation_on_and_off` checks Full and Reduce reach both themes'
   styles through `theme::install`, and that changing motion keeps the chosen theme.

8. **About screenshots were missing** (`tests/screenshots.rs`): the comment said "Preferences
   and About" but only Preferences was saved, so the licence and credits text had never been
   looked at. **Fixed** (`9e7ff96`): `imai-{dark,light}-about.png` added; looked at in both
   themes.

9. **Menu titles sat high in the 32-pt bar** (`menu_bar`, ~line 215): egui's one-row menu bar
   was top-aligned, about 4 px above the logo's centre. **Fixed** (`b70afd0`); screenshots in
   docs/screenshots/part-1/ regenerated.

10. **About → "Licences and credits" duplicates "About Imai"** (line 308): both open the same
    window, which is not quite "neat". **Not fixed**: removing it changes the menu the PR
    describes; the owner can drop it, or point it at the notice file from finding 3 once that
    exists.

11. **Shortcuts still fire with a menu open** (`handle_shortcuts`, line 147). Ctrl+O with File
    open sets the status but leaves the menu open; Ctrl+Q quits at once. Harmless today (nothing
    to lose); **not fixed**. When culling decisions exist, Quit should confirm or flush first.

12. **Preferences and About share one centred anchor** (lines 524, 568), so with both open About
    covers Preferences and neither can be moved. Escape (finding 5) makes this workable;
    **not fixed**.

13. **Options checkbox labels embed the key in the text** ("Shortcuts panel  (F1)", line 256)
    with a double space, while the other menus show shortcuts in a right-hand column. Cosmetic;
    egui checkboxes have no shortcut column. **Not fixed**.

### Information (not defects in this PR)

- "Opening folders arrives in Part 2." (status line, line 315) predates this PR. Part 2 (#13)
  is the RAW engine library; check that folder opening really lands there, or say "a later
  part".
- The menu bar has no hairline under it; it and the toolbar read as one band. That matches
  "panels sit flat"; left as a design choice.
- The bundled SVG logo and icons are rasterised by egui's loader on the UI thread at first use.
  They are small compiled-in assets, not photos; acceptable under rule 5.

## Checklist walk

**3. Responsiveness.** Every new call in `app.rs` checked: menus, windows and shortcuts only
change fields and send viewport commands (`Close`, `Fullscreen`); `set_motion` re-installs
fonts and styles from memory (no disk). Pass. Long work / cancellation: not applicable (none).
Errors: not applicable (no fallible work added).

**5. Code.** No `unsafe`, `unwrap`, `expect` or `panic!` outside tests; logs via `tracing`
(quit, open, import requests; nothing sensitive). No new dependencies (Cargo.toml and
Cargo.lock untouched). SPDX headers present; `reuse lint` compliant. Original design; nothing
copied. No secrets. Pass. The one pedantic allow (`struct_excessive_bools` on `ImaiApp`) has a
reason.

**6. UI.** Colours from `theme::current` / tokens only (no new hard-coded colour); spacing in
`UNIT` multiples; windows use the theme's 8-px radius, hairline stroke and soft shadow; panels
flat. Both themes looked at (main, File menu, Preferences, About). Reduced motion: OS default
honoured, and the Motion preference overrides it (now tested). Keyboard: every menu reachable
by mouse and Tab; Ctrl+O, Ctrl+I, Ctrl+Q, Ctrl+, , F1, F11 and now Escape; accessible names on
icon buttons and the close button (tested). Shortcut labels spelled out; every glyph shown
renders in Inter (checked in screenshots: "…", ",", "+"). Pass after fixes.

**7. Process.** Branch and base correct; label `part-1` and milestone `2.0.0-alpha.1` set.
Gaps, **not fixed** (owner's call): the PR body has no `Closes #<issue>` (it is a follow-up to
closed #4; rule 11 wants an issue or an explicit note), there is no self-audit for this PR (the
CI audit check passes only because `docs/audits/part-1.md` already exists from #12), and the PR
body still lists "Licences and credits" and says nothing about Escape. CHANGELOG updated
under *Unreleased*.

## Not tested

- On a real desktop: real full-screen round trips on Windows, X11 and Wayland (the viewport
  state is simulated in the test), Ctrl+Q closing the window, and window-manager interception of
  F11 or Ctrl+Q.
- A screen reader (accesskit names are checked through the tree only).
- macOS (set aside); the "Cmd" text is checked with egui's OS override only.

## Owner decisions

- **Finding 3 (notices not shipped):** fixed. `cargo about` generates THIRD-PARTY-NOTICES.txt
  (`about.toml`, `about.hbs`) offline from the locked dependencies of the Windows and Linux
  builds, all features. The file is committed, compiled into the app, and copied into both
  release archives with LICENSE.txt. The CI job "Third-party notices up to date" fails if it is
  stale, and is added to the ruleset's required checks.
- **Finding 10 ("Licences and credits" duplicate):** it now opens its own Licences window
  (offset from About so both stay visible), reachable from the About menu and from a button in
  About. Escape closes it first.
- **Folder opening:** the status text no longer names a part ("coming in the next update");
  folder opening is built in Part 3 whether or not its prompt asks for it.
- **Finding 11 (shortcuts while a menu is open; Quit without asking):** deferred until there are
  culling decisions to lose; recorded in the follow-up issue.
- **Finding 12 (windows open in the same spot):** the Licences window is offset; Preferences and
  About overlapping is in the follow-up issue.
- **Self-audit:** this independent audit stands in for one, by the owner's decision.

