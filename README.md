<!-- SPDX-FileCopyrightText: 2026 Varun Marimuthu -->
<!-- SPDX-License-Identifier: GPL-3.0-or-later -->
# Imai — cull RAW in the blink of an eye

**Imai** (இமை, Tamil for *eyelid*) is a fast, free RAW culling app for wildlife and bird
photographers who shoot long bursts. Open a folder, or let Imai copy a card first, press **P** to keep a frame and
**X** to reject it; Imai copies each frame into *Picks* or *Rejects*. Your originals are never
touched.

## Imai 2 beta

Imai 2 is a rewrite in Rust, for Windows only for now, in beta: it culls as Imai
1.x does, starts and decodes faster, and the folder you cull, and the card you import, are still only ever read.
[Release notes for 2.0.0-beta.1](docs/releases/2.0.0-beta.1.md) ·
[What maps to what from 1.x](docs/PARITY.md).

- **Moments:** bursts split where you paused or the focus point jumped; the sharpest frame of
  each moment is marked in amber, never decided for you. J jumps to it, K keeps it and
  rejects the rest.
- **Group by group, if you like:** one burst open at a time, the others as stacks, a star on the
  best frame, and the next group opens by itself. Or all photos in one strip. Press G to change.
- **Compare, Survey and Burst views** (C, V, B), with zoom kept in step.
- **Focus peaking (E) and the clipping view (H)**, drawn on the GPU; a RAW-first histogram.
- **First and last pass:** soft frames suggested as rejects (copied only when you confirm), and
  a review of picks that are soft, blown or beaten by a sharper pick.
- **Sidecars for your editor** (Lightroom, Capture One, darktable, digiKam and others), a
  session scorecard, card import with a backup, and panels that keep their share of the window and always show everything.
- **Names for your picks (Ctrl+N):** species suggested on your computer, confirmed by you, and
  sorted into folders if you like.
- **The animal's face** beside every photo, found by Imai, with its sharpness judged there.
- **A quality score out of 100** for every photo, and **Field Notes (Ctrl+T)**: what cost you
  photos, and what to try next time. Both are worked out while you cull and never hold you up.
  ISO is shown, never counted.
- **Is the eye sharp?** Told for the best frames and your picks, at full size.
- **Search my photos (Ctrl+J):** find any photo by what it shows, in your own words, on your own
  computer. **Progress** shows month by month where focus is missed.
- **With the mouse, if you like (M):** left click keeps, right click rejects.
- **Autopick, only if you turn it on:** Imai learns from your picks and rejects, picks as you do when
  you ask, leaves you what it is unsure of, and one Ctrl+Z takes it back.

**Imai 1.x is still the stable version.**
[⬇ Download the latest 1.x release](https://github.com/varunmarimuthu-alt/imai/releases/latest).
Its source lives in [`legacy/`](legacy/) and its features are described in
[legacy/README.md](legacy/README.md).

## Building Imai 2

You need Rust (the version in `rust-toolchain.toml` is installed automatically by rustup).
Imai is released for Windows only for now, but builds on Linux too. There, also install the usual windowing libraries (`libxkbcommon-dev`, `libwayland-dev`,
`libx11-dev`, `libxcursor-dev`, `libxrandr-dev`, `libxi-dev`, `libgl1-mesa-dev`).

```
cargo run -p imai-app --bin imai
```

Logs go to `%LOCALAPPDATA%\Imai\logs` on Windows, `~/Library/Logs/Imai` on macOS and
`~/.local/state/imai/logs` on Linux.

## Safety

- The input folder or card is opened read-only. Every write goes through one guarded writer
  that refuses anything outside the output folder, and tests check the input is byte-identical
  after every operation.
- No network use unless you turn on a feature that needs it. See [SECURITY.md](SECURITY.md).

## Contributing and licence

See [CONTRIBUTING.md](CONTRIBUTING.md) and [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md).
Imai is free software under the GNU General Public License v3.0 or later
([LICENSE.txt](LICENSE.txt)); third-party credits are in [NOTICE.txt](NOTICE.txt).
