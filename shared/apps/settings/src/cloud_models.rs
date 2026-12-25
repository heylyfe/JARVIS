//! The models a person can pick by name for each cloud engine of Echo.

/// A model as people call it, and as its service does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CloudModel {
    pub name: &'static str,
    pub id: &'static str,
}

const fn model(name: &'static str, id: &'static str) -> CloudModel {
    CloudModel { name, id }
}

/// Claude Code's own short names, which always mean the newest one.
const CLAUDE_CODE: &[CloudModel] = &[
    model("Haiku", "haiku"),
    model("Sonnet", "sonnet"),
    model("Opus", "opus"),
    model("Fable", "fable"),
];
const CLAUDE_API: &[CloudModel] = &[
    model("Haiku", "claude-haiku-5-5"),
    model("Sonnet", "claude-sonnet-5-6"),
    model("Opus", "claude-opus-5-6"),
    model("Fable", "claude-fable-5-2"),
];
const OPENAI: &[CloudModel] = &[
    model("Luna", "gpt-6-luna"),
    model("Terra", "gpt-6.1-terra"),
    model("Sol", "gpt-6.2-sol"),
    model("Astra", "gpt-6.3-astra"),
];
const MISTRAL: &[CloudModel] = &[
    model("Mistral Small", "mistral-small-latest"),
    model("Mistral Large", "mistral-large-latest"),
];

/// Quickest and cheapest first. Empty for a local engine and "other api".
pub fn cloud_models(engine: &str) -> &'static [CloudModel] {
    match engine {
        "claude code" => CLAUDE_CODE,
        "claude api" => CLAUDE_API,
        "codex" | "openai api" => OPENAI,
        "mistral api" => MISTRAL,
        _ => &[],
    }
}

/// The model used when none was picked. Codex has its own default.
pub fn default_cloud_model(engine: &str) -> Option<CloudModel> {
    let name = match engine {
        "claude code" | "claude api" => "Haiku",
        "openai api" => "Terra",
        "mistral api" => "Mistral Small",
        _ => return None,
    };
    named(cloud_models(engine), name)
}

fn named(models: &[CloudModel], text: &str) -> Option<CloudModel> {
    let same = |known: &str| known.eq_ignore_ascii_case(text);
    models
        .iter()
        .copied()
        .find(|model| same(model.name) || same(model.id))
}

/// The listed model that a name or an id means, whatever service has it.
pub fn find_cloud_model(text: &str) -> Option<CloudModel> {
    [CLAUDE_CODE, CLAUDE_API, OPENAI, MISTRAL]
        .into_iter()
        .find_map(|models| named(models, text.trim()))
}

/// What to ask `engine` for when `saved` is the model in the settings. A model
/// left over from another service becomes this engine's own one of that name,
/// or empty, which means the default. A name on no list stays as typed.
pub fn model_for_engine(engine: &str, saved: &str) -> String {
    let saved = saved.trim();
    let name = find_cloud_model(saved).map_or(saved, |model| model.name);
    match (named(cloud_models(engine), name), find_cloud_model(saved)) {
        (Some(model), _) => model.id.into(),
        (None, Some(_)) if !matches!(engine, "other api" | "cli") => String::new(),
        _ => saved.into(),
    }
}
