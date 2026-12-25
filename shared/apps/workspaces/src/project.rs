//! Context switch: one action that arranges windows and asks the other
//! LyfeOS apps to do their part for a project. The other apps plug in
//! through these traits, so this crate depends on none of them.

use crate::apply::{execute, plan, ApplyReport, Plan};
use crate::desktop::Desktop;
use crate::game::{game_pause, PauseReason};
use crate::safety::DenyList;
use crate::workspace::Workspace;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Implemented by an adapter over the Terminal app (project sessions).
pub trait TerminalSessions {
    /// Launch a saved session. Ok carries a short human summary.
    fn launch(&mut self, session: &str) -> Result<String, String>;
}

/// Implemented by an adapter over the Audio app. A preset sets per-app
/// volumes; switching the default output device has no documented
/// Windows API, so the Audio adapter opens Sound settings for that.
pub trait AudioPresets {
    fn apply_preset(&mut self, preset: &str) -> Result<String, String>;
}

/// Implemented by an adapter over Explorer (or the shell): open a folder.
pub trait FolderOpener {
    fn open(&mut self, folder: &str) -> Result<String, String>;
}

/// Implemented by an adapter over a desktop agent such as Echo
/// (`EchoAgent`): hand it one plain-language task after the layout is in
/// place. Ok carries a short human summary.
pub trait DesktopAgent {
    fn run_task(&mut self, task: &str) -> Result<String, String>;
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Project {
    pub name: String,
    /// Name of a workspace in the same set.
    pub workspace: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub terminal_session: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio_preset: Option<String>,
    /// Folders and files to open, in order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub folders: Vec<String>,
    /// Web pages, opened together in one new browser window.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pages: Vec<String>,
    /// Start the setup's apps that are not open.
    #[serde(default = "yes")]
    pub start_apps: bool,
    /// What an app opens when it is started: its file name, then one file,
    /// folder or web page.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub open_with: BTreeMap<String, String>,
    /// Minimise the windows that are not part of the setup. Never closes them.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub tidy: bool,
    /// Its note in Notepad's folder. Its first line is where you left off.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// One task for the desktop agent (Echo), run last, e.g. "open my
    /// inbox and show me unread mail", or "macro:name" for a saved macro.
    /// Echo runs it in its own safety gates; see docs/workspaces/ECHO.md.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_task: Option<String>,
}

fn yes() -> bool {
    true
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StepResult {
    Done(String),
    Failed(String),
    /// The project asks for it but no adapter is connected.
    NotConnected,
    /// The project does not use this step.
    NotUsed,
}

impl From<Result<String, String>> for StepResult {
    fn from(r: Result<String, String>) -> Self {
        match r {
            Ok(s) => Self::Done(s),
            Err(e) => Self::Failed(e),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProjectReport {
    /// Game-safe mode: set, and no step ran (launching apps would steal
    /// focus from the game).
    pub paused: Option<PauseReason>,
    pub layout: Result<ApplyReport, String>,
    pub terminal: StepResult,
    pub folders: Vec<(String, StepResult)>,
    pub audio: StepResult,
    pub agent: StepResult,
}

#[derive(Default)]
pub struct Integrations<'a> {
    pub terminal: Option<&'a mut dyn TerminalSessions>,
    pub audio: Option<&'a mut dyn AudioPresets>,
    pub folders: Option<&'a mut dyn FolderOpener>,
    pub agent: Option<&'a mut dyn DesktopAgent>,
}

fn run<T: ?Sized>(
    want: Option<&str>,
    with: &mut Option<&mut T>,
    f: impl FnOnce(&mut T, &str) -> Result<String, String>,
) -> StepResult {
    match (want, with) {
        (None, _) => StepResult::NotUsed,
        (Some(_), None) => StepResult::NotConnected,
        (Some(w), Some(t)) => f(t, w).into(),
    }
}

impl Project {
    /// What a setup without a project file does: arrange, and start its apps.
    pub fn for_setup(name: &str) -> Self {
        Self {
            name: name.into(),
            workspace: name.into(),
            terminal_session: None,
            audio_preset: None,
            folders: Vec::new(),
            pages: Vec::new(),
            start_apps: true,
            open_with: BTreeMap::new(),
            tidy: false,
            note: None,
            agent_task: None,
        }
    }

    fn workspace<'a>(&self, all: &'a [Workspace]) -> Result<&'a Workspace, String> {
        all.iter()
            .find(|w| w.name.eq_ignore_ascii_case(&self.workspace))
            .ok_or_else(|| {
                format!(
                    "project {:?} names workspace {:?}, which does not exist",
                    self.name, self.workspace
                )
            })
    }

    pub fn from_toml(text: &str) -> Result<Self, String> {
        toml::from_str(text).map_err(|error| error.to_string())
    }

    pub fn to_toml(&self) -> String {
        toml::to_string_pretty(self).expect("a project is always valid TOML")
    }

    /// Dry run for Automation and the switch button's tooltip: the layout
    /// plan plus every other step, in plain words. Moves nothing and calls
    /// no adapter.
    pub fn preview(
        &self,
        all: &[Workspace],
        desk: &dyn Desktop,
        deny: &DenyList,
    ) -> Result<(Plan, Vec<String>), String> {
        let ws = self.workspace(all)?;
        let p = plan(ws, desk, deny).map_err(|e| e.to_string())?;
        if let Some(reason) = &p.paused {
            return Ok((
                p.clone(),
                vec![format!("{}: nothing will change", reason.label())],
            ));
        }
        let n = p.moves.iter().filter(|m| m.target.is_ok()).count();
        let mut steps = vec![format!(
            "arrange {n} window(s) with workspace {:?}",
            ws.name
        )];
        if let Some(s) = &self.terminal_session {
            steps.push(format!("launch terminal session {s:?}"));
        }
        for f in &self.folders {
            steps.push(format!("open folder {f:?}"));
        }
        if let Some(a) = &self.audio_preset {
            steps.push(format!("apply audio preset {a:?}"));
        }
        if let Some(t) = &self.agent_task {
            if let Some(name) = t.strip_prefix("macro:") {
                steps.push(format!("run saved Echo macro {name:?}"));
            } else {
                steps.push(format!("ask Echo: {t:?}"));
            }
        }
        Ok((p, steps))
    }

    /// The context switch. Order: layout, terminal, folders, audio, agent. A
    /// failed step does not stop the others; each reports on its own. The
    /// layout's undo snapshot is in `layout.undo`. Paused while a game runs.
    pub fn activate(
        &self,
        all: &[Workspace],
        desk: &mut dyn Desktop,
        deny: &DenyList,
        mut with: Integrations<'_>,
    ) -> ProjectReport {
        if let Ok(Some(reason)) = game_pause(&*desk, deny) {
            return ProjectReport {
                paused: Some(reason),
                layout: Err("paused for game".into()),
                terminal: StepResult::NotUsed,
                folders: Vec::new(),
                audio: StepResult::NotUsed,
                agent: StepResult::NotUsed,
            };
        }
        let layout = self
            .workspace(all)
            .and_then(|ws| plan(ws, &*desk, deny).map_err(|e| e.to_string()))
            .map(|p| execute(p, desk));
        let terminal = run(
            self.terminal_session.as_deref(),
            &mut with.terminal,
            |t, s| t.launch(s),
        );
        let folders = self
            .folders
            .iter()
            .map(|f| {
                (
                    f.clone(),
                    run(Some(f.as_str()), &mut with.folders, |o, f| o.open(f)),
                )
            })
            .collect();
        let audio = run(self.audio_preset.as_deref(), &mut with.audio, |a, s| {
            a.apply_preset(s)
        });
        let agent = run(self.agent_task.as_deref(), &mut with.agent, |a, t| {
            a.run_task(t)
        });
        ProjectReport {
            paused: None,
            layout,
            terminal,
            folders,
            audio,
            agent,
        }
    }
}

/// Check projects against the workspace set: unique names, each names an
/// existing workspace, no empty folder entries.
pub fn validate_projects(projects: &[Project], all: &[Workspace]) -> Result<(), String> {
    let mut seen = std::collections::HashSet::new();
    for p in projects {
        if p.name.trim().is_empty() {
            return Err("a project has an empty name".into());
        }
        if !seen.insert(p.name.to_lowercase()) {
            return Err(format!("two projects are called {:?}", p.name));
        }
        if p.folders.iter().any(|f| f.trim().is_empty()) {
            return Err(format!("project {:?} has an empty folder entry", p.name));
        }
        if p.agent_task.as_deref().is_some_and(|t| t.trim().is_empty()) {
            return Err(format!("project {:?} has an empty agent_task", p.name));
        }
        if p.agent_task
            .as_deref()
            .and_then(|task| task.strip_prefix("macro:"))
            .is_some_and(|name| name.trim().is_empty())
        {
            return Err(format!("project {:?} has an empty macro name", p.name));
        }
        p.workspace(all)?;
    }
    Ok(())
}
