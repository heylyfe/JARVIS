#!/usr/bin/env bash
# Checks uninstall.sh with a home path that has spaces and non-ASCII letters,
# a running host, a held settings lock, a model download in progress, locked
# files, and a repeat run.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
TMP="$(mktemp -d)"
HOST_PID=""
LOCK_PID=""
cleanup() {
  [[ -n "$HOST_PID" ]] && kill "$HOST_PID" 2>/dev/null || true
  [[ -n "$LOCK_PID" ]] && kill "$LOCK_PID" 2>/dev/null || true
  chmod -R u+w "$TMP" 2>/dev/null || true
  rm -rf "$TMP"
}
trap cleanup EXIT

HOME_DIR="$TMP/Nate Tester/Ünïcode home"
mkdir -p "$HOME_DIR"
export HOME="$HOME_DIR"
unset XDG_CONFIG_HOME XDG_DATA_HOME XDG_CACHE_HOME
BIN_DIR="$HOME/.local/bin"
VOICE_DIR="$BIN_DIR/voice"
SETTINGS_DIR="$HOME/.config/Jarvis"
MODELS_DIR="$HOME/.local/share/Jarvis/models"
ENGINE_DIR="$MODELS_DIR/engines/llama.cpp/b1"
DOC_DIR="$HOME/.local/share/Jarvis/docs"
DESKTOP_FILE="$HOME/.local/share/applications/jarvis.desktop"
DOWNLOADS_DIR="$MODELS_DIR/downloads"

mkdir -p "$BIN_DIR" "$VOICE_DIR" "$SETTINGS_DIR/echo" "$ENGINE_DIR" "$DOC_DIR" \
  "$(dirname "$DESKTOP_FILE")" "$HOME/.cache/jarvis/build" "$DOWNLOADS_DIR"
for binary in jarvis-settings jarvis-settings-window jarvis-host jarvis-host.bin jarvis-pill-demo desktop-agent; do
  printf '#!/bin/sh\n' > "$BIN_DIR/$binary"
  chmod +x "$BIN_DIR/$binary"
done
for name in tinyasr-worker espeak-ng-worker transcribe-worker en-ru-uk.tzf silero_vad.onnx silero-vad-v6.2-F32.gguf stray.tmp; do
  printf 'voice\n' > "$VOICE_DIR/$name"
done
chmod +x "$VOICE_DIR/tinyasr-worker" "$VOICE_DIR/espeak-ng-worker" "$VOICE_DIR/transcribe-worker"
for doc in README.txt ECHO-LICENSE ECHO-GATE-LICENSE THIRD_PARTY.md SBOM.md ECHO.md \
  TINYASR-LICENSE ESPEAK-NG-LICENSE SILERO-VAD-LICENSE APACHE-2.0-LICENSE \
  CC-BY-4.0-LICENSE TRANSCRIBE-CPP-LICENSE; do
  printf 'doc\n' > "$DOC_DIR/$doc"
done
printf '[Desktop Entry]\n' > "$DESKTOP_FILE"
printf 'build\n' > "$HOME/.cache/jarvis/build/out"

# User data, including a model download that is still in progress. uninstall.sh
# must keep all of it.
printf '{"main_brain":"qwen3-0.6b"}\n' > "$SETTINGS_DIR/settings.json"
printf '{"main_brain":"qwen3-0.6b"}\n' > "$SETTINGS_DIR/settings.json.bak"
printf '{ broken\n' > "$SETTINGS_DIR/settings.json.corrupt"
printf 'secret-key\n' > "$SETTINGS_DIR/llama-api-key.txt"
printf 'gguf\n' > "$MODELS_DIR/model.gguf"
printf 'engine\n' > "$ENGINE_DIR/llama-server"
printf 'partial model bytes\n' > "$DOWNLOADS_DIR/model-qwen3-0.6b-Qwen3-0.6B-Q4_K_M.gguf.part"
mkdir -p "$DOWNLOADS_DIR/staging-model-qwen3-q4"
printf 'staged bytes\n' > "$DOWNLOADS_DIR/staging-model-qwen3-q4/model.gguf"

# Runtime files that uninstall.sh must remove.
for file in voice-timers.json echo-jobs.json desktop-agent.json control-8765.json \
  pill-events.jsonl pill-events.jsonl.1 pill-events.jsonl.2 engine.log engine.log.1 engine.log.2 \
  engine-strata.log engine-strata.log.1 engine-strata.log.2 engine-magnitude.log engine-magnitude.log.1 \
  jarvis-window.log; do
  printf '{"runtime":true}\n' > "$SETTINGS_DIR/$file"
done
: > "$SETTINGS_DIR/settings.json.lock"
printf '{}\n' > "$SETTINGS_DIR/echo/history.json"

# Simulate a host that is still running. On Linux removing its program file
# must still work while the process keeps running.
cat > "$BIN_DIR/jarvis-host" <<'EOF'
#!/bin/sh
trap 'exit 0' TERM
while :; do sleep 0.2; done
EOF
chmod +x "$BIN_DIR/jarvis-host"
"$BIN_DIR/jarvis-host" </dev/null >/dev/null 2>&1 &
HOST_PID=$!

# Hold the settings lock like a running host or a settings server with a
# download in progress.
mkfifo "$TMP/lock-go"
( exec 9>"$SETTINGS_DIR/settings.json.lock"; flock 9; echo held > "$TMP/lock-held"; cat "$TMP/lock-go" >/dev/null ) &
LOCK_PID=$!
for _ in $(seq 1 100); do
  [[ -f "$TMP/lock-held" ]] && break
  sleep 0.02
done
if [[ ! -f "$TMP/lock-held" ]]; then
  echo "could not prepare the held lock" >&2
  exit 1
fi

bash "$ROOT/uninstall.sh" > "$TMP/first.log"

for binary in jarvis-settings jarvis-settings-window jarvis-host jarvis-host.bin jarvis-pill-demo desktop-agent; do
  if [[ -e "$BIN_DIR/$binary" || -L "$BIN_DIR/$binary" ]]; then echo "uninstall.sh left $BIN_DIR/$binary" >&2; exit 1; fi
done
if [[ -e "$VOICE_DIR" ]]; then echo "uninstall.sh left $VOICE_DIR" >&2; exit 1; fi
if [[ -e "$DESKTOP_FILE" ]]; then echo "uninstall.sh left $DESKTOP_FILE" >&2; exit 1; fi
if [[ -e "$DOC_DIR" ]]; then echo "uninstall.sh left $DOC_DIR" >&2; exit 1; fi
for file in voice-timers.json echo-jobs.json desktop-agent.json control-8765.json \
  pill-events.jsonl pill-events.jsonl.1 pill-events.jsonl.2 engine.log engine.log.1 engine.log.2 \
  engine-strata.log engine-strata.log.1 engine-strata.log.2 engine-magnitude.log engine-magnitude.log.1 \
  jarvis-window.log; do
  if [[ -e "$SETTINGS_DIR/$file" || -L "$SETTINGS_DIR/$file" ]]; then
    echo "uninstall.sh left $SETTINGS_DIR/$file" >&2
    exit 1
  fi
done
if [[ -e "$SETTINGS_DIR/echo" ]]; then echo "uninstall.sh left $SETTINGS_DIR/echo" >&2; exit 1; fi
if [[ -e "$HOME/.cache/jarvis/build" ]]; then echo "uninstall.sh left the build cache" >&2; exit 1; fi
if [[ ! -e "$SETTINGS_DIR/settings.json.lock" ]]; then
  echo "uninstall.sh removed a settings lock that JARVIS was still holding" >&2
  exit 1
fi
if ! grep -q 'Kept .*settings.json.lock because JARVIS is still using it' "$TMP/first.log"; then
  echo "uninstall.sh did not explain why the held lock was kept" >&2
  exit 1
fi
if ! kill -0 "$HOST_PID" 2>/dev/null; then
  echo "the running host stopped during uninstall, or uninstall removed it wrongly" >&2
  exit 1
fi
if [[ ! -f "$DOWNLOADS_DIR/model-qwen3-0.6b-Qwen3-0.6B-Q4_K_M.gguf.part" ]] || \
  [[ ! -f "$DOWNLOADS_DIR/staging-model-qwen3-q4/model.gguf" ]]; then
  echo "uninstall.sh removed a model download in progress" >&2
  exit 1
fi
left="$(find "$SETTINGS_DIR" -mindepth 1 -maxdepth 1 -printf '%f\n' | sort | tr '\n' ' ')"
if [[ "$left" != "llama-api-key.txt settings.json settings.json.bak settings.json.corrupt settings.json.lock " ]]; then
  echo "uninstall.sh left unexpected settings files: $left" >&2
  exit 1
fi
for path in "$SETTINGS_DIR/settings.json" "$SETTINGS_DIR/settings.json.bak" \
  "$SETTINGS_DIR/settings.json.corrupt" "$SETTINGS_DIR/llama-api-key.txt" \
  "$MODELS_DIR/model.gguf" "$ENGINE_DIR/llama-server"; do
  if [[ ! -f "$path" ]]; then echo "uninstall.sh removed $path" >&2; exit 1; fi
done
if ! grep -q 'Removed .*pill-events.jsonl' "$TMP/first.log"; then
  echo "uninstall.sh did not report removing pill-events.jsonl" >&2
  exit 1
fi

kill "$HOST_PID" 2>/dev/null || true
wait "$HOST_PID" 2>/dev/null || true
HOST_PID=""

# Release the held lock; the next uninstall removes the now-stale lock file.
echo release > "$TMP/lock-go"
wait "$LOCK_PID" 2>/dev/null || true
LOCK_PID=""

bash "$ROOT/uninstall.sh" > "$TMP/second.log"
if [[ -e "$SETTINGS_DIR/settings.json.lock" ]]; then
  echo "second uninstall.sh did not remove the stale lock file" >&2
  exit 1
fi
for path in "$SETTINGS_DIR/settings.json" "$SETTINGS_DIR/llama-api-key.txt" \
  "$MODELS_DIR/model.gguf" "$ENGINE_DIR/llama-server" \
  "$DOWNLOADS_DIR/model-qwen3-0.6b-Qwen3-0.6B-Q4_K_M.gguf.part" \
  "$DOWNLOADS_DIR/staging-model-qwen3-q4/model.gguf"; do
  if [[ ! -f "$path" ]]; then echo "second uninstall.sh removed $path" >&2; exit 1; fi
done

bash "$ROOT/uninstall.sh" > "$TMP/third.log"
if ! grep -q 'Not installed:' "$TMP/third.log"; then
  echo "repeat uninstall.sh run did not say Not installed" >&2
  exit 1
fi

# A folder that cannot be written (a locked file on Linux) must name the
# problem, remove everything else it can, and succeed on the next run.
LOCKED_HOME="$TMP/Locked Home"
export HOME="$LOCKED_HOME"
unset XDG_CONFIG_HOME XDG_DATA_HOME XDG_CACHE_HOME
BIN_DIR="$HOME/.local/bin"
SETTINGS_DIR="$HOME/.config/Jarvis"
DOC_DIR="$HOME/.local/share/Jarvis/docs"
mkdir -p "$BIN_DIR" "$SETTINGS_DIR" "$DOC_DIR"
printf '#!/bin/sh\n' > "$BIN_DIR/jarvis-host"
chmod +x "$BIN_DIR/jarvis-host"
printf 'doc\n' > "$DOC_DIR/README.txt"
printf 'runtime\n' > "$SETTINGS_DIR/voice-timers.json"
chmod 0555 "$BIN_DIR"
set +e
bash "$ROOT/uninstall.sh" > "$TMP/locked.log" 2>&1
locked_status=$?
set -e
chmod 0755 "$BIN_DIR"
if [[ "$locked_status" -eq 0 ]]; then
  echo "uninstall.sh succeeded even though a program file could not be removed" >&2
  exit 1
fi
if ! grep -q 'Could not remove program jarvis-host' "$TMP/locked.log"; then
  echo "uninstall.sh did not explain the locked program file" >&2
  cat "$TMP/locked.log" >&2
  exit 1
fi
if ! grep -q 'Close jarvis-host' "$TMP/locked.log"; then
  echo "uninstall.sh did not give a fix hint for the locked program file" >&2
  exit 1
fi
if [[ -e "$DOC_DIR" ]]; then
  echo "uninstall.sh stopped before removing other items after a locked file" >&2
  exit 1
fi
if [[ -e "$SETTINGS_DIR/voice-timers.json" ]]; then
  echo "uninstall.sh stopped before removing runtime files after a locked file" >&2
  exit 1
fi
bash "$ROOT/uninstall.sh" > "$TMP/unlocked.log"
if [[ -e "$BIN_DIR/jarvis-host" ]]; then
  echo "repeat uninstall.sh did not remove the program after it was unlocked" >&2
  exit 1
fi

echo "uninstall.sh passed: spaces/non-ASCII home, running host, held lock, model download, locked file, repeat run"
