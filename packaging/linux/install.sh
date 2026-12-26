#!/bin/sh
# SPDX-FileCopyrightText: 2026 Varun Marimuthu
# SPDX-License-Identifier: GPL-3.0-or-later
#
# Installs Imai 2 for the current user, from the folder this file is in: the program and its
# models to ~/.local/opt/imai-2, and an entry in the applications menu.
#   ./install.sh               install, or replace the version there
#   ./install.sh --uninstall   remove it; settings, marks and logs are kept
set -eu
here=$(cd "$(dirname "$0")" && pwd)
data=${XDG_DATA_HOME:-$HOME/.local/share}
dest=$HOME/.local/opt/imai-2
entry=$data/applications/imai-2.desktop
icon=$data/icons/hicolor/256x256/apps/imai-2.png
link=$HOME/.local/bin/imai-2

if [ "${1:-}" = "--uninstall" ]; then
  rm -rf "$dest"
  rm -f "$entry" "$icon" "$link"
  echo "Imai 2 is removed. Your settings, marks and logs were kept."
  exit 0
fi
[ -x "$here/imai" ] || { echo "Run this from the unpacked Imai folder." >&2; exit 1; }
[ "$here" != "$dest" ] || { echo "Imai 2 is already installed here." >&2; exit 1; }
mkdir -p "$HOME/.local/opt" "$(dirname "$entry")" "$(dirname "$icon")" "$(dirname "$link")"
# Whole in its place or not at all.
rm -rf "$dest.new"
cp -R "$here" "$dest.new"
rm -rf "$dest"
mv "$dest.new" "$dest"
cp "$dest/imai.png" "$icon"
ln -sf "$dest/imai" "$link"
cat > "$entry" <<EOF
[Desktop Entry]
Type=Application
Name=Imai 2
GenericName=RAW culling
Comment=Cull RAW photos fast
Exec="$dest/imai" %f
Icon=imai-2
Terminal=false
Categories=Graphics;Photography;Viewer;
MimeType=inode/directory;
StartupWMClass=imai
EOF
echo "Imai 2 is installed. Find it in your applications menu, or run: imai-2 [folder]"
