#!/usr/bin/env bash
# Remove what install.sh installed and the runtime files written by the new
# features. Settings, API key, models and any partial downloads are left alone.
# Safe to run more than once. It never writes to LyfeOS files.
set -euo pipefail

BIN_DIR="$HOME/.local/bin"
VOICE_DIR="$BIN_DIR/voice"
APPLICATIONS_DIR="${XDG_DATA_HOME:-$HOME/.local/share}/applications"
DESKTOP_FILE="$APPLICATIONS_DIR/jarvis.desktop"
DOC_DIR="${XDG_DATA_HOME:-$HOME/.local/share}/Jarvis/docs"
SETTINGS_DIR="${XDG_CONFIG_HOME:-$HOME/.config}/Jarvis"
FAILED=0

hint_for() {
  echo "Close jarvis-host, JARVIS Settings, Echo (desktop-agent) and any voice workers (tinyasr-worker, espeak-ng-worker, transcribe-worker), then run uninstall.sh again."
}

remove_file() {
  local label="$1"
  local path="$2"
  if [[ -e "$path" || -L "$path" ]]; then
    if rm -f -- "$path" 2>/dev/null; then
      echo "Removed $path"
    else
      echo "Could not remove $label: $path is locked or not writable." >&2
      hint_for >&2
      FAILED=1
    fi
  else
    echo "Not installed: $path"
  fi
}

remove_dir() {
  local path="$1"
  if [[ -e "$path" || -L "$path" ]]; then
    if rm -rf -- "$path" 2>/dev/null; then
      echo "Removed $path"
    else
      echo "Could not remove folder ${path}: a file inside is locked or not writable." >&2
      hint_for >&2
      FAILED=1
    fi
  else
    echo "Not installed: $path"
  fi
}

remove_runtime_lock() {
  local path="$SETTINGS_DIR/settings.json.lock"
  if [[ ! -e "$path" && ! -L "$path" ]]; then
    return
  fi
  if command -v flock >/dev/null 2>&1; then
    # A running host or settings server holds this lock. Removing it while it
    # is held would let two writers use different lock files, so keep it and
    # let the next uninstall after JARVIS closes remove the stale file.
    if flock -n "$path" true 2>/dev/null; then
      remove_file "the lock file" "$path"
    else
      echo "Kept $path because JARVIS is still using it. Close JARVIS and run uninstall.sh again."
    fi
  else
    remove_file "the lock file" "$path"
  fi
}

for binary in jarvis-settings jarvis-settings-window jarvis-host jarvis-host.bin jarvis-pill-demo desktop-agent; do
  remove_file "program $binary" "$BIN_DIR/$binary"
done

if [[ -d "$VOICE_DIR" ]]; then
  remove_dir "$VOICE_DIR"
else
  remove_file "voice files" "$VOICE_DIR"
fi

remove_file "desktop entry" "$DESKTOP_FILE"
if [[ ! -e "$DESKTOP_FILE" && ! -L "$DESKTOP_FILE" ]] && command -v update-desktop-database >/dev/null 2>&1; then
  update-desktop-database "$APPLICATIONS_DIR" >/dev/null 2>&1 || true
fi

# Notices, licences and readme copied beside the Jarvis data, when installed.
for doc in README.txt ECHO-LICENSE ECHO-GATE-LICENSE THIRD_PARTY.md SBOM.md ECHO.md TINYASR-LICENSE ESPEAK-NG-LICENSE SILERO-VAD-LICENSE APACHE-2.0-LICENSE CC-BY-4.0-LICENSE TRANSCRIBE-CPP-LICENSE; do
  if [[ -e "$DOC_DIR/$doc" || -L "$DOC_DIR/$doc" ]]; then
    remove_file "doc $doc" "$DOC_DIR/$doc"
  fi
done
rmdir "$DOC_DIR" 2>/dev/null || true

# Runtime files written by timers, the pill, the engine, Echo job cards, the
# agent and its control port. A stale settings.json.lock is removed only when
# no running JARVIS program holds it.
for file in voice-timers.json echo-jobs.json desktop-agent.json; do
  if [[ -e "$SETTINGS_DIR/$file" || -L "$SETTINGS_DIR/$file" ]]; then
    remove_file "runtime file $file" "$SETTINGS_DIR/$file"
  fi
done
for log in "$SETTINGS_DIR"/pill-events.jsonl \
  "$SETTINGS_DIR"/pill-events.jsonl.* \
  "$SETTINGS_DIR"/engine.log \
  "$SETTINGS_DIR"/engine.log.* \
  "$SETTINGS_DIR"/jarvis-window.log \
  "$SETTINGS_DIR"/engine-*.log \
  "$SETTINGS_DIR"/engine-*.log.*; do
  if [[ -e "$log" || -L "$log" ]]; then
    remove_file "rotated log" "$log"
  fi
done
remove_runtime_lock
for control in "$SETTINGS_DIR"/control-*.json; do
  if [[ -e "$control" || -L "$control" ]]; then
    remove_file "control file" "$control"
  fi
done
if [[ -d "$SETTINGS_DIR/echo" ]]; then
  remove_dir "$SETTINGS_DIR/echo"
fi

# The build cache created by install.sh, when the default location was used.
CACHE_DIR="${XDG_CACHE_HOME:-$HOME/.cache}/jarvis"
if [[ -d "$CACHE_DIR/build" ]]; then
  remove_dir "$CACHE_DIR/build"
  rmdir "$CACHE_DIR" 2>/dev/null || true
fi

echo
echo "Kept your settings, API key, models and any partial downloads:"
echo "  $SETTINGS_DIR"
echo "  ${XDG_DATA_HOME:-$HOME/.local/share}/Jarvis"
if [[ "$FAILED" -ne 0 ]]; then
  echo "Some items were not removed. Close JARVIS and any voice workers, then run uninstall.sh again." >&2
  exit 1
fi
