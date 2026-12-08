#!/usr/bin/env bash
# Imai - macOS build: dist/Imai.app and dist/Imai-1.3.0-macOS.dmg
set -euo pipefail
cd "$(dirname "$0")"
python3 -m venv .venv-build
source .venv-build/bin/activate
python -m pip install --upgrade pip
python -m pip install -r requirements-build.txt
python tests/test_rawfile.py
pyinstaller --noconfirm --clean --distpath dist --workpath build packaging/imai.spec
rm -f dist/Imai-1.3.0-macOS.dmg
hdiutil create -volname Imai -srcfolder dist/Imai.app -ov -format UDZO dist/Imai-1.3.0-macOS.dmg
echo "DONE: dist/Imai-1.3.0-macOS.dmg  (unsigned: first launch via right-click > Open)"
