#!/usr/bin/env bash
# Install Jarvis on Linux: build release binaries, copy them to ~/.local/bin,
# and add a desktop entry that opens the settings screen.
# Safe to run more than once. It never writes to LyfeOS files.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
BIN_DIR="$HOME/.local/bin"
APPLICATIONS_DIR="${XDG_DATA_HOME:-$HOME/.local/share}/applications"
DESKTOP_FILE="$APPLICATIONS_DIR/jarvis.desktop"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-${XDG_CACHE_HOME:-$HOME/.cache}/jarvis/build}"

if [[ "$(uname -s)" != "Linux" ]]; then
  echo "install.sh is for Linux. Use install.ps1 on Windows." >&2
  exit 1
fi

# A release zip holds the built programs next to this script. A source folder
# does not, so it builds them with Cargo instead.
PREBUILT=0
if [[ -f "$ROOT/jarvis-settings" && -f "$ROOT/jarvis-settings-window" && -f "$ROOT/jarvis-host" && -f "$ROOT/jarvis-pill-demo" && -f "$ROOT/desktop-agent" ]]; then
  PREBUILT=1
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
  install -m 0755 "$built" "$BIN_DIR/$binary"
  echo "  installed $BIN_DIR/$binary"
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
  build_and_install "jarvis/apps/jarvis-host/Cargo.toml" "jarvis-host"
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
install_doc ECHO.md ECHO.md packaging/ECHO.md

# The desktop entry opens the native window; --open stays for browser debugging.
if [[ "$BIN_DIR" == *" "* ]]; then
  EXEC_LINE="\"$BIN_DIR/jarvis-settings\""
else
  EXEC_LINE="$BIN_DIR/jarvis-settings"
fi

mkdir -p "$APPLICATIONS_DIR"
cat > "$DESKTOP_FILE" <<EOF
[Desktop Entry]
Type=Application
Version=1.0
Name=Jarvis Settings
Comment=Open Jarvis settings and live Monitor
Exec=$EXEC_LINE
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
echo "Echo desktop agent is included and OFF by default. Turn on Settings -> Echo,"
echo "pick a brain and download its model, then run:"
echo "  $BIN_DIR/desktop-agent serve"
if [[ ":$PATH:" != *":$BIN_DIR:"* ]]; then
  echo "Note: $BIN_DIR is not in PATH; use the full path above or add ~/.local/bin to PATH."
fi
