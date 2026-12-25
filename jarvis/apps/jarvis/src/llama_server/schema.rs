use std::collections::{BTreeMap, BTreeSet};

use serde_json::{json, Map, Value};

use crate::{
    error::{CoreError, Result},
    tool::ToolDefinition,
};

/// llama.cpp refuses a whole grammar in which something may repeat more often.
const MAX_REPEATS: u64 = 2000;

pub(super) fn intent_grammar(allow_escalation: bool, tools: &[ToolDefinition]) -> Result<String> {
    let mut builder = GrammarBuilder::default();
    builder.add_schema_rule(
        "response-text",
        &json!({"type": "string", "minLength": 1, "maxLength": 4096}),
        0,
    )?;
    builder.add_schema_rule(
        "noop-text",
        &json!({"type": "string", "minLength": 1, "maxLength": 4096}),
        0,
    )?;
    builder.add_schema_rule(
        "tool-rationale",
        &json!({"type": "string", "maxLength": 500}),
        0,
    )?;

    let mut intent_variants = vec!["response-intent".to_string(), "noop-intent".to_string()];
    builder.insert(
        "response-intent",
        "\"\\\"response\\\"\" ws \",\" ws \"\\\"text\\\"\" ws \":\" ws response-text \"}\" ws",
    )?;
    builder.insert(
        "noop-intent",
        "\"\\\"noop\\\"\" ws \",\" ws \"\\\"text\\\"\" ws \":\" ws noop-text \"}\" ws",
    )?;
    builder.insert(
        "optional-rationale",
        "| \",\" ws \"\\\"rationale\\\"\" ws \":\" ws tool-rationale",
    )?;

    if !tools.is_empty() {
        intent_variants.push("tool-call-intent".to_string());
        builder.insert(
            "tool-call-intent",
            "\"\\\"tool_call\\\"\" ws \",\" ws tool-call-body",
        )?;
        let mut tool_variants = Vec::new();
        for (index, tool) in tools.iter().enumerate() {
            let arguments_rule = format!("tool-{index}-arguments");
            builder.add_schema_rule(&arguments_rule, &tool.parameters, 0)?;
            let call_rule = format!("tool-{index}-call");
            let tool_name = quoted_json_string(&tool.name)?;
            builder.insert(
                &call_rule,
                &format!(
                    "\"\\\"tool\\\"\" ws \":\" ws {tool_name} ws \",\" ws \"\\\"arguments\\\"\" ws \":\" ws {arguments_rule} optional-rationale \"}}\" ws"
                ),
            )?;
            tool_variants.push(call_rule);
        }
        builder.insert("tool-call-body", &tool_variants.join(" | "))?;
    }

    if tools.iter().any(|tool| tool.name == "screen_task") {
        intent_variants.push("screen-task-intent".to_string());
        builder.add_schema_rule(
            "screen-task-text",
            &json!({"type": "string", "minLength": 1, "maxLength": 4096}),
            0,
        )?;
        builder.insert(
            "screen-task-intent",
            "\"\\\"screen_task\\\"\" ws \",\" ws \"\\\"task\\\"\" ws \":\" ws screen-task-text \"}\" ws",
        )?;
    }

    if allow_escalation {
        intent_variants.push("escalate-intent".to_string());
        builder.add_schema_rule(
            "escalation-task",
            &json!({"type": "string", "minLength": 1, "maxLength": 4096}),
            0,
        )?;
        builder.add_schema_rule(
            "escalation-reason",
            &json!({
                "type": "string",
                "enum": [
                    "complex_reasoning",
                    "insufficient_context",
                    "low_confidence",
                    "repeated_failure"
                ]
            }),
            0,
        )?;
        builder.insert(
            "escalate-intent",
            "\"\\\"escalate\\\"\" ws \",\" ws \"\\\"task\\\"\" ws \":\" ws escalation-task ws \",\" ws \"\\\"reason\\\"\" ws \":\" ws escalation-reason \"}\" ws",
        )?;
    }

    builder.insert("intent", &intent_variants.join(" | "))?;
    builder.insert("root", "\"{\" ws \"\\\"type\\\"\" ws \":\" ws intent")?;
    builder.insert("ws", "| \" \" | \"\\n\" [ \\t]{0,20}")?;
    builder.insert(
        "char",
        "[^\"\\\\\\x7F\\x00-\\x1F] | \"\\\\\" ([\"\\\\bfnrt] | \"u\" [0-9a-fA-F]{4})",
    )?;
    Ok(builder
        .rules
        .into_iter()
        .map(|(name, rule)| format!("{name} ::= {rule}"))
        .collect::<Vec<_>>()
        .join("\n"))
}

#[derive(Default)]
struct GrammarBuilder {
    rules: BTreeMap<String, String>,
}

impl GrammarBuilder {
    fn insert(&mut self, name: &str, rule: &str) -> Result<()> {
        if self.rules.contains_key(name) {
            return Err(CoreError::InvalidInput(format!(
                "Duplicate grammar rule '{name}'"
            )));
        }
        self.rules.insert(name.to_string(), rule.to_string());
        Ok(())
    }

    fn add_schema_rule(&mut self, name: &str, schema: &Value, depth: usize) -> Result<()> {
        if depth > 32 {
            return Err(CoreError::InvalidInput(
                "Constrained tool schema exceeds 32 levels".to_string(),
            ));
        }
        let object = schema.as_object().ok_or_else(|| {
            CoreError::InvalidInput("Constrained tool schema nodes must be objects".to_string())
        })?;
        reject_unsupported_keywords(object)?;
        let kind = object.get("type").and_then(Value::as_str).ok_or_else(|| {
            CoreError::InvalidInput(format!(
                "Constrained tool schema '{name}' needs a string type"
            ))
        })?;
        let rule = match kind {
            "object" => self.object_rule(name, object, depth)?,
            "string" => string_rule(object)?,
            "integer" => integer_rule(object)?,
            _ => {
                return Err(CoreError::InvalidInput(format!(
                    "Constrained grammar does not support schema type '{kind}' at '{name}'"
                )))
            }
        };
        self.insert(name, &rule)
    }

    fn object_rule(
        &mut self,
        name: &str,
        object: &Map<String, Value>,
        depth: usize,
    ) -> Result<String> {
        reject_inapplicable_keywords(
            object,
            &[
                "type",
                "properties",
                "required",
                "additionalProperties",
                "default",
            ],
            "object",
        )?;
        if object.get("additionalProperties") != Some(&Value::Bool(false)) {
            return Err(CoreError::InvalidInput(format!(
                "Constrained object '{name}' must set additionalProperties to false"
            )));
        }
        let properties = object
            .get("properties")
            .and_then(Value::as_object)
            .ok_or_else(|| {
                CoreError::InvalidInput(format!(
                    "Constrained object '{name}' needs a properties object"
                ))
            })?;
        let required = string_array(object.get("required"), "required")?;
        let mut seen = BTreeSet::new();
        let mut required_fields = Vec::new();
        for field in required {
            if !seen.insert(field.clone()) {
                return Err(CoreError::InvalidInput(format!(
                    "Constrained object '{name}' repeats required field '{field}'"
                )));
            }
            if !properties.contains_key(&field) {
                return Err(CoreError::InvalidInput(format!(
                    "Constrained object '{name}' requires unknown field '{field}'"
                )));
            }
            required_fields.push(field);
        }
        let optional_fields = properties
            .keys()
            .filter(|field| !seen.contains(*field))
            .cloned()
            .collect::<Vec<_>>();
        if optional_fields.len() > 6 {
            return Err(CoreError::InvalidInput(format!(
                "Constrained object '{name}' has more than six optional properties"
            )));
        }

        let mut fields = Vec::new();
        for field in required_fields.iter().chain(optional_fields.iter()) {
            let child_name = format!("{name}-field-{}", fields.len());
            self.add_schema_rule(&child_name, &properties[field], depth + 1)?;
            fields.push((field.clone(), child_name));
        }
        let required_count = required_fields.len();
        let optional_count = optional_fields.len();
        let mut variants = Vec::new();
        for mask in 0..(1_u32 << optional_count) {
            let mut parts = Vec::new();
            for (index, (field, child)) in fields.iter().enumerate() {
                if index >= required_count && mask & (1 << (index - required_count)) == 0 {
                    continue;
                }
                parts.push(format!(
                    "{} ws \":\" ws {}",
                    quoted_json_string(field)?,
                    child
                ));
            }
            variants.push(format!(
                "\"{{\" ws {} \"}}\" ws",
                parts.join(" ws \",\" ws ")
            ));
        }
        Ok(variants.join(" | "))
    }
}

fn reject_unsupported_keywords(object: &Map<String, Value>) -> Result<()> {
    for key in object.keys() {
        if !matches!(
            key.as_str(),
            "type"
                | "properties"
                | "required"
                | "additionalProperties"
                | "enum"
                | "const"
                | "minLength"
                | "maxLength"
                | "minimum"
                | "maximum"
                | "default"
        ) {
            return Err(CoreError::InvalidInput(format!(
                "Constrained grammar does not support schema keyword '{key}'"
            )));
        }
    }
    Ok(())
}

fn reject_inapplicable_keywords(
    object: &Map<String, Value>,
    allowed: &[&str],
    kind: &str,
) -> Result<()> {
    for key in object.keys() {
        if !allowed.contains(&key.as_str()) {
            return Err(CoreError::InvalidInput(format!(
                "Constrained grammar does not support keyword '{key}' for schema type '{kind}'"
            )));
        }
    }
    Ok(())
}

fn string_rule(object: &Map<String, Value>) -> Result<String> {
    reject_inapplicable_keywords(
        object,
        &["type", "enum", "const", "minLength", "maxLength", "default"],
        "string",
    )?;
    if object.contains_key("enum") && object.contains_key("const") {
        return Err(CoreError::InvalidInput(
            "Constrained string cannot combine enum and const".to_string(),
        ));
    }
    if object.contains_key("enum") || object.contains_key("const") {
        if object.contains_key("minLength") || object.contains_key("maxLength") {
            return Err(CoreError::InvalidInput(
                "Constrained string enums cannot also specify lengths".to_string(),
            ));
        }
        let values = if let Some(value) = object.get("const") {
            vec![value.clone()]
        } else {
            object
                .get("enum")
                .and_then(Value::as_array)
                .cloned()
                .ok_or_else(|| {
                    CoreError::InvalidInput("Constrained enum must be an array".to_string())
                })?
        };
        if values.is_empty() {
            return Err(CoreError::InvalidInput(
                "Constrained string enum must not be empty".to_string(),
            ));
        }
        return values
            .iter()
            .map(|value| {
                value
                    .as_str()
                    .ok_or_else(|| {
                        CoreError::InvalidInput(
                            "Constrained string enum values must be strings".to_string(),
                        )
                    })
                    .and_then(|value| quoted_json_string(value).map(|value| format!("{value} ws")))
            })
            .collect::<Result<Vec<_>>>()
            .map(|values| values.join(" | "));
    }
    let minimum = optional_u64(object, "minLength")?.unwrap_or(0);
    let maximum = optional_u64(object, "maxLength")?;
    if maximum.is_some_and(|maximum| maximum > 4096) || minimum > 4096 {
        return Err(CoreError::InvalidInput(
            "Constrained string lengths must not exceed 4096".to_string(),
        ));
    }
    if maximum.is_some_and(|maximum| minimum > maximum) {
        return Err(CoreError::InvalidInput(
            "Constrained minLength exceeds maxLength".to_string(),
        ));
    }
    let repetition = match maximum {
        Some(maximum) => format!(
            "{{{},{}}}",
            minimum.min(MAX_REPEATS),
            maximum.min(MAX_REPEATS)
        ),
        None if minimum == 0 => "*".to_string(),
        None => format!("{{{minimum},}}"),
    };
    Ok(format!("\"\\\"\" char{repetition} \"\\\"\" ws"))
}

fn integer_rule(object: &Map<String, Value>) -> Result<String> {
    reject_inapplicable_keywords(
        object,
        &["type", "enum", "const", "minimum", "maximum", "default"],
        "integer",
    )?;
    if object.contains_key("enum") && object.contains_key("const") {
        return Err(CoreError::InvalidInput(
            "Constrained integer cannot combine enum and const".to_string(),
        ));
    }
    if object.contains_key("enum") || object.contains_key("const") {
        if object.contains_key("minimum") || object.contains_key("maximum") {
            return Err(CoreError::InvalidInput(
                "Constrained integer enums cannot also specify ranges".to_string(),
            ));
        }
        let values = if let Some(value) = object.get("const") {
            vec![value.clone()]
        } else {
            object
                .get("enum")
                .and_then(Value::as_array)
                .cloned()
                .ok_or_else(|| {
                    CoreError::InvalidInput("Constrained enum must be an array".to_string())
                })?
        };
        if values.is_empty() {
            return Err(CoreError::InvalidInput(
                "Constrained integer enum must not be empty".to_string(),
            ));
        }
        return values
            .iter()
            .map(|value| {
                value.as_i64().ok_or_else(|| {
                    CoreError::InvalidInput(
                        "Constrained integer enum values must be integers".to_string(),
                    )
                })
            })
            .collect::<Result<Vec<_>>>()
            .map(|values| {
                values
                    .iter()
                    .map(|value| format!("\"{value}\" ws"))
                    .collect::<Vec<_>>()
                    .join(" | ")
            });
    }
    let minimum = optional_i64(object, "minimum")?;
    let maximum = optional_i64(object, "maximum")?;
    match (minimum, maximum) {
        (None, None) => Ok("\"-\"? ([0-9] | [1-9] [0-9]{0,15}) ws".to_string()),
        (Some(minimum), Some(maximum)) => {
            if minimum > maximum {
                return Err(CoreError::InvalidInput(
                    "Constrained integer minimum exceeds maximum".to_string(),
                ));
            }
            let span = maximum.saturating_sub(minimum);
            if span > 256 {
                return Err(CoreError::InvalidInput(
                    "Constrained integer ranges may span at most 256 values".to_string(),
                ));
            }
            Ok((minimum..=maximum)
                .map(|value| format!("\"{value}\" ws"))
                .collect::<Vec<_>>()
                .join(" | "))
        }
        _ => Err(CoreError::InvalidInput(
            "Constrained integer ranges need both minimum and maximum".to_string(),
        )),
    }
}

fn string_array(value: Option<&Value>, name: &str) -> Result<Vec<String>> {
    match value {
        None => Ok(Vec::new()),
        Some(value) => value
            .as_array()
            .ok_or_else(|| CoreError::InvalidInput(format!("Constrained {name} must be an array")))?
            .iter()
            .map(|value| {
                value.as_str().map(str::to_string).ok_or_else(|| {
                    CoreError::InvalidInput(format!("Constrained {name} entries must be strings"))
                })
            })
            .collect(),
    }
}

fn optional_u64(object: &Map<String, Value>, key: &str) -> Result<Option<u64>> {
    object
        .get(key)
        .map(|value| {
            value.as_u64().ok_or_else(|| {
                CoreError::InvalidInput(format!("Constrained {key} must be an unsigned integer"))
            })
        })
        .transpose()
}

fn optional_i64(object: &Map<String, Value>, key: &str) -> Result<Option<i64>> {
    object
        .get(key)
        .map(|value| {
            value.as_i64().ok_or_else(|| {
                CoreError::InvalidInput(format!("Constrained {key} must be an integer"))
            })
        })
        .transpose()
}

fn quoted_json_string(value: &str) -> Result<String> {
    let json = serde_json::to_string(value)
        .map_err(|error| CoreError::Internal(format!("Cannot encode grammar string: {error}")))?;
    serde_json::to_string(&json)
        .map_err(|error| CoreError::Internal(format!("Cannot encode grammar literal: {error}")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tool::{ActionClass, ConfirmationRequirement, PermissionLevel};

    fn tool(name: &str, parameters: Value) -> ToolDefinition {
        ToolDefinition {
            name: name.to_string(),
            description: "test tool".to_string(),
            permission: PermissionLevel::Read,
            confirmation: ConfirmationRequirement::Never,
            action: ActionClass::ReadOnly,
            parameters,
        }
    }

    #[test]
    fn grammar_branches_after_type_and_requires_typed_tool_arguments() {
        let tools = vec![
            tool(
                "search",
                json!({
                    "type": "object",
                    "properties": {
                        "query": {"type": "string", "minLength": 1, "maxLength": 512},
                        "limit": {"type": "integer", "minimum": 1, "maximum": 20, "default": 5}
                    },
                    "required": ["query"],
                    "additionalProperties": false
                }),
            ),
            tool(
                "monitor",
                json!({
                    "type": "object",
                    "properties": {
                        "metric": {"type": "string", "enum": ["cpu", "memory", "gpu"]}
                    },
                    "required": ["metric"],
                    "additionalProperties": false
                }),
            ),
        ];
        let grammar = intent_grammar(true, &tools).expect("grammar");
        assert!(grammar.contains("root ::= \"{\" ws \"\\\"type\\\"\" ws \":\" ws intent"));
        assert!(grammar.contains("response-text ::= \"\\\"\" char{1,2000}"));
        assert!(grammar.contains("tool-0-arguments-field-0 ::= \"\\\"\" char{1,512}"));
        assert!(grammar.contains("\"1\" ws | \"2\" ws"));
        assert!(grammar.contains("\"20\" ws"));
        assert!(grammar.contains("\"\\\"cpu\\\"\" ws | \"\\\"memory\\\"\" ws | \"\\\"gpu\\\"\" ws"));
        assert!(grammar.contains("optional-rationale"));
        assert!(grammar.contains("escalation-reason"));

        let specialist = intent_grammar(false, &tools).expect("specialist grammar");
        assert!(!specialist.contains("escalate-intent ::="));
    }

    #[test]
    fn grammar_includes_screen_task_only_with_its_tool() {
        let tools = vec![
            tool(
                "screen_task",
                json!({
                    "type": "object",
                    "properties": {"task": {"type": "string", "minLength": 1, "maxLength": 4096}},
                    "required": ["task"],
                    "additionalProperties": false
                }),
            ),
            tool(
                "start_echo",
                json!({
                    "type": "object",
                    "properties": {},
                    "required": [],
                    "additionalProperties": false
                }),
            ),
        ];
        let grammar = intent_grammar(false, &tools).expect("screen grammar");
        assert!(grammar.contains("screen-task-intent ::="));
        assert!(grammar.contains("screen-task-text ::="));
        assert!(!intent_grammar(false, &[])
            .expect("ordinary grammar")
            .contains("screen-task-intent"));
    }

    #[test]
    fn unsupported_or_ambiguous_tool_schemas_fail_closed() {
        for parameters in [
            json!({"type": "object", "pattern": "x"}),
            json!({"type": "object", "properties": {}, "additionalProperties": true}),
            json!({
                "type": "object",
                "properties": {"x": {"type": "string"}},
                "required": ["x", "x"],
                "additionalProperties": false
            }),
            json!({
                "type": "object",
                "properties": {"x": {"type": "array", "items": {"type": "string"}}},
                "required": ["x"],
                "additionalProperties": false
            }),
            json!({
                "type": "object",
                "properties": {"x": {"type": "integer", "minimum": 1}},
                "required": ["x"],
                "additionalProperties": false
            }),
            json!({
                "type": "object",
                "properties": {"x": {"type": "string", "minimum": 1}},
                "required": ["x"],
                "additionalProperties": false
            }),
            json!({
                "type": "object",
                "properties": {"x": {"type": "integer", "minLength": 1}},
                "required": ["x"],
                "additionalProperties": false
            }),
            json!({
                "type": "object",
                "properties": {"x": {"type": "string", "enum": ["x"], "const": "x"}},
                "required": ["x"],
                "additionalProperties": false
            }),
            json!({
                "type": "object",
                "properties": {"x": {"type": "integer", "enum": [1], "minimum": 1}},
                "required": ["x"],
                "additionalProperties": false
            }),
            json!({"type": "object", "enum": [], "properties": {}, "additionalProperties": false}),
        ] {
            assert!(
                intent_grammar(true, &[tool("bad\"tool", parameters)]).is_err(),
                "accepted unsupported schema"
            );
        }
    }
}
