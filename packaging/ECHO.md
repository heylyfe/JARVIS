Echo desktop agent in Jarvis (short guide)

Echo is a separate on/off switch in Jarvis Settings, and it is OFF by default.
Until you turn on Settings -> Echo, desktop-agent.exe stops with:
  Echo is off. Turn it on in Jarvis Settings -> Echo.

Turn Echo on, pick a main brain and download its model in Jarvis Settings,
then start the agent from PowerShell in the install folder:

  & "$env:LOCALAPPDATA\Jarvis\desktop-agent.exe" serve

No settings flag is needed. By default the agent starts from the same folder
as Jarvis, %APPDATA%\Jarvis, and uses the shared brain and engine from Jarvis
settings: the main brain (and the bigger brain when picked) on the llama.cpp
port saved in settings.json. It downloads no model and starts no engine of
its own. Keep Jarvis Settings open or its engine running so the brain answers.
Use --settings PATH only for a different Jarvis settings file, and --config
PATH only for an optional desktop-agent.json (default beside settings.json).
Use --port N or FREEFALL_PORT for another session/control port (default 8765).
Stop the agent with Ctrl+C.

Files in %APPDATA%\Jarvis:
  settings.json          shared Jarvis settings, including the Echo switch
  desktop-agent.json     optional planner config (not required with Jarvis)
  control-8765.json      loopback control endpoint while the agent runs
  echo\history.json      local Echo task history (last 20)
  echo\macros.json       saved Echo macros
  voice-timers.json      voice timers and reminders (host)
  echo-jobs.json         Echo long-job cards (Settings -> Echo jobs)
On Linux the same files are in ~/.config/Jarvis (agent: ~/.local/bin/desktop-agent).

Environment overrides (all optional):
  DESKTOP_AGENT_CONFIG, DESKTOP_AGENT_PLANNER, DESKTOP_AGENT_LLAMA_URL,
  DESKTOP_AGENT_LLAMA_MODEL, DESKTOP_AGENT_VISION_URL,
  DESKTOP_AGENT_VISION_MODEL, DESKTOP_AGENT_TIMEOUT_MS,
  DESKTOP_AGENT_SEND_SCREENSHOTS, DESKTOP_AGENT_STATE_DIR,
  FREEFALL_PORT, ECHO_ENGINE_KEY.
Keys belong in environment variables, never in a file or in Git.

What you can try:
  - Ctrl+Alt+Shift+E stops Echo mouse and keyboard actions at once (panic key).
    It says it does not close apps or undo clicks already done. Pressing it
    twice is safe. With no Echo session it says there is nothing to freeze.
  - Echo pauses while game mode is on (game mode on / game mode off by voice).
  - Long Echo jobs (over 30 seconds of actions) write a short card in
    Settings -> Echo -> Recent long Echo jobs. Undo last action takes back only the last action,
    and refuses with "cannot undo this one" when another window is in front.
  - First use of Drive asks for confirmation; Guide only points and tells you.

Licences and notices are in ECHO-LICENSE (Echo, MIT), ECHO-GATE-LICENSE
(vendored echo-gate, MIT) and THIRD_PARTY.md (including the Apache-2.0 notes
for Echo models; no model is shipped in this zip).
