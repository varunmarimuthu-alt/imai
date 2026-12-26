<!-- SPDX-FileCopyrightText: 2026 Varun Marimuthu -->
<!-- SPDX-License-Identifier: GPL-3.0-or-later -->
# Installing Imai 2

Everything is inside: the program, the models and the species lists. Nothing is downloaded, and
Imai works without a network.

## Windows 10 (May 2019 or later) and 11, 64-bit

1. Start `Imai-Setup-<version>-x64.exe`.
2. Windows may show *Windows protected your PC*, because the installer is not signed. Choose *More
   info*, then *Run anyway*, if you got it from Imai's own GitHub page.
3. Follow the steps. No administrator is needed.

Imai is then in the Start menu as **Imai 2**. If you chose it, a right click on a folder or a card
shows **Cull with Imai 2** (in Windows 11 under *Show more options*). Installing a newer version goes
over the old one. Imai 1.x stays as it is.

**Remove it** in Settings → Apps → Imai.

## Linux (x64)

```
tar -xf Imai-<version>-linux-x64.tar.gz
Imai-<version>-linux-x64/install.sh
```

It goes to `~/.local/opt/imai-2`, for you alone. `install.sh --uninstall` removes it.

## What stays when you remove it

Your photos and output folders, and Imai's settings, marks and logs: `%APPDATA%\Imai` and
`%LOCALAPPDATA%\Imai` (Windows), `~/.config/imai` and `~/.local/state/imai` (Linux). Delete them by hand if you
want them gone.

## How it is built

The search model is made on the way by `tools/build_search_model.py` from LAION's OpenCLIP ViT-B/32 (MIT), pinned by
revision and checksum, and is part of the installer only.

`.github/workflows/installer.yml` builds the program, fetches the published models named in
`packaging/models.lock`, checks each file, and makes the installer (`packaging/windows/imai.iss`, Inno Setup) and
the Linux package. It then installs, starts, updates and removes them. A `v2.*` tag attaches them to the release.

**The graphics card on Windows.** ONNX Runtime uses it through DirectML. Imai uses the `DirectML.dll` that is part
of Windows and does not ship Microsoft's newer one, whose licence is not an open one. Where that does not work, the
processor does the work. Microsoft's C++ runtime, which ONNX Runtime needs, is included.
