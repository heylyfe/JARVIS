//! The front-end boundary. All logic lives in the headless core; a
//! front-end implements [`Frontend`] and renders [`crate::editor::ViewModel`]
//! values. The UI framework evaluation (PR #24) has not selected a
//! framework, so the only front-ends today are the scripting
//! [`HeadlessFrontend`] and the thin Win32 front-end in `src/windows.rs`
//! (compile-checked, not run on physical Windows hardware here).

use crate::editor::{App, EditorError, TabId};
use std::fmt;
use std::path::PathBuf;

/// Errors a front-end can surface.
#[derive(Debug)]
pub enum FrontendError {
    Editor(EditorError),
    Message(String),
}

impl fmt::Display for FrontendError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Editor(e) => write!(f, "{e}"),
            Self::Message(m) => f.write_str(m),
        }
    }
}

impl std::error::Error for FrontendError {}

impl From<EditorError> for FrontendError {
    fn from(e: EditorError) -> Self {
        Self::Editor(e)
    }
}

/// A user-interface front-end for the headless core.
pub trait Frontend {
    fn run(&mut self, app: &mut App) -> Result<(), FrontendError>;
}

/// Scripted commands for the headless front-end (CLI `--script`, demos and
/// tests drive the exact same core API a GUI would).
#[derive(Debug, Clone, PartialEq)]
pub enum HeadlessCommand {
    Open(PathBuf),
    NewTab,
    Insert(String),
    Newline,
    Backspace,
    Save,
    SaveAs(PathBuf),
    Undo,
    Redo,
    FindNext(String),
    ReplaceAll { query: String, replacement: String },
    GotoLine(usize),
    ScanStep,
    Status,
    CloseTab,
    Quit,
}

/// A front-end that executes a script and records status lines.
#[derive(Debug, Default)]
pub struct HeadlessFrontend {
    pub commands: Vec<HeadlessCommand>,
    pub output: Vec<String>,
}

impl HeadlessFrontend {
    pub fn new(commands: Vec<HeadlessCommand>) -> Self {
        Self {
            commands,
            output: Vec::new(),
        }
    }

    fn active(&self, app: &App) -> Result<TabId, FrontendError> {
        app.active_tab_id()
            .ok_or_else(|| FrontendError::Message("no active tab".to_string()))
    }
}

impl Frontend for HeadlessFrontend {
    fn run(&mut self, app: &mut App) -> Result<(), FrontendError> {
        let commands = std::mem::take(&mut self.commands);
        for command in commands {
            match command {
                HeadlessCommand::Open(path) => {
                    let id = app.open_file(&path)?;
                    self.output
                        .push(format!("opened tab {id}: {}", path.display()));
                }
                HeadlessCommand::NewTab => {
                    let id = app.new_tab();
                    self.output.push(format!("new tab {id}"));
                }
                HeadlessCommand::Insert(text) => {
                    let id = self.active(app)?;
                    app.insert_text(id, &text)?;
                }
                HeadlessCommand::Newline => {
                    let id = self.active(app)?;
                    app.insert_newline(id)?;
                }
                HeadlessCommand::Backspace => {
                    let id = self.active(app)?;
                    app.backspace(id)?;
                }
                HeadlessCommand::Save => {
                    let id = self.active(app)?;
                    app.save_tab(id)?;
                    self.output.push("saved".to_string());
                }
                HeadlessCommand::SaveAs(path) => {
                    let id = self.active(app)?;
                    app.save_tab_as(id, &path)?;
                    self.output.push(format!("saved as {}", path.display()));
                }
                HeadlessCommand::Undo => {
                    let id = self.active(app)?;
                    app.undo(id)?;
                }
                HeadlessCommand::Redo => {
                    let id = self.active(app)?;
                    app.redo(id)?;
                }
                HeadlessCommand::FindNext(query) => {
                    let id = self.active(app)?;
                    let opts = crate::find::FindOptions::default();
                    match app.find_next(id, &query, &opts, true)? {
                        Some(m) => self.output.push(format!("match {}..{}", m.start, m.end)),
                        None => self.output.push("no match".to_string()),
                    }
                }
                HeadlessCommand::ReplaceAll { query, replacement } => {
                    let id = self.active(app)?;
                    let opts = crate::find::FindOptions::default();
                    let count = app.replace_all(id, &query, &replacement, &opts)?;
                    self.output.push(format!("replaced {count}"));
                }
                HeadlessCommand::GotoLine(line) => {
                    let id = self.active(app)?;
                    app.goto_line(id, line)?;
                }
                HeadlessCommand::ScanStep => {
                    if let Some(id) = app.active_tab_id() {
                        app.scan_step(id)?;
                    }
                }
                HeadlessCommand::Status => {
                    if let Some(id) = app.active_tab_id() {
                        let status = app.status_line(id)?;
                        self.output.push(format!(
                            "{} | {} | {} | line {}, col {} | {}{}",
                            status.title,
                            status.encoding_indicator,
                            status.line_ending,
                            status.line,
                            status.col,
                            status.language,
                            if status.dirty { " [modified]" } else { "" }
                        ));
                    }
                }
                HeadlessCommand::CloseTab => {
                    let id = self.active(app)?;
                    app.close_tab(id)?;
                }
                HeadlessCommand::Quit => break,
            }
        }
        Ok(())
    }
}
