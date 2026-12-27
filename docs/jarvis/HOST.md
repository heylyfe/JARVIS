# JARVIS host and owner verification

## Status and boundaries

`apps/jarvis-host` is a small per-user process joining Voice, the deterministic default JARVIS Core, the wake pill, and Resource Engine. Resource Engine runs as an in-process `PolicyEngine` fed by `WindowsSensorSource`; this is not an external engine IPC service. It does not install a service, autostart, elevate, write the registry, or change system policy. **Nothing has run on Windows or with a real microphone.** All owner steps below are **UNRUN**. Linux evidence uses fake audio, fake launchers, fake TTS, fake hotkey backends, fake presence/sensors, and scripted worker processes only.

The host is off unless `run --enabled` is explicitly supplied. `mic-test` is also explicit and uses only scripted audio. Live mode requires Windows and the `native-audio` feature. An LLM runs only when you pass the `--llama-...` options, see [Quick answers, LFM 3 and Peter's voice](#quick-answers-lfm-3-and-peters-voice). App launching is enabled only for the exact files in the fixed table below, and every launch still requires Core confirmation.

## Runtime defaults

- Push-to-talk unless one or more `--wake-ref WAV` files are supplied.
- Global push-to-talk hotkey `Ctrl+Alt+J` from `jarvis.host.push_to_talk_hotkey`; Enter remains a console fallback. Wake-word mode and `mic-test` do not register a global hotkey.
- TinyASR `finished_recording`, 2 threads, beam 4, in one worker (`--serve`) that keeps its model loaded and rests while a game or full-screen app is in front; Pocket TTS when set up, else eSpeak NG one-shot synthesis.
- Note vault: `%USERPROFILE%\Documents\LyfeOS Notes`, or the explicit `--vault-root DIR`; lookup is lazy and read-only.
- ASR/TTS process timeout: 30 seconds. One fresh-process retry after an ASR/TTS crash or disconnect; no retry after timeout or cancellation.
- Resource Engine poll: 1 second. Windows presence poll: 200 ms.
- Initial/sensor-error pill state: suppressed. After an error, two fresh samples are required before unsuppressing.
- `jarvis.pill.enabled=true`, `show_over_fullscreen=false`, and `reduced_motion=false` unless the per-user Settings file says otherwise.
- Games in the usual folders (`apps/resource-engine/src/games.rs`) are known. `--game-allowlist` adds games from other places, and is empty by default. When [Session](../session/DESIGN.md) runs, its gaming state and the Game mode switch count too. Windows full-screen/presence suppression still applies.
- `q` then Enter, or stdin EOF, cancels Voice and Core, joins the Voice thread, hides the overlay, and exits. Active one-shot workers receive the existing process-tree cancellation. Apps already launched by the owner-confirmed commands are not closed by host shutdown.

## Quick answers, LFM 3 and Peter's voice

What you say goes to the first of these that knows it:

1. **JARVIS itself**, at once and without a model: the time and date (also "in Tokyo"), sums, percentages, unit conversions, coin and dice, greetings, and "pause", "play", "next song", "previous song" through Windows' own media controls. English and French, in `src/quick_answers.rs` and `src/media_control.rs`. It also knows:
   - **Timers, alarms and reminders** (`src/timers.rs`): "set a timer for 10 minutes", "remind me to call Sam at 5 PM", "wake me up at 7", "how much time is left", "cancel the timer", the stopwatch. They go into Clock's own `clock.json`, which an open Clock reads again every second, and to Windows, which rings them with Clock closed. Only today and tomorrow. JARVIS always says the time it understood, and asks for a time instead of guessing.
   - **The weather** (`src/weather.rs`): "what's the weather", "weather tomorrow", "do I need an umbrella", "weather in Lyon". Same source (Open-Meteo, credited in the Weather app) and city as the Weather app. The city's place, or the city name you say, goes to Open-Meteo.
   - **The PC** (`src/pc_control.rs`): "lock my PC", "put the PC to sleep" (after 5 seconds), and the five performance modes, such as "gaming mode" and "back to normal mode". Modes need [Session](../session/DESIGN.md).
   - **Volume and sound output** (`src/sound_control.rs`): "volume 30 percent", "mets le volume à 30", "switch to headphones", "play the sound on (device name)". An app that uses a separate device for calls keeps it.
2. **Echo's command library**, see [voice control](../desktop-agent/VOICE-CONTROL.md). Without hands-on control, JARVIS tells you to say "Echo" first.
3. **LFM 3**, for the rest. The first sentence is spoken while the model still writes the next one. After "summon Gemma", Gemma 4 answers instead, see [Summon Gemma](#summon-gemma).

**LFM 3 stays loaded and rests by itself.** It loads and warms up when the host starts. It is unloaded whenever Resource Engine reports anything but Normal (a game, a heavy app, low memory, away), and loads again when the PC is free. While it rests, 1 and 2 still work, and JARVIS says that it is resting for the rest. The check runs in `src/model_keeper.rs`. What JARVIS's own engines hold (LFM 3, whether the host or Jarvis Settings started it, plus Pocket TTS, TinyASR and eSpeak) does not count as used memory, or loading them on a PC with about 3 GB free would unload them again at once (`src/own_memory.rs`). Under 512 MB free or over 95 % committed it counts. The host prints one line when they leave memory, with the reason, and one when they load again.

A desktop task that LFM 3 chose itself always asks first, also with hands-on control.

### Summon Gemma

Say **"summon Gemma"** ("invoque Gemma") and the bigger model takes over the conversation. Gemma sees what was said before. Say **"back to LFM"** or "goodbye Gemma" ("retour à LFM", "au revoir Gemma") to end it. Code: `src/gemma.rs`.

- **You see who listens:** the pill gets a gold edge, gold signs and the name "Gemma". See [the pill](WAKE-PILL.md#a-guest-such-as-gemma).
- **Which model:** the "Bigger model" picked in Settings, JARVIS, "AI models". Its name must contain "gemma" and it must run on this PC. Setup: [Gemma 4 12B in Magnitude](../desktop-agent/VOICE-CONTROL.md#gemma-4-12b-in-magnitude-as-the-bigger-brain).
- **Gemma only talks.** Instant answers, app commands, "Echo, ..." and all questions before risky steps work as before, without it. Gemma has no tools and does not see the screen.
- **Gemma leaves by itself** after 5 quiet minutes, when a game starts or the PC needs its memory, and when JARVIS stops. JARVIS then asks the engine to free the model's memory, as Echo does after a long task.
- **If Gemma can't come,** JARVIS says why and stays: not set up, engine closed, not downloaded, no memory now, or not loaded within 55 seconds. The first load in Magnitude tunes itself for minutes, so press Load there once before.
- Both speak with the same voice. LFM 3 stays loaded, so going back takes no time.

**Tried here** with the real Gemma 4 12B file in llama.cpp, on a 4-core Linux processor and with typed words: Gemma remembered a cat's name that was only told to LFM, and asked for "Echo" when told to tidy the desktop. **Not tried:** Windows, a microphone, the Radeon, its speed and memory with both models loaded, real Magnitude in this path, and a French answer.

**Set up LFM 3.** You need a `llama-server.exe` (Vulkan build for the Radeon), the LFM 3 GGUF file, and a text file with a key you make up. Add to the live command below:

```powershell
  --llama-server $LlamaServer --llama-model $Lfm3 --llama-key $LlamaKeyFile --llama-gpu Vulkan0
```

`llama-server.exe --list-devices` prints the name for `--llama-gpu`; the 9600X has a small graphics chip too, so pick the RX 9060 XT. Without `--llama-gpu` the model runs on the processor. If the graphics card fails, or its memory cannot be measured, it falls back to the processor. The context is 8192 tokens, because the host's own instructions took about 4,500 with our small test model.

**DFlash2, off by default.** [DFlash2](https://huggingface.co/LiquidAI/LFM3-1.7B-DFlash2-GGUF) is a small second model that guesses the next words, and LFM 3 checks them in one go. To use it:

1. Put `LFM3-1.7B-DFlash2-Q4_K_M.gguf` (206 MB) in the same folder as LFM 3. JARVIS does not download it.
2. Use llama.cpp 1.2.0 or newer. Version 0.9.0 refuses it.
3. Turn on Settings, JARVIS, AI models, "DFlash2 for LFM 3", and start JARVIS again.

It only runs on the graphics card (`--llama-gpu`). If it fails to start, JARVIS says so and goes on without it. Liquid AI reports 3.4 times the speed on an Apple M5 Max with its own program. llama.cpp checks one row of guesses instead of a tree, so expect less.

Measured here with LFM 3 Q4_K_M and llama.cpp 1.2.0 on a 4-core Linux processor, without any graphics card:

| | Without | With DFlash2 |
|---|---|---|
| Six answers, tokens a second | 18.3 | 10.8 (16.9 with 3 guesses instead of 15) |
| Echo's practice commands right | 65 of 70 | 64 of 70 |
| Extra memory set aside, 8192 tokens of context | | 434 MiB: 196 for the file, 238 for its work |

So a processor gets slower, which is why JARVIS leaves it out there. In ordinary text about 1 to 4 guessed words in a row were right; in JARVIS's own answer format fewer than one. **Not measured:** the Radeon. Compare with the switch on and off before you keep it.

Echo uses the llama-server that you start yourself. To try it there too, add `-md PATH\LFM3-1.7B-DFlash2-Q4_K_M.gguf --spec-type draft-dflash2 --spec-draft-n-max 15 --spec-draft-n-ubatch 64` to its command.

**Newer engines.** When JARVIS starts, it looks in the background for a newer llama.cpp, Strata and Unsloth, and shows one Windows notification if there is one, at most once a week. It never downloads or installs anything, and says nothing without internet. Turn it off with "Look for newer AI engines" in Settings.

| Engine | Your version | The newest |
|---|---|---|
| llama.cpp | `llama-server --version`, of the one in `--llama-server` | GitHub's latest release (the numbered ones such as 1.2.0, not the daily builds) |
| Strata | the app list of Windows | GitHub's latest release |
| Unsloth Studio | the name of a folder in `.unsloth\studio`; nothing in it is opened | PyPI |

An engine that is not found is skipped. Radiance is not checked: it is Linux only. GitHub and PyPI see your internet address, as with any website, and nothing else about you.

**Set up Peter's voice.** Build Pocket TTS 4.0.1 from [its repository](https://github.com/kyutai-labs/pocket-tts) (folder `rust`, needs CMake and a C++ compiler). Then download its models once, about 1 GB:

```powershell
$env:HF_HOME = 'D:\LyfeOS\voice'
pocket-tts.exe generate --language english --voice peter_yearsley --text "Hello."
pocket-tts.exe generate --language french --voice peter_yearsley --text "Bonjour."
```

Add `--pocket-tts PATH\pocket-tts.exe --pocket-home D:\LyfeOS\voice` to the live command. The host then keeps it running with its internet downloads off, one language in memory at a time. eSpeak speaks when Pocket TTS is missing, and while the PC needs its memory. Its local port has no key: another program on this PC could ask it to make speech, and nothing else.

Measured on a 4-core Linux machine, from request to the full sound: "On it." 0.3 s, a French sentence 0.5 s, 1.3 to 1.4 s when the language has to load first. Memory: about 0.5 to 0.7 GB.

| Component | Version | Licence | Obligation |
|---|---|---|---|
| [Pocket TTS](https://github.com/kyutai-labs/pocket-tts) program | 4.0.1 | MIT | Keep the notice |
| [Pocket TTS models](https://huggingface.co/kyutai/pocket-tts-without-voice-cloning) | downloaded 2026-12-23 | CC BY 4.0 | Credit Kyutai |
| [LFM3-1.7B-DFlash2-GGUF](https://huggingface.co/LiquidAI/LFM3-1.7B-DFlash2-GGUF) (optional) | revision d061c25, 2026-12-21 | LFM Open License 1.0 | Same terms as LFM 3 |
| [Peter Yearsley's voice](https://huggingface.co/kyutai/tts-voices) (`voice-zero/peter_yearsley.wav`, from LibriVox) | downloaded 2026-12-23 | CC0 | None |

None of it is in Git or linked into the host. Chosen because it runs on the processor without Python, speaks English and French, and Marie picked this voice.

**Not checked:** Windows, the Radeon, a real microphone, and any of this with the real LFM 3 file. With a real `llama-server` and a tiny random model, the instructions and the answer format were accepted, but such a model cannot give a real answer.

## Voice commands for apps

| Exact spoken phrase, case-insensitive | Current-user app | Action boundary |
| --- | --- | --- |
| `open notepad`, `launch notepad` | `%SystemRoot%\System32\notepad.exe` | Opens Notepad only after confirmation |
| `take a screenshot`, `take screenshot`, `open snipping tool` | `%SystemRoot%\System32\SnippingTool.exe` | Opens Snipping Tool only after confirmation; does not automatically capture or save an image |
| `open sketch`, `launch sketch` | `%LOCALAPPDATA%\Programs\LyfeOS\sketch\launch.exe` | Opens the owner-confirmed Setup `sketch` target only after confirmation |
| `open media`, `launch media`, `play music` | `%LOCALAPPDATA%\Programs\LyfeOS\media\launch.exe` | Opens Media only after confirmation; does not select or play a track |
| `open launcher`, `launch launcher` | `%LOCALAPPDATA%\Programs\LyfeOS\launcher\launch.exe` | Starts Launcher only after confirmation; its normal hidden/hotkey behavior still applies |

Extra whitespace is ignored, but other phrases are not aliases. Startup resolves and canonicalizes the two system paths and each per-user Setup launcher that exists. Missing Sketch/Media/Launcher launchers are skipped and do not prevent startup. Core allowlists only the exact canonical files that were found, so this table does not authorize arbitrary `open PATH` requests. No Sketch app or component definition exists in this repository. The owner confirmed `sketch` as the Setup component ID for this command, but that stable launcher and its actual behavior remain unverified owner-test items.

The existing Core `NativeLauncher` uses `ShellExecuteW` in the current user's session without elevation. Its receipt explicitly leaves window state, playback, and capture success unverified. Say `confirm` or `deny` while one action is pending. Typed `:confirm ID` and `:deny ID` commands use the same Core adapter and Voice speech queue. A wrong ID does not execute the action.

## Desktop Agent voice tasks

The explicit phrase `Echo, open my inbox` uses the same wake-word or push-to-talk pipeline and routes to a Core `desktop_agent` tool. Core confirmation is required before any task starts. The host then uses the existing token-authenticated Desktop Agent control wire in **Guide** mode. Exception: with `echo.voice_drive` on and the talk key in use, the task starts at once in Drive, see [voice control](../desktop-agent/VOICE-CONTROL.md). The receipt is asynchronous and unverified until the host polls a terminal status.

The pill maps Thinking to Acting while the task runs, then Done or cancelled. While a task waits for you (a step of a walkthrough, or a message to read), the pill makes room for Echo's own card. While a task runs, "stop" also works without the talk key: see [voice control](../desktop-agent/VOICE-CONTROL.md#stop-without-the-key). `cancel`, `stop`, a cancellation event, a new wake, and host shutdown request stop. Echo's separate safety-gate Confirm/Deny prompts are never auto-approved. The endpoint defaults to `%APPDATA%\Jarvis\control-8765.json`, with `FREEFALL_PORT` as the existing port override. See [Desktop Agent phases 4 and 5 owner steps](../desktop-agent/OWNER-TEST.md#optional-phase-5-voice-through-the-existing-jarvis-host) for the PC checklist. Nothing ran on Windows or with a real microphone.

## Read a Notepad note aloud

Use `read my note NAME aloud` or `read my note aloud NAME`. `NAME` is a case-insensitive Markdown file stem—the part before `.md` or `.markdown` on disk. Do not include the extension; `NAME` is not a path, title search, or fuzzy match. For example, `Shopping.md` is read with `read my note shopping aloud`. Hidden files/directories and symlinks are skipped. Missing names, duplicate stems, invalid UTF-8, empty notes, and read failures produce spoken errors; duplicates are never resolved arbitrarily.

The host intercepts this command before Core, reads the file directly, and sends `Reading note NAME. ...` to the same Voice speech queue and separate local eSpeak worker used for other responses. Note contents do not enter Core history or an LLM. The explicit command is the consent, so no app-launch confirmation is required. Notepad is not opened, and its write-capable `Vault::open` index/cache path is not used. The host creates no vault files, cache files, or directories.

Whitespace is collapsed for speech; Markdown is not rendered. Non-whitespace control characters are rejected. The scan stops with an error after 4,096 entries or 32 directory levels. A matched note is limited to 64 KiB and 7,000 characters after whitespace normalization, leaving room for the prefix under the existing 8,000-character TTS limit. Custom vaults use `--vault-root DIR`; Notepad currently has no persisted custom-vault-root setting for the host to reuse.

## Push-to-talk hotkey and conflicts

The setting requires at least two modifiers, including Ctrl or Alt, and exactly one supported letter, number, function key, or named navigation/editing key. Modifiers may be written as `Ctrl`/`Control`, `Alt`, `Shift`, and `Win`/`Windows`/`Super`/`Meta`. The normalized form orders them as Ctrl, Alt, Shift, Win.

Live startup fails closed for:

1. Malformed or ambiguous values, duplicate modifiers, multiple non-modifier keys, or fewer than two modifiers.
2. A conflict with the actual configured `clipboard.hotkey`, or the default `Ctrl+Alt+V` when Clipboard has no override.
3. A conflict with the actual configured `screenshot.hotkey` or Screenshot's default when it has no override.
4. Search's reserved `Alt+Space` and `Ctrl+Alt+Space` shortcuts.
5. A Windows `RegisterHotKey` failure, including a conflict with another application. The error includes the normalized hotkey and OS error; the host never silently substitutes another shortcut.

A press starts push-to-talk. Releasing the non-modifier key or any required modifier ends it. Duplicate press/release notifications are ignored. Scripted tests use `NoopHotkey` or a fake backend and never register a global shortcut.

## Owner steps (Marie's PC) — UNRUN

Use this PR branch. Run the visual, hotkey, app-launch, note-reading, and real-audio steps only when you intentionally want an overlay, global shortcut, visible app, and microphone/speaker/worker access on your desktop. No model or worker download is part of these steps.

### 1. Build and test

Open PowerShell at the repo root:

```powershell
cd apps\jarvis-host
cargo test --locked -- --test-threads=1
cargo run --locked --bin jarvis-host
```

Expected on Windows: **55 passed**, 1 ignored: 9 unit, 7 app-command, 5 CLI, 9 Desktop Agent voice, 1 risky-line, 8 hands-on, 6 host, 4 hotkey, 3 model and 3 note-command tests. The Linux run has **57 passed**: the same plus 1 Unix-only worker test and 1 Linux-only no-registration test. The no-argument command prints `jarvis-host is off by default; no audio or workers were started.` and exits without opening audio, registering a hotkey, or starting workers.

On Windows, also run:

```powershell
cargo test --locked --features native-audio -- --test-threads=1
```

Expected: the same **55 passed** on Windows. These tests still use fake audio, fake launchers, fake TTS, fake hotkeys, and fake Desktop Agent/capture/UIA/input backends; this command does not test a physical microphone, real app launch, real eSpeak synthesis, global registration, a real model, or a real desktop. Windows crash recovery is not verified by the Unix-only process fixtures.

Optional shared-settings check from `apps\settings`: `cargo test --locked -- --test-threads=1` should report **37 passed** (2 unit + 10 provider + 4 Screenshot + 21 store/persistence).

### 2. Create isolated Settings, game-allowlist, and note-vault files

These commands create temporary files only. They do not overwrite `%LOCALAPPDATA%\LyfeOS\Settings\config.json` or your real Notepad vault. The vault contains synthetic, non-sensitive text.

```powershell
$config = Join-Path $env:TEMP 'lyfeos-jarvis-host-settings.json'
$games = Join-Path $env:TEMP 'lyfeos-jarvis-host-games.txt'
$vault = Join-Path $env:TEMP 'lyfeos-jarvis-host-vault'
Remove-Item $vault -Recurse -Force -ErrorAction SilentlyContinue
New-Item -ItemType Directory -Path $vault | Out-Null
@'
Milk and bread.
Buy coffee.
'@ | Set-Content -Encoding ASCII (Join-Path $vault 'Shopping.md')
$noteHashBefore = (Get-FileHash (Join-Path $vault 'Shopping.md')).Hash
@'
{
  "version": 2,
  "values": {
    "jarvis.pill.enabled": { "type": "boolean", "value": true },
    "jarvis.pill.show_over_fullscreen": { "type": "boolean", "value": false },
    "jarvis.pill.reduced_motion": { "type": "boolean", "value": false },
    "jarvis.host.push_to_talk_hotkey": { "type": "string", "value": "Ctrl+Alt+J" }
  }
}
'@ | Set-Content -Encoding ASCII $config
@'
# One full executable path per line; replace the example for gaming tests.
C:\Games\Example\game.exe
'@ | Set-Content -Encoding ASCII $games
```

The allowlist is unused by `mic-test`. For a real gaming-policy check, replace the example with the full path of a non-anti-cheat application you explicitly choose. An empty or example-only allowlist does not establish game detection. `$noteHashBefore` is used after the read-aloud checks to verify that the synthetic note was not changed.

### 3. Run the fake mic test

```powershell
cargo run --locked --bin jarvis-host -- mic-test --settings $config
```

Expected stdout begins with:

```text
mic-test: scripted fake audio; no real microphone or speaker is used.
mic-test: push-to-talk hotkey setting is Ctrl+Alt+J; global registration is not used.
```

It ends with `mic-test complete: MetricsSnapshot ...` showing one started/completed segment and `errors: 0` in the debug representation. For about two seconds, the Windows pill should show Listening and a changing five-bar level meter, then finish and hide. It must not take focus, must remain click-through, and must have no taskbar button. No real microphone, app launcher, or global hotkey is opened.

Edit only `$config` and set `jarvis.pill.reduced_motion` to `true`, then rerun. Expected: instantaneous state changes and no animated meter/progress. Set it back to `false` for the remaining checks.

### 4. Start live Voice and verify hotkey press/release

Set these four variables to your existing, trusted worker/model paths. The examples are placeholders, not paths supplied by this PR:

```powershell
$TinyAsrWorker = 'D:\path\to\tinyasr-worker.exe'
$TinyModel = 'D:\path\to\english-model.bin'
$TinyVad = 'D:\path\to\vad.bin'
$ESpeakWorker = 'D:\path\to\espeak-ng-worker.exe'
```

Then run:

```powershell
cargo run --locked --features native-audio --bin jarvis-host -- `
  run --enabled `
  --tinyasr-worker $TinyAsrWorker `
  --tinyasr-model $TinyModel `
  --tinyasr-vad $TinyVad `
  --espeak-worker $ESpeakWorker `
  --game-allowlist $games `
  --vault-root $vault `
  --settings $config
```

This step **does use the real default microphone, speaker, separate worker processes, real eSpeak synthesis, and global hotkey registration**. Startup must resolve both system app executables before Voice starts; installed per-user launchers are also resolved, while missing Sketch/Media/Launcher launchers are skipped. Expected stderr includes `Push-to-talk global hotkey: Ctrl+Alt+J` and `Push-to-talk: Enter toggles; type Core commands; q then Enter quits.`

Hold `Ctrl+Alt+J`, speak a short phrase, then release `J` or either modifier. Expected: Listening and meter while held, then final transcription, Thinking, Speaking, and Done after release. Also test Enter as the console fallback. If registration fails, paste the exact normalized-hotkey/OS-error line and do not assume the host started.

Optional: append `--wake-ref C:\path\to\your-recorded-jarvis.wav` to use the template wake-word detector instead of push-to-talk. Wake-word mode does not register the global hotkey. This does not establish wake-word accuracy. Add `--tinyasr-french-model PATH` and `--language fr` only with your existing French model.

### 5. Verify confirmed per-user app commands

Close Notepad, Snipping Tool, and any installed Sketch/Media/Launcher windows first so a new window is observable. Keep the live host running. Check which stable launchers exist:

```powershell
$appPaths = @(
  "$env:SystemRoot\System32\notepad.exe",
  "$env:SystemRoot\System32\SnippingTool.exe",
  "$env:LOCALAPPDATA\Programs\LyfeOS\sketch\launch.exe",
  "$env:LOCALAPPDATA\Programs\LyfeOS\media\launch.exe",
  "$env:LOCALAPPDATA\Programs\LyfeOS\launcher\launch.exe"
)
$appPaths | ForEach-Object { '{0}: {1}' -f $_, (Test-Path $_) }
```

1. Hold the hotkey and say `open notepad`, then release it. Expected: a Core prompt beginning `Confirmation required:` with a pending ID. **Notepad must not open yet.**
2. Say `confirm`, or type `:confirm ID` using the exact displayed ID and press Enter. Expected: Notepad opens in your current session without an admin prompt, followed by a launch response whose window-state verification remains incomplete.
3. Repeat with `take a screenshot` and confirm. Expected: Snipping Tool opens for you to act; no image is captured or saved automatically.
4. For each available new launcher, test `open sketch`, `play music`, and `open launcher` in the same way. Expected before confirmation: no new app window or process. Expected after confirmation: the corresponding stable launcher starts per-user without elevation. Media must not start a track automatically. Launcher can remain hidden; use its configured hotkey, normally `Ctrl+Space`, to check its window. Sketch can be checked only if your existing `sketch\launch.exe` really belongs to Sketch; this PR does not supply or verify that app.
5. If a per-user launcher is absent, record the exact response to its phrase and paste it back. Do not create a fake `launch.exe` or assume the command worked. Repeat `open notepad` or an available new-app phrase, but say `deny` or type `:deny ID`. Expected: `Action denied; no tool execution was started.` and no launch.
6. Try a wrong ID once. Expected: an error and no launch; the correct pending action remains available to deny.

These are intentional visible-app tests, not headless evidence. Record exactly what opened before and after each confirmation.

### 6. Verify read-only note reading through eSpeak

Use the synthetic `$vault` from step 2, not a real note. Keep the live host running. You can type the exact command at the host console instead of speaking it when checking punctuation or error cases.

1. Say or type `read my note shopping aloud`. Expected: no confirmation prompt and no app window; the pill enters Speaking, and the real eSpeak worker says `Reading note Shopping. Milk and bread. Buy coffee.` followed by Done.
2. Repeat with `read my note aloud shopping`. Expected: the same text and audio path.
3. Use `read my note missing aloud`. Expected: a spoken `no Markdown note named 'missing' was found` error and no note content.
4. Create a duplicate, then repeat `read my note shopping aloud`:

   ```powershell
   New-Item -ItemType Directory -Path (Join-Path $vault 'Archive') | Out-Null
   Copy-Item (Join-Path $vault 'Shopping.md') (Join-Path $vault 'Archive\shopping.markdown')
   ```

   Expected: a spoken ambiguity error naming both relative paths; neither copy is chosen. Remove the duplicate with `Remove-Item (Join-Path $vault 'Archive') -Recurse -Force`.
5. Type `read my note ..\secret aloud`. Expected: a spoken `note name must be a file name, not a path` error. No outside file is opened or read.
6. Verify content and cleanup state:

   ```powershell
   $noteHashAfter = (Get-FileHash (Join-Path $vault 'Shopping.md')).Hash
   $noteHashBefore -eq $noteHashAfter
   Get-ChildItem $vault -Recurse -File | Select-Object -ExpandProperty FullName
   ```

   Expected: `True` and only the original `Shopping.md`. This checks content and file creation, not last-access timestamps. Paste back exactly what eSpeak said for each success/error and whether any confirmation or window appeared.

### 7. Check hotkey conflict handling

With the host stopped, edit only `$config`:

1. Set `jarvis.host.push_to_talk_hotkey` to `Ctrl+Alt+V`, the default Clipboard shortcut, and rerun the live command. Expected: exit code 2 and a `conflicts with clipboard.hotkey` error before microphone/worker startup.
2. Restore the host value to `Ctrl+Alt+J` and add `screenshot.hotkey` with the same value. Expected: exit code 2 and a `conflicts with screenshot.hotkey` error. Remove that temporary Screenshot override after the check.
3. Set the host value to `Ctrl+Alt+Space`. Expected: exit code 2 and a `conflicts with Search` error.
4. Set it to `Ctrl+J`. Expected: exit code 2 and an `at least two modifiers` error.
5. Restore `Ctrl+Alt+J`. If another application owns your chosen shortcut, expected behavior is a clear `RegisterHotKey` conflict error rather than silent fallback. Paste that exact error and choose a different value only if you intentionally want to retry.

### 8. Check gaming suppression and opt-in

Use only a non-anti-cheat application you explicitly allowlist in `$games`; this is not an anti-cheat compatibility test.

1. Keep `jarvis.pill.show_over_fullscreen` as `false` and start live Voice as above.
2. Make the allowlisted application foreground and full-screen. After Resource Engine's gaming dwell and the 1-second poll, expect the pill to stay hidden. If it appears, paste the timing and application path; do not assume the allowlist matched.
3. Leave gaming/full-screen. After policy clear and two fresh samples, a new wake may show the pill again.
4. Stop the host, set `jarvis.pill.show_over_fullscreen` to `true` in `$config`, and repeat. Expect the pill to be allowed over the same Gaming state. Lock-screen/`Away` suppression must still win.
5. Repeat with an empty allowlist if useful: unless the application is in a known game folder, Resource Engine will not classify it as Gaming, although independent Windows full-screen/presence suppression may still hide the pill.

Do not run this check in a game with anti-cheat unless you explicitly accept that unverified risk.

### 9. LFM 3, Peter's voice and quick answers

Start the live command with the extra options from [the setup above](#quick-answers-lfm-3-and-peters-voice).

1. Say "what time is it", then "what is 15 percent of 80". Expected: Peter answers at once.
2. Play a song and say "pause", then "play". Expected: the player obeys.
3. Ask "tell me about the moon". Expected: he starts before the whole answer is ready. Talk over him: he stops.
4. In Task Manager, check that `llama-server.exe` uses the RX 9060 XT's memory.
5. Start a full-screen game without anti-cheat. Expected: `llama-server.exe` and `pocket-tts.exe` go away, and come back after the game.
6. Ask the same three questions with "DFlash2 for LFM 3" off, then on (start JARVIS again after the switch). Expected: the same kind of answers, quicker, and about 0.5 GB more graphics memory in Task Manager. If it is not quicker, leave it off.
7. Start JARVIS while an engine is out of date. Expected: one notification that names your version and the new one, and nothing installed.
8. Say "set a timer for 1 minute" with Clock closed, then again with it open. Expected: Windows shows both, and the open Clock lists the second one at once. Then "remind me to stretch in 2 minutes", "how much time is left" and "cancel all timers".
9. Load Gemma once in Magnitude, pick it as the bigger model in Settings, then say "summon Gemma". Expected: the pill gets a gold edge and the name Gemma, and "Gemma is here". Ask something, then ask about it again without naming it. Say "back to LFM". Expected: the pill without gold, and Magnitude shows the model as stopped. Then close Magnitude and summon again. Expected: JARVIS says that its program is closed, and stays.
10. Say "what's the weather", "gaming mode", "back to normal mode", "CPU usage" and "lock my PC". Expected: an answer or the change each time, without the model. Then "volume 30 percent" and "switch to headphones" with two outputs connected. Expected: the slider goes to 30, and the sound moves. Save your work, then say "put the PC to sleep". Expected: it sleeps after 5 seconds.

### 10. Clean up and paste back

Stop the host with `q` then Enter. Close any Notepad/Snipping Tool/Sketch/Media/Launcher windows you opened; host shutdown does not close launched apps. Then run:

```powershell
Remove-Item $config, $games, $vault -Recurse -Force
```

Expected host shutdown: a final `jarvis-host stopped: MetricsSnapshot ...` line, a hidden pill, exit code 0, no remaining TinyASR/eSpeak worker processes, and no registered JARVIS hotkey.

Paste back: Windows version and relevant hardware; test totals; exact startup/completion/conflict lines; observed pill states and meter behavior; hotkey press/release behavior; each app phrase and whether the app opened before confirmation, after confirmation, or after denial; which stable launchers were present; focus/click-through/taskbar/DPI observations; each note phrase, the exact synthesized success/error text, and the hash/file-list results; whether workers exited; gaming/allowlist timings and both show-over-full-screen results; and any errors. Explicitly say which steps used fake audio/TTS and which used your real mic and eSpeak worker. Nothing in the agent-run Linux evidence establishes Windows, real-device, real-launch, or real-worker behavior.
