# Session

The per-user background process that connects the LyfeOS apps. It has no window and no tray icon. It starts with Windows only if you tick that in Setup, and every app also works without it.

**Tried in Wine only, never on Windows.** Use the [owner test](../../docs/session/OWNER-TEST.md). Why it is built this way: [DESIGN.md](../../docs/session/DESIGN.md).

- **Crash restart**: Helper and Launcher come back when they crash, after 1, 5 and 30 seconds. After three crashes in ten minutes Session gives up. An app you exit stays closed.
- **Settings news**: a change in the shared settings file reaches the running apps at once. Helper takes new hotkeys without a restart, and open windows take a new theme.
- **System events**: display changes, sleep and resume, lock and unlock, mains or battery.
- **Games**: every app hears when a game runs, and `session_core::gaming()` tells it at any time. An app that should stay closed after a crash calls `listen` instead of `join`.
- **Performance modes**: Normal, Gaming, Saver, Minimal and AI. `session_core::performance()` tells an app which one is on. What each one changes: [DESIGN.md](../../docs/session/DESIGN.md#performance-modes).

| Command | What it does |
|---|---|
| `session` | Runs it. Nothing happens if it already runs |
| `session status` | Which apps are connected, and which ones stopped |
| `session watch` | Prints events as they happen |
| `session stop` | Ends it. The apps keep running |

To connect an app, add `session = { path = "../session" }` and call this once its window exists:

```rust
session_core::join("setup-id", |event| { /* runs on its own thread; post to your window */ });
```

After a crash the app is started without arguments, so it must do the right thing without them.

Tests: `cargo test` runs the rules anywhere. `tests/session.rs` uses the real pipe, window, files and processes and needs Windows (or Wine with a display).
