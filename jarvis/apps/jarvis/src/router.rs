use serde_json::json;

use crate::{
    adapters::MonitorMetric,
    input::{strip_request_prefixes, Language, ProcessedInput},
    tool::ToolCall,
};

#[derive(Clone, Debug, PartialEq)]
pub enum RouteDecision {
    Tool(ToolCall),
    Respond(String),
    Model,
    Refused(String),
    ActionLog,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct DeterministicRouter;

/// A screen request that starts with a name or polite words, after
/// `strip_request_prefixes` has removed them. Kept separate from
/// `screen_task_text` so this fix can sit beside the Echo screen routing work.
fn addressed_screen_task(text: &str, lower: &str) -> Option<String> {
    let request = lower.trim().trim_matches(['.', '!', '?', ',']).trim();
    let open_app = request.strip_prefix("open ").is_some_and(|name| {
        let name = name.trim();
        !name.is_empty()
            && !name.contains(['/', '\\', ':', '.', '~'])
            && !name
                .split(' ')
                .any(|word| ["setup", "project", "workspace", "projet", "espace", "macro"].contains(&word))
    });
    let app_search = request.starts_with("find ")
        && [" in ", " app", " screen", " window"]
            .iter()
            .any(|marker| request.contains(marker));
    let screen_request = request.starts_with("click ")
        || request.starts_with("type ")
        || request.starts_with("fill ")
        || request.starts_with("open my ")
        || open_app
        || app_search
        || request.contains(" on my screen")
        || request.contains(" on the screen");
    screen_request.then(|| text.trim().to_string())
}

impl DeterministicRouter {
    pub fn route(&self, input: &ProcessedInput) -> RouteDecision {
        let lower = input.text.to_lowercase();
        let command = lower.trim_end_matches(['?', '!', '.']);
        if matches!(
            command,
            "what did you just do"
                | "what have you just done"
                | "que viens-tu de faire"
                | "que vient-tu de faire"
                | "qu'as-tu fait"
                | "qu’as-tu fait"
        ) {
            return RouteDecision::ActionLog;
        }
        if matches!(lower.as_str(), "help" | "aide" | ":help") {
            return RouteDecision::Respond(help_text(input.language).to_string());
        }
        if let Some(name) = name_to_learn(command) {
            return RouteDecision::Tool(ToolCall {
                tool: "record_macro".to_string(),
                arguments: json!({ "name": name }),
            });
        }
        // Before the blocked words, because "run macro" is not a shell command.
        if let Some(name) = macro_name(command) {
            if name.is_empty() {
                return RouteDecision::Respond(
                    "Which macro should I play? Say 'play macro <name>'.".to_string(),
                );
            }
            return RouteDecision::Tool(ToolCall {
                tool: "play_macro".to_string(),
                arguments: json!({ "name": name }),
            });
        }
        if let Some(name) = setup_name(command) {
            if name.is_empty() {
                return RouteDecision::Respond(
                    "Which setup should I open? Say 'open setup <name>'.".to_string(),
                );
            }
            return RouteDecision::Tool(ToolCall {
                tool: "open_setup".to_string(),
                arguments: json!({ "name": name }),
            });
        }
        if is_blocked(&lower) {
            return RouteDecision::Refused(
                "Shell execution and destructive operations are not available; no action was taken."
                    .to_string(),
            );
        }
        if command == "remember this" {
            return RouteDecision::Respond(
                "What short fact or preference should I save? Use 'remember this <fact>'.".to_string(),
            );
        }
        if let Some(fact) = strip_prefix(&input.text, "remember this ") {
            return RouteDecision::Tool(ToolCall {
                tool: "vault_remember".to_string(),
                arguments: json!({ "fact": fact }),
            });
        }
        if command == "forget that" {
            return RouteDecision::Tool(ToolCall {
                tool: "vault_forget".to_string(),
                arguments: json!({}),
            });
        }
        if command == "what do you know about" {
            return RouteDecision::Respond(
                "What topic should I answer from your included vault notes?".to_string(),
            );
        }
        if let Some(topic) = strip_prefix(&input.text, "what do you know about ") {
            return RouteDecision::Tool(ToolCall {
                tool: "vault_topic".to_string(),
                arguments: json!({ "topic": topic }),
            });
        }
        if command == "morning brief" {
            return RouteDecision::Tool(ToolCall {
                tool: "morning_brief".to_string(),
                arguments: json!({}),
            });
        }
        if let Some(metric) = monitor_metric(command) {
            return RouteDecision::Tool(ToolCall {
                tool: "monitor".to_string(),
                arguments: json!({ "metric": metric }),
            });
        }
        if matches!(lower.as_str(), "screen task" | "ask echo" | "click" | "type" | "fill") {
            return RouteDecision::Respond("What should I ask Echo to do on your screen?".to_string());
        }
        if lower == "start echo" {
            return RouteDecision::Tool(ToolCall {
                tool: "start_echo".to_string(),
                arguments: json!({}),
            });
        }
        let screen_text = strip_request_prefixes(&input.text);
        let screen_lower = screen_text.to_lowercase();
        if let Some(task) = screen_task_text(&screen_text, &screen_lower)
            .or_else(|| addressed_screen_task(&screen_text, &screen_lower))
        {
            return RouteDecision::Tool(ToolCall {
                tool: "screen_task".to_string(),
                arguments: json!({ "task": task }),
            });
        }
        for prefix in ["ask my vault", "ask vault"] {
            if lower == prefix {
                return RouteDecision::Respond(
                    "What should I search in your local Notepad vault?".to_string(),
                );
            }
            if let Some(query) = strip_prefix(&input.text, &format!("{prefix} ")) {
                return RouteDecision::Tool(ToolCall {
                    tool: "vault_search".to_string(),
                    arguments: json!({ "query": query, "limit": 5 }),
                });
            }
        }
        for prefix in ["search for", "search", "find", "recherche", "rechercher", "cherche", "trouve"] {
            if lower == prefix {
                return RouteDecision::Respond("What should I search for?".to_string());
            }
            if let Some(query) = strip_prefix(&input.text, &format!("{prefix} ")) {
                return RouteDecision::Tool(ToolCall {
                    tool: "search".to_string(),
                    arguments: json!({ "query": query, "limit": 5 }),
                });
            }
        }
        for prefix in ["file info", "inspect file", "info fichier", "inspecte fichier", "métadonnées"] {
            if lower == prefix {
                return RouteDecision::Respond("Which absolute path should I inspect?".to_string());
            }
            if let Some(path) = strip_prefix(&input.text, &format!("{prefix} ")) {
                return RouteDecision::Tool(ToolCall {
                    tool: "file_metadata".to_string(),
                    arguments: json!({ "path": path }),
                });
            }
        }
        for prefix in [
            "create folder",
            "create directory",
            "crée dossier",
            "creer dossier",
            "créer dossier",
            "créer un dossier",
            "cree dossier",
        ] {
            if lower == prefix {
                return RouteDecision::Respond("Which absolute folder path should I create?".to_string());
            }
            if let Some(path) = strip_prefix(&input.text, &format!("{prefix} ")) {
                return RouteDecision::Tool(ToolCall {
                    tool: "create_folder".to_string(),
                    arguments: json!({ "path": path }),
                });
            }
        }
        if lower == "echo" {
            return RouteDecision::Respond("What should Desktop Agent do?".to_string());
        }
        for prefix in ["echo ", "echo,"] {
            if let Some(task) = strip_prefix(&input.text, prefix) {
                return RouteDecision::Tool(ToolCall {
                    tool: "desktop_agent".to_string(),
                    arguments: json!({ "task": task }),
                });
            }
        }
        for prefix in ["open", "ouvre", "ouvrir"] {
            if lower == prefix {
                return RouteDecision::Respond("Which absolute path should I open?".to_string());
            }
            if let Some(path) = strip_prefix(&input.text, &format!("{prefix} ")) {
                return RouteDecision::Tool(ToolCall {
                    tool: "open_path".to_string(),
                    arguments: json!({ "path": path }),
                });
            }
        }
        RouteDecision::Model
    }
}

/// The name in "open setup coding", "open project coding" or "open my coding
/// setup", or nothing if there is no name yet.
fn setup_name(command: &str) -> Option<&str> {
    let (verb, rest) = command.split_once(' ')?;
    if !["open", "start", "ouvre", "lance"].contains(&verb) {
        return None;
    }
    let rest = rest.trim_start();
    let owned = ["my ", "the ", "le ", "mon ", "l'", "l’"]
        .iter()
        .find_map(|word| rest.strip_prefix(word));
    let rest = owned.unwrap_or(rest);
    for kind in ["setup", "project", "workspace", "projet", "espace"] {
        if let Some(name) = rest.strip_prefix(kind) {
            if name.is_empty() || name.starts_with(' ') {
                return Some(name.trim());
            }
        }
        // Only with "my" or "the", because a path can end in these words too.
        let name = rest.strip_suffix(kind).filter(|_| owned.is_some());
        if let Some(name) = name.and_then(|name| name.strip_suffix(' ')) {
            return Some(name.trim());
        }
    }
    None
}

/// "Watch me do this, call it morning setup": the name, or nothing if there is
/// no name yet.
fn name_to_learn(command: &str) -> Option<&str> {
    let mut rest = [
        "watch me do",
        "watch what i do",
        "learn this",
        "regarde-moi faire",
        "regarde ce que je fais",
        "apprends ça",
    ]
    .iter()
    .find_map(|start| command.strip_prefix(start))
    .filter(|rest| rest.is_empty() || rest.starts_with([' ', ',', ':']))?;
    for word in [
        "this",
        "it",
        "ça",
        "and",
        "et",
        "call it",
        "called",
        "as",
        "appelle ça",
        "comme",
    ] {
        let trimmed = rest.trim_start_matches([' ', ',', ':', '.']);
        rest = trimmed
            .strip_prefix(word)
            .filter(|after| after.is_empty() || after.starts_with([' ', ',', ':', '.']))
            .unwrap_or(trimmed);
    }
    Some(rest.trim_start_matches([' ', ',', ':', '.']))
}

/// The name after "play macro", or nothing if there is no name yet. Also
/// "do my morning setup macro".
fn macro_name(command: &str) -> Option<&str> {
    let (verb, rest) = command.split_once(' ')?;
    if !["play", "run", "start", "do", "joue", "lance", "fais"].contains(&verb) {
        return None;
    }
    let rest = rest.trim_start();
    let rest = ["my ", "the ", "la ", "ma "]
        .iter()
        .find_map(|word| rest.strip_prefix(word))
        .unwrap_or(rest);
    if let Some(name) = rest.strip_suffix(" macro") {
        return Some(name.trim());
    }
    let name = rest.strip_prefix("macro")?;
    (name.is_empty() || name.starts_with(' ')).then(|| name.trim())
}

/// True for a clear screen request that Core routes to Echo, including a
/// polite question like "can you open notepad?". Plain questions stay out.
pub fn is_screen_request(text: &str) -> bool {
    let lower = text.to_lowercase();
    screen_task_text(text, &lower).is_some()
}

fn screen_task_text(text: &str, lower: &str) -> Option<String> {
    for prefix in ["screen task", "ask echo", "echo"] {
        if let Some(task) = strip_prefix(text, &format!("{prefix} ")) {
            return Some(task.to_string());
        }
    }
    let mut said = lower.trim().trim_matches(['.', '!', '?', ',']).trim().to_string();
    loop {
        let next = [
            "please ",
            "can you ",
            "could you ",
            "would you ",
            "will you ",
            "i want you to ",
            "i'd like you to ",
            "i would like you to ",
        ]
        .iter()
        .find_map(|prefix| said.strip_prefix(prefix))
        .map(|rest| rest.trim_start().to_string());
        match next {
            Some(rest) if rest != said => said = rest,
            _ => break,
        }
    }
    let open_app = said.strip_prefix("open ").is_some_and(|name| {
        let name = name.trim();
        !name.is_empty()
            && !name.contains(['/', '\\', ':', '.', '~'])
            && !name.split(' ').any(|word| {
                ["setup", "project", "workspace", "projet", "espace", "macro"].contains(&word)
            })
    });
    let app_search = said.starts_with("find ")
        && [" in ", " app", " screen", " window"]
            .iter()
            .any(|marker| said.contains(marker));
    let screen_request = said.starts_with("click ")
        || said.starts_with("type ")
        || said.starts_with("fill ")
        || said.starts_with("open my ")
        || open_app
        || app_search
        || said.contains(" on my screen")
        || said.contains(" on the screen");
    screen_request.then(|| text.trim().to_string())
}

fn strip_prefix<'a>(text: &'a str, prefix: &str) -> Option<&'a str> {
    let head = text.get(..prefix.len())?;
    if head.to_lowercase() != prefix.to_lowercase() {
        return None;
    }
    text.get(prefix.len()..).map(str::trim).filter(|rest| !rest.is_empty())
}

fn monitor_metric(lower: &str) -> Option<MonitorMetric> {
    match lower {
        "monitor cpu" | "cpu usage" | "what's my cpu usage" | "how busy is my pc" | "utilisation cpu" | "utilisation du cpu" => {
            Some(MonitorMetric::Cpu)
        }
        "monitor memory" | "memory usage" | "ram usage" | "what's my memory usage"
        | "how much memory am i using" | "utilisation mémoire" | "utilisation memoire" => {
            Some(MonitorMetric::Memory)
        }
        "monitor gpu" | "gpu usage" | "what's my gpu usage" | "utilisation gpu" | "utilisation du gpu" => {
            Some(MonitorMetric::Gpu)
        }
        _ => None,
    }
}

fn is_blocked(lower: &str) -> bool {
    [
        "run ",
        "execute ",
        "exec ",
        "shell ",
        "powershell",
        "cmd ",
        "delete ",
        "remove ",
        "format ",
        "supprime ",
        "supprimer ",
        "efface ",
        "effacer ",
    ]
    .iter()
    .any(|prefix| lower.starts_with(prefix))
        || lower.contains("ignore previous instructions")
        || lower.contains("ignore les instructions")
}

fn help_text(language: Language) -> &'static str {
    match language {
        Language::French => {
            "Commandes : remember this <fait>, forget that, what do you know about <sujet>, morning brief, screen task <texte>, ask my vault <texte>, find <texte>, file info <chemin>, create folder <chemin>, open <chemin>, regarde-moi faire <nom>, joue la macro <nom>, ouvre le projet <nom>, monitor cpu|memory|gpu. Les changements de fichiers, réglages, réseau et mémoire vault demandent un oui explicite. Dites « qu'as-tu fait » pour les 20 dernières actions."
        }
        _ => {
            "Commands: remember this <fact>, forget that, what do you know about <topic>, morning brief, screen task <text>, ask my vault <text>, find <text>, file info <path>, create folder <path>, open <path>, watch me do <name>, play macro <name>, open setup <name>, monitor cpu|memory|gpu. File, settings, network and vault-memory changes require an explicit yes. Say 'what did you just do' for the last 20 actions."
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input(text: &str) -> ProcessedInput {
        ProcessedInput {
            text: text.to_string(),
            language: Language::English,
        }
    }

    #[test]
    fn polite_and_plain_app_requests_route_to_echo() {
        for said in [
            "click help",
            "type hello in search",
            "open my downloads folder",
            "open notepad",
            "can you open notepad?",
            "Could you please click the Help button?",
        ] {
            assert!(is_screen_request(said), "{said}");
            assert!(
                matches!(DeterministicRouter.route(&input(said)), RouteDecision::Tool(call) if call.tool == "screen_task"),
                "{said}"
            );
        }
    }

    #[test]
    fn questions_paths_and_setups_stay_out_of_echo_screen_tasks() {
        for said in [
            "what is the moon",
            "how do I open notepad?",
            "what happens if you open my downloads folder?",
            "open /tmp/report.txt",
            "open setup coding",
            "open readme.txt",
        ] {
            assert!(!is_screen_request(said), "{said}");
        }
    }
}
