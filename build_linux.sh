#!/usr/bin/env bash
# Imai - Linux build: dist/Imai-1.2.0-linux-x86_64.tar.gz (with install.sh)
set -euo pipefail
cd "$(dirname "$0")"
python3 -m venv .venv-build
source .venv-build/bin/activate
python -m pip install --upgrade pip
python -m pip install -r requirements-build.txt
python tests/test_rawfile.py
QT_QPA_PLATFORM=offscreen python tests/smoke_gui.py
pyinstaller --noconfirm --clean --distpath dist --workpath build packaging/imai.spec
cp packaging/linux/install.sh packaging/linux/imai.desktop dist/Imai/
cp -r assets/icons/hicolor dist/Imai/hicolor
chmod +x dist/Imai/install.sh
tar -C dist -czf dist/Imai-1.2.0-linux-x86_64.tar.gz Imai
echo "DONE: dist/Imai-1.2.0-linux-x86_64.tar.gz  (unpack, then run ./Imai/install.sh)"
