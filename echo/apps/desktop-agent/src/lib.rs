//! Desktop Agent brain, phases 2 to 6 of the Rust port of Echo
//! (https://github.com/deegolol/echo, MIT). See docs/desktop-agent/PLAN.md.
//!
//! The control port keeps its original JSON-lines wire. The session module
//! speaks Echo's Rust client protocol; every planner line still goes through
//! Echo's streaming parser and safety gate before it can reach that client.

pub mod apps;
pub mod chat;
mod cloud;
pub mod control;
pub mod engine;
mod guide;
pub mod indicator;
pub mod instant;
pub mod job_card;
#[cfg(target_os = "linux")]
pub mod linux;
pub mod mcp;
mod outgoing;
mod phrases;
pub mod planner;
pub mod prompt;
mod results;
mod risk;
pub mod session;
pub mod settings;
mod small;
pub mod speed;
pub mod takeover;
mod talk;
pub mod uia;
mod undo;
pub mod vision;
mod waits;

pub use engine::Engine;
pub use instant::SpeedPlanner;
pub use planner::{BigModel, LlamaServerPlanner, MistralPlanner, PlannerConfig, PlannerKind};
pub use settings::EchoSettings;
pub use speed::{HistoryEntry, LocalState, Macro, MacroStep};

use crate::session::SessionHandle;
use freefall_gate::{Action, Platform, Rules};
use freefall_lines::elements::ElementTable;
use freefall_lines::{parse_line, Elements, LineParser, Parsed};
use serde_json::{json, Value};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};

/// Echo's input modes. `Drive` exists so it can be refused by name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    DryRun,
    Background,
    Guide,
    Drive,
}

impl Mode {
    pub fn parse(s: &str) -> Result<Self, String> {
        match s {
            "dry-run" => Ok(Self::DryRun),
            "background" => Ok(Self::Background),
            "guide" => Ok(Self::Guide),
            "drive" => Ok(Self::Drive),
            _ => Err("mode unavailable on this client".into()),
        }
    }
    pub fn as_str(self) -> &'static str {
        match self {
            Self::DryRun => "dry-run",
            Self::Background => "background",
            Self::Guide => "guide",
            Self::Drive => "drive",
        }
    }
}

/// The latest client observations supplied to a planner. JPEG bytes are only
/// used by HTTP planners that support image content; the line parser always
/// receives the validated element table and frame bounds.
#[derive(Clone, Debug, Default)]
pub struct PlanContext {
    pub frame_seq: Option<u32>,
    pub frame_width: Option<u32>,
    pub frame_height: Option<u32>,
    pub frame_display: Option<u32>,
    pub frame_window: Option<String>,
    pub frame_jpeg: Option<Vec<u8>>,
    pub elements: Option<ElementTable>,
    pub history: Vec<String>,
    pub turn: usize,
    pub mode: Option<Mode>,
    /// The person wants to know something, so the answer is one `done` line.
    pub question: bool,
}

#[derive(Clone, Debug)]
pub struct PlanDirective {
    pub lines: String,
    pub source_lines: Option<String>,
    pub allow_vision: bool,
    pub force_confirm: bool,
    pub defer_turn: bool,
}

impl PlanDirective {
    pub fn new(lines: String) -> Self {
        Self {
            lines,
            source_lines: None,
            allow_vision: true,
            force_confirm: false,
            defer_turn: false,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct PlannerCancellation {
    cancelled: Arc<AtomicBool>,
}

impl From<Arc<AtomicBool>> for PlannerCancellation {
    fn from(cancelled: Arc<AtomicBool>) -> Self {
        Self { cancelled }
    }
}

impl PlannerCancellation {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::SeqCst);
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::SeqCst)
    }

    pub fn check(&self) -> Result<(), String> {
        if self.is_cancelled() {
            Err(CANCELLED.into())
        } else {
            Ok(())
        }
    }
}

/// The error of a planner that was stopped.
pub(crate) const CANCELLED: &str = "planner cancelled";

/// Produces an untrusted planner reply for a task. [`Brain`] always sends the
/// reply through [`LineParser`] and the safety gate before reporting it.
pub trait Planner: Send {
    /// Reply text in Echo's grammar (`click 10 20`, `type "hi"`, `press ctrl+t`),
    /// or Err with a question for the user. This is not an approval to act.
    fn plan(&mut self, task: &str) -> Result<String, String>;

    fn plan_with_context(&mut self, task: &str, _context: &PlanContext) -> Result<String, String> {
        self.plan(task)
    }

    /// Lines this planner knows without a model: instant commands and macros.
    /// `None` means the task needs a normal plan.
    fn local_directive(
        &mut self,
        _task: &str,
        _context: &PlanContext,
    ) -> Result<Option<PlanDirective>, String> {
        Ok(None)
    }

    /// True if a plan may be made before the person finished talking. Not where
    /// a guess costs money, leaves this PC, or loads a big model.
    fn may_start_early(&self, _task: &str) -> bool {
        false
    }

    /// The task is over; free what was only needed for it.
    fn finished(&mut self) {}

    fn plan_stream(
        &mut self,
        task: &str,
        cancel: &PlannerCancellation,
        on_chunk: &mut dyn FnMut(&str) -> Result<(), String>,
    ) -> Result<String, String> {
        cancel.check()?;
        let lines = self.plan(task)?;
        cancel.check()?;
        on_chunk(&lines)?;
        Ok(lines)
    }

    fn plan_stream_with_context(
        &mut self,
        task: &str,
        context: &PlanContext,
        cancel: &PlannerCancellation,
        on_chunk: &mut dyn FnMut(&str) -> Result<(), String>,
    ) -> Result<String, String> {
        cancel.check()?;
        let lines = self.plan_with_context(task, context)?;
        cancel.check()?;
        on_chunk(&lines)?;
        Ok(lines)
    }
}

/// The default planner: the task text is already command lines. Anything else
/// ends on a plain question, so a caller never mistakes it for done.
pub struct LinesPlanner;

impl Planner for LinesPlanner {
    fn plan(&mut self, task: &str) -> Result<String, String> {
        let any = task.lines().any(|l| {
            matches!(
                parse_line(l, None, None, 0, None, true).map(repair_parsed),
                Some(Parsed::Command(_))
            )
        });
        if any {
            Ok(task.to_string())
        } else {
            Err("Lines planner expects command lines such as `press ctrl+t`; select `local` or `mistral` in config for plain language.".into())
        }
    }
}

/// One checked line: what it is and what the gate says.
#[derive(Clone, Debug, PartialEq)]
pub struct Checked {
    pub line: String,
    /// "allow", "confirm", "deny" or "rejected".
    pub verdict: &'static str,
    pub reason: String,
}

/// Parse a complete reply with Echo's streaming parser and gate every line.
/// Prose and code fences are not commands; rejected lines remain visible.
pub fn check_lines(lines: &str) -> Vec<Checked> {
    check_lines_with_context(lines, None)
}

pub fn check_lines_with_context(lines: &str, context: Option<&PlanContext>) -> Vec<Checked> {
    let (width, height) = context.map_or((None, None), |context| {
        (
            context.frame_width.map(i64::from),
            context.frame_height.map(i64::from),
        )
    });
    let elements = context_elements(context);
    let mut parser = LineParser::new(width, height, "pixels", elements, true)
        .expect("pixels is a valid coordinate space");
    let mut parsed: Vec<Parsed> = parser
        .feed(lines)
        .into_iter()
        .map(repair_parsed)
        .collect();
    parsed.extend(parser.flush().into_iter().map(repair_parsed));
    let rules = Rules::new(Platform::host());
    parsed
        .into_iter()
        .filter_map(|parsed| check_parsed(parsed, &rules))
        .collect()
}

/// Echo's pinned line parser refuses any `open` argument that starts with
/// `scheme:`. A Windows drive path such as `C:\Users\...` is a path, not a
/// URL scheme (Echo's own `open` backend treats it that way), so recover it
/// as an `open` command with the same unescaped text.
pub(crate) fn repair_parsed(parsed: Parsed) -> Parsed {
    if let Parsed::Rejected(rejected) = &parsed {
        if rejected.reason.starts_with("open_scheme_refused") {
            if let Some(text) = drive_open_text(&rejected.raw) {
                let args = match json!({ "text": text }) {
                    Value::Object(args) => args,
                    _ => unreachable!("object literal"),
                };
                return Parsed::Command(freefall_lines::Command::new(
                    "open",
                    args,
                    &rejected.raw,
                    rejected.index,
                ));
            }
        }
    }
    parsed
}

fn drive_open_text(raw: &str) -> Option<String> {
    let (verb, rest) = raw.trim().split_once(char::is_whitespace)?;
    if !verb.eq_ignore_ascii_case("open") {
        return None;
    }
    let rest = rest.trim_start();
    if !rest.starts_with(['"', '\'']) {
        return None;
    }
    let text = freefall_lines::commands::unquote(rest);
    let b = text.as_bytes();
    (b.len() >= 3
        && b[0].is_ascii_alphabetic()
        && b[1] == b':'
        && (b[2] == b'\\' || b[2] == b'/'))
    .then_some(text)
}

pub(crate) fn context_elements(context: Option<&PlanContext>) -> Option<Elements> {
    context.and_then(|context| {
        context.elements.as_ref().map(|table| Elements {
            table: Value::String(table.table.clone()),
            items: table
                .elements
                .iter()
                .map(|(n, element)| (*n, Value::Object(element.clone())))
                .collect(),
        })
    })
}

/// The parts of a parsed line that Echo's rules read.
pub(crate) fn gate_command(c: &freefall_lines::Command) -> freefall_gate::Command {
    let a = |k: &str| c.args.get(k);
    freefall_gate::Command {
        verb: c.verb.clone(),
        text: a("text").and_then(Value::as_str).map(str::to_string),
        keys: a("keys").and_then(Value::as_array).map(|v| {
            v.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        }),
        key: a("key").and_then(Value::as_str).map(str::to_string),
        modifier: a("modifier").and_then(Value::as_bool),
    }
}

pub(crate) fn check_parsed(parsed: Parsed, rules: &Rules) -> Option<Checked> {
    match parsed {
        Parsed::Rejected(r) => Some(Checked {
            line: r.raw,
            verdict: "rejected",
            reason: r.reason,
        }),
        Parsed::Command(c) => {
            let ruled = rules.rule_check(&gate_command(&c), &[]);
            let (verdict, reason) = match crate::risk::keep_ctrl_alt_ask(&c, rules, ruled) {
                Some(v) => (v.action, v.reason),
                None => (Action::Allow, String::new()),
            };
            Some(Checked {
                line: c.as_written().to_string(),
                verdict: verdict.as_str(),
                reason,
            })
        }
    }
}

struct Task {
    id: u64,
    title: String,
    state: &'static str,
    notes: Vec<String>,
    asked: bool,
}

impl Task {
    fn describe(&self) -> Value {
        let outcome = match self.state {
            "stopped" => json!("stopped"),
            "done" if self.asked => json!("needs_input"),
            "done" => json!("completed"),
            _ => Value::Null,
        };
        json!({
            "task_id": self.id, "title": self.title, "state": self.state,
            "notes": self.notes, "origin": "model", "outcome": outcome,
        })
    }
}

/// The brain: answers Echo control requests.
pub struct Brain {
    mode: Mode,
    tasks: Vec<Task>,
    next_id: u64,
    planner: Box<dyn Planner>,
    session: Option<SessionHandle>,
}

/// The card on the screen shows this much, and the person must see it all.
const AGENT_MAX: usize = 160;

/// Signs that could make the card read otherwise than what runs.
fn hidden(c: char) -> bool {
    c.is_control()
        || matches!(c, '\u{ad}' | '\u{61c}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}'
            | '\u{2060}'..='\u{206f}' | '\u{feff}')
}

fn one_line(text: &str) -> String {
    let text = text.replace(hidden, " ");
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The lines another AI program wrote, if the person can judge them.
fn agent_lines(lines: &Value) -> Result<String, String> {
    let lines: Vec<&str> = lines
        .as_array()
        .and_then(|lines| lines.iter().map(Value::as_str).collect())
        .ok_or("lines must be a list of texts")?;
    let shown = lines.join("\n");
    if lines.is_empty() || lines.iter().any(|line| line.contains(hidden)) {
        return Err("send at least one line, each without line breaks or hidden signs".into());
    }
    if shown.chars().count() > AGENT_MAX {
        return Err(format!(
            "at most {AGENT_MAX} characters at once, so the person can read them all"
        ));
    }
    let numbered = |line: &&str| {
        let mut words = line.split_whitespace();
        words.nth(1).is_some_and(|word| word.starts_with('#'))
    };
    if lines.iter().any(numbered) {
        return Err("use click @\"name\" instead of a number the person cannot read".into());
    }
    Ok(shown)
}

impl Brain {
    pub fn new(planner: Box<dyn Planner>) -> Self {
        Self {
            mode: Mode::Guide,
            tasks: Vec::new(),
            next_id: 1,
            planner,
            session: None,
        }
    }

    pub fn with_session(planner: Box<dyn Planner>, session: SessionHandle) -> Self {
        let mut brain = Self::new(planner);
        brain.session = Some(session);
        brain
    }

    fn mode_for(&self, m: Option<&str>) -> Result<Mode, String> {
        let mode = m.map(Mode::parse).transpose()?.unwrap_or(self.mode);
        if mode == Mode::Drive {
            return Err("drive requires explicit app consent".into());
        }
        Ok(mode)
    }

    /// One request (`{"op": ...}`) to `{"value": ...}` or `{"error": ...}`.
    pub fn handle(&mut self, req: &Value) -> Value {
        match self.call(req) {
            Ok(v) => json!({ "value": v }),
            Err(e) => json!({ "error": e }),
        }
    }

    fn call(&mut self, req: &Value) -> Result<Value, String> {
        let s = |k: &str| req.get(k).and_then(Value::as_str);
        match s("op").unwrap_or("") {
            "run_task" => {
                let text = s("text")
                    .filter(|t| !t.trim().is_empty())
                    .ok_or("run_task needs text")?;
                if let Some(name) = s("macro") {
                    crate::speed::validate_macro_name(name)?;
                    if text != format!("macro:{name}") {
                        return Err("macro and text fields disagree".into());
                    }
                }
                // Only a spoken task may ask for Drive; the session then checks
                // Settings and its own consent.
                let spoken = s("mode") == Some("drive") && s("origin") == Some("voice");
                let mode = if spoken && self.session.is_some() {
                    Mode::Drive
                } else {
                    self.mode_for(s("mode"))?
                };
                if let Some(session) = self.session.clone() {
                    let value = session.run_task(text, mode)?;
                    let id = value
                        .get("task_id")
                        .and_then(Value::as_u64)
                        .ok_or("Echo session returned no task id")?;
                    self.tasks.push(Task {
                        id,
                        title: text.lines().next().unwrap_or("").chars().take(80).collect(),
                        state: "running",
                        notes: Vec::new(),
                        asked: false,
                    });
                    return Ok(value);
                }
                let id = self.next_id;
                self.next_id += 1;
                let mut task = Task {
                    id,
                    title: text.lines().next().unwrap_or("").chars().take(80).collect(),
                    state: "done",
                    notes: Vec::new(),
                    asked: false,
                };
                match self.planner.plan(text) {
                    Err(q) => {
                        task.notes.push(q);
                        task.asked = true;
                    }
                    Ok(lines) => {
                        let checked = check_lines(&lines);
                        if checked.is_empty() {
                            task.asked = true;
                            task.notes.push("planner returned no command lines".into());
                        }
                        for c in checked {
                            if c.verdict != "allow" {
                                task.asked = true;
                            }
                            task.notes.push(note(&c, mode));
                        }
                    }
                }
                let d = task.describe();
                self.tasks.push(task);
                Ok(d)
            }
            // Only from the talk key, like a spoken task.
            "hold" | "change" | "prepare" => {
                if s("origin") != Some("voice") {
                    return Err("only the person can do this, by voice".into());
                }
                let session = self.session.clone().ok_or("no Echo session")?;
                match s("op") {
                    Some("hold") => session.hold(),
                    Some("prepare") => session.prepare(s("text").unwrap_or("")),
                    _ => session.change(s("text").unwrap_or("")),
                }
            }
            "agent_task" => {
                let session = self.session.clone().ok_or("no Echo session")?;
                let name: String = one_line(s("name").unwrap_or("?"))
                    .chars()
                    .take(30)
                    .collect();
                if req.get("look") == Some(&Value::Bool(true)) {
                    let text = "see the names and texts on your screen";
                    return session.agent_task(&name, text, Some(crate::session::LOOK.into()));
                }
                let lines = match req.get("lines") {
                    None => None,
                    Some(lines) => Some(agent_lines(lines)?),
                };
                let text = s("text").map(one_line).unwrap_or_default();
                if text.is_empty() || text.chars().count() > AGENT_MAX {
                    return Err(format!("say in 1 to {AGENT_MAX} characters what to do"));
                }
                session.agent_task(&name, &text, lines)
            }
            "task_status" => {
                let id = req
                    .get("id")
                    .and_then(Value::as_u64)
                    .ok_or("task_status needs id")?;
                if let Some(session) = self.session.clone() {
                    return session
                        .task_status(id)
                        .ok_or_else(|| "unknown task: not started in this app session".into());
                }
                self.tasks
                    .iter()
                    .find(|t| t.id == id)
                    .map(Task::describe)
                    .ok_or_else(|| "unknown task: not started in this app session".into())
            }
            "tasks" => {
                if let Some(session) = self.session.clone() {
                    Ok(Value::Array(session.tasks()))
                } else {
                    Ok(Value::Array(
                        self.tasks.iter().map(Task::describe).collect(),
                    ))
                }
            }
            "save_macro" => {
                let id = req
                    .get("id")
                    .and_then(Value::as_u64)
                    .ok_or("save_macro needs id")?;
                let name = s("name").ok_or("save_macro needs name")?;
                let session = self
                    .session
                    .clone()
                    .ok_or("saving a macro needs a connected Echo session")?;
                session.save_macro(id, name)
            }
            "history" => {
                if let Some(session) = self.session.clone() {
                    session.history()
                } else {
                    let start = self.tasks.len().saturating_sub(20);
                    Ok(Value::Array(
                        self.tasks[start..].iter().map(Task::describe).collect(),
                    ))
                }
            }
            "forget_history" => {
                self.tasks.clear();
                if let Some(session) = self.session.clone() {
                    session.forget_history()
                } else {
                    Ok(json!({ "forgotten": true }))
                }
            }
            "act" => {
                let mode = self.mode_for(None)?;
                let lines: Vec<&str> = req
                    .get("lines")
                    .and_then(Value::as_array)
                    .ok_or("act needs lines")?
                    .iter()
                    .filter_map(Value::as_str)
                    .collect();
                Ok(json!(check_lines(&lines.join("\n"))
                    .iter()
                    .map(|c| note(c, mode))
                    .collect::<Vec<_>>()))
            }
            "freeze" => {
                let session = self
                    .session
                    .clone()
                    .ok_or_else(|| "Echo is not running".to_string())?;
                session.freeze()
            }
            "resume" => {
                let session = self
                    .session
                    .clone()
                    .ok_or_else(|| "Echo is not running".to_string())?;
                session.resume()
            }
            "undo_job" => {
                let id = req
                    .get("id")
                    .and_then(Value::as_u64)
                    .ok_or("undo_job needs id")?;
                let session = self
                    .session
                    .clone()
                    .ok_or_else(|| "Echo is not running".to_string())?;
                session.undo_job(id)
            }
            "stop" => {
                if let Some(session) = self.session.clone() {
                    let value = session.stop()?;
                    for t in &mut self.tasks {
                        if t.state != "done" {
                            t.state = "stopped";
                        }
                    }
                    return Ok(value);
                }
                for t in &mut self.tasks {
                    if t.state != "done" {
                        t.state = "stopped";
                    }
                }
                Ok(json!({ "stopped": true }))
            }
            "set_mode" => {
                let requested = s("mode").ok_or("set_mode needs mode")?;
                if self.session.is_some() {
                    return Err("mode is selected by the connected Echo client".into());
                }
                self.mode = self.mode_for(Some(requested))?;
                Ok(json!({ "mode": self.mode.as_str() }))
            }
            "observe" | "decide" => Err("not in phase 2: no screen capture yet".into()),
            other => Err(format!("unknown op {other:?}")),
        }
    }
}

fn note(c: &Checked, mode: Mode) -> String {
    let what = match c.verdict {
        "allow" => format!("would {} ({}, not sent in phase 2)", c.line, mode.as_str()),
        "confirm" => format!("needs your OK: {} ({})", c.line, c.reason),
        "deny" => format!("blocked: {} ({})", c.line, c.reason),
        _ => format!("not a command: {} ({})", c.line, c.reason),
    };
    what
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drive_open_paths_are_commands_and_not_url_schemes() {
        let checked = check_lines("open \"C:\\\\Users\\\\Nate\\\\Documents\\\\notes.txt\"");
        assert_eq!(checked.len(), 1);
        assert_eq!(checked[0].verdict, "allow");
        assert_eq!(
            checked[0].line,
            "open \"C:\\\\Users\\\\Nate\\\\Documents\\\\notes.txt\""
        );
        assert!(matches!(
            check_lines("open \"~/Documents/notes.txt\"").first().map(|c| c.verdict),
            Some("allow")
        ));
        let refused = check_lines("open \"ftp://example.com/file\"");
        assert_eq!(refused.len(), 1);
        assert_eq!(refused[0].verdict, "rejected");
        assert!(refused[0].reason.starts_with("open_scheme_refused"));
    }
}
