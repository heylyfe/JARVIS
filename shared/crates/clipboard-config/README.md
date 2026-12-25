# Clipboard config

Lightweight configuration types originally extracted from `clipboard-history` at commit `17ce9ff657dd12b5ec37dbdd26d0c16d4cdb3baa` (draft PR #22).

This crate is the single owner of `HistoryConfig`, its defaults, validation, excluded-application defaults, and app-name normalization. Both `clipboard-history` and Settings consume it through a path dependency. `clipboard-history` re-exports `HistoryConfig` and `normalize_app_name` so its existing public API and serialized history format remain compatible.

`ClipboardConfig` adds the prototype’s fixed Ctrl+Alt+V hotkey as a normalized, configurable value. This crate intentionally excludes the Clipboard UI, clipboard capture, cryptography, Notepad export, and history storage.
