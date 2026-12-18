#!/usr/bin/env bash
# Installs Imai for the current user: ~/.local/opt/imai + app-menu entry + icons.
# Uninstall:  ./install.sh --uninstall
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
DEST="$HOME/.local/opt/imai"
APPS="$HOME/.local/share/applications"
ICONS="$HOME/.local/share/icons/hicolor"

if [[ "${1:-}" == "--uninstall" ]]; then
  rm -rf "$DEST" "$APPS/imai.desktop" "$HOME/.local/bin/imai"
  find "$ICONS" -name imai.png -o -name imai.svg 2>/dev/null | xargs -r rm -f
  echo "Imai removed."; exit 0
fi

mkdir -p "$DEST" "$APPS" "$ICONS" "$HOME/.local/bin"
cp -r "$HERE"/. "$DEST"/
cp -r "$HERE/hicolor"/. "$ICONS"/
sed "s|@EXEC@|$DEST/Imai|" "$HERE/imai.desktop" > "$APPS/imai.desktop"
ln -sf "$DEST/Imai" "$HOME/.local/bin/imai"
command -v update-desktop-database >/dev/null && update-desktop-database "$APPS" || true
command -v gtk-update-icon-cache >/dev/null && gtk-update-icon-cache -q "$ICONS" || true
echo "Imai installed. Find it in your applications menu, or run: imai [folder]"
echo "(Qt needs libxcb-cursor0 on Ubuntu/Debian:  sudo apt install libxcb-cursor0)"
