//! Opening a setup: arrange what is open, start what is not, and place each
//! new window when it appears. Every item reports on its own and can be tried
//! again alone. Nothing here watches the desktop once it returns.

use crate::apply::{execute, plan, skip_reason, ApplyReport, Outcome, PlannedMove, SkipReason};
use crate::desktop::{Desktop, Window, WindowId, WindowState};
use crate::game::game_pause;
use crate::project::Project;
use crate::safety::DenyList;
use crate::snapshot::Snapshot;
use crate::workspace::{Rule, Workspace};
use std::collections::BTreeSet;

/// An app as a setup remembers it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoredApp {
    pub exe: String,
    pub app_id: Option<String>,
}

impl StoredApp {
    fn of(rule: &Rule) -> Self {
        Self {
            exe: rule.exe.clone(),
            app_id: rule.app_id.clone(),
        }
    }

    fn is(&self, rule: &Rule) -> bool {
        match (&self.app_id, &rule.app_id) {
            (None, None) => self.exe.eq_ignore_ascii_case(&rule.exe),
            (Some(a), Some(b)) => a.eq_ignore_ascii_case(b),
            _ => false,
        }
    }

    /// `Code.exe`, the key of [`Project::open_with`].
    pub fn file_name(&self) -> &str {
        self.exe.rsplit(['\\', '/']).next().unwrap_or(&self.exe)
    }

    /// A name to show: `Code`.
    pub fn label(&self) -> String {
        if let Some(id) = &self.app_id {
            // Microsoft.WindowsCalculator_8wekyb3d8bbwe!App
            let package = id.split('_').next().unwrap_or(id);
            return package.rsplit('.').next().unwrap_or(package).into();
        }
        let file = self.file_name();
        let stem = file.len().saturating_sub(4);
        let name = match file.get(stem..) {
            Some(end) if end.eq_ignore_ascii_case(".exe") => &file[..stem],
            _ => file,
        };
        let mut letters = name.chars();
        letters
            .next()
            .map(|first| first.to_uppercase().chain(letters).collect())
            .unwrap_or_default()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OpenItem {
    App(StoredApp),
    Terminal(String),
    /// A folder or a file.
    Path(String),
    /// All web pages of the project, in one window.
    Pages(Vec<String>),
    Agent(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StepState {
    Waiting,
    AlreadyOpen,
    Opened,
    Failed(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpenStep {
    pub item: OpenItem,
    pub state: StepState,
}

impl OpenStep {
    pub fn label(&self) -> String {
        match &self.item {
            OpenItem::App(app) => app.label(),
            OpenItem::Terminal(session) => format!("Terminal: {session}"),
            OpenItem::Path(path) => path.clone(),
            OpenItem::Pages(pages) if pages.len() == 1 => pages[0].clone(),
            OpenItem::Pages(pages) => format!("{} web pages", pages.len()),
            OpenItem::Agent(task) => format!("Echo: {task}"),
        }
    }
}

/// Starts things. Ok means that Windows accepted it, not that a window is up.
pub trait Opener {
    fn app(&mut self, app: &StoredApp, with: Option<&str>) -> Result<(), String>;
    fn terminal(&mut self, session: &str) -> Result<(), String>;
    fn path(&mut self, path: &str) -> Result<(), String>;
    fn pages(&mut self, pages: &[String]) -> Result<(), String>;
    fn agent(&mut self, task: &str) -> Result<(), String>;
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Opening {
    /// Why nothing more was done: a game is running.
    pub paused: Option<String>,
    pub steps: Vec<OpenStep>,
    /// Where every moved or minimised window was before.
    pub undo: Snapshot,
    pub minimised: usize,
    /// Slots whose monitor is not connected, shown on another one.
    pub remapped: usize,
}

/// Everything a setup opens, in order.
pub fn open_items(project: &Project, ws: &Workspace) -> Vec<OpenItem> {
    let mut apps: Vec<StoredApp> = Vec::new();
    for rule in &ws.rules {
        if !apps.iter().any(|app| app.is(rule)) {
            apps.push(StoredApp::of(rule));
        }
    }
    let mut items: Vec<OpenItem> = apps.into_iter().map(OpenItem::App).collect();
    items.extend(project.terminal_session.clone().map(OpenItem::Terminal));
    items.extend(project.folders.iter().cloned().map(OpenItem::Path));
    if !project.pages.is_empty() {
        items.push(OpenItem::Pages(project.pages.clone()));
    }
    items.extend(project.agent_task.clone().map(OpenItem::Agent));
    items
}

/// Whether an app may be started, or why not. Only whole paths to programs:
/// scripts would run through a shell, and a bare name could be anything.
pub fn can_start(app: &StoredApp, deny: &DenyList) -> Result<(), String> {
    if deny.denies(&app.exe) {
        return Err("games and their launchers are left alone".into());
    }
    if app.app_id.is_some() {
        return Ok(());
    }
    let exe = app.exe.replace('/', "\\");
    let letters: Vec<char> = exe.chars().take(3).collect();
    let whole = matches!(letters[..], [drive, ':', '\\'] if drive.is_ascii_alphabetic());
    if !whole {
        return Err("the setup does not say where this app is. Save the windows again".into());
    }
    if !exe.to_lowercase().ends_with(".exe") {
        return Err("only programs can be started, not scripts".into());
    }
    Ok(())
}

/// Whether this is a web address that may go to the browser.
pub fn web_page(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    let rest = ["https://", "http://"]
        .iter()
        .find_map(|start| lower.strip_prefix(start));
    rest.is_some_and(|rest| !rest.is_empty() && !rest.starts_with('/'))
        && !text.contains(|c: char| c.is_whitespace() || c.is_control() || c == '"')
}

/// Opens `items`. With `arrange`, first puts the windows that are open already
/// in place (and minimises the others if the project says so); without it, only
/// those items are tried, for a retry.
///
/// `beat` waits a moment and says whether to go on waiting for windows; `tell`
/// gets every change.
#[allow(clippy::too_many_arguments)]
pub fn open_setup(
    project: &Project,
    ws: &Workspace,
    items: Vec<OpenItem>,
    arrange: bool,
    desk: &mut dyn Desktop,
    deny: &DenyList,
    opener: &mut dyn Opener,
    beat: &mut dyn FnMut() -> bool,
    tell: &mut dyn FnMut(&[OpenStep]),
) -> Result<Opening, String> {
    let text = |error: crate::ApplyError| error.to_string();
    let mut out = Opening::default();
    if let Some(reason) = game_pause(desk, deny).map_err(|error| error.to_string())? {
        out.paused = Some(reason.label());
        return Ok(out);
    }
    out.steps = items
        .into_iter()
        .map(|item| OpenStep {
            item,
            state: StepState::Waiting,
        })
        .collect();
    tell(&out.steps);

    let windows = desk.windows().map_err(|error| error.to_string())?;
    let mut seen: BTreeSet<WindowId> = windows.iter().map(|w| w.id).collect();
    if arrange && project.tidy {
        minimise_rest(ws, &windows, desk, deny, &mut out);
    }
    let mut first = plan(ws, desk, deny).map_err(text)?;
    out.remapped = first.remaps.len();
    if !arrange {
        first
            .moves
            .retain(|m| out.steps.iter().any(|step| belongs(ws, m, &step.item)));
    }
    let report = execute(first, desk);
    settle(ws, &report, StepState::AlreadyOpen, &mut out);
    tell(&out.steps);

    for index in 0..out.steps.len() {
        if out.steps[index].state != StepState::Waiting {
            continue;
        }
        let done = match &out.steps[index].item {
            OpenItem::App(_) if !project.start_apps => Err("not open".into()),
            OpenItem::App(app) => can_start(app, deny).and_then(|()| {
                let with = project
                    .open_with
                    .iter()
                    .find(|(name, _)| name.eq_ignore_ascii_case(app.file_name()))
                    .map(|(_, with)| with.as_str());
                // Still waiting: it is open once its window is there.
                opener.app(app, with).map(|()| StepState::Waiting)
            }),
            OpenItem::Terminal(session) => opener.terminal(session).map(|()| StepState::Opened),
            OpenItem::Path(path) => opener.path(path).map(|()| StepState::Opened),
            OpenItem::Pages(pages) => match pages.iter().find(|page| !web_page(page)) {
                Some(bad) => Err(format!("{bad} is not a web address")),
                None => opener.pages(pages).map(|()| StepState::Opened),
            },
            OpenItem::Agent(task) => opener.agent(task).map(|()| StepState::Opened),
        };
        out.steps[index].state = done.unwrap_or_else(StepState::Failed);
        tell(&out.steps);
    }

    // Some apps show a splash screen first, so go on for a little after the
    // last window came.
    const QUIET_BEATS: u32 = 8;
    let mut quiet = 0;
    let started = |step: &OpenStep| {
        matches!(step.item, OpenItem::App(_))
            && matches!(step.state, StepState::Waiting | StepState::Opened)
    };
    while out.steps.iter().any(started) {
        let waiting = out.steps.iter().any(|s| s.state == StepState::Waiting);
        if (!waiting && quiet >= QUIET_BEATS) || !beat() {
            break;
        }
        quiet += 1;
        let windows = desk.windows().map_err(|error| error.to_string())?;
        let new: BTreeSet<WindowId> = windows
            .iter()
            .map(|w| w.id)
            .filter(|id| !seen.contains(id))
            .collect();
        if new.is_empty() {
            continue;
        }
        let mut next = plan(ws, desk, deny).map_err(text)?;
        if let Some(reason) = &next.paused {
            out.paused = Some(reason.label());
            break;
        }
        next.moves.retain(|m| new.contains(&m.id));
        seen.extend(new);
        if next.moves.is_empty() {
            continue;
        }
        quiet = 0;
        let report = execute(next, desk);
        settle(ws, &report, StepState::Opened, &mut out);
        tell(&out.steps);
    }
    for step in &mut out.steps {
        if step.state == StepState::Waiting {
            step.state = StepState::Failed(match &out.paused {
                Some(reason) => reason.clone(),
                None => "it was started, but no window appeared".into(),
            });
        }
    }
    tell(&out.steps);
    Ok(out)
}

fn belongs(ws: &Workspace, planned: &PlannedMove, item: &OpenItem) -> bool {
    matches!(item, OpenItem::App(app) if app.is(&ws.rules[planned.rule]))
}

/// Writes down how the windows in `report` went.
fn settle(ws: &Workspace, report: &ApplyReport, good: StepState, out: &mut Opening) {
    for result in &report.windows {
        let state = match &result.outcome {
            Outcome::Placed { .. } | Outcome::Elsewhere { .. } => good.clone(),
            // Its next window can still come.
            Outcome::WindowClosed => continue,
            Outcome::Skipped(reason) => StepState::Failed(format!("not moved: {}", why(reason))),
            Outcome::Refused => StepState::Failed("Windows refused to move it".into()),
            Outcome::Failed(error) => StepState::Failed(error.clone()),
        };
        let rule = &ws.rules[result.rule];
        let step = out
            .steps
            .iter_mut()
            .find(|step| matches!(&step.item, OpenItem::App(app) if app.is(rule)));
        if let Some(step) = step {
            // One window that failed is worth more than one that went well.
            if !matches!(step.state, StepState::Failed(_)) {
                step.state = state;
            }
        }
    }
    let known: BTreeSet<WindowId> = out.undo.windows.iter().map(|w| w.id).collect();
    let more = report.undo.windows.iter();
    out.undo
        .windows
        .extend(more.filter(|w| !known.contains(&w.id)).cloned());
}

pub(crate) fn why(reason: &SkipReason) -> &'static str {
    match reason {
        SkipReason::DenyList => "games and their launchers are left alone",
        SkipReason::Fullscreen => "it is full screen",
        SkipReason::Elevated => "it runs as administrator",
        SkipReason::NotResponding => "it is not responding",
    }
}

fn minimise_rest(
    ws: &Workspace,
    windows: &[Window],
    desk: &mut dyn Desktop,
    deny: &DenyList,
    out: &mut Opening,
) {
    for (window, rule) in windows.iter().zip(ws.assign(windows)) {
        if rule.is_some()
            || window.state == WindowState::Minimized
            || skip_reason(window, deny).is_some()
        {
            continue;
        }
        let before = Snapshot::take(desk, &[window.id]);
        if desk.set_state(window.id, WindowState::Minimized).is_ok() {
            out.undo.windows.extend(before.windows);
            out.minimised += 1;
        }
    }
}
