#!/usr/bin/env bash
# Checks install.sh and uninstall.sh from a staged release folder with spaces
# and non-ASCII letters in the path and home directory. It mirrors the Windows
# installer checks: an incomplete or damaged voice folder must fail before
# anything is copied, a repeat install is safe, and a damaged installed model
# is repaired.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
TMP="$(mktemp -d)"
trap 'chmod -R u+w "$TMP" 2>/dev/null || true; rm -rf "$TMP"' EXIT

MODELS="${JARVIS_VOICE_MODELS_DIR:-}"
if [[ -z "$MODELS" ]]; then
  MODELS="$TMP/voice-models"
  PWSH="${PWSH:-$(command -v pwsh || true)}"
  if [[ -z "$PWSH" ]]; then
    echo "pwsh is needed to download the pinned voice models, or set JARVIS_VOICE_MODELS_DIR." >&2
    exit 1
  fi
  "$PWSH" -NoProfile -File "$ROOT/packaging/fetch-voice-models.ps1" -OutDir "$MODELS"
fi
for name in en-ru-uk.tzf silero_vad.onnx silero-vad-v6.2-F32.gguf; do
  if [[ ! -f "$MODELS/$name" ]]; then
    echo "missing model $MODELS/$name" >&2
    exit 1
  fi
done
if [[ -e "$MODELS/fr-de.tzf" ]]; then
  echo "the French model must not be in the voice source" >&2
  exit 1
fi

STAGE="$TMP/Jarvis Nate Tester Ünïcode"
HOME_DIR="$TMP/Nate Tester/Ünïcode home"
mkdir -p "$STAGE/voice" "$HOME_DIR"
export HOME="$HOME_DIR"
unset XDG_CONFIG_HOME XDG_DATA_HOME XDG_CACHE_HOME
BIN_DIR="$HOME/.local/bin"
VOICE_DIR="$BIN_DIR/voice"
DOC_DIR="$HOME/.local/share/Jarvis/docs"
SETTINGS_DIR="$HOME/.config/Jarvis"
MODELS_DIR="$HOME/.local/share/Jarvis/models"
DOWNLOADS_DIR="$MODELS_DIR/downloads"

# Dummy prebuilt programs. jarvis-host.bin is /bin/true, a real dynamic
# program, so the launcher's ALSA library check can run without ALSA.
for name in jarvis-settings jarvis-settings-window jarvis-pill-demo desktop-agent; do
  printf '#!/bin/sh\nexit 0\n' > "$STAGE/$name"
  chmod +x "$STAGE/$name"
done
cp /bin/true "$STAGE/jarvis-host.bin"
cp "$ROOT/packaging/jarvis-host-launcher.sh" "$STAGE/jarvis-host"
chmod +x "$STAGE/jarvis-host" "$STAGE/jarvis-host.bin"
cp "$ROOT/install.sh" "$STAGE/install.sh"
cp "$ROOT/uninstall.sh" "$STAGE/uninstall.sh"
chmod +x "$STAGE/install.sh" "$STAGE/uninstall.sh"
cp "$ROOT/packaging/README-linux.txt" "$STAGE/README.txt"
for name in ECHO-LICENSE ECHO-GATE-LICENSE THIRD_PARTY.md SBOM.md ECHO.md \
  TINYASR-LICENSE ESPEAK-NG-LICENSE SILERO-VAD-LICENSE APACHE-2.0-LICENSE \
  CC-BY-4.0-LICENSE TRANSCRIBE-CPP-LICENSE; do
  printf 'licence or notice: %s\n' "$name" > "$STAGE/$name"
done
printf 'worker\n' > "$STAGE/voice/tinyasr-worker"
printf 'worker\n' > "$STAGE/voice/espeak-ng-worker"
printf 'worker\n' > "$STAGE/voice/transcribe-worker"
cp "$MODELS/en-ru-uk.tzf" "$STAGE/voice/en-ru-uk.tzf"
cp "$MODELS/silero_vad.onnx" "$STAGE/voice/silero_vad.onnx"
cp "$MODELS/silero-vad-v6.2-F32.gguf" "$STAGE/voice/silero-vad-v6.2-F32.gguf"
if [[ -e "$STAGE/voice/fr-de.tzf" ]]; then
  echo "the French model must not be in the release stage" >&2
  exit 1
fi

sha256_file() {
  if command -v sha256sum >/dev/null 2>&1; then
    sha256sum -- "$1" | awk '{print $1}'
  else
    shasum -a 256 -- "$1" | awk '{print $1}'
  fi
}
source_hash() {
  sha256_file "$MODELS/$1"
}

fail_logged=0
assert_install_fails() {
  local needle="$1" label="$2"
  set +e
  bash "$STAGE/install.sh" > "$TMP/fail.log" 2>&1
  local status=$?
  set -e
  if [[ "$status" -eq 0 ]]; then
    echo "$label: install.sh succeeded unexpectedly" >&2
    cat "$TMP/fail.log" >&2
    exit 1
  fi
  if ! grep -qF -- "$needle" "$TMP/fail.log"; then
    echo "$label: expected to find '$needle' in output:" >&2
    cat "$TMP/fail.log" >&2
    exit 1
  fi
  if [[ -e "$BIN_DIR" ]]; then
    echo "$label: install.sh copied files before the voice check failed" >&2
    exit 1
  fi
}

# 1. Every incomplete or damaged voice folder must fail with a clear reason
# before install.sh copies anything.
mv "$STAGE/voice" "$STAGE/voice-hold"
assert_install_fails 'voice folder is missing' 'missing voice folder'
mv "$STAGE/voice-hold" "$STAGE/voice"

rm "$STAGE/voice/silero_vad.onnx"
assert_install_fails 'voice folder is incomplete' 'partial voice folder'
assert_install_fails 'missing voice/silero_vad.onnx' 'partial voice folder names the missing file'
cp "$MODELS/silero_vad.onnx" "$STAGE/voice/silero_vad.onnx"

: > "$STAGE/voice/espeak-ng-worker"
assert_install_fails 'voice/espeak-ng-worker is empty (0 bytes)' 'empty worker'
printf 'worker\n' > "$STAGE/voice/espeak-ng-worker"

# Change one byte of the model without changing its size, to test the hash.
python3 - "$STAGE/voice/silero_vad.onnx" <<'PY'
import sys
path = sys.argv[1]
data = bytearray(open(path, "rb").read())
data[0] ^= 0xFF
open(path, "wb").write(data)
PY
assert_install_fails 'voice/silero_vad.onnx failed its SHA-256 check' 'wrong hash model'
cp "$MODELS/silero_vad.onnx" "$STAGE/voice/silero_vad.onnx"

printf 'wrong size\n' > "$STAGE/voice/en-ru-uk.tzf"
assert_install_fails 'voice/en-ru-uk.tzf has the wrong size' 'wrong size model'
cp "$MODELS/en-ru-uk.tzf" "$STAGE/voice/en-ru-uk.tzf"

# A voice path that is a file must also fail before any copy.
mv "$STAGE/voice" "$STAGE/voice-hold"
printf 'not a folder\n' > "$STAGE/voice"
assert_install_fails 'is a file, not a folder' 'voice path is a file'
rm "$STAGE/voice"
mv "$STAGE/voice-hold" "$STAGE/voice"

# 2. A good install copies the programs, notices, launcher and checked voice files.
bash "$STAGE/install.sh" > "$TMP/install.log"
for name in jarvis-settings jarvis-settings-window jarvis-host jarvis-host.bin jarvis-pill-demo desktop-agent; do
  if [[ ! -f "$BIN_DIR/$name" ]]; then echo "install.sh did not copy $BIN_DIR/$name" >&2; exit 1; fi
done
if [[ ! -x "$BIN_DIR/jarvis-host" || ! -x "$BIN_DIR/jarvis-host.bin" ]]; then
  echo "install.sh did not make the host program and launcher executable" >&2
  exit 1
fi
"$BIN_DIR/jarvis-host"
for name in README.txt ECHO-LICENSE ECHO-GATE-LICENSE THIRD_PARTY.md SBOM.md ECHO.md \
  TINYASR-LICENSE ESPEAK-NG-LICENSE SILERO-VAD-LICENSE APACHE-2.0-LICENSE \
  CC-BY-4.0-LICENSE TRANSCRIBE-CPP-LICENSE; do
  if [[ ! -f "$DOC_DIR/$name" ]]; then echo "install.sh did not copy doc $name" >&2; exit 1; fi
done
for name in tinyasr-worker espeak-ng-worker transcribe-worker en-ru-uk.tzf silero_vad.onnx silero-vad-v6.2-F32.gguf; do
  if [[ ! -f "$VOICE_DIR/$name" ]]; then echo "install.sh did not copy voice/$name" >&2; exit 1; fi
done
if [[ -e "$VOICE_DIR/fr-de.tzf" ]]; then echo "install.sh copied a French model" >&2; exit 1; fi
if [[ ! -x "$VOICE_DIR/tinyasr-worker" || ! -x "$VOICE_DIR/espeak-ng-worker" || ! -x "$VOICE_DIR/transcribe-worker" ]]; then
  echo "install.sh did not make the voice workers executable" >&2
  exit 1
fi
for name in en-ru-uk.tzf silero_vad.onnx silero-vad-v6.2-F32.gguf; do
  if [[ "$(sha256_file "$VOICE_DIR/$name")" != "$(sha256_file "$MODELS/$name")" ]]; then
    echo "install.sh copied voice/$name with the wrong hash" >&2
    exit 1
  fi
done
DESKTOP_FILE="$HOME/.local/share/applications/jarvis.desktop"
if [[ ! -f "$DESKTOP_FILE" ]]; then echo "install.sh did not write the desktop entry" >&2; exit 1; fi
if ! grep -qF "Exec=\"$BIN_DIR/jarvis-settings\"" "$DESKTOP_FILE"; then
  echo "desktop entry did not quote the settings path with spaces:" >&2
  cat "$DESKTOP_FILE" >&2
  exit 1
fi

# 3. A repeat install is safe and repairs a damaged installed model.
bash "$STAGE/install.sh" > "$TMP/repeat.log"
printf 'broken copy\n' > "$VOICE_DIR/silero_vad.onnx"
bash "$STAGE/install.sh" > "$TMP/repair.log"
if [[ "$(sha256_file "$VOICE_DIR/silero_vad.onnx")" != "$(sha256_file "$MODELS/silero_vad.onnx")" ]]; then
  echo "install.sh did not replace a damaged installed model" >&2
  exit 1
fi
for name in tinyasr-worker espeak-ng-worker transcribe-worker en-ru-uk.tzf silero_vad.onnx silero-vad-v6.2-F32.gguf; do
  if [[ ! -f "$VOICE_DIR/$name" ]]; then echo "install.sh lost voice/$name on a later run" >&2; exit 1; fi
done
printf 'stray file\n' > "$VOICE_DIR/stray.tmp"

# 4. Uninstall removes programs, launcher, voice files, notices and runtime
# files, and keeps settings, models and any partial download.
mkdir -p "$SETTINGS_DIR/echo" "$MODELS_DIR/engines/llama.cpp/b1" "$DOWNLOADS_DIR"
printf '{"main_brain":"qwen3-0.6b"}\n' > "$SETTINGS_DIR/settings.json"
printf '{"main_brain":"qwen3-0.6b"}\n' > "$SETTINGS_DIR/settings.json.bak"
printf 'secret-key\n' > "$SETTINGS_DIR/llama-api-key.txt"
printf 'runtime\n' > "$SETTINGS_DIR/voice-timers.json"
printf 'window error\n' > "$SETTINGS_DIR/jarvis-window.log"
for file in pill-events.jsonl.1 pill-events.jsonl.2 engine.log.1 engine.log.2 engine-strata.log engine-strata.log.1; do
  printf 'runtime\n' > "$SETTINGS_DIR/$file"
done
printf 'partial download\n' > "$DOWNLOADS_DIR/model-qwen3.part"
printf 'gguf\n' > "$MODELS_DIR/model.gguf"
printf 'engine\n' > "$MODELS_DIR/engines/llama.cpp/b1/llama-server"

bash "$STAGE/uninstall.sh" > "$TMP/uninstall1.log"
for name in jarvis-settings jarvis-settings-window jarvis-host jarvis-host.bin jarvis-pill-demo desktop-agent; do
  if [[ -e "$BIN_DIR/$name" ]]; then echo "uninstall.sh left $BIN_DIR/$name" >&2; exit 1; fi
done
if [[ -e "$VOICE_DIR" ]]; then echo "uninstall.sh left $VOICE_DIR" >&2; exit 1; fi
if [[ -e "$DOC_DIR" ]]; then echo "uninstall.sh left $DOC_DIR" >&2; exit 1; fi
if [[ -e "$DESKTOP_FILE" ]]; then echo "uninstall.sh left $DESKTOP_FILE" >&2; exit 1; fi
for file in voice-timers.json jarvis-window.log pill-events.jsonl.1 pill-events.jsonl.2 engine.log.1 engine.log.2 engine-strata.log engine-strata.log.1; do
  if [[ -e "$SETTINGS_DIR/$file" ]]; then echo "uninstall.sh left $file" >&2; exit 1; fi
done
for path in "$SETTINGS_DIR/settings.json" "$SETTINGS_DIR/settings.json.bak" \
  "$SETTINGS_DIR/llama-api-key.txt" \
  "$MODELS_DIR/model.gguf" "$MODELS_DIR/engines/llama.cpp/b1/llama-server" \
  "$DOWNLOADS_DIR/model-qwen3.part"; do
  if [[ ! -f "$path" ]]; then echo "uninstall.sh removed $path" >&2; exit 1; fi
done
bash "$STAGE/uninstall.sh" > "$TMP/uninstall2.log"
if ! grep -q 'Not installed:' "$TMP/uninstall2.log"; then
  echo "second uninstall.sh run did not say Not installed" >&2
  exit 1
fi
if [[ ! -f "$SETTINGS_DIR/settings.json" || ! -f "$MODELS_DIR/model.gguf" || ! -f "$DOWNLOADS_DIR/model-qwen3.part" ]]; then
  echo "second uninstall.sh removed user data" >&2
  exit 1
fi

echo "install.sh and uninstall.sh passed from $STAGE"
