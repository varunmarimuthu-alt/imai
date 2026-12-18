<!-- SPDX-FileCopyrightText: 2026 Varun Marimuthu -->
<!-- SPDX-License-Identifier: GPL-3.0-or-later -->
<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/brand/logo/logo-dark-ui.png">
    <img src="assets/brand/logo/logo-light-ui.png" alt="Imai" width="360">
  </picture>
</p>

# Imai — cull RAW in the blink of an eye

**Imai** (இமை, Tamil for *eyelid*) is a fast, free RAW culling app for wildlife and bird
photographers who shoot long bursts. Open a folder or card, press **P** to keep a frame and
**X** to reject it; Imai copies each frame into *Picks* or *Rejects*. Your originals are never
touched.

## Imai 2 is in progress

Imai 2 is a rewrite in Rust for Windows and Linux: faster start-up and decoding, a smaller
download, and the same promise that the folder or card you cull is only ever read. It is being
built in parts on the `next` branch; see the
[milestones](https://github.com/varunmarimuthu-alt/imai/milestones) for progress.

**Imai 1.x is still the version to use.**
[⬇ Download the latest 1.x release](https://github.com/varunmarimuthu-alt/imai/releases/latest).
Its source lives in [`legacy/`](legacy/) and its features are described in
[legacy/README.md](legacy/README.md).

## Building Imai 2

You need Rust (the version in `rust-toolchain.toml` is installed automatically by rustup).
On Linux, also install the usual windowing libraries (`libxkbcommon-dev`, `libwayland-dev`,
`libx11-dev`, `libxcursor-dev`, `libxrandr-dev`, `libxi-dev`, `libgl1-mesa-dev`).

```
cargo run -p imai-app --bin imai
```

Logs go to `%LOCALAPPDATA%\Imai\logs` on Windows and `~/.local/state/imai/logs` on Linux.

## Safety

- The input folder or card is opened read-only. Every write goes through one guarded writer
  that refuses anything outside the output folder, and tests check the input is byte-identical
  after every operation.
- No network use unless you turn on a feature that needs it. See [SECURITY.md](SECURITY.md).

## Contributing and licence

See [CONTRIBUTING.md](CONTRIBUTING.md) and [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md).
Imai is free software under the GNU General Public License v3.0 or later
([LICENSE.txt](LICENSE.txt)); third-party credits are in [NOTICE.txt](NOTICE.txt).
