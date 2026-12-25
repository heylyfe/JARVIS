//! Notepad: a quick, performant text editor with a built-in local notes vault.
//!
//! All logic lives in this headless core crate with a tested API. The user
//! interface is a thin front-end behind the [`frontend::Frontend`] trait: the
//! UI framework evaluation (PR #24, `docs/design/UI-FRAMEWORK-EVALUATION.md`)
//! has not selected a framework, so only a minimal Win32 front-end
//! (`src/windows.rs`, compile-checked) and a headless scripting front-end
//! exist for now.
//!
//! Guarantees:
//! - Local only. No network client, no telemetry, no cloud, no account.
//! - User level only. Data lives in `%APPDATA%\LyfeOS\Notepad` (or the XDG
//!   data home on Linux). No admin, no registry writes, no default-app
//!   changes; everything is reversible by deleting that folder.
//! - Never silent. Encoding and line endings are detected, shown in the
//!   status model, and preserved on save. Saves are atomic (temp file +
//!   replace). Autosave and session restore bring unsaved tabs back after a
//!   crash. The vault never deletes or overwrites user files outside
//!   explicit actions; external edits produce conflict copies, never
//!   clobbers.

pub mod board;
pub mod buffer;
pub mod cards;
pub mod clipboard;
pub mod editor;
pub mod encoding;
pub mod fake;
pub mod find;
pub mod frontend;
pub mod fs;
pub mod highlight;
pub mod hooks;
pub mod palette;
pub mod recent;
pub mod session;
pub mod settings;
pub mod text_view;
pub mod theme;
pub mod undo;
pub mod vault;

#[cfg(windows)]
pub mod windows;

pub use editor::{App, Config, StatusLine, TabId};
pub use encoding::{Encoding, LineEnding};
pub use fs::{FileMeta, FsBackend, RealFs};
