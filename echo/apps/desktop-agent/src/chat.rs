//! Talks with the bigger model picked in Settings, in plain words. Nothing it
//! writes here is ever read as a command.

use crate::engine::Engine;
use crate::planner::{engine_url, local_endpoint, read_local_key, without_thoughts, Server};
use crate::{BigModel, PlannerCancellation, PlannerConfig};
use serde_json::{json, Value};
use std::path::Path;
use std::thread::JoinHandle;
use std::time::Duration;

pub struct BigChat {
    engine: Engine,
    endpoint: String,
    model: String,
    api_key: Option<String>,
}

/// What the engine says about the model before it is asked anything.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Found {
    Yes,
    /// The engine runs, but has no such model.
    Missing,
    /// Nothing answers at its address.
    EngineOff,
}

impl BigChat {
    /// The bigger model on this PC whose name holds `name`. None when another
    /// one is picked, one in the cloud, or none.
    pub fn named(name: &str, settings: Option<&Path>) -> Result<Option<Self>, String> {
        let big = PlannerConfig::from_env()?.with_settings(settings)?.big;
        big.filter(|big| !big.engine.is_cloud() && has(&big.model, name))
            .map(Self::new)
            .transpose()
    }

    /// A bigger model given directly by engine, address and model name.
    /// None when the engine is a cloud one or the model name does not hold
    /// `name`. Used when the caller reads the pick from its own settings file.
    pub fn from_picked(
        name: &str,
        engine: &str,
        url: &str,
        model: &str,
        key_file: Option<&Path>,
    ) -> Result<Option<Self>, String> {
        let engine = Engine::parse(engine)?;
        if engine.is_cloud() || !has(model, name) {
            return Ok(None);
        }
        let mut chat = Self::new(BigModel {
            engine,
            url: url.to_string(),
            model: model.to_string(),
        })?;
        if chat.api_key.is_none() && engine == Engine::LlamaCpp {
            chat.api_key = read_local_key(key_file)?;
        }
        Ok(Some(chat))
    }

    fn new(big: BigModel) -> Result<Self, String> {
        let endpoint = local_endpoint(engine_url(big.engine, &big.url)?, "big model")?;
        Ok(Self {
            endpoint: big.engine.endpoint(endpoint),
            api_key: big.engine.api_key()?,
            engine: big.engine,
            model: big.model,
        })
    }

    /// Looks for a model with this name in the engine's own list, because
    /// Magnitude lets any loaded model answer to a name it does not know.
    pub fn find(&self, name: &str) -> Found {
        let mut request = ureq::AgentBuilder::new()
            .redirects(0)
            .timeout_connect(Duration::from_secs(1))
            .timeout(Duration::from_secs(5))
            .build()
            .get(&self.endpoint.replace("/chat/completions", "/models"));
        if let Some(key) = &self.api_key {
            request = request.set("Authorization", &format!("Bearer {key}"));
        }
        let list: Option<Value> = match request.call() {
            Err(ureq::Error::Transport(_)) => return Found::EngineOff,
            Err(_) => None,
            Ok(answer) => answer.into_json().ok(),
        };
        match list.as_ref().and_then(|list| list["data"].as_array()) {
            Some(models)
                if !models
                    .iter()
                    .any(|model| model["id"].as_str().is_some_and(|id| has(id, name))) =>
            {
                Found::Missing
            }
            // No list is no proof, the first question will tell.
            _ => Found::Yes,
        }
    }

    /// `messages` are in OpenAI's chat format. Loads the model when needed.
    pub fn ask(
        &self,
        messages: Vec<Value>,
        timeout: Duration,
        cancel: &PlannerCancellation,
        on_words: &mut dyn FnMut(&str),
    ) -> Result<String, String> {
        let mut extras = self.engine.extras();
        if let Some(extras) = extras.as_object_mut() {
            extras.remove("grammar");
            extras.insert("temperature".into(), Value::Null);
        }
        let server = Server {
            endpoint: &self.endpoint,
            model: &self.model,
            api_key: self.api_key.as_deref(),
            timeout,
            extras,
            whole_reply: false,
        };
        let mut start = String::new();
        let mut open = false;
        let reply = server.stream(messages, cancel, &mut |words| {
            if open {
                on_words(words);
                return Ok(());
            }
            start.push_str(words);
            // "<think>" and the like must not be said aloud; the whole reply
            // is cleaned below.
            open = !start.trim().is_empty() && !start.trim_start().starts_with('<');
            if open {
                on_words(&start);
            }
            Ok(())
        })?;
        without_thoughts(reply)
    }

    /// Gives the model's memory back. Wait for the thread only before exiting.
    pub fn unload(&self) -> Option<JoinHandle<()>> {
        self.engine
            .unload(&self.endpoint, &self.model, self.api_key.as_deref())
    }
}

fn has(model: &str, name: &str) -> bool {
    model.to_lowercase().contains(name)
}

/// One message in the chat format.
pub fn message(role: &str, text: &str) -> Value {
    json!({"role": role, "content": text})
}
