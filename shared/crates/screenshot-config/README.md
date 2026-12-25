# Screenshot config

Dependency-free Screenshot preferences shared by the capture app and Settings. It defines Print Screen/region/clipboard-only defaults, canonical hotkey parsing and virtual-key mapping, capture modes, and local save-folder validation.

Clashes with other shortcuts are checked by [`crates/hotkeys`](../hotkeys/README.md). The crate deliberately contains no capture, clipboard, image, OCR, UI, or storage code. Dangerous Windows shortcuts, Win shortcuts, the LyfeOS Clipboard Ctrl+Alt+V conflict, relative/UNC/device paths, traversal, and reserved path components are rejected. Auto-save and annotation are opt-in; sound and notifications default on.

```sh
cargo test --locked
cargo clippy --locked --all-targets -- -D warnings
```

See [`docs/screenshot/DESIGN.md`](../../docs/screenshot/DESIGN.md) for the complete settings contract and evidence limits. MIT licensed; Rust 1.75 MSRV.
