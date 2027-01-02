Jarvis v0.3.13 for Windows (64-bit)

Two commands, in PowerShell in this folder:

  powershell -ExecutionPolicy Bypass -File .\install.ps1
  & "$env:LOCALAPPDATA\Jarvis\jarvis-settings.exe"

The first command copies the programs and notices to %LOCALAPPDATA%\Jarvis
and adds "Jarvis Settings" to the Start menu. After that, open Jarvis Settings
from the Start menu. Run install.ps1 again to update; it is safe to repeat it
from a folder whose path has spaces.

Files in this zip:
  install.ps1                 installs the programs from this folder.
  uninstall.ps1               removes the programs, Start menu shortcut and
                              runtime files; your settings and models stay.
  jarvis-settings.exe         Settings launcher (no console window). Opens the
                              native settings window and tray icon; add
                              --open to use your browser for debugging.
  jarvis-settings-window.exe  Native settings window with the tray icon, run
                              by jarvis-settings.exe. Has Open settings, Start
                              engine, Stop engine, Unload model and Quit.
  jarvis-host.exe             JARVIS voice host: wake pill, timers, GPU
                              answer, game mode and Echo control. Start voice
                              with "jarvis-host.exe run --enabled" plus the four
                              voice paths shown below (see --help). mic-test
                              runs a scripted fake-audio check, not a real
                              microphone.
  jarvis-pill-demo.exe        Wake status pill demo and overlay (on Windows).
  desktop-agent.exe           Echo desktop agent (the shared brain/engine from
                              Jarvis settings; Echo is off by default).
  voice\tinyasr-worker.exe    TinyASR speech recognition worker
                              (GPL-3.0-or-later).
  voice\espeak-ng-worker.exe  eSpeak NG speech synthesis worker
                              (GPL-3.0-or-later).
  voice\transcribe-worker.exe transcribe.cpp speech worker for Cohere, Qwen
                              and Parakeet speech models (MIT runtime).
  voice\en-ru-uk.tzf          TinyASR English model (GPL-3.0-or-later).
  voice\silero_vad.onnx       Silero VAD model for TinyASR (MIT).
  voice\silero-vad-v6.2-F32.gguf  Silero VAD GGUF for transcribe-worker (MIT).
  ECHO-LICENSE                Echo licence (MIT).
  ECHO-GATE-LICENSE           Vendored echo-gate licence (MIT).
  TINYASR-LICENSE             TinyASR worker/model licence (GPL-3.0-or-later).
  ESPEAK-NG-LICENSE           eSpeak NG worker licence (GPL-3.0-or-later).
  SILERO-VAD-LICENSE          Silero VAD licence (MIT).
  APACHE-2.0-LICENSE          Apache-2.0 licence (Cohere and Qwen models).
  CC-BY-4.0-LICENSE           CC-BY-4.0 licence (Parakeet Ultra model).
  TRANSCRIBE-CPP-LICENSE      transcribe.cpp licence (MIT).
  THIRD_PARTY.md              Licence, model, Echo and voice notes (no Echo or
                              LLM model is shipped; the voice model is listed).
  SBOM.md                     Speech stack component and licence list.
  ECHO.md                     Short guide: starting Echo and voice, paths, env.
  README.txt                  This file.

The Linux zip has its own Linux workers and voice files in voice/, and its
jarvis-host uses ALSA for the microphone and speaker; see its README.txt.

Jarvis Settings opens a native window with the LyfeOS look, and a tray icon
with Open settings, Start engine, Stop engine, Unload model and Quit.
Closing the window hides it to the tray; Quit stops a running engine and exits.
Use --open on jarvis-settings.exe to open the page in your browser instead.
Before you close a browser-only server on Windows, click Stop engine in the
page: a forced close cannot run cleanup.

Echo desktop agent
Echo stays OFF until you turn on Settings -> Echo. Pick a main brain and
download its model there, then start the agent:

  & "$env:LOCALAPPDATA\Jarvis\desktop-agent.exe" serve

It starts from the same settings folder as Jarvis (%APPDATA%\Jarvis) with no
extra flags, and uses the main brain, bigger brain (when picked), engine and
llama.cpp port saved in Jarvis settings. It downloads no model and starts no
engine itself. Optional flags: --settings PATH, --config PATH, --port N.
The control endpoint is %APPDATA%\Jarvis\control-8765.json. History and macros
are in %APPDATA%\Jarvis\echo. See ECHO.md for the full short guide and the
optional DESKTOP_AGENT_* / FREEFALL_PORT / ECHO_ENGINE_KEY environment list.

Real voice (microphone and speaker)
The zip includes the TinyASR and eSpeak NG workers and the English TinyASR
model in voice\. install.ps1 copies them to %LOCALAPPDATA%\Jarvis\voice.
Start the host from PowerShell:

  $J = "$env:LOCALAPPDATA\Jarvis"
  & "$J\jarvis-host.exe" run --enabled `
    --tinyasr-worker "$J\voice\tinyasr-worker.exe" `
    --tinyasr-model "$J\voice\en-ru-uk.tzf" `
    --tinyasr-vad "$J\voice\silero_vad.onnx" `
    --espeak-worker "$J\voice\espeak-ng-worker.exe"

Choose the speech-to-text engine in Settings -> Brain -> Listening. Cohere
Transcribe 2 Nano is the default and is downloaded there (about 528 MB); it
listens in English and French. Cohere Transcribe 2, Qwen3-ASR 1.7B, Parakeet
Ultra (English only: it cannot be told which language to expect) and TinyASR
are the other choices. If a chosen model or worker is missing or broken,
JARVIS listens with TinyASR and says so in Settings and in the log. French
speech works through eSpeak NG; French listening with TinyASR needs the
optional fr-de.tzf pack (not in this zip, pass --tinyasr-french-model). The
workers and the TinyASR model are separate GPL-3.0-or-later programs and
model; Silero VAD is MIT; see TINYASR-LICENSE, ESPEAK-NG-LICENSE,
SILERO-VAD-LICENSE, APACHE-2.0-LICENSE, CC-BY-4.0-LICENSE,
TRANSCRIBE-CPP-LICENSE and THIRD_PARTY.md.
The host opens the default microphone when it starts. If the microphone is lost or the
default input changes while listening, the host prints one plain error and keeps
retrying until it is back. Type phrases at the
host console and press Enter to try commands without speaking; q then Enter
quits.

Real voice phrases to try with jarvis-host:
  Timers and reminders:
    "set a timer for 20 minutes"
    "set a timer for an hour and a half"
    "set a timer for half an hour"
    "remind me at 4 to call mum"
    "remind me at 4:30 pm to call mum"
    "remind me at 16:00 to call mum"
    "cancel the timer"
    "cancel all"
    A finished timer says "Timer finished." and a reminder says
    "Reminder: call mum." Timers are saved in %APPDATA%\Jarvis\voice-timers.json,
    fire once after a host restart, and stay silent in quiet hours while the
    pill still shows "Timer finished".
  GPU question:
    "what's eating my GPU?"
    "what is using my graphics card?"
    "how much VRAM is used?"
    Answers come from the live Monitor snapshot; anything unknown is spoken
    as "not reported", and a stopped Monitor says "The monitor is not
    answering." with every field "not reported".
  Game mode:
    "game mode on"        (also "turn game mode on", "start game mode")
    "game mode off"       (also "turn game mode off", "stop game mode")
    Game mode waits/refuses while Echo is working. On stops the managed
    engine and pauses Echo; off starts the engine with saved settings and
    resumes Echo. If the engine will not start, game mode stays on. A command
    sent while the engine is starting or stopping waits briefly; if it is still
    not ready, the host says plainly that the engine is starting.
  Echo panic key:
    Ctrl+Alt+Shift+E

    Stops Echo mouse and keyboard actions at once. It says it does not close
    apps or undo clicks already done. Pressing it twice is safe; with no Echo
    session it says there is nothing to freeze. On Windows the panic key is
    registered by jarvis-host (run it with the worker paths above), and a
    key conflict is reported instead of hidden.
  Echo job card and undo (Settings -> Echo -> Recent long Echo jobs):
    Long Echo jobs (over 30 seconds of actions) leave a short card in
    Settings -> Echo -> Recent long Echo jobs and in %APPDATA%\Jarvis\echo-jobs.json (capped at
    10 jobs and 24 KiB). "Undo last action" takes back only the last action;
    if another window is in front, Echo says "cannot undo this one" and
    changes nothing.

Settings are kept in %APPDATA%\Jarvis; models and engines are kept in
%LOCALAPPDATA%\Jarvis\models.

To remove the programs, Start menu shortcut, notices, the voice folder
(voice\ with the workers and English model) and runtime files
(voice-timers.json, echo-jobs.json, desktop-agent.json, control-*.json,
pill-events.jsonl and .1, engine.log and .1, engine-<id>.log and .1,
jarvis-window.log, a stale settings.json.lock and the echo folder; settings.json with its .bak and
.corrupt backups, llama-api-key.txt, models, engines and partial model
downloads stay). If a JARVIS program is still running, uninstall.ps1 keeps the held
settings.json.lock, names the locked files, removes what it can, and asks you
to close JARVIS and run it again:
  powershell -ExecutionPolicy Bypass -File "$env:LOCALAPPDATA\Jarvis\uninstall.ps1"

No extra DLLs are needed: the programs and voice workers use the static C
runtime, and the
settings page files are built into jarvis-settings.exe. The window uses the
WebView2 Runtime that comes with Windows 10 and 11. jarvis-settings.exe and
jarvis-settings-window.exe are no-console Windows GUI programs.
