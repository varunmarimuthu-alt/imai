![Imai](assets/branding/banner.png)

# Imai — cull RAW in the blink of an eye

**Imai** (இமை, Tamil for *eyelid*) is a fast RAW culling viewer for Windows, macOS and Linux.
Point it at a card or folder, press **P** to keep a frame and **X** to reject it, and Imai
copies each file into a *Picks* or *Rejects* folder and jumps to the next frame.

Created by Varun Marimuthu. Built with AI assistance.

## Why it's fast
- **No demosaicing.** Imai pulls the camera's own embedded JPEG preview out of the RAW
  (Nikon Z bodies embed a full-resolution one), using memory-mapped reads that touch only a
  few kilobytes of file structure.
- **Screen-sized decode first.** libjpeg-turbo decodes at reduced size for the monitor,
  then the full-resolution preview loads in the background for 100 % zoom.
- **Prefetching.** The next frames (in the direction you are moving) are already decoded
  while you look at the current one.
- **Copies never block you.** Files are copied on a background thread while you keep culling.

## Safe by design
- Your **input folder is never modified.** Every write is checked to land inside the output
  folder, and the output can't be inside the input folder.
- Decisions are **copies**, never moves. Changing your mind (or **U** / **Ctrl+Z**) removes
  only Imai's own copy from the output folder.
- JPEGs in the input folder are ignored. Matching `.xmp` sidecars are copied too (this can be
  turned off in Settings).
- Progress is saved in `.imai-session.json` in the output folder. Reopen the same folder to
  resume at the first undecided frame.

## Supported RAW formats
NEF, NRW, CR3, CR2, CRW, ARW, SR2, SRF, RAF, ORF, RW2, RWL, DNG, PEF, SRW, IIQ, 3FR, FFF,
ERF, MEF, MOS, KDC, DCR, MRW, X3F, GPR and more. Files without a usable embedded preview
fall back to LibRaw (rawpy).

## Keyboard
| Key | Action |
|---|---|
| **P** | Pick → copy to *Picks*, next photo |
| **X** / **Delete** | Reject → copy to *Rejects*, next photo |
| **U** | Clear the decision (removes the copy) |
| **Ctrl+Z** | Undo the last decision |
| **→ / Space**, **← / Backspace** | Next / previous |
| **Home / End**, **N** | First / last, next undecided |
| **Z** or double-click | Fit ↔ 100 % centred on the cursor — check the eye |
| Mouse wheel, drag | Zoom at cursor, pan |
| **F / 0**, **1 / 2 / 3**, **+ / −** | Fit, 100 / 200 / 50 %, zoom in / out |
| **L** | Lock zoom & position across frames (great for bursts) |
| **R** | Render this frame from RAW data (LibRaw) |
| **I / S / F11** | Info panel / filmstrip / full screen |
| **Ctrl+O**, **Ctrl+Shift+O**, **Ctrl+E** | Open input, change output, open output folder |

The right-hand panel shows the camera, lens, focal length, shutter speed, aperture, ISO,
exposure compensation, mode, metering, focus mode and shutter count (Nikon), capture time,
sensor size, GPS and an RGB histogram with clipping warnings.

## Install (Windows)
Run `Imai-Setup-1.0.0-x64.exe`. You can choose the install folder (any drive), install for
just yourself without admin rights, add a desktop shortcut, and add **“Cull with Imai”** to the
right-click menu of folders. The installer adds a Start-menu entry and an uninstaller.

## Build it yourself
**Windows, easiest:** double-click `MAKE_INSTALLER.bat` — it installs Python and Inno Setup if needed and builds the installer.

**Windows, manual** (Python 3.11–3.13 from python.org, plus `winget install JRSoftware.InnoSetup`):
```
build_windows.bat
```
→ `dist\installer\Imai-Setup-1.0.0-x64.exe` (the app itself is in `dist\Imai\`).

**macOS:** `./build_macos.sh` → `dist/Imai-1.0.0-macOS.dmg`
**Linux:** `./build_linux.sh` → `dist/Imai-1.0.0-linux-x86_64.tar.gz` (then `Imai/install.sh`)

**All three at once:** push this folder to a GitHub repository and push a tag such as `v1.0.0`.
`.github/workflows/build.yml` builds the Windows installer, macOS DMG and Linux tarball and
attaches them to a GitHub Release. You can also start it by hand from the Actions tab.

**Run from source:** `pip install -r requirements.txt` then `python run_imai.py [folder]`.

**Diagnostics:** `python -m imai.rawfile path\to\DSC_0001.NEF` prints what preview was found,
how long extraction took, and the parsed metadata.

**Icons:** `python tools/make_icons.py` regenerates every icon from the SVG logo
(needs Pillow and `rsvg-convert`).

## Project layout
```
imai/rawfile.py     RAW container parsing, embedded-preview extraction, EXIF (pure Python)
imai/loader.py      thread-pool decoding, multi-level caches, histogram
imai/viewer.py      zoom/pan view
imai/session.py     decisions + background copier (non-destructive guards)
imai/widgets.py     info panel, histogram, filmstrip
imai/mainwindow.py  window, shortcuts, navigation
assets/             logo (SVG), PNG/ICO/ICNS icons, installer artwork
packaging/          PyInstaller spec, Inno Setup script, Linux desktop entry
```

See `LICENSE.txt` (personal, non-commercial use) and `NOTICE.txt` (third-party credits).
