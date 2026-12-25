#!/usr/bin/env bash
# Remove what install.sh installed. Settings and models are left alone.
# Safe to run more than once. It never writes to LyfeOS files.
set -euo pipefail

BIN_DIR="$HOME/.local/bin"
APPLICATIONS_DIR="${XDG_DATA_HOME:-$HOME/.local/share}/applications"
DESKTOP_FILE="$APPLICATIONS_DIR/jarvis.desktop"

for binary in jarvis-settings jarvis-settings-window jarvis-host jarvis-pill-demo; do
  if [[ -e "$BIN_DIR/$binary" || -L "$BIN_DIR/$binary" ]]; then
    rm -f "$BIN_DIR/$binary"
    echo "Removed $BIN_DIR/$binary"
  else
    echo "Not installed: $BIN_DIR/$binary"
  fi
done

if [[ -e "$DESKTOP_FILE" || -L "$DESKTOP_FILE" ]]; then
  rm -f "$DESKTOP_FILE"
  echo "Removed $DESKTOP_FILE"
  if command -v update-desktop-database >/dev/null 2>&1; then
    update-desktop-database "$APPLICATIONS_DIR" >/dev/null 2>&1 || true
  fi
else
  echo "Not installed: $DESKTOP_FILE"
fi

# The build cache created by install.sh, when the default location was used.
CACHE_DIR="${XDG_CACHE_HOME:-$HOME/.cache}/jarvis"
if [[ -d "$CACHE_DIR/build" ]]; then
  rm -rf "$CACHE_DIR/build"
  rmdir "$CACHE_DIR" 2>/dev/null || true
  echo "Removed build cache $CACHE_DIR/build"
fi

echo
echo "Kept your settings and models:"
echo "  ${XDG_CONFIG_HOME:-$HOME/.config}/Jarvis"
echo "  ${XDG_DATA_HOME:-$HOME/.local/share}/Jarvis"
