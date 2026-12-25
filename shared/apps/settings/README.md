# Settings

Rust crate for typed app settings, schema validation, explicit safety policy, persistence, actual-result reports, and reversible history. See [the specification](../../docs/settings/SPEC.md) for provider defaults, migration, Windows safety rules, and the later Control Centre boundary.

`register_providers` adds:

- Theme: light, dark, high-contrast, and system, derived from `design-tokens`; system falls back to light.
- Dark by itself: `appearance.dark_when` (`off`, `sunset`, `hours`), `appearance.dark_from` and `appearance.dark_until`. `night.rs` works out the sunset from the city in Weather, offline; Session does the switching.
- Reduced motion: an app override ORed with the OS preference.
- Clipboard: retention, sensitive filtering, hotkey, and excluded apps using the shared `clipboard-config` types and defaults.
- Shortcuts: `hotkeys.windows_key` (`start`, `search`, `launcher`) and one `hotkeys.<name>` for each shortcut in [`crates/hotkeys`](../../crates/hotkeys/README.md) that has no older key of its own.
- Echo: `echo.drive_enabled` defaults to `false` and still requires explicit session consent before Drive can start. `echo.voice_drive` defaults to `false` and lets tasks spoken with the talk key use Drive. `echo.agents` defaults to `false` and lets Claude Code, Codex and similar programs ask to use the PC; each request still asks on screen. `echo.engine`, `echo.engine_url`, `echo.model`, `echo.big_engine` (default `off`), `echo.big_url`, `echo.big_model` and `echo.words` choose the engine, models and vocabulary. `echo.engines` and `echo.clis` hold the engines and programs a person added, as `Name = address` and `Name = command`. `echo.cloud_sees_screen` defaults to `false` and lets a cloud engine see the screen. `echo.show_outline` and `echo.show_pill` default to `true` and independently control the acting indicator.
- JARVIS pill: on/off, show over full screen, and reduced motion as validated per-user booleans.
- JARVIS host: normalized `jarvis.host.push_to_talk_hotkey`, default `Ctrl+Alt+J`, with modifier/key validation. The host checks Clipboard, Search, Screenshot, and OS registration conflicts before live startup. `jarvis.host.dflash2` defaults to `false` and lets a small second model guess ahead for LFM 3 on the graphics card. `jarvis.host.engine_updates` defaults to `true` and looks for newer AI engines when JARVIS starts; it only tells.
- Updater: stable/beta/pinned channel, pinned version, and opt-in automatic updates.
- Screenshot: hotkey, mode, save folder, auto-save, sound, notification, annotation, and Notepad vault using the shared `screenshot-config` types and defaults.

Hosts can register additional providers with both the registry and `PerUserConfigBackend::register_provider` before opening the store; Screenshot uses this for Notifications. Unknown keys remain rejected.

`PerUserConfigBackend` stores only LyfeOS's own versioned JSON values. Windows defaults to `%LOCALAPPDATA%\LyfeOS\Settings\config.json`; tests use explicit temporary paths. It rejects privileged requests and contains no registry or system-settings API. Version-1 flat prototype files migrate to namespaced version 2 on first access; invalid and future versions fail without rewriting.

The crate is MIT-licensed. Serde/JSON dependencies and their licenses are recorded in [DEPENDENCIES.md](DEPENDENCIES.md), with pinned draft-source decisions in [PROVENANCE.md](PROVENANCE.md). The internal design-token snapshot still needs an explicit license before external redistribution.

## Verification

From the repository root:

```text
cargo test --manifest-path apps/settings/Cargo.toml
cargo clippy --manifest-path apps/settings/Cargo.toml --all-targets -- -D warnings
cargo test --manifest-path crates/clipboard-config/Cargo.toml
cargo test --manifest-path crates/screenshot-config/Cargo.toml
cargo test --manifest-path crates/design-tokens/Cargo.toml
cargo check --manifest-path apps/settings/Cargo.toml --target x86_64-pc-windows-msvc --all-targets
```

Linux tests use fake and real temporary-file backends. The MSVC command compile-checks the library and tests; it does not run Windows integration tests. Nothing in the new hotkey tests registers a global shortcut.

## The Settings window

`app/` builds `settings.exe`. On the left is a list of 14 places. The tab on its side folds it to the icons and back, and Settings remembers which. At the top is one search box over every setting and the Windows settings pages.

- **LyfeOS settings** and **55 Windows settings of your account** change right here. Every change shows an **Undo** at the bottom, and Home lists the latest ones. The rules for the Windows ones are in [the specification](../../docs/settings/SPEC.md#windows-preferences).
- **Privacy** has one button that turns off tracking and adverts in Windows. Windows asks for permission once, since usage data is a setting of the whole PC. Each part has its own switch to turn it back on.
- **Apps** removes extras that came with Windows, such as Copilot and Widgets, and gets them back from the Store. For Edge it opens the Windows page with the Uninstall button. What an app saved on the PC goes with it.
- **Wallpaper and look** has the pictures for the desktop and the lock screen ([apps/backgrounds](../backgrounds/README.md)), and light, dark, or dark at sunset.
- **Apps** shows everything that opens at sign-in, also from the Store and for everyone on the PC, and switches it off the same way as Task Manager does. One more switch stops Store apps from running in the background.
- **Everything else** is a button that opens the right page of Windows Settings (the `ms-settings:` addresses Microsoft documents).

| File in `app/src` | What it holds |
|---|---|
| `places.rs` | The places, and which settings are on each |
| `prefs.rs` | The fixed list of Windows settings |
| `tracking.rs` | What Windows sends, for the whole PC |
| `startup.rs` | The places where Windows keeps what opens at sign-in |
| `extras.rs` | The apps of Windows that can go |
| `system.rs` | How Windows is read and changed |
| `names.rs` | The words for each setting |
| `windows/` | The window: `parts.rs` lays out a page, `paint.rs` draws it |

To add a LyfeOS setting, give it a name in `names.rs` and a place in `places.rs`. A test fails if a setting is on no page or on two.

Changes made by other LyfeOS apps are listed when Settings opens; changes made in Windows Settings are not. It is a separate crate because it also shows the notification settings, whose crate depends on this one.

Tried in Wine only: every page in light and dark, the folding list, search, switches, Undo and choosing a picture. **Never run on Windows.** Wine has no taskbar settings, lock screen or power plans, so what those switches do is untested. It has no Store apps either: the list of extras was looked at with stand-ins, and no app was ever removed. Steps: [docs/setup/OWNER-TEST.md](../../docs/setup/OWNER-TEST.md), Parts G and H.
