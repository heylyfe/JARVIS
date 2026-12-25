use crate::phrases::{
    after, key_press, phrase_lines, spoken_link, typed_text, without_article, CHANGED, CLICK,
    GO_TO, OPEN, SWITCH,
};
pub use crate::phrases::{correction, is_command, is_go_on, may_open_first, spoken};
use crate::speed::{macro_request, LocalState, Macro};
use crate::uia::{find_expected, parse_named_click, ScreenFingerprint, UiaCache, UiaMatch};
use crate::{apps, results};
use crate::{check_lines_with_context, PlanContext, PlanDirective, Planner, PlannerCancellation};

pub struct SpeedPlanner {
    inner: Box<dyn Planner>,
    state: LocalState,
    cache: UiaCache,
    replay: Option<ReplayState>,
    apps: Vec<String>,
}

struct ReplayState {
    request: String,
    macro_value: Macro,
    next: usize,
    turn: usize,
    finished: bool,
}

impl SpeedPlanner {
    pub fn new(inner: Box<dyn Planner>, state: LocalState) -> Self {
        Self {
            inner,
            state,
            cache: UiaCache::default(),
            replay: None,
            apps: Vec::new(),
        }
    }

    /// The full plan in one reply: a local directive, else the inner planner.
    pub fn plan_directive(
        &mut self,
        task: &str,
        context: &PlanContext,
    ) -> Result<PlanDirective, String> {
        match self.local_directive(task, context)? {
            Some(directive) => Ok(directive),
            None => self
                .inner
                .plan_with_context(task, context)
                .map(PlanDirective::new),
        }
    }

    fn local(
        &mut self,
        task: &str,
        context: &PlanContext,
    ) -> Result<Option<PlanDirective>, String> {
        if self
            .replay
            .as_ref()
            .is_some_and(|replay| replay.request != task)
        {
            self.replay = None;
        }
        if macro_request(task).is_some() {
            return self.replay(task, context).map(Some);
        }
        self.replay = None;
        // What a change means is for the model.
        if task.contains(CHANGED) {
            return Ok(None);
        }
        self.instant(task, context)
    }

    fn instant(
        &mut self,
        task: &str,
        context: &PlanContext,
    ) -> Result<Option<PlanDirective>, String> {
        let said = spoken(task);
        if let Some(lines) = phrase_lines(&said, context) {
            return directive(&lines, &lines, context).map(Some);
        }
        if let Some(place) = results::request(&said) {
            let found = results::on_screen(context);
            return match (found.get(place - 1), found.len()) {
                (Some((number, name)), _) => {
                    let source = format!("click @{}", freefall_lines::commands::quote(name));
                    directive(&format!("press #{number}"), &source, context).map(Some)
                }
                // Not a page with results as we know them: the model looks.
                (None, 0) => Ok(None),
                (None, seen) => Ok(Some(PlanDirective::new(format!(
                    "done \"I only see {seen} on the screen. Scroll down and ask again.\""
                )))),
            };
        }
        if let Some(link) = spoken_link(&said) {
            let line = format!("open {}", freefall_lines::commands::quote(&link));
            return directive(&line, &line, context).map(Some);
        }
        if let Some(text) = typed_text(task) {
            let line = format!("type {}", freefall_lines::commands::quote(&text));
            return directive(&line, &line, context).map(Some);
        }
        if let Some(line) = key_press(&said) {
            return directive(&line, &line, context).map(Some);
        }
        // "click X" is only a guess that X is a name, so a miss goes to the model.
        let (target, must_exist) = match said.as_str() {
            "open inbox" | "open my inbox" => ("Inbox".to_string(), true),
            said => match (after(said, SWITCH), after(said, CLICK)) {
                (Some(target), _) => (target.to_string(), true),
                (_, Some(target)) => (target.to_string(), false),
                _ => return self.open(said, context),
            },
        };
        let mut target = target;
        validate_target(&target)?;
        let mut found = self.cache.resolve(&target, context);
        if found == UiaMatch::Missing {
            if let Some(name) = closest_on_screen(&target, context) {
                found = self.cache.resolve(&name, context);
                target = name;
            }
        }
        let number = match found {
            UiaMatch::Unique(number) => number,
            _ if !must_exist => return Ok(None),
            UiaMatch::Ambiguous => {
                return Err(format!(
                    "instant command needs one enabled UIA match for {target:?}; no model call was made"
                ));
            }
            UiaMatch::Missing => {
                // "switch to Obsidian" when nothing on screen has that name.
                if let Some(opened) = self.open(&format!("open {target}"), context)? {
                    return Ok(Some(opened));
                }
                return Err(format!(
                    "instant command could not find {target:?} through UI Automation; no model call was made"
                ));
            }
        };
        let source = format!("click @{}", freefall_lines::commands::quote(&target));
        directive(&format!("press #{number}"), &source, context).map(Some)
    }

    /// "open X" for an installed app, a folder or a well-known website.
    fn open(&mut self, said: &str, context: &PlanContext) -> Result<Option<PlanDirective>, String> {
        let Some(name) = after(said, OPEN).or_else(|| after(said, GO_TO)) else {
            return Ok(None);
        };
        let name = without_article(name);
        let mut target = apps::target(name, &self.apps);
        if target.is_none() || self.apps.is_empty() {
            // It may have been installed since the last look.
            self.apps = self.state.installed_apps();
            target = apps::target(name, &self.apps);
        }
        let Some(target) = target else {
            return Ok(None);
        };
        let line = format!("open {}", freefall_lines::commands::quote(&target));
        directive(&line, &line, context).map(Some)
    }

    fn replay(&mut self, request: &str, context: &PlanContext) -> Result<PlanDirective, String> {
        let continuing = self
            .replay
            .as_ref()
            .is_some_and(|replay| replay.request == request && context.turn > replay.turn);
        if !continuing {
            self.replay = None;
            let name = macro_request(request).unwrap_or("");
            let macro_value = self.state.macro_named(name)?;
            self.replay = Some(ReplayState {
                request: request.to_string(),
                macro_value,
                next: 0,
                turn: context.turn,
                finished: false,
            });
        }
        if self
            .replay
            .as_ref()
            .is_some_and(|replay| replay.finished && context.turn == replay.turn + 1)
        {
            self.replay = None;
            return Ok(PlanDirective::new(format!(
                "done {}",
                freefall_lines::commands::quote("macro finished")
            )));
        }
        let Some(mut replay) = self.replay.take() else {
            return Err("macro replay could not start".into());
        };
        if replay.finished {
            return Err("macro replay stopped because a fresh frame was not received".into());
        }
        if context.turn != replay.turn + 1 && !(replay.next == 0 && context.turn == replay.turn) {
            return Err("macro replay stopped because a fresh frame was not received".into());
        }
        let step_number = replay.next + 1;
        let step = replay.macro_value.steps[replay.next].clone();
        if ScreenFingerprint::capture(context) != step.screen {
            return Err(format!(
                "macro replay stopped at step {step_number}: the screen differs"
            ));
        }
        let (line, source) = match parse_named_click(&step.line)? {
            Some(target) => {
                let expected = step.target.as_ref().ok_or_else(|| {
                    format!("macro replay step {step_number} has no UIA expectation")
                })?;
                match find_expected(context.elements.as_ref(), &target, expected) {
                    UiaMatch::Unique(number) => (format!("press #{number}"), step.line.clone()),
                    UiaMatch::Ambiguous => {
                        return Err(format!(
                            "macro replay stopped at step {step_number}: the element is ambiguous"
                        ));
                    }
                    UiaMatch::Missing => {
                        return Err(format!(
                            "macro replay stopped at step {step_number}: the element is missing"
                        ));
                    }
                }
            }
            None => (step.line.clone(), step.line.clone()),
        };
        let checked = check_lines_with_context(&line, Some(context));
        if checked.len() != 1 {
            return Err(format!(
                "macro replay stopped at step {step_number}: the safety gate rejected the step"
            ));
        }
        let force_confirm = step.require_confirm
            || checked[0].verdict == "confirm"
            || context.mode == Some(crate::Mode::Drive);
        let directive = PlanDirective {
            lines: line,
            source_lines: Some(source),
            allow_vision: false,
            force_confirm,
            defer_turn: true,
        };
        replay.next += 1;
        replay.turn = context.turn;
        replay.finished = replay.next == replay.macro_value.steps.len();
        self.replay = Some(replay);
        Ok(directive)
    }
}

impl Planner for SpeedPlanner {
    fn plan(&mut self, task: &str) -> Result<String, String> {
        self.plan_directive(task, &PlanContext::default())
            .map(|directive| directive.lines)
    }

    fn plan_with_context(&mut self, task: &str, context: &PlanContext) -> Result<String, String> {
        self.plan_directive(task, context)
            .map(|directive| directive.lines)
    }

    fn local_directive(
        &mut self,
        task: &str,
        context: &PlanContext,
    ) -> Result<Option<PlanDirective>, String> {
        self.local(task, context)
    }

    fn may_start_early(&self, task: &str) -> bool {
        macro_request(task).is_none() && self.inner.may_start_early(task)
    }

    fn finished(&mut self) {
        self.inner.finished();
    }

    /// Streams the inner planner. The session asks `local_directive` first.
    fn plan_stream_with_context(
        &mut self,
        task: &str,
        context: &PlanContext,
        cancel: &PlannerCancellation,
        on_chunk: &mut dyn FnMut(&str) -> Result<(), String>,
    ) -> Result<String, String> {
        self.inner
            .plan_stream_with_context(task, context, cancel, on_chunk)
    }
}

/// One command (or the same one a few times) and the end of the task, so nothing waits for a new screenshot
/// (there may be none: "copy that" changes nothing on screen).
fn directive(line: &str, source: &str, context: &PlanContext) -> Result<PlanDirective, String> {
    let count = line.lines().count();
    if line.lines().any(|other| Some(other) != line.lines().next())
        || check_lines_with_context(line, Some(context)).len() != count
    {
        return Err("instant command did not produce exactly one gate-checked line".into());
    }
    Ok(PlanDirective {
        lines: format!("{line}\ndone \"\""),
        source_lines: Some(format!("{source}\ndone \"\"")),
        allow_vision: false,
        force_confirm: false,
        defer_turn: false,
    })
}

/// The name on screen that a misheard one stands for.
fn closest_on_screen(target: &str, context: &PlanContext) -> Option<String> {
    let table = context.elements.as_ref()?;
    let names = table.elements.iter().flat_map(|(_, element)| {
        ["title", "label", "placeholder"]
            .into_iter()
            .filter_map(|key| element.get(key).and_then(|name| name.as_str()))
    });
    apps::closest(target, names).map(str::to_string)
}

fn validate_target(target: &str) -> Result<(), String> {
    if target.is_empty()
        || target.trim() != target
        || target.chars().count() > 256
        || target.chars().any(|ch| ch.is_control())
    {
        return Err("instant UIA target must be printable text of at most 256 characters".into());
    }
    Ok(())
}
