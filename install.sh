#!/usr/bin/env bash
# Install Jarvis on Linux: copy the release programs (or build them from source),
# put them in ~/.local/bin, copy the checked voice files beside them, and add a
# desktop entry that opens the settings screen.
# Safe to run more than once. It never writes to LyfeOS files.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
BIN_DIR="$HOME/.local/bin"
VOICE_DIR="$BIN_DIR/voice"
APPLICATIONS_DIR="${XDG_DATA_HOME:-$HOME/.local/share}/applications"
DESKTOP_FILE="$APPLICATIONS_DIR/jarvis.desktop"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-${XDG_CACHE_HOME:-$HOME/.cache}/jarvis/build}"

if [[ "$(uname -s)" != "Linux" ]]; then
  echo "install.sh is for Linux. Use install.ps1 on Windows." >&2
  exit 1
fi

# The release zip carries the voice workers (TinyASR, eSpeak NG and the
# transcribe.cpp worker), the English TinyASR model, the Silero VAD ONNX model
# and the Silero VAD GGUF model used by transcribe-worker in voice/. The French
# TinyASR model (fr-de.tzf) is not shipped; speech models are downloaded in
# Settings -> Listening.
VOICE_FILES=(tinyasr-worker espeak-ng-worker transcribe-worker en-ru-uk.tzf silero_vad.onnx silero-vad-v6.2-F32.gguf)
declare -A VOICE_MODEL_HASHES=(
  ["en-ru-uk.tzf"]="78ab8bfdf294829dcc804ec9403283bb9ce4e69483ea59812c49ea5934b7ee69"
  ["silero_vad.onnx"]="f6f4407b41e05e277e7f5cfd9b9ae957b1dfe763c6076a934734c0b448e09b31"
  ["silero-vad-v6.2-F32.gguf"]="0d871a800c420fdd5d1b17a3aea4296d1c39608f0ff4a9295eb76457eb1c88e6"
)
declare -A VOICE_MODEL_SIZES=(
  ["en-ru-uk.tzf"]=38257705
  ["silero_vad.onnx"]=2204103
  ["silero-vad-v6.2-F32.gguf"]=1241056
)

sha256_file() {
  local path="$1"
  if command -v sha256sum >/dev/null 2>&1; then
    sha256sum -- "$path" | awk '{print $1}'
  elif command -v shasum >/dev/null 2>&1; then
    shasum -a 256 -- "$path" | awk '{print $1}'
  else
    echo "sha256sum was not found. Install coreutils and run install.sh again." >&2
    return 1
  fi
}

# A release zip holds the built programs next to this script. A source folder
# does not, so it builds them with Cargo instead. The real host program is
# jarvis-host.bin; jarvis-host in the zip is the small ALSA-checking launcher.
PREBUILT=0
if [[ -f "$ROOT/jarvis-settings" && -f "$ROOT/jarvis-settings-window" && -f "$ROOT/jarvis-host" && -f "$ROOT/jarvis-host.bin" && -f "$ROOT/jarvis-pill-demo" && -f "$ROOT/desktop-agent" ]]; then
  PREBUILT=1
fi

# Check the voice files before copying anything, so an incomplete release
# folder fails with one clear reason and leaves the installed copy untouched.
# This mirrors install.ps1 on Windows.
VOICE_SOURCE="$ROOT/voice"
COPY_VOICE=0
if [[ "$PREBUILT" -eq 1 || -e "$VOICE_SOURCE" ]]; then
  if [[ -f "$VOICE_SOURCE" && ! -d "$VOICE_SOURCE" ]]; then
    echo "The release folder is incomplete: $VOICE_SOURCE is a file, not a folder. Restore the voice folder from the Linux zip and run install.sh again." >&2
    exit 1
  fi
  if [[ ! -d "$VOICE_SOURCE" ]]; then
    echo "The release folder is incomplete: the voice folder is missing at $VOICE_SOURCE. Download the full Linux zip again, or run install.sh from the folder that holds install.sh and voice/." >&2
    exit 1
  fi
  missing=()
  for name in "${VOICE_FILES[@]}"; do
    if [[ ! -f "$VOICE_SOURCE/$name" ]]; then
      missing+=("voice/$name")
    fi
  done
  if (( ${#missing[@]} > 0 )); then
    missing_text="$(printf '%s, ' "${missing[@]}")"
    missing_text="${missing_text%, }"
    echo "The voice folder is incomplete at ${VOICE_SOURCE}: missing ${missing_text}. Download the full Linux zip again, or remove the partial voice folder and run install.sh from the release zip." >&2
    exit 1
  fi
  for name in "${VOICE_FILES[@]}"; do
    from="$VOICE_SOURCE/$name"
    size="$(wc -c < "$from" | tr -d ' ')"
    if [[ "$size" -le 0 ]]; then
      echo "voice/$name is empty (0 bytes). The zip is damaged or incomplete; download the Linux zip again." >&2
      exit 1
    fi
    expected_size="${VOICE_MODEL_SIZES[$name]:-}"
    if [[ -n "$expected_size" && "$size" -ne "$expected_size" ]]; then
      echo "voice/$name has the wrong size ($size bytes; expected $expected_size). The zip is damaged or incomplete; download the Linux zip again." >&2
      exit 1
    fi
    expected_hash="${VOICE_MODEL_HASHES[$name]:-}"
    if [[ -n "$expected_hash" ]]; then
      hash="$(sha256_file "$from")"
      if [[ "$hash" != "$expected_hash" ]]; then
        echo "voice/$name failed its SHA-256 check (got $hash, expected $expected_hash). The zip is damaged or changed; download the Linux zip again." >&2
        exit 1
      fi
    fi
  done
  if [[ -e "$VOICE_DIR" && ! -d "$VOICE_DIR" ]]; then
    echo "$VOICE_DIR exists as a file, not a folder. Remove it and run install.sh again." >&2
    exit 1
  fi
  COPY_VOICE=1
fi

if [[ "$PREBUILT" -eq 0 ]]; then
  if ! command -v cargo >/dev/null 2>&1 && [[ -x "$HOME/.cargo/bin/cargo" ]]; then
    export PATH="$HOME/.cargo/bin:$PATH"
  fi

  if ! command -v cargo >/dev/null 2>&1; then
    cat >&2 <<'EOF'
Rust is not installed, so Jarvis cannot be built yet.

Install Rust with this exact command:

  curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y

Then load Rust into this shell and run install.sh again:

  . "$HOME/.cargo/env"
  ./install.sh

Or download a release zip, which already holds the built programs.
EOF
    exit 1
  fi

  RUST_VERSION="$(rustc --version | awk '{print $2}')"
  RUST_MAJOR="${RUST_VERSION%%.*}"
  RUST_REST="${RUST_VERSION#*.}"
  RUST_MINOR="${RUST_REST%%.*}"
  if [[ "$RUST_MAJOR" -lt 1 || ( "$RUST_MAJOR" -eq 1 && "$RUST_MINOR" -lt 85 ) ]]; then
    echo "Rust 1.85 or newer is needed; found $RUST_VERSION." >&2
    echo "Update it with: rustup update stable" >&2
    exit 1
  fi
fi

install_binary() {
  local binary="$1"
  local built="$2"
  if [[ ! -f "$built" ]]; then
    echo "Program not found: $built" >&2
    exit 1
  fi
  mkdir -p "$BIN_DIR"
  if ! install -m 0755 "$built" "$BIN_DIR/$binary"; then
    echo "Could not install $BIN_DIR/$binary. Close jarvis-host or another JARVIS program using it, check permissions and free disk space, then run install.sh again." >&2
    exit 1
  fi
  echo "  installed $BIN_DIR/$binary"
}

install_host_launcher() {
  local launcher="$1"
  if [[ ! -f "$launcher" ]]; then
    echo "Host launcher not found: $launcher" >&2
    exit 1
  fi
  install_binary "jarvis-host" "$launcher"
}

build_and_install() {
  local manifest="$1"
  local binary="$2"
  echo "Building $binary (release)..."
  cargo build --release --locked --manifest-path "$ROOT/$manifest"
  install_binary "$binary" "$CARGO_TARGET_DIR/release/$binary"
}

if [[ "$PREBUILT" -eq 1 ]]; then
  echo "Installing the prebuilt programs from $ROOT..."
  install_binary "jarvis-settings" "$ROOT/jarvis-settings"
  install_binary "jarvis-settings-window" "$ROOT/jarvis-settings-window"
  install_binary "jarvis-host" "$ROOT/jarvis-host"
  install_binary "jarvis-host.bin" "$ROOT/jarvis-host.bin"
  install_binary "jarvis-pill-demo" "$ROOT/jarvis-pill-demo"
  install_binary "desktop-agent" "$ROOT/desktop-agent"
else
  build_and_install "jarvis/apps/jarvis-settings/Cargo.toml" "jarvis-settings"
  # The native window helper needs WebKitGTK and GTK 3 headers at build time.
  # Without them, install the rest; the settings screen then opens in the browser.
  if command -v pkg-config >/dev/null 2>&1 && pkg-config --exists webkit2gtk-4.1 && pkg-config --exists gtk+-3.0; then
    build_and_install "jarvis/apps/jarvis-window/Cargo.toml" "jarvis-settings-window"
  else
    echo "Note: WebKitGTK development files were not found. The native window helper is skipped;"
    echo "      Jarvis Settings will open in your browser. Install libwebkit2gtk-4.1-dev libgtk-3-dev"
    echo "      and run install.sh again to get the native window."
    rm -f "$BIN_DIR/jarvis-settings-window"
  fi
  # Native audio needs the ALSA development files. Build the real microphone
  # and speaker path when they exist; otherwise keep the console build working.
  if command -v pkg-config >/dev/null 2>&1 && pkg-config --exists alsa; then
    echo "Building jarvis-host (release, native audio)..."
    cargo build --release --locked --manifest-path "$ROOT/jarvis/apps/jarvis-host/Cargo.toml" --features native-audio
  else
    echo "Note: ALSA development files were not found (install libasound2-dev or your distribution's"
    echo "      ALSA development package for microphone and speaker support). Building the console host."
    cargo build --release --locked --manifest-path "$ROOT/jarvis/apps/jarvis-host/Cargo.toml"
  fi
  install_binary "jarvis-host.bin" "$CARGO_TARGET_DIR/release/jarvis-host"
  install_host_launcher "$ROOT/packaging/jarvis-host-launcher.sh"
  build_and_install "jarvis/apps/jarvis-pill/Cargo.toml" "jarvis-pill-demo"
  build_and_install "echo/apps/desktop-agent/Cargo.toml" "desktop-agent"
fi

# The release zip holds the readme and Echo notices beside this script. Keep
# them with the other Jarvis data; uninstall.sh removes them again.
DOC_DIR="${XDG_DATA_HOME:-$HOME/.local/share}/Jarvis/docs"
install_doc() {
  local name="$1"
  shift
  for candidate in "$@"; do
    if [[ -f "$ROOT/$candidate" ]]; then
      mkdir -p "$DOC_DIR"
      install -m 0644 "$ROOT/$candidate" "$DOC_DIR/$name"
      echo "  installed $DOC_DIR/$name"
      return
    fi
  done
}
install_doc README.txt README.txt
install_doc ECHO-LICENSE ECHO-LICENSE echo/ECHO-LICENSE
install_doc ECHO-GATE-LICENSE ECHO-GATE-LICENSE echo/third_party/echo-gate/LICENSE
install_doc THIRD_PARTY.md THIRD_PARTY.md docs/THIRD_PARTY.md
install_doc SBOM.md SBOM.md docs/SBOM.md
install_doc ECHO.md ECHO.md packaging/ECHO.md
install_doc TINYASR-LICENSE TINYASR-LICENSE packaging/licenses/TINYASR-LICENSE
install_doc ESPEAK-NG-LICENSE ESPEAK-NG-LICENSE packaging/licenses/ESPEAK-NG-LICENSE
install_doc SILERO-VAD-LICENSE SILERO-VAD-LICENSE packaging/licenses/SILERO-VAD-LICENSE
install_doc APACHE-2.0-LICENSE APACHE-2.0-LICENSE packaging/licenses/APACHE-2.0-LICENSE
install_doc CC-BY-4.0-LICENSE CC-BY-4.0-LICENSE packaging/licenses/CC-BY-4.0-LICENSE
install_doc TRANSCRIBE-CPP-LICENSE TRANSCRIBE-CPP-LICENSE packaging/licenses/TRANSCRIBE-CPP-LICENSE

# Copy the checked voice files beside the programs so jarvis-host finds them.
if [[ "$COPY_VOICE" -eq 1 ]]; then
  if [[ -e "$VOICE_DIR" && ! -d "$VOICE_DIR" ]]; then
    echo "$VOICE_DIR exists as a file, not a folder. Remove it and run install.sh again." >&2
    exit 1
  fi
  mkdir -p "$VOICE_DIR"
  for name in "${VOICE_FILES[@]}"; do
    from="$VOICE_SOURCE/$name"
    to="$VOICE_DIR/$name"
    mode=0644
    if [[ "$name" == "tinyasr-worker" || "$name" == "espeak-ng-worker" || "$name" == "transcribe-worker" ]]; then
      mode=0755
    fi
    if ! install -m "$mode" "$from" "$to"; then
      echo "Could not copy voice/$name to $to. Close jarvis-host or any voice worker using it, check free disk space and permissions, then run install.sh again." >&2
      exit 1
    fi
    source_size="$(wc -c < "$from" | tr -d ' ')"
    copied_size="$(wc -c < "$to" | tr -d ' ')"
    if [[ "$copied_size" -ne "$source_size" ]]; then
      rm -f -- "$to" 2>/dev/null || true
      echo "voice/$name copied to $to has size $copied_size bytes, expected $source_size. The bad copy was removed; check free disk space and run install.sh again." >&2
      exit 1
    fi
    expected_hash="${VOICE_MODEL_HASHES[$name]:-}"
    if [[ -n "$expected_hash" ]]; then
      hash="$(sha256_file "$to")"
      if [[ "$hash" != "$expected_hash" ]]; then
        rm -f -- "$to" 2>/dev/null || true
        echo "voice/$name copied to $to failed its SHA-256 check (got $hash, expected $expected_hash). The bad copy was removed; run install.sh again." >&2
        exit 1
      fi
    fi
    echo "  installed $to"
  done
else
  echo "Voice files: this source install has no voice folder, so the workers and voice models are not copied. Build them (transcribe-worker needs CMake and a C++ compiler) and pass their paths to jarvis-host, or use the Linux release zip."
fi

# The desktop entry opens the native window; --open stays for browser debugging.
# Quote the path when it has spaces or characters that are special in a desktop
# Exec value, so homes such as "/home/Nate Tester/Jarvis" still launch.
desktop_quote() {
  local value="$1"
  if [[ "$value" == *[[:space:]]* || "$value" == *'"'* || "$value" == *'\\'* || "$value" == *'$'* || "$value" == *'`'* || "$value" == *'%'* ]]; then
    value="${value//%/%%}"
    value="${value//\\/\\\\}"
    value="${value//\"/\\\"}"
    value="${value//\$/\\\$}"
    value="${value//\`/\\\`}"
    printf '"%s"' "$value"
  else
    printf '%s' "$value"
  fi
}
SETTINGS_EXEC="$(desktop_quote "$BIN_DIR/jarvis-settings")"

mkdir -p "$APPLICATIONS_DIR"
cat > "$DESKTOP_FILE" <<EOF
[Desktop Entry]
Type=Application
Version=1.0
Name=Jarvis Settings
Comment=Open Jarvis settings and live Monitor
Exec=$SETTINGS_EXEC
Icon=utilities-system-monitor
Terminal=false
Categories=Utility;System;
StartupNotify=false
EOF
chmod 0644 "$DESKTOP_FILE"
if command -v update-desktop-database >/dev/null 2>&1; then
  update-desktop-database "$APPLICATIONS_DIR" >/dev/null 2>&1 || true
fi
echo "  installed $DESKTOP_FILE"

echo
echo "Jarvis is installed."
echo "Start the settings screen with:"
echo "  $BIN_DIR/jarvis-settings"
echo "  $BIN_DIR/jarvis-settings --open   # browser debugging mode"
echo "Or launch Jarvis Settings from the applications menu."
if [[ "$COPY_VOICE" -eq 1 ]]; then
  echo "Voice files (TinyASR, eSpeak and transcribe.cpp workers, the TinyASR and Silero models;"
  echo "no French TinyASR model) are in $VOICE_DIR."
  echo "Start the voice host with:"
  echo "  $BIN_DIR/jarvis-host run --enabled"
else
  echo "No voice files were copied; the host needs worker and model paths, or use the Linux release zip."
fi
echo "Echo desktop agent is included and OFF by default. Turn on Settings -> Echo,"
echo "pick a brain and download its model, then run:"
echo "  $BIN_DIR/desktop-agent echo"
if [[ ":$PATH:" != *":$BIN_DIR:"* ]]; then
  echo "Note: $BIN_DIR is not in PATH; use the full path above or add ~/.local/bin to PATH."
fi
