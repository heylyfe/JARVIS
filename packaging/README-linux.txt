Jarvis v0.3.13 for Linux (x64)

Two commands, in a terminal in this folder:

  bash ./install.sh
  "$HOME/.local/bin/jarvis-settings"

The first command checks the voice files, copies the programs and voice folder
to ~/.local/bin and docs to ~/.local/share/Jarvis/docs, and adds "Jarvis
Settings" to the applications menu. After that, launch Jarvis Settings from
the applications menu. Run install.sh again to update or repair a damaged
voice file; it is safe to repeat.

Files in this zip:
  install.sh                  installs the programs and voice files.
  uninstall.sh                removes the programs, menu entry, notices, voice
                              folder and runtime files; settings, models and
                              partial downloads stay.
  jarvis-settings             Settings launcher; opens a native window.
  jarvis-settings-window      Native settings window (WebKitGTK).
  jarvis-host                 Launcher for jarvis-host.bin. Checks for the
                              ALSA library and prints a fix hint if it is
                              missing.
  jarvis-host.bin             JARVIS voice host: real microphone and speaker
                              through ALSA (native-audio build), plus wake pill
                              states and typed commands in the console.
  jarvis-pill-demo            Wake status pill demo; prints states in terminal.
  desktop-agent               Echo desktop agent (shared brain/engine from
                              Jarvis settings; Echo is off by default).
  voice/tinyasr-worker        TinyASR speech recognition worker
                              (GPL-3.0-or-later).
  voice/espeak-ng-worker      eSpeak NG speech synthesis worker
                              (GPL-3.0-or-later).
  voice/transcribe-worker     transcribe.cpp speech worker for Cohere, Qwen
                              and Parakeet speech models (MIT runtime).
  voice/en-ru-uk.tzf          TinyASR English model (GPL-3.0-or-later).
  voice/silero_vad.onnx       Silero VAD model for TinyASR (MIT).
  voice/silero-vad-v6.2-F32.gguf  Silero VAD GGUF for transcribe-worker (MIT).
  ECHO-LICENSE                Echo licence (MIT), and Apache-2.0 for parts
                              of its Linux version.
  ECHO-GATE-LICENSE           Vendored echo-gate licence (MIT).
  TINYASR-LICENSE             TinyASR worker/model licence (GPL-3.0-or-later).
  ESPEAK-NG-LICENSE           eSpeak NG worker licence (GPL-3.0-or-later).
  SILERO-VAD-LICENSE          Silero VAD licence (MIT).
  APACHE-2.0-LICENSE          Apache-2.0 licence (Cohere and Qwen models).
  CC-BY-4.0-LICENSE           CC-BY-4.0 licence (Parakeet Ultra model).
  TRANSCRIBE-CPP-LICENSE      transcribe.cpp licence (MIT).
  THIRD_PARTY.md              Licence, model, Echo and voice notes (no Echo or
                              LLM model is shipped; the voice models are listed).
  SBOM.md                     Speech stack component and licence list.
  ECHO.md                     Short guide for the Echo desktop agent.
  README.txt                  This file.

Choose the speech-to-text engine in Settings -> Brain -> Listening. Cohere
Transcribe 2 Nano is the default and is downloaded there (about 528 MB); it
listens in English and French. Cohere Transcribe 2, Qwen3-ASR 1.7B, Parakeet
Ultra (English only: it cannot be told which language to expect) and TinyASR
are the other choices. If a chosen model or worker is missing or broken,
JARVIS listens with TinyASR and says so in Settings and in the log. TinyASR
speaks French through eSpeak NG; French listening with TinyASR needs the
optional fr-de.tzf pack (not in this zip, pass --tinyasr-french-model).

Jarvis Settings opens a native window with WebKitGTK. If WebKitGTK is missing,
it prints one line and opens the page in your browser instead. Use --open on
jarvis-settings to open the browser directly for debugging. With --open (or
the browser fallback), Ctrl+C or a plain kill stops the settings server and
any engine it started. Closing the native window also stops running engines.

Real voice on Linux (microphone and speaker)
The Linux zip includes the Linux voice workers and models in voice/
and installs them to ~/.local/bin/voice. jarvis-host run --enabled uses the
default microphone and speaker through ALSA (PipeWire/PulseAudio ALSA
compatibility works too). It needs the ALSA runtime library libasound.so.2:
on Debian or Ubuntu run "sudo apt install libasound2t64" (older releases:
libasound2); on Fedora "sudo dnf install alsa-lib"; on Arch "sudo pacman -S
alsa-lib". The jarvis-host launcher prints these hints if libasound is missing.

Start the voice host with:

  "$HOME/.local/bin/jarvis-host" run --enabled

It finds the voice workers and models in ~/.local/bin/voice automatically. Push-to-talk is
on by default: press Enter in the host console to start listening, speak, and
press Enter again to stop. Type a Core command and press Enter to send it as
text instead; q then Enter quits. For wake word mode, pass one or more
reference WAV clips of the wake word (0.2 to 3 seconds each, 16 kHz mono):

  "$HOME/.local/bin/jarvis-host" run --enabled --wake-ref /path/to/jarvis.wav

The wake pill overlay and the global push-to-talk hotkey are Windows-only on
Linux; pill states and the microphone level print in the terminal.

If no microphone or speaker is found, the host stops with a plain message and
a fix hint (check 'arecord -l' or 'aplay -l', and 'alsamixer'), not a raw ALSA
crash. If the microphone is lost or the default input changes while listening,
the host prints one plain error and keeps retrying until the device is back. If libasound is missing, the launcher names the package to install.
The host waits only a few seconds for an engine that is starting or stopping,
then says plainly that the engine is starting; it never prints raw HTTP 503
JSON.

Voice phrases: "set a timer for 20 minutes", "set a timer for an hour and a
half", "set a timer for half an hour", "remind me at 4 to call mum", "remind
me at 4:30 pm to call mum", "cancel the timer", "cancel all"; GPU: "what's
eating my GPU?", "how much VRAM is used?" (answers from the local Monitor;
unknown values are spoken as "not reported"); game mode: "game mode on" and
"game mode off"; any question goes to the local engine. Timers are saved in
~/.config/Jarvis/voice-timers.json. Quiet hours mute spoken answers but keep
the pill notice.

Echo desktop agent
Echo is off by default. Turn it on in Settings -> Echo, pick a main brain and
download its model, then run:

  ~/.local/bin/desktop-agent echo

It works on KDE Plasma and on X11 desktops such as XFCE.

It starts from ~/.config/Jarvis/settings.json with no extra flags and uses
the shared main brain, bigger brain (when picked), engine and llama.cpp port
from Jarvis settings. Optional flags: --settings PATH, --config PATH,
--port N. Control endpoint: ~/.config/Jarvis/control-8765.json. History and
macros: ~/.config/Jarvis/echo. See ECHO.md for paths, environment overrides
and what to try.

Settings are kept in ~/.config/Jarvis; models and engines are kept in
~/.local/share/Jarvis/models.

To remove the programs, launcher, voice folder, menu entry, notices and
runtime files (voice-timers.json, echo-jobs.json, desktop-agent.json,
control-*.json, pill-events.jsonl and .1, engine.log, engine.log.1,
engine-<id>.log and .1, jarvis-window.log, a stale settings.json.lock and the
echo folder;
settings.json with its .bak and .corrupt backups, llama-api-key.txt, models,
engines and any partial downloads stay):
  bash ./uninstall.sh

A settings.json.lock still held by a running JARVIS program is kept, and
uninstall.sh asks you to close JARVIS and run it again. If a file cannot be
removed, uninstall.sh names it, removes what it can, and exits with a clear
hint to close JARVIS and retry.
