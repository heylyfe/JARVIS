Jarvis v0.3.3 for Linux (x64)

Two commands, in a terminal in this folder:

  bash ./install.sh
  "$HOME/.local/bin/jarvis-settings"

The first command copies the programs to ~/.local/bin and adds "Jarvis
Settings" to the applications menu. After that, launch Jarvis Settings from
the applications menu. Run install.sh again to update; it is safe to repeat.

Files in this zip:
  install.sh                  installs the programs from this folder.
  uninstall.sh                removes the programs, menu entry, notices and
                              runtime files; settings and models stay.
  jarvis-settings             Settings launcher; opens a native window.
  jarvis-settings-window      Native settings window (WebKitGTK).
  jarvis-host                 JARVIS console host: runs without ALSA, prints
                              answers in the terminal, and keeps timers, game
                              mode and quiet hours working. mic-test runs a
                              scripted audio check; Windows-only parts are
                              noted in docs.
  jarvis-pill-demo            Wake status pill demo; prints states in terminal.
  desktop-agent               Echo desktop agent (shared brain/engine from
                              Jarvis settings; Echo is off by default).
  ECHO-LICENSE                Echo licence (MIT).
  ECHO-GATE-LICENSE           Vendored echo-gate licence (MIT).
  THIRD_PARTY.md              Licence, model, Echo and voice notes (no Echo or
                              LLM model is shipped; this Linux zip has no voice files).
  ECHO.md                     Short guide for the Echo desktop agent.
  README.txt                  This file.

Jarvis Settings opens a native window with WebKitGTK. If WebKitGTK is missing,
it prints one line and opens the page in your browser instead. Use --open on
jarvis-settings to open the browser directly for debugging.

Echo desktop agent
Echo is off by default. Turn it on in Settings -> Echo, pick a main brain and
download its model, then run:

  ~/.local/bin/desktop-agent serve

It starts from ~/.config/Jarvis/settings.json with no extra flags and uses
the shared main brain, bigger brain (when picked), engine and llama.cpp port
from Jarvis settings. Optional flags: --settings PATH, --config PATH,
--port N. Control endpoint: ~/.config/Jarvis/control-8765.json. History and
macros: ~/.config/Jarvis/echo. See ECHO.md for paths, environment overrides
and what to try.

Voice phrases (same as the Windows README): "set a timer for 20 minutes",
"set a timer for an hour and a half", "remind me at 4 to call mum",
"cancel the timer", "cancel all"; GPU: "what's eating my GPU?",
"how much VRAM is used?"; game mode: "game mode on" and "game mode off";
panic key for Echo: Ctrl+Alt+Shift+E (the global hotkey is Windows-only as
noted in docs).

The Linux host now runs without ALSA (no libasound needed). Start it with:

  "$HOME/.local/bin/jarvis-host" run --enabled

Type commands at the prompt, for example "set a timer for 20 minutes",
"game mode on" and "game mode off". Quiet hours mute spoken answers but keep
the pill notice.

Settings are kept in ~/.config/Jarvis; models and engines are kept in
~/.local/share/Jarvis/models.

To remove the programs, menu entry, notices and runtime files (voice-timers.json,
echo-jobs.json, desktop-agent.json, control-*.json, pill-events.jsonl,
engine.log, a stale empty settings.json.lock and the echo folder; settings.json,
llama-api-key.txt, models and engines stay):
  bash ./uninstall.sh

If a command arrives while the engine is starting or shutting down, the host
waits briefly and then says plainly that the engine is starting instead of
printing raw HTTP 503 JSON.
