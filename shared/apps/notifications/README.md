# notifications-core

Shared notification library for LyfeOS apps: model, settings, de-duplication,
rate limits, quiet hours, gaming/full-screen suppression, capped history and
a Windows toast backend. Notifications never approve anything.

Design: [docs/notifications/DESIGN.md](../../docs/notifications/DESIGN.md).
Dependencies and licences: [DEPENDENCIES.md](DEPENDENCIES.md).

```
cargo test
cargo clippy --all-targets -- -D warnings
cargo check --target x86_64-pc-windows-msvc --all-targets
```

The Windows backend is compile-checked only; it has not run on Windows yet.
