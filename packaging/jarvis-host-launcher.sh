#!/bin/sh
# Starts the real jarvis-host program beside this launcher.
# On Linux the real program links to ALSA (libasound). Check the dynamic
# loader first, so a missing libasound gets a clear message and fix hint
# instead of a raw loader error.
here=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
real="$here/jarvis-host.bin"
if [ ! -x "$real" ]; then
  echo "jarvis-host: the program file $real is missing. Run install.sh again with the full Linux release zip." >&2
  exit 2
fi

if [ "$(uname -s)" = "Linux" ] && [ -r "$real" ]; then
  trace=$(LD_TRACE_LOADED_OBJECTS=1 "$real" 2>&1)
  # glibc still exits 0 for a missing library in trace mode; look at the text.
  case "$trace" in
    *libasound*"not found"*)
      cat >&2 <<'EOF'
jarvis-host: the ALSA library (libasound.so.2) is missing, so sound cannot start.
Install it, then run jarvis-host again:
  Debian or Ubuntu: sudo apt install libasound2t64   (older releases: libasound2)
  Fedora:           sudo dnf install alsa-lib
  Arch:             sudo pacman -S alsa-lib
EOF
      exit 1
      ;;
    *"not found"*)
      echo "jarvis-host: a system library needed by $real is missing. Reinstall the Jarvis Linux zip and install your system's missing libraries, then try again." >&2
      exit 1
      ;;
  esac
fi

exec "$real" "$@"
