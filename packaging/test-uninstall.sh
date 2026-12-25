#!/usr/bin/env bash
# Checks that uninstall.sh removes runtime files and leaves user data alone.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT

export HOME="$TMP/home"
unset XDG_CONFIG_HOME XDG_DATA_HOME XDG_CACHE_HOME
BIN_DIR="$HOME/.local/bin"
SETTINGS_DIR="$HOME/.config/Jarvis"
MODELS_DIR="$HOME/.local/share/Jarvis/models"
ENGINE_DIR="$MODELS_DIR/engines/llama.cpp/b1"
DOC_DIR="$HOME/.local/share/Jarvis/docs"
DESKTOP_FILE="$HOME/.local/share/applications/jarvis.desktop"

mkdir -p "$BIN_DIR" "$SETTINGS_DIR/echo" "$ENGINE_DIR" "$DOC_DIR" \
  "$(dirname "$DESKTOP_FILE")" "$HOME/.cache/jarvis/build"
for binary in jarvis-settings jarvis-settings-window jarvis-host jarvis-pill-demo desktop-agent; do
  printf '#!/bin/sh\n' > "$BIN_DIR/$binary"
  chmod +x "$BIN_DIR/$binary"
done
for doc in README.txt ECHO-LICENSE ECHO-GATE-LICENSE THIRD_PARTY.md ECHO.md; do
  printf 'doc\n' > "$DOC_DIR/$doc"
done
printf '[Desktop Entry]\n' > "$DESKTOP_FILE"
printf 'build\n' > "$HOME/.cache/jarvis/build/out"

# User data that uninstall.sh must keep.
printf '{"main_brain":"qwen3-0.6b"}\n' > "$SETTINGS_DIR/settings.json"
printf 'secret-key\n' > "$SETTINGS_DIR/llama-api-key.txt"
printf 'gguf\n' > "$MODELS_DIR/model.gguf"
printf 'engine\n' > "$ENGINE_DIR/llama-server"

# Runtime files that uninstall.sh must remove.
for file in voice-timers.json echo-jobs.json desktop-agent.json control-8765.json \
  pill-events.jsonl engine.log; do
  printf '{"runtime":true}\n' > "$SETTINGS_DIR/$file"
done
: > "$SETTINGS_DIR/settings.json.lock"
printf '{}\n' > "$SETTINGS_DIR/echo/history.json"

bash "$ROOT/uninstall.sh" > "$TMP/first.log"

for binary in jarvis-settings jarvis-settings-window jarvis-host jarvis-pill-demo desktop-agent; do
  if [[ -e "$BIN_DIR/$binary" ]]; then echo "uninstall.sh left $BIN_DIR/$binary" >&2; exit 1; fi
done
if [[ -e "$DESKTOP_FILE" ]]; then echo "uninstall.sh left $DESKTOP_FILE" >&2; exit 1; fi
if [[ -e "$DOC_DIR" ]]; then echo "uninstall.sh left $DOC_DIR" >&2; exit 1; fi
for file in voice-timers.json echo-jobs.json desktop-agent.json control-8765.json \
  pill-events.jsonl engine.log settings.json.lock; do
  if [[ -e "$SETTINGS_DIR/$file" || -L "$SETTINGS_DIR/$file" ]]; then
    echo "uninstall.sh left $SETTINGS_DIR/$file" >&2
    exit 1
  fi
done
if [[ -e "$SETTINGS_DIR/echo" ]]; then echo "uninstall.sh left $SETTINGS_DIR/echo" >&2; exit 1; fi
if [[ -e "$HOME/.cache/jarvis/build" ]]; then echo "uninstall.sh left the build cache" >&2; exit 1; fi

left="$(find "$SETTINGS_DIR" -mindepth 1 -maxdepth 1 -printf '%f\n' | sort | tr '\n' ' ')"
if [[ "$left" != "llama-api-key.txt settings.json " ]]; then
  echo "uninstall.sh left unexpected settings files: $left" >&2
  exit 1
fi
for path in "$SETTINGS_DIR/settings.json" "$SETTINGS_DIR/llama-api-key.txt" \
  "$MODELS_DIR/model.gguf" "$ENGINE_DIR/llama-server"; do
  if [[ ! -f "$path" ]]; then echo "uninstall.sh removed $path" >&2; exit 1; fi
done
if ! grep -q 'Removed .*pill-events.jsonl' "$TMP/first.log"; then
  echo "uninstall.sh did not report removing pill-events.jsonl" >&2
  exit 1
fi

bash "$ROOT/uninstall.sh" > "$TMP/second.log"
if ! grep -q 'Not installed:' "$TMP/second.log"; then
  echo "second uninstall.sh run did not say Not installed" >&2
  exit 1
fi
if [[ ! -f "$SETTINGS_DIR/settings.json" || ! -f "$SETTINGS_DIR/llama-api-key.txt" || ! -f "$MODELS_DIR/model.gguf" || ! -f "$ENGINE_DIR/llama-server" ]]; then
  echo "second uninstall.sh removed user data" >&2
  exit 1
fi

echo "uninstall.sh passed: runtime files removed, user data kept, second run clean"
