# Hotkeys

The one list of every LyfeOS shortcut that works while another app is in front. Settings shows it on its Shortcuts page, and every app takes its keys from it.

## Add a shortcut

1. Add a variant to `Shortcut`, to `Shortcut::ALL` and to `Shortcut::about`, with default keys that nothing else has.
2. In the app, call `hotkeys::windows::take(window, id, Shortcut::Yours)`, and call it again when the message `hotkeys::windows::changed()` arrives.

It is then on the Shortcuts page, in the search of Settings, and in every clash check. `tests/every_shortcut.rs` fails when an app calls `RegisterHotKey` by itself, when a listed shortcut is used by no app, or when two defaults are the same.

## Where the keys are saved

In the settings file that all LyfeOS apps share (`%LOCALAPPDATA%\LyfeOS\Settings\config.json`), one value for each shortcut. The older places still count until a new choice is saved: `hotkey` in Launcher's `config.json`, and `hotkey=` in Search's `config.txt`.
