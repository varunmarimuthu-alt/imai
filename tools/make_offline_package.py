# Imai (c) 2026 Varun Marimuthu
# SPDX-License-Identifier: GPL-3.0-or-later (see LICENSE.txt). No warranty.
"""Put the program, ONNX Runtime and the whole model pack in one folder that needs no installation, no download
and no network. Runs in CI (models.yml, job "package").

  python tools/make_offline_package.py --bin target/release --runtime <onnxruntime package> --pack modelpack --out Imai

The models sit in `models` beside the program, where Imai looks when nothing newer was downloaded. Every file of
the pack is checked against the manifest while it is copied.
"""
from __future__ import annotations

import argparse
import hashlib
import json
import os
import shutil
import stat

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.join(HERE, "..")
README = """Imai, offline package ({version})

Everything is in this folder: the program, the models and the species lists. Nothing is downloaded and
nothing is sent anywhere. Your photos are only read.

Start imai (Windows: imai.exe). On Linux, ./install.sh adds it to the applications menu.

To test identification on photos you have already sorted into folders by species:
  Windows: drag the folder onto "Check my photos.bat"
  Linux:   ./check-my-photos.sh <folder>
The report appears in the window and is saved in this folder as "report.txt". For photos without GPS, the
script asks where they were taken.

Optional: an AI of your choice can be asked about the photos Imai is unsure of. The script offers the list:
Gemini, Claude, ChatGPT's models, Mistral, Grok, OpenRouter and others, with your own key, which is used for
that run and not kept; or an open model on this computer (Ollama, LM Studio, llama.cpp), with no key and
nothing leaving it. An AI elsewhere is sent a small crop of the animal, the region and the month.

Free software under the GNU GPL v3 or later, without warranty (LICENSE.txt). Licences of the runtime, the
models and the lists: the "licences" folder and models/manifest.json.
"""
BAT = """@echo off
setlocal
chcp 65001 >nul
set "ORT_DISABLE_TELEMETRY=1"
cd /d "%~dp0"
set "OUT=%~dp0report.txt"
(>>"%OUT%" rem) 2>nul || set "OUT=%USERPROFILE%\\Imai report.txt"
if "%~1"=="" (
  echo Drag a folder of photos, sorted into folders by species, onto this file.
  pause
  exit /b 1
)
set "PLACE="
set /p PLACE=Where were they taken, for photos without GPS (a town, or press Enter to skip): 
set "ARGS=--place"
if defined PLACE set "ARGS="--place=%PLACE%""
echo.
echo An AI can be asked about the photos Imai is unsure of:
imai-cli.exe ai
echo.
set "AI="
set /p AI=Its name from the list, or press Enter to stay offline: 
if not defined AI goto run
set "ARGS=%ARGS% "--ai=%AI%""
set /p IMAI_AI_KEY=Your key for it (Enter if none is needed or it is already set): 
set "MODEL="
set /p MODEL=Another model than its usual one (Enter for the usual): 
if defined MODEL set "ARGS=%ARGS% --ai-model "%MODEL%""
:run
echo Looking at the photos. This can take a few seconds for each one without a graphics card.
imai-cli.exe accuracy %ARGS% "%~1" > "%OUT%"
type "%OUT%"
echo.
echo This report is saved as %OUT%
pause
"""
SH = """#!/bin/sh
cd "$(dirname "$0")" || exit 1
here=$PWD
export ORT_DISABLE_TELEMETRY=1
[ -n "$1" ] || { echo "usage: ./check-my-photos.sh <folder of photos sorted into folders by species>"; exit 1; }
case "$1" in /*) photos=$1 ;; *) photos=$OLDPWD/$1 ;; esac
printf 'Where were they taken, for photos without GPS (a town, or press Enter to skip): '
read -r place
if [ -n "$place" ]; then set -- "--place=$place"; else set -- --place; fi
echo
echo "An AI can be asked about the photos Imai is unsure of:"
"$here/imai-cli" ai
printf '\\nIts name from the list, or press Enter to stay offline: '
read -r ai
if [ -n "$ai" ]; then
  set -- "$@" "--ai=$ai"
  printf 'Your key for it (Enter if none is needed or it is already set): '
  stty -echo 2>/dev/null
  read -r key
  stty echo 2>/dev/null
  echo
  [ -z "$key" ] || export IMAI_AI_KEY="$key"
  printf 'Another model than its usual one (Enter for the usual): '
  read -r model
  [ -z "$model" ] || set -- "$@" --ai-model "$model"
fi
"$here/imai-cli" accuracy "$@" "$photos" | tee "$here/report.txt"
"""


# What onnxruntime.dll needs of Microsoft's C++ runtime. Not every Windows has it.
CRT = ("msvcp140.dll", "msvcp140_1.dll", "vcruntime140.dll", "vcruntime140_1.dll")


def copy_checked(src: str, dest: str, want: dict | None) -> None:
    h = hashlib.sha256()
    with open(src, "rb") as r, open(dest, "xb") as w:
        for b in iter(lambda: r.read(1 << 20), b""):
            h.update(b)
            w.write(b)
    if want and h.hexdigest() != want["sha256"]:
        raise SystemExit(f"{os.path.basename(src)} does not match the manifest")


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("--bin", required=True, help="folder with the built imai and imai-cli")
    ap.add_argument("--runtime", required=True, help="the installed onnxruntime Python package")
    ap.add_argument("--pack", required=True)
    ap.add_argument("--system-directml", action="store_true",
                    help="leave Microsoft's DirectML.dll out: Windows has one of its own")
    ap.add_argument("--crt", help="Windows: the folder with Microsoft's C++ runtime, which ONNX Runtime needs")
    ap.add_argument("--search", help="the folder made by build_search_model.py")
    ap.add_argument("--out", required=True, help="a folder that does not exist yet")
    a = ap.parse_args()
    os.makedirs(os.path.join(a.out, "models"))
    os.makedirs(os.path.join(a.out, "licences"))
    windows = os.path.exists(os.path.join(a.bin, "imai-cli.exe"))
    for name in ("imai", "imai-cli"):
        f = name + (".exe" if windows else "")
        shutil.copy2(os.path.join(a.bin, f), os.path.join(a.out, f))
    capi = os.path.join(a.runtime, "capi")
    if windows:
        for f in ("onnxruntime.dll",) if a.system_directml else ("onnxruntime.dll", "DirectML.dll"):
            shutil.copy2(os.path.join(capi, f), os.path.join(a.out, f))
        for f in CRT if a.crt else ():
            shutil.copy2(os.path.join(a.crt, f), os.path.join(a.out, f))
    else:
        libs = [f for f in os.listdir(capi) if f.startswith("libonnxruntime.so")]
        if len(libs) != 1:
            raise SystemExit(f"expected one libonnxruntime.so in {capi}, found {libs}")
        shutil.copy2(os.path.join(capi, libs[0]), os.path.join(a.out, "libonnxruntime.so"))
    for f in ("LICENSE", "ThirdPartyNotices.txt"):
        shutil.copy2(os.path.join(a.runtime, f), os.path.join(a.out, "licences", f"onnxruntime-{f}"))
    for f in ("LICENSE.txt", "THIRD-PARTY-NOTICES.txt"):
        shutil.copy2(os.path.join(ROOT, f), a.out)

    with open(os.path.join(a.pack, "manifest.json"), encoding="utf-8") as f:
        manifest = json.load(f)
    files = {n: e for part in manifest["packs"].values() for n, e in part["files"].items()}
    for name, entry in sorted(files.items()):
        if os.path.basename(name) != name:
            raise SystemExit(f"unsafe name {name}")
        copy_checked(os.path.join(a.pack, name), os.path.join(a.out, "models", name), entry)
    shutil.copy2(os.path.join(a.pack, "manifest.json"), os.path.join(a.out, "models", "manifest.json"))

    if a.search:
        shutil.copytree(a.search, os.path.join(a.out, "models", "search"))

    def write(name: str, text: str, newline: str) -> str:
        path = os.path.join(a.out, name)
        with open(path, "w", encoding="utf-8", newline=newline) as f:
            f.write(text)
        return path
    end = "\r\n" if windows else "\n"
    write("README.txt", README.format(version=manifest["version"]), end)
    if windows:
        write("Check my photos.bat", BAT, end)
    else:
        os.chmod(write("check-my-photos.sh", SH, end), 0o755)
        shutil.copy2(os.path.join(ROOT, "packaging", "linux", "install.sh"), a.out)
        shutil.copy2(os.path.join(ROOT, "assets", "brand", "app-icon", "png", "imai-256.png"),
                     os.path.join(a.out, "imai.png"))
        for f in ("imai", "imai-cli", "install.sh"):
            p = os.path.join(a.out, f)
            os.chmod(p, os.stat(p).st_mode | stat.S_IXUSR | stat.S_IXGRP | stat.S_IXOTH)
    size = sum(os.path.getsize(os.path.join(r, f)) for r, _d, fs in os.walk(a.out) for f in fs)
    print(f"{a.out}: {len(files)} model files, {size / 1e6:.0f} MB in all")


if __name__ == "__main__":
    main()
