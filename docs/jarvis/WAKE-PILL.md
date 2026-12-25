# JARVIS wake pill

Marie's idea: when JARVIS is woken, a pill pops up at the top of the screen to show when he is ready to listen and what he is doing. Crate: `apps/jarvis-pill`.

Status: **the Voice contract forwarder, Settings schemas/loader, Windows overlay, scripted demo, opt-in `jarvis-host` prototype, host-driven Full Access marker, and Desktop Agent Echo indicator are connected at library/process level. The host is off by default and has no autostart; no running Core-to-pill Full Access integration is claimed. Nothing has run on Windows or with a real microphone.** Local verification is Linux-only; every owner step is **UNRUN**. See [the host guide](HOST.md) for live and fake-mic owner steps and [Desktop Agent owner steps](../desktop-agent/OWNER-TEST.md) for Echo.

## Your companion

A pixel pet sits at the left of the pill, where the rose dot was. It is still while JARVIS listens, moves twice a second while he thinks or acts and a little faster while he speaks, hops once when he is done, and closes its eyes on an error. Reduced motion keeps it still. The Echo indicator keeps the rose dot.

- **Choose one:** Setup's welcome asks once (`apps/setup/cli/src/companion.rs`), and Settings has *JARVIS: your companion*. A double click there shows the next pet. The key is `jarvis.pill.companion`: a pet's id, a pet code, or `none` for the rose dot. The JARVIS host reads it when it starts.
- **Jarvis settings screen:** the Pixel pet section lists every built-in pet with a pixel preview, plus on/off and size (small 16 DIP, medium 32 DIP, default, large 48 DIP with a taller pill). It writes `pet.enabled`, `pet.pet` and `pet.size` in Jarvis's own settings file; the host backend exposes `jarvis.pill.companion` (`none` when off) and `jarvis.pill.pet_size`, which `jarvis_pill::settings` reads. On Windows the tray icon also follows the chosen pet and updates as soon as the setting is saved; pet off keeps the Jarvis logo. On Linux these settings are saved and read by `jarvis-host`, but the floating pill overlay and tray icon are Windows-only (the console demo prints pill states).
- **Drawings:** our own, 16 by 16 pixels, two pictures each. They live once, in `apps/tern-agents/pets.luau`; `design_tokens::pets` reads that file, so the agent panel and the pill have the same pets. Built in now: sunset, cat, fox, frog, penguin, daruma, onigiri, ghost, robot, axolotl, mushroom, owl, panda, bunny and turtle.
### Add a pet

Your own, without touching any code:

1. In Tern, open the agent panel's settings, press **New pet** and draw its two pictures.
2. Press **Copy code**. Any code that starts with `PET1` works, also one a friend or an AI made.
3. In Settings, search *companion*, click *Your companion*, paste the code in **Value** and press **Save**.

It stays among the choices. *JARVIS: pets you added* (`jarvis.pill.my_pets`) holds the codes; delete a code there to remove that pet.

For everyone, built in: copy one `pet("id", "Name the animal", [[ ... ]])` block in `apps/tern-agents/pets.luau` and redraw it. Each row has both pictures side by side, 16 letters each; the letters are the colours in `sprite.luau`, and `.` is see-through. It then shows in the agent panel, the pill, Setup and Settings. Never rename an id, since people's settings hold it. `apps/tern-agents/tests/pets.txt` counts the tiles, so add one to its two tile numbers.

## A guest, such as Gemma

While Gemma has the conversation (["summon Gemma"](HOST.md#summon-gemma)), the pill stays black but gets a 2 DIP gold edge, gold signs and the name "Gemma" in gold beside the companion, in every state. The check stays green and the "!" stays red. The name is there so that colour alone never tells who listens. The change stretches the pill in 200 ms, or at once with reduced motion. `PillModel::set_guest`; try it with `jarvis-pill-demo --gemma`.

## States

| State | Shown | Enters on | Leaves |
|---|---|---|---|
| Hidden | nothing, or a static red Full Access exclamation marker | start, cancel, timeouts | `WakeWord` or `PushToTalk` pressed |
| Listening | companion or rose dot + 5-bar mic meter | `WakeWord` or `PushToTalk` pressed | final transcript; cancellation; 5.5 s with no speech → hide |
| Thinking | three dots that fill once (0.6 s apart) and stay | `TranscriptionFinal` (non-empty) | playback starts / text answer; 60 s → error "No answer" |
| Acting | three static rose lines | host reports a running Desktop Agent task | task completes or is cancelled; no animation loop or timeout |
| Speaking | rose progress line over the speech length | `PlaybackStarted` | `PlaybackFinished` |
| Done | green check | playback finished or text answer | 0.9 s → hide |
| Error | "!" in the error colour | any Voice error except `cancelled` | 2.5 s → hide |

Stray final, playback, and cancellation events do not pop the pill up while it is hidden. Wake word and push-to-talk open Listening; a Voice failure shows Error with fixed short text. The explicit Full Access safety marker is the exception: `set_full_access(true)` shows a static red exclamation while hidden and adds it to wake states, without bypassing JARVIS-disabled or presence-suppressed hiding.

## Decisions (defaults, change freely)

- **Shape**: solid ink pill, 1 DIP dark border, 40 DIP tall, 96–248 DIP wide by state, 8 DIP below the top of the work area of the monitor with the foreground window. No glass, blur or shadow.
- **Colours** come from `crates/design-tokens`: ink surface, paper glyphs, rose mark (same rose as the Setup welcome), dark-theme success/error for done/error. Full Access uses the error colour for a clear red exclamation.
- **Motion** uses the motion tokens: grow 300 ms, morph 200 ms, shrink 200 ms, standard easing `cubic-bezier(0.2,0,0,1)`. 60 Hz only while the outline moves, 24 Hz for the meter/progress (token cap). **No loops** besides the companion, which moves only while JARVIS works: thinking dots fill once, speaking is a progress line. Hidden pill requests no frames.
- **Reduced motion**: every change is instant, the meter stays still, dots show full, no progress line.
- **JARVIS off** (`enabled = false`): nothing shows, inputs are ignored, and turning it off hides the pill mid-animation.
- **Full-screen and games**: hidden when Windows reports busy/full-screen/presentation (`SystemPresence::Busy`) or Resource Engine reports `Gaming`, and when the PC is locked (`Away`). Roadmap rules out gaming overlays and anti-cheat cannot be tested from here. Opt in with `show_over_fullscreen`. A failure that cannot be shown is returned as a `notifications-core` Warning (`source: jarvis`) for the caller's `Notifier`.
- **Error text**: fixed short phrases per Voice error code; raw messages (which can contain paths) are never shown. The software painter draws icons only (no font yet); `PillFrame.error` carries the phrase for a renderer that has text.
- **Mic meter**: `set_mic_level_dbfs` takes levels Voice already computes (e.g. `vad::rms_dbfs`). The pill never opens an audio device.

## Settings

`register_providers` in `apps/settings` registers these per-user preferences:

| Key | Default | Effect |
|---|---:|---|
| `jarvis.pill.enabled` | `true` | Show the pill and accept Voice events. |
| `jarvis.pill.show_over_fullscreen` | `false` | Allow the pill when Windows reports busy/full-screen/presentation or Resource Engine reports Gaming. Lock-screen suppression still wins. |
| `jarvis.pill.companion` | `sunset` | Which pixel pet sits in the pill, or `none`. |
| `jarvis.pill.pet_size` | `2` | Pet size in DIP per picture pixel: 1 small, 2 medium, 3 large. Read from the Jarvis settings backend, not a shared LyfeOS schema key. |
| `jarvis.pill.my_pets` | empty | Codes of the pets you added. |
| `jarvis.pill.reduced_motion` | `false` | Disable pill animation, meter, and progress motion. |

`jarvis_pill::settings::config_from_values` and `config_from_backend` build `PillConfig`. The pill-specific reduced-motion toggle is ORed with `accessibility.reduced_motion`, so either preference can request reduced motion. Settings remains a headless typed core; this change does not add a Settings GUI. Full Access is not a shared pill preference: the host must mirror `JarvisCore::full_access_enabled()` through `PillModel::set_full_access` and redraw after changes.

## Echo acting indicator

The Desktop Agent uses the independent `EchoEvent` / `EchoModel` / `EchoFrame` contract; Voice `PillModel` remains a separate contract. Echo shows `Echo · pointing`, `Echo · acting`, `Echo · waiting for you`, `Echo · done`, and `Echo · stopped`. Active states include `Esc Esc to stop`. After the person takes the mouse it shows `Want me to continue?` with a Continue button; only then does the overlay take clicks, and only on the button.

- Only **Drive + Acting** draws the outline: a separate 3-physical-pixel, solid design-token rose edge on the active monitor, with a transparent center. It is click-through, never takes focus, and has no glow, blur, content coverage, or looping animation. Guide is pill-only and publishes Pointing rather than Acting. Foreground-monitor/DPI changes request a redraw even when the semantic frame is unchanged.
- `echo.show_pill` and `echo.show_outline` are independent default-on Settings. Both use `jarvis.pill.show_over_fullscreen`, `jarvis.pill.reduced_motion`, and `accessibility.reduced_motion`; lock-screen suppression always wins.
- Done/stopped hide the outline immediately and show one 200 ms terminal pill fade-out so the terminal label remains observable; reduced motion hides instantly. Disconnect and watchdog expiry hide both immediately.
- The session publishes a heartbeat every 500 ms. The 2 s watchdog latches hidden until a fresh Connected event. Event delivery uses a bounded 256-event queue and fails closed to hidden if full or disconnected.
- Normal session drop, errors, and session-thread panic publish Disconnected. Process termination relies on Windows destroying its top-level windows; no surviving overlay process is claimed.

## Overlay (Windows)

Layered popup window with `WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW`, `HTTRANSPARENT` hit-test, `MA_NOACTIVATE`, shown with `SW_SHOWNOACTIVATE`. Per-monitor DPI v2 set on the overlay thread only. Pixels go in through `UpdateLayeredWindow` with per-pixel alpha. Per user, no admin, no hooks, no registry writes, nothing installed. Dependencies: `windows-sys =0.61.2` (already pinned by Voice), path crates only; no new third-party crates.

## Wiring

1. `VoicePipeline` emits the existing `VoiceEvent` contract. `PushToTalk` is emitted only on press/release edges, after any barge-in cancellation, so an old playback cancellation cannot hide the new Listening state. Release leaves the active turn visible for Thinking/Speaking/Done; a press with no speech still times out.
2. A receiver calls `jarvis_pill::apply_voice_event`, which maps the event through `input_from_voice` and applies it to `PillModel`. Fake-pipeline tests cover wake, listening, thinking, speaking, done, error, and push-to-talk press/release.
3. The demo uses that same forwarder and polls `notifications_core::windows::WindowsPresence` on Windows. The demo itself supplies `PolicyState::Normal`.
4. `jarvis-host run --enabled` owns the long-running event loop, forwards the same events, and polls both Windows presence and Resource Engine. It also polls Desktop Agent task status every 250 ms: running maps to Acting, done maps to Done, and stopped maps to the existing cancelled transition. Repeated samples do not restart transitions, and late speech cannot replace Acting with a premature Done. Gaming suppresses the pill unless `show_over_fullscreen` is enabled; sensor failure suppresses it until two fresh samples recover.
5. Settings values load through `config_from_backend`; the demo and host accept `--settings PATH` so tests can use an isolated file.
6. Mirror `JarvisCore::full_access_enabled()` through `PillModel::set_full_access` and redraw immediately after every change. The hidden marker is static and needs no periodic wakeup; the demo's `--full-access` flag only renders the marker and does not enable Core Full Access.
7. Still follow-up: autostart/service packaging, live Settings refresh, running Core-to-pill Full Access status, and a UIA live-region announcement for Narrator. Host owner steps are in [HOST.md](HOST.md).

## Owner steps (Marie's PC) — UNRUN

Nothing in this section has been run by the agent. Use this PR branch, not an older `vibe/main` checkout. The demo intentionally shows an overlay; run it only when you want that on your desktop.

1. Open PowerShell at the repo root:

   ```powershell
   cd apps\jarvis-pill
   cargo test --locked
   cargo test --locked --manifest-path ..\settings\Cargo.toml
   ```

   Expected on this branch: **23 passed** in `tests/pill.rs` and **7 passed** in `tests/echo.rs` (**30 pill tests total**), then **38 Settings tests total** across unit and integration targets.

2. Create an isolated Settings file. This does not read or overwrite your real `%LOCALAPPDATA%\LyfeOS\Settings\config.json`:

   ```powershell
   $config = Join-Path $env:TEMP 'lyfeos-pill-owner.json'
   @'
   {
     "version": 2,
     "values": {
       "jarvis.pill.enabled": { "type": "boolean", "value": true },
       "jarvis.pill.show_over_fullscreen": { "type": "boolean", "value": false },
       "jarvis.pill.reduced_motion": { "type": "boolean", "value": false }
     }
   }
   '@ | Set-Content -Encoding ASCII $config
   cargo run --release --locked --bin jarvis-pill-demo -- --settings $config
   ```

   Expected stdout starts with `pill settings: enabled=true show_over_fullscreen=false reduced_motion=false`. For about 12 s, expect listen → think → speak → done, then a second wake and error. Keep typing in Notepad: the pill must not take focus. Clicks must go through it, and it must have no taskbar button.

3. Move a window to your second monitor (if any), click it, and rerun the same command. Expected: the pill follows that monitor and remains sharp at its scaling.

4. Edit only `$config` (for example, `notepad $config`). Set `jarvis.pill.enabled` to `false` and rerun. Expected stdout says `enabled=false` and no pill appears for the full 12 s. Set it back to `true`.

5. Set `jarvis.pill.reduced_motion` to `true` and rerun. Expected stdout says `reduced_motion=true`; states change instantly, with no meter or progress animation. Set it back to `false`.

6. For the full-screen check, first leave `jarvis.pill.show_over_fullscreen` as `false`. Intentionally run a full-screen app or presentation and rerun the demo. If Windows reports busy, expect no pill. Change the value to `true` and rerun under the same conditions; expect the pill when Windows reports busy. If Windows does not report busy, paste that observation rather than treating it as a toggle failure. Lock-screen suppression must still hide it.

7. Run `cargo run --release --locked --bin jarvis-pill-demo -- --settings $config --full-access`. Expect the red exclamation in wake states and the static marker between wakes. This flag only demonstrates the marker; it does not enable Core Full Access.

8. Remove the temporary file:

   ```powershell
   Remove-Item $config
   ```

9. Paste back: the test totals; each exact `pill settings:` line; the observed state sequence and approximate timings; focus, click-through, taskbar, monitor/DPI results; reduced-motion, full-screen and Full Access marker observations; and anything that looked wrong.
