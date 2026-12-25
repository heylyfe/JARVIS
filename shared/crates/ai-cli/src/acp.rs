//! One conversation with a program that speaks the Agent Client Protocol,
//! version 1: https://agentclientprotocol.com/protocol/v1/overview
//!
//! These programs are made to read files and run commands by themselves. Here
//! they may only answer. They get an empty folder, no access through us, and
//! are ended at the first tool they try to use.

use crate::{client, command_words, program_of, words_of, Folder, Model, Program};
use serde_json::{json, Value};
use std::process::Command;
use std::time::Duration;

type GoOn<'a> = &'a dyn Fn() -> Result<(), String>;

/// OpenCode allows its tools unless its settings say otherwise.
const OPENCODE: (&str, &str) = ("OPENCODE_CONFIG_CONTENT", r#"{"permission":{"*":"deny"}}"#);

pub struct Acp {
    program: Program,
    session: String,
    next_id: u64,
    timeout: Duration,
    pub models: Vec<Model>,
    /// Whether it takes pictures.
    pub pictures: bool,
}

impl Acp {
    /// Starts the program and picks `model`, or keeps its own when empty.
    pub fn start(
        command: &str,
        model: &str,
        timeout: Duration,
        go_on: GoOn,
    ) -> Result<Self, String> {
        let file = program_of(command).ok_or("it is not installed on this PC")?;
        let mut process = Command::new(file);
        process.args(command_words(command).into_iter().skip(1));
        process.env(OPENCODE.0, OPENCODE.1);
        let mut acp = Self {
            program: Program::start(process, Folder::new()?)?,
            session: String::new(),
            next_id: 0,
            timeout,
            models: Vec::new(),
            pictures: false,
        };
        let hello = json!({
            "protocolVersion": 1,
            "clientCapabilities": {
                "fs": {"readTextFile": false, "writeTextFile": false},
                "terminal": false,
            },
            "clientInfo": client(),
        });
        let answer = acp.call("initialize", hello, go_on, &mut |_| Ok(()))?;
        acp.pictures = answer["agentCapabilities"]["promptCapabilities"]["image"] == true;
        let folder = json!({"cwd": acp.program.folder(), "mcpServers": []});
        let session = acp.call("session/new", folder, go_on, &mut |_| Ok(()))?;
        acp.session = session["sessionId"]
            .as_str()
            .ok_or("it did not start a conversation")?
            .into();
        let found = model_choice(&session);
        acp.models = found.models;
        if !model.is_empty() {
            let (method, key) = match &found.option {
                Some(option) => ("session/set_config_option", ("configId", option.as_str())),
                None => ("session/set_model", ("modelId", model)),
            };
            let mut params = json!({"sessionId": acp.session, key.0: key.1});
            if found.option.is_some() {
                params["value"] = model.into();
            }
            acp.call(method, params, go_on, &mut |_| Ok(()))?;
        }
        Ok(acp)
    }

    /// Asks the next question of the conversation. `jpeg` is in base64.
    pub fn ask(
        &mut self,
        text: &str,
        jpeg: Option<String>,
        go_on: GoOn,
        on_text: &mut dyn FnMut(&str) -> Result<(), String>,
    ) -> Result<(), String> {
        let mut prompt = vec![json!({"type": "text", "text": text})];
        if let Some(jpeg) = jpeg.filter(|_| self.pictures) {
            prompt.push(json!({"type": "image", "mimeType": "image/jpeg", "data": jpeg}));
        }
        let params = json!({"sessionId": self.session, "prompt": prompt});
        let answer = self.call("session/prompt", params, go_on, on_text)?;
        match answer["stopReason"].as_str() {
            Some("end_turn") | None => Ok(()),
            Some("refusal") => Err("the model declined this request".into()),
            Some(other) => Err(format!("it stopped early: {}", words_of(&json!(other)))),
        }
    }

    fn call(
        &mut self,
        method: &str,
        params: Value,
        go_on: GoOn,
        on_text: &mut dyn FnMut(&str) -> Result<(), String>,
    ) -> Result<Value, String> {
        let id = self.next_id;
        self.next_id += 1;
        let question = json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});
        self.program.ask(format!("{question}\n"));
        let mut result = Value::Null;
        self.program.answer(self.timeout, go_on, &mut |event| {
            if let Some(method) = event["method"].as_str() {
                let update = &event["params"]["update"];
                return match (method, update["sessionUpdate"].as_str()) {
                    ("session/update", Some("agent_message_chunk")) => {
                        if let Some(piece) = update["content"]["text"].as_str() {
                            on_text(piece)?;
                        }
                        Ok(false)
                    }
                    ("session/update", Some("tool_call" | "tool_call_update"))
                    | ("session/request_permission", _) => {
                        Err("it tried to use its own tools, so Echo stopped it".into())
                    }
                    // Anything else it asks of us is a tool too.
                    (_, _) if !event["id"].is_null() => {
                        Err("it asked for something Echo does not give".into())
                    }
                    _ => Ok(false),
                };
            }
            if event["id"] != id {
                return Ok(false);
            }
            if !event["error"].is_null() {
                let words = words_of(&event["error"]["message"]);
                // "auth_required" in the protocol.
                return Err(if event["error"]["code"] == -32000 {
                    format!("sign in to it first, in a terminal ({words})")
                } else {
                    words
                });
            }
            result = event["result"].clone();
            Ok(true)
        })?;
        Ok(result)
    }
}

struct Choice {
    /// The option that picks the model, or none for the older way.
    option: Option<String>,
    models: Vec<Model>,
}

/// Newer programs have an option for the model, older ones a list of models.
fn model_choice(session: &Value) -> Choice {
    let options = session["configOptions"].as_array().into_iter().flatten();
    let mut options = options.filter(|option| option["type"] == "select");
    let picks_model = |option: &&Value| option["category"] == "model" || option["id"] == "model";
    if let Some(option) = options.find(picks_model) {
        let now = &option["currentValue"];
        let mut models = Vec::new();
        for one in option["options"].as_array().into_iter().flatten() {
            // Some put their models in groups.
            match one["options"].as_array() {
                Some(group) => models.extend(group.iter().filter_map(|m| model(m, "value", now))),
                None => models.extend(model(one, "value", now)),
            }
        }
        return Choice {
            option: option["id"].as_str().map(String::from),
            models,
        };
    }
    let list = &session["models"];
    let models = list["availableModels"].as_array().into_iter().flatten();
    Choice {
        option: None,
        models: models
            .filter_map(|one| model(one, "modelId", &list["currentModelId"]))
            .collect(),
    }
}

fn model(one: &Value, key: &str, now: &Value) -> Option<Model> {
    let id = one[key].as_str()?;
    Some(Model {
        id: id.into(),
        name: one["name"].as_str().unwrap_or(id).into(),
        default: one[key] == *now,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn models_come_from_an_option_in_groups_or_the_older_list() {
        let ids = |choice: &Choice| {
            let models = choice.models.iter();
            models
                .map(|m| (m.id.clone(), m.default))
                .collect::<Vec<_>>()
        };
        let both = [("a".to_owned(), false), ("b".to_owned(), true)];
        let new = model_choice(&json!({"configOptions": [
            {"id": "mode", "category": "mode", "type": "select", "options": []},
            {"id": "llm", "category": "model", "type": "select", "currentValue": "b", "options": [
                {"value": "a", "name": "A"},
                {"group": "g", "name": "G", "options": [{"value": "b", "name": "B"}]},
            ]},
        ]}));
        assert_eq!(new.option.as_deref(), Some("llm"));
        assert_eq!(ids(&new), both);
        let old = model_choice(
            &json!({"models": {"currentModelId": "b", "availableModels": [
                {"modelId": "a", "name": "A"}, {"modelId": "b"},
            ]}}),
        );
        assert_eq!((old.option.clone(), ids(&old)), (None, both.to_vec()));
        assert!(model_choice(&json!({})).models.is_empty());
    }
}
