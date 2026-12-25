//! The AI engines Echo can talk to, and the choice between a small, quick
//! model and a bigger one for long requests.
//!
//! A local engine is a separate program that serves OpenAI's chat format on
//! this computer. Echo never starts, downloads or installs one. The cloud ones
//! are used only when the owner picks them; see `cloud.rs`.

use crate::{PlanContext, Planner, PlannerCancellation};
use serde::Deserialize;
use serde_json::{json, Value};
use std::process::Stdio;
use std::thread::JoinHandle;
use std::time::Duration;

/// Makes llama.cpp write nothing but command lines Echo understands.
const GRAMMAR: &str = include_str!("echo.gbnf");

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
pub enum Engine {
    #[default]
    #[serde(rename = "llama.cpp")]
    LlamaCpp,
    #[serde(rename = "unsloth")]
    Unsloth,
    #[serde(rename = "strata")]
    Strata,
    #[serde(rename = "radiance")]
    Radiance,
    #[serde(rename = "magnitude")]
    Magnitude,
    #[serde(rename = "other")]
    Other,
    /// The owner's own Claude Code, signed in with their Claude plan.
    #[serde(rename = "claude code")]
    ClaudeCode,
    /// The owner's own Codex, signed in with their ChatGPT plan.
    #[serde(rename = "codex")]
    Codex,
    /// Any other program of the owner's that speaks the Agent Client Protocol.
    /// Its command is in the address.
    #[serde(rename = "cli")]
    Cli,
    #[serde(rename = "claude api")]
    ClaudeApi,
    #[serde(rename = "openai api")]
    OpenAiApi,
    #[serde(rename = "mistral api")]
    MistralApi,
    /// Any other service with OpenAI's chat format.
    #[serde(rename = "other api")]
    OtherApi,
}

impl Engine {
    pub fn parse(name: &str) -> Result<Self, String> {
        serde_json::from_value(json!(name)).map_err(|_| {
            format!(
                "unknown engine {name:?}: use llama.cpp, unsloth, strata, radiance, magnitude, \
                 other, claude code, codex, cli, claude api, openai api, mistral api or other api"
            )
        })
    }

    /// True when the task leaves this computer.
    pub fn is_cloud(self) -> bool {
        match self {
            Self::LlamaCpp
            | Self::Unsloth
            | Self::Strata
            | Self::Radiance
            | Self::Magnitude
            | Self::Other => false,
            Self::ClaudeCode
            | Self::Codex
            | Self::Cli
            | Self::ClaudeApi
            | Self::OpenAiApi
            | Self::MistralApi
            | Self::OtherApi => true,
        }
    }

    /// Where the engine listens unless it was told otherwise.
    pub(crate) fn default_url(self) -> Option<&'static str> {
        match self {
            Self::LlamaCpp | Self::Strata => Some("http://127.0.0.1:8080"),
            Self::Unsloth => Some("http://127.0.0.1:8888"),
            Self::Radiance => Some("http://127.0.0.1:8000"),
            Self::Magnitude => Some("http://127.0.0.1:10100"),
            Self::OpenAiApi => Some("https://api.openai.com/v1/chat/completions"),
            Self::MistralApi => Some(crate::planner::MISTRAL_URL),
            Self::ClaudeApi => Some("https://api.anthropic.com/v1/messages"),
            Self::Other | Self::OtherApi | Self::ClaudeCode | Self::Codex | Self::Cli => None,
        }
    }

    /// The model name to send when none was chosen, if the engine has one that
    /// means "whatever is loaded".
    pub(crate) fn default_model(self) -> Option<&'static str> {
        match self {
            Self::LlamaCpp => Some(crate::planner::DEFAULT_LLAMA_MODEL),
            Self::Unsloth => Some("default"),
            // Quick and cheap: Echo asks again after every few commands.
            Self::ClaudeCode => settings::default_cloud_model("claude code").map(|m| m.id),
            Self::ClaudeApi => settings::default_cloud_model("claude api").map(|m| m.id),
            Self::OpenAiApi => settings::default_cloud_model("openai api").map(|m| m.id),
            Self::MistralApi => settings::default_cloud_model("mistral api").map(|m| m.id),
            _ => None,
        }
    }

    /// The variable that holds the key. Keys are never read from a file. Claude
    /// and OpenAI get names of ours, because their usual ones would also make
    /// Claude Code and Codex bill the key instead of the plan.
    pub(crate) fn key_variable(self) -> &'static str {
        match self {
            Self::LlamaCpp => "LLAMA_API_KEY",
            Self::Unsloth => "UNSLOTH_STUDIO_AUTH_TOKEN",
            Self::Strata => "STRATA_API_KEY",
            Self::Radiance => "RADIANCE_API_KEY",
            Self::Magnitude => "MAGNITUDE_API_KEY",
            Self::Other => "ECHO_ENGINE_KEY",
            Self::ClaudeApi | Self::ClaudeCode => "ECHO_CLAUDE_KEY",
            Self::OpenAiApi | Self::Codex => "ECHO_OPENAI_KEY",
            Self::MistralApi => "MISTRAL_API_KEY",
            Self::OtherApi | Self::Cli => "ECHO_CLOUD_KEY",
        }
    }

    pub(crate) fn api_key(self) -> Result<Option<String>, String> {
        let name = self.key_variable();
        match std::env::var(name) {
            Ok(key) if key.is_empty() => Ok(None),
            Ok(key) if key.trim() == key && !key.chars().any(char::is_control) => Ok(Some(key)),
            Ok(_) | Err(std::env::VarError::NotUnicode(_)) => {
                Err(format!("{name} must be a single-line value"))
            }
            Err(std::env::VarError::NotPresent) => Ok(None),
        }
    }

    /// Request fields only this engine knows. Thinking is off: it is slow, and
    /// Echo needs commands.
    pub(crate) fn extras(self) -> Value {
        match self {
            Self::LlamaCpp => json!({
                "cache_prompt": true,
                // A Windows checkout embeds the grammar with CRLF; send LF only.
                "grammar": GRAMMAR.replace("\r\n", "\n"),
                "chat_template_kwargs": {"enable_thinking": false},
            }),
            Self::Unsloth => json!({"enable_thinking": false}),
            Self::Strata | Self::Radiance | Self::Magnitude | Self::Other => {
                json!({"chat_template_kwargs": {"enable_thinking": false}})
            }
            // Its models refuse a temperature and count thoughts as output.
            Self::OpenAiApi => json!({
                "temperature": null,
                "max_tokens": null,
                "max_completion_tokens": 4000,
                "reasoning_effort": "low",
            }),
            _ => Value::Null,
        }
    }

    /// Lines may run while the model is still writing only when the reply is
    /// sure to hold no thoughts: by the grammar, or because the service keeps
    /// them apart.
    pub(crate) fn runs_while_writing(self) -> bool {
        matches!(
            self,
            Self::LlamaCpp | Self::OpenAiApi | Self::MistralApi | Self::ClaudeApi
        )
    }

    /// Where on its server the engine answers.
    pub(crate) fn endpoint(self, endpoint: String) -> String {
        match self {
            Self::Magnitude => endpoint.replace("/v1/", "/inference/v1/"),
            _ => endpoint,
        }
    }

    /// Asks the engine to free the model's memory. Engines without such a
    /// request ignore it or answer with an error, which changes nothing.
    pub(crate) fn unload(
        self,
        endpoint: &str,
        model: &str,
        key: Option<&str>,
    ) -> Option<JoinHandle<()>> {
        let path = match self {
            Self::LlamaCpp => "/models/unload",
            Self::Strata => "/model/unload",
            Self::Magnitude => return stop_magnitude(endpoint, model),
            _ => return None,
        };
        let base = endpoint.strip_suffix("/v1/chat/completions")?;
        let mut request = ureq::AgentBuilder::new()
            .redirects(0)
            .timeout(Duration::from_secs(5))
            .build()
            .post(&format!("{base}{path}"));
        if let Some(key) = key {
            request = request.set("Authorization", &format!("Bearer {key}"));
        }
        let body = json!({"model": model});
        // The task is over; nobody has to wait for this.
        Some(std::thread::spawn(move || {
            let _ = request.send_json(body);
        }))
    }
}

/// Magnitude has no request for this, only its own command. Without it the
/// model would keep its memory for an hour, also into a game.
fn stop_magnitude(endpoint: &str, model: &str) -> Option<JoinHandle<()>> {
    let base = endpoint.strip_suffix("/inference/v1/chat/completions")?;
    let health = format!("{base}/health");
    let model = model.to_owned();
    Some(std::thread::spawn(move || {
        let agent = ureq::AgentBuilder::new()
            .redirects(0)
            .timeout(Duration::from_secs(5))
            .build();
        // Its command may start Magnitude when it is closed.
        if agent.get(&health).call().is_err() {
            return;
        }
        let Some(program) = ai_cli::find_program("magnitude") else {
            eprintln!("cannot free the big model's memory: the magnitude command was not found");
            return;
        };
        let mut command = std::process::Command::new(program);
        command
            .args(["models", "stop", &model])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            command.creation_flags(CREATE_NO_WINDOW);
        }
        if !command.status().is_ok_and(|status| status.success()) {
            eprintln!("magnitude did not free the big model's memory");
        }
    }))
}

/// True for a request that needs planning: a long one, or several steps.
pub fn needs_big_model(task: &str) -> bool {
    let task = format!(
        " {} ",
        crate::uia::normalize(task).replace([',', '.', ';'], " ")
    );
    let words = task.split_whitespace().count();
    let has = |any: &[&str]| any.iter().any(|word| task.contains(word));
    words >= 14
        || (words >= 5
            && has(&[
                " then ",
                " after that ",
                " puis ",
                " ensuite ",
                " après ça ",
            ]))
        || (words >= 8 && has(&[" and ", " et "]))
}

/// Short requests go to the small model; long ones to the big one, which is
/// unloaded when the task ends, so it never stays loaded into a game.
pub(crate) struct TwoModels {
    small: Box<dyn Planner>,
    big: Box<dyn Planner>,
    big_ran: bool,
}

impl TwoModels {
    pub(crate) fn new(small: Box<dyn Planner>, big: Box<dyn Planner>) -> Self {
        Self {
            small,
            big,
            big_ran: false,
        }
    }
}

impl Planner for TwoModels {
    fn plan(&mut self, task: &str) -> Result<String, String> {
        self.plan_with_context(task, &PlanContext::default())
    }

    fn plan_with_context(&mut self, task: &str, context: &PlanContext) -> Result<String, String> {
        self.plan_stream_with_context(task, context, &PlannerCancellation::new(), &mut |_| Ok(()))
    }

    fn plan_stream_with_context(
        &mut self,
        task: &str,
        context: &PlanContext,
        cancel: &PlannerCancellation,
        on_chunk: &mut dyn FnMut(&str) -> Result<(), String>,
    ) -> Result<String, String> {
        if needs_big_model(task) {
            self.big_ran = true;
            let mut started = false;
            let result = self
                .big
                .plan_stream_with_context(task, context, cancel, &mut |chunk| {
                    started = true;
                    on_chunk(chunk)
                });
            match result {
                // Not running or too slow: the small model is better than nothing.
                Err(error) if !started && !cancel.is_cancelled() => {
                    eprintln!("the big model did not answer ({error}); using the small one");
                }
                result => return result,
            }
        }
        self.small
            .plan_stream_with_context(task, context, cancel, on_chunk)
    }

    fn may_start_early(&self, task: &str) -> bool {
        !needs_big_model(task) && self.small.may_start_early(task)
    }

    fn finished(&mut self) {
        if std::mem::take(&mut self.big_ran) {
            self.big.finished();
        }
        // The small one stays loaded, that is what makes it quick; this only
        // ends its conversation.
        self.small.finished();
    }
}

impl Drop for TwoModels {
    fn drop(&mut self) {
        self.finished();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_long_or_many_step_requests_need_the_big_model() {
        for task in [
            "open Spotify",
            "click the blue button",
            "search for cats and dogs",
            "ferme cette page",
            "write hello in the search box",
        ] {
            assert!(!needs_big_model(task), "{task}");
        }
        for task in [
            "open Notepad, then write my list",
            "find the invoice from Bob and put its total in my sheet",
            "ouvre Obsidian puis crée une note",
            "look through these settings for anything that slows down my games when I play online",
        ] {
            assert!(needs_big_model(task), "{task}");
        }
    }
}
