# daily-core

Headless shared logic for the separate LyfeOS Calculator, Clock, Notes, and Calendar apps. This crate has no executable and no Win32 module. The four app crates are thin native front-ends over this library and `design-tokens`.

**Nothing has run on Windows.** Linux tests and MSVC compile checks do not prove window behavior, fonts, DPI, high contrast, IANA-zone detection, Notifications delivery, or Launcher activation on a physical PC.

## Modules

- `calculator` / `calculator_session`: exact decimal Standard arithmetic, approximate Scientific functions, conversions, percent, keypad input, session memory, and bounded session history.
- `clock` / `world_clock`: persistent timers, stopwatch, alarms, and up to 16 IANA world clocks.
- `notes`: bounded UTF-8 Markdown files with path/symlink checks and recoverable `.trash`.
- `calendar` / `ics`: plain-file events, month/week/day agendas, recurrence, reminders, and strict ICS import/export.
- `today`: read-only local-date events and alarms for Launcher.
- `runtime`: system app/notifier construction; Windows uses Notifications' toast backend and non-Windows tests use fakes.

`tick_clock` and `tick_calendar` are independent so one app cannot deliver the other app's notifications. The legacy combined `Command::Tick` remains only for core compatibility tests.

## Compatible per-user data

Existing files remain in place; splitting the UI does not migrate or delete user data:

- `%APPDATA%\LyfeOS\Daily\clock.json`
- `%APPDATA%\LyfeOS\Daily\world-clocks.json` (new; defaults to UTC, Asia/Tokyo, and America/New_York)
- `%APPDATA%\LyfeOS\Daily\calendar\events\<UID>.ics`
- `%APPDATA%\LyfeOS\Daily\calendar-reminders.json`
- `%USERPROFILE%\Documents\LyfeOS Notes\Sticky Notes`

Calculator memory and history are session-only. Notes' always-on-top choice is per window, off by default, and not persisted. No cloud, telemetry, admin feature, autostart, or network service is used.

## Checks

```sh
cargo fmt -p daily-core -- --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked --all-targets
cargo check --locked --all-targets --target x86_64-pc-windows-msvc
cargo clippy --locked --all-targets --target x86_64-pc-windows-msvc -- -D warnings
```

The Windows-target commands are compile/lint checks only. See [DESIGN.md](../../docs/daily/DESIGN.md), the per-app owner tests, and [SBOM.md](SBOM.md).
