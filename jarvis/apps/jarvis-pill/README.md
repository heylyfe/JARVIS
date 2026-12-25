# jarvis-pill

The JARVIS wake status pill: when JARVIS is woken, a small solid pill grows at the top centre of the screen, shows **listening → thinking → speaking → done** (or **error**), then shrinks away. Desktop Agent tasks add a distinct static **acting** state between thinking and done.

- `PillModel`: state machine + animation timeline, driven by explicit `Instant`s (testable, no sleeps).
- `apply_voice_event`: forwards Voice contract events into the pill; `input_from_voice` exposes the mapping.
- `settings`: builds `PillConfig` from the shared on/off, full-screen, and reduced-motion preferences.
- `set_full_access`: red warning marker in wake states and a static marker while otherwise hidden; default off.
- `PillConfig::pet`: the pixel pet at the left (`design_tokens::pets`), chosen in Setup or Settings; `None` draws the rose dot.
- `paint`: software painter (premultiplied BGRA) and the `PillRenderer` seam for a future UI framework.
- `windows::Overlay` (Windows only): topmost, click-through, never takes focus, per-monitor DPI, no admin.
- `EchoModel` / `EchoFrame`: independent pointing, acting, waiting-for-you, done, and stopped states with `Esc Esc to stop`.
- Drive + Acting only: a 3 px solid rose active-monitor edge outline, transparent center, no focus/glow/blur/looping animation; Guide is pill-only and reports Pointing, not Acting. Monitor/DPI changes refresh an unchanged frame.
- Default-on `echo.show_pill` and `echo.show_outline`, existing reduced-motion/fullscreen/gaming rules, a 500 ms heartbeat, and a latching 2 s watchdog.
- Done/stopped use one 200 ms terminal pill fade (instant with reduced motion); disconnect/watchdog hide immediately.

```bash
cargo test --locked
cargo run --release --bin jarvis-pill-demo -- --frames out/      # any OS: PPM frames
cargo run --release --bin jarvis-pill-demo                       # Windows: real overlay, 12 s
cargo run --release --bin jarvis-pill-demo -- --reduced-motion
cargo run --release --bin jarvis-pill-demo -- --pet frog
cargo run --release --bin jarvis-pill-demo -- --settings /path/to/config.json
cargo run --release --bin jarvis-pill-demo -- --frames out-full-access/ --full-access
```

The demo consumes scripted `VoiceEvent` values, not a microphone or model. The existing JARVIS host maps Desktop Agent task status to **acting** and **done** without opening an audio device; the Desktop Agent's independent Echo indicator consumes `EchoEvent` values. The Full Access marker is host-driven and is not a running Core integration. **Nothing ran on Windows or with a real microphone for this branch**; MSVC compile checks ran from Linux, and all owner steps remain UNRUN.

Verification: 30 pill tests and 38 Settings tests pass on Linux; strict Clippy and pill/Settings MSVC compile checks pass. The full Desktop Agent and JARVIS host MSVC checks are blocked by missing `lib.exe`.

Design, decisions, wiring and owner test steps: [docs/jarvis/WAKE-PILL.md](../../docs/jarvis/WAKE-PILL.md).
