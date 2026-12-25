#!/usr/bin/env bash
# Remove what install.sh installed and the runtime files written by the new
# features. Settings, API key and models are left alone. Safe to run more than
# once. It never writes to LyfeOS files.
set -euo pipefail

BIN_DIR="$HOME/.local/bin"
APPLICATIONS_DIR="${XDG_DATA_HOME:-$HOME/.local/share}/applications"
DESKTOP_FILE="$APPLICATIONS_DIR/jarvis.desktop"
DOC_DIR="${XDG_DATA_HOME:-$HOME/.local/share}/Jarvis/docs"
SETTINGS_DIR="${XDG_CONFIG_HOME:-$HOME/.config}/Jarvis"

for binary in jarvis-settings jarvis-settings-window jarvis-host jarvis-pill-demo desktop-agent; do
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

# Notices and readme copied beside the Jarvis data, when they were installed.
for doc in README.txt ECHO-LICENSE ECHO-GATE-LICENSE THIRD_PARTY.md ECHO.md; do
  if [[ -e "$DOC_DIR/$doc" || -L "$DOC_DIR/$doc" ]]; then
    rm -f "$DOC_DIR/$doc"
    echo "Removed $DOC_DIR/$doc"
  fi
done
rmdir "$DOC_DIR" 2>/dev/null || true

# Runtime files written by timers, the pill, the engine, Echo job cards, the
# agent and its control port. An empty settings.json.lock is a stale lock file.
for file in voice-timers.json echo-jobs.json desktop-agent.json pill-events.jsonl engine.log settings.json.lock; do
  if [[ -e "$SETTINGS_DIR/$file" || -L "$SETTINGS_DIR/$file" ]]; then
    rm -f "$SETTINGS_DIR/$file"
    echo "Removed $SETTINGS_DIR/$file"
  fi
done
for control in "$SETTINGS_DIR"/control-*.json; do
  if [[ -e "$control" || -L "$control" ]]; then
    rm -f "$control"
    echo "Removed $control"
  fi
done
if [[ -d "$SETTINGS_DIR/echo" ]]; then
  rm -rf "$SETTINGS_DIR/echo"
  echo "Removed $SETTINGS_DIR/echo"
fi

# The build cache created by install.sh, when the default location was used.
CACHE_DIR="${XDG_CACHE_HOME:-$HOME/.cache}/jarvis"
if [[ -d "$CACHE_DIR/build" ]]; then
  rm -rf "$CACHE_DIR/build"
  rmdir "$CACHE_DIR" 2>/dev/null || true
  echo "Removed build cache $CACHE_DIR/build"
fi

echo
echo "Kept your settings, API key and models:"
echo "  $SETTINGS_DIR"
echo "  ${XDG_DATA_HOME:-$HOME/.local/share}/Jarvis"
