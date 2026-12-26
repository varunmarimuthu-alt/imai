<!--
SPDX-FileCopyrightText: 2026 Varun Marimuthu
SPDX-License-Identifier: GPL-3.0-or-later
-->

# Part 8 self-audit: installers

Issue #11; asked for by the owner on 26 December 2026. Built on Part 12 (#40).

## What was built, and how it is tested

| Requirement | How | Tests |
| --- | --- | --- |
| A Windows installer with everything inside | `packaging/windows/imai.iss` (Inno Setup), brand art, no administrator | `installer.yml` on a clean Windows: silent install, Start menu, right-click entry, models found and run, the window stays open on a folder, installed over itself, removed with nothing left but settings and logs |
| A Linux package | `packaging/linux/install.sh` | the same on Ubuntu, without the window |
| The models that were published, and no others | `packaging/models.lock` pins the manifest's SHA-256, which has every file's | the workflow stops at a difference |
| Beside Imai 1.x | Another AppId, folder and menu entry; its older models no longer come first | `an_earlier_versions_models_do_not_come_before_the_programs` |
| Release | On a `v2.*` tag, attached with checksums | not run yet: there is no tag |

## Decisions

- **DirectML.** Left open in Part 6: Microsoft's `DirectML.dll` has a licence of its own. The installer
  uses the copy Windows has. If it is too old for ONNX Runtime, the processor is used; the culling log
  says which.
- **Settings → Find animals on the graphics card** turns it off, for a driver that misbehaves.
- **Not signed.** Windows warns about an unknown publisher. A signing certificate costs money and is the
  owner's decision.

## Found on the way

**The window of Imai 2 ended at once on Windows with Direct3D 12**, since Part 5: the overlays' shader
ended in `discard`, which Direct3D's compiler refuses. No test had opened the window on Windows; the
overlays were tested on Linux only, and the crash was in no log. Now the shader is right, a refused
one costs only the overlays, crashes are logged, CI compares the overlays on Direct3D, and the
installer's test opens the window.

## Checklist

1. **Automatic.** As in `installer.yml` and `rust.yml`.
2. **Data safety.** No new write in the app. The installer writes its own folder, menu entries and, if
   chosen, three registry keys; it removes only these.
3. **Network and privacy.** None at install or run time.
4. **Code.** No new library.
5. **Licences.** Imai's licence and the notices of its libraries and of ONNX Runtime are in the folder.
   Microsoft's C++ runtime files are ones Microsoft allows to be passed on.

## Not tested

- A real graphics card: the build machines have none.
- Windows 10, and a Windows without any C++ runtime: the build machines are Windows Server 2025 with one.
- The installer's own pages, by hand.
