use crate::PlanContext;
use freefall_lines::elements::ElementTable;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::time::{Duration, Instant};

pub const UIA_CACHE_TTL: Duration = Duration::from_secs(3);
const MAX_TARGET_CHARS: usize = 256;
const MAX_NAMED_CLICKS: usize = 4;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScreenFingerprint {
    pub window: Option<String>,
    pub display: Option<u32>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub jpeg_len: Option<usize>,
    pub hash: Option<String>,
}

impl ScreenFingerprint {
    pub fn capture(context: &PlanContext) -> Self {
        let jpeg = context.frame_jpeg.as_deref();
        let hash = jpeg.map(|jpeg| {
            let mut hasher = std::collections::hash_map::DefaultHasher::new();
            context.frame_window.hash(&mut hasher);
            context.frame_display.hash(&mut hasher);
            context.frame_width.hash(&mut hasher);
            context.frame_height.hash(&mut hasher);
            jpeg.len().hash(&mut hasher);
            jpeg.hash(&mut hasher);
            if let Some(table) = context.elements.as_ref() {
                table.width.hash(&mut hasher);
                table.height.hash(&mut hasher);
                table.truncated.hash(&mut hasher);
                table.elements.len().hash(&mut hasher);
                for (number, element) in &table.elements {
                    number.hash(&mut hasher);
                    Value::Object(element.clone()).to_string().hash(&mut hasher);
                }
            }
            format!("{:016x}", hasher.finish())
        });
        Self {
            window: context.frame_window.clone(),
            display: context.frame_display,
            width: context.frame_width,
            height: context.frame_height,
            jpeg_len: jpeg.map(<[u8]>::len),
            hash,
        }
    }

    pub fn is_complete(&self) -> bool {
        self.width.is_some()
            && self.height.is_some()
            && self.jpeg_len.is_some()
            && self.hash.is_some()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ElementExpectation {
    pub role: String,
    pub title: String,
    pub rect: [i64; 4],
}

impl ElementExpectation {
    pub fn from_element(element: &Map<String, Value>) -> Option<Self> {
        let title = ["title", "label", "placeholder", "value"]
            .iter()
            .filter_map(|key| element.get(*key).and_then(Value::as_str))
            .find(|title| !title.trim().is_empty())?
            .to_string();
        let role = element
            .get("role")
            .and_then(Value::as_str)
            .unwrap_or("element")
            .to_string();
        let rect = [
            element.get("x")?.as_i64()?,
            element.get("y")?.as_i64()?,
            element.get("w")?.as_i64()?,
            element.get("h")?.as_i64()?,
        ];
        Some(Self { role, title, rect })
    }

    pub fn from_command(command: &freefall_lines::Command) -> Option<Self> {
        let element = command.args.get("element")?.as_object()?;
        Self::from_element(element)
    }

    pub fn matches(&self, element: &Map<String, Value>) -> bool {
        if element.get("enabled") == Some(&Value::Bool(false)) {
            return false;
        }
        let role = element
            .get("role")
            .and_then(Value::as_str)
            .unwrap_or("element");
        normalize(role) == normalize(&self.role)
            && ["title", "label", "placeholder", "value"]
                .iter()
                .filter_map(|key| element.get(*key).and_then(Value::as_str))
                .any(|title| normalize(title) == normalize(&self.title))
            && Self::from_element(element).is_some_and(|current| current.rect == self.rect)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UiaMatch {
    Unique(i64),
    Ambiguous,
    Missing,
}

/// Nobody says the dots of "Create Folder...".
pub fn normalize(text: &str) -> String {
    let said = text.trim_end();
    let said = said.strip_suffix("...").or(said.strip_suffix('…')).unwrap_or(said);
    said.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

fn has_target(element: &Map<String, Value>, target: &str) -> bool {
    element.get("enabled") != Some(&Value::Bool(false))
        && ["title", "label", "placeholder", "value"]
            .iter()
            .filter_map(|key| element.get(*key).and_then(Value::as_str))
            .any(|candidate| normalize(candidate) == target)
}

/// Roles that only show something.
pub(crate) fn is_passive(element: &Map<String, Value>) -> bool {
    matches!(
        element.get("role").and_then(Value::as_str),
        Some("text" | "image" | "document")
    )
}

pub fn find_unique(table: Option<&ElementTable>, target: &str) -> UiaMatch {
    let Some(table) = table else {
        return UiaMatch::Missing;
    };
    let target = normalize(target);
    let mut matches: Vec<_> = table
        .elements
        .iter()
        .filter(|(_, element)| has_target(element, &target))
        .collect();
    // The label beside a field has its name; the field is what was meant.
    if matches.iter().any(|(_, element)| !is_passive(element)) {
        matches.retain(|(_, element)| !is_passive(element));
    }
    match matches[..] {
        [] => UiaMatch::Missing,
        [(number, _)] => UiaMatch::Unique(*number),
        _ => UiaMatch::Ambiguous,
    }
}

pub fn find_expected(
    table: Option<&ElementTable>,
    target: &str,
    expected: &ElementExpectation,
) -> UiaMatch {
    let Some(table) = table else {
        return UiaMatch::Missing;
    };
    let target = normalize(target);
    let mut matches = table
        .elements
        .iter()
        .filter(|(_, element)| has_target(element, &target) && expected.matches(element));
    let Some((number, _)) = matches.next() else {
        return UiaMatch::Missing;
    };
    if matches.next().is_some() {
        UiaMatch::Ambiguous
    } else {
        UiaMatch::Unique(*number)
    }
}

#[derive(Clone)]
struct CacheEntry {
    number: i64,
    expected: ElementExpectation,
    screen: ScreenFingerprint,
    at: Instant,
}

pub struct UiaCache {
    ttl: Duration,
    entries: HashMap<String, CacheEntry>,
}

impl Default for UiaCache {
    fn default() -> Self {
        Self {
            ttl: UIA_CACHE_TTL,
            entries: HashMap::new(),
        }
    }
}

impl UiaCache {
    pub fn with_ttl(ttl: Duration) -> Self {
        Self {
            ttl,
            entries: HashMap::new(),
        }
    }

    pub fn resolve(&mut self, target: &str, context: &PlanContext) -> UiaMatch {
        self.resolve_at(target, context, Instant::now())
    }

    pub fn resolve_at(&mut self, target: &str, context: &PlanContext, now: Instant) -> UiaMatch {
        let key = normalize(target);
        let screen = ScreenFingerprint::capture(context);
        if let Some(entry) = self.entries.get(&key).cloned() {
            let fresh = now
                .checked_duration_since(entry.at)
                .is_some_and(|age| age <= self.ttl);
            if fresh && entry.screen == screen {
                let valid = context.elements.as_ref().is_some_and(|table| {
                    table.get(entry.number).is_some_and(|element| {
                        has_target(element, &key) && entry.expected.matches(element)
                    })
                });
                if valid {
                    return UiaMatch::Unique(entry.number);
                }
            }
            self.entries.remove(&key);
        }
        let found = find_unique(context.elements.as_ref(), &key);
        let expected = match found {
            UiaMatch::Unique(number) => context
                .elements
                .as_ref()
                .and_then(|table| table.get(number))
                .and_then(ElementExpectation::from_element)
                .map(|expected| (number, expected)),
            _ => None,
        };
        if let Some((number, expected)) = expected {
            self.entries.insert(
                key,
                CacheEntry {
                    number,
                    expected,
                    screen,
                    at: now,
                },
            );
        }
        found
    }
}

pub fn parse_named_click(line: &str) -> Result<Option<String>, String> {
    let line = line.trim().trim_end_matches('\r');
    let Some(rest) = line.strip_prefix("click") else {
        return Ok(None);
    };
    if !rest.starts_with(char::is_whitespace) {
        return Ok(None);
    }
    let rest = rest.trim_start();
    if !rest.starts_with('@') {
        return Ok(None);
    }
    let Some(quoted) = rest.strip_prefix("@\"") else {
        return Err("named click must use click @\"visible description\"".into());
    };
    let mut target = String::new();
    let mut chars = quoted.chars();
    let mut closed = false;
    while let Some(ch) = chars.next() {
        match ch {
            '"' => {
                closed = true;
                break;
            }
            '\\' => {
                let escaped = chars
                    .next()
                    .ok_or_else(|| "named click has an unfinished escape".to_string())?;
                if !matches!(escaped, '\\' | '"') {
                    return Err("named click only allows escaped quotes and backslashes".into());
                }
                target.push(escaped);
            }
            ch if ch.is_control() => {
                return Err("named click target contains a control character".into());
            }
            ch => target.push(ch),
        }
    }
    if !closed || !chars.as_str().trim().is_empty() {
        return Err("named click must contain exactly one quoted target".into());
    }
    if target.trim().is_empty() || target.chars().count() > MAX_TARGET_CHARS {
        return Err(format!(
            "named click target must contain 1 to {MAX_TARGET_CHARS} characters"
        ));
    }
    Ok(Some(target))
}

pub fn named_click_limit() -> usize {
    MAX_NAMED_CLICKS
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn table(items: &[(&str, &str)]) -> ElementTable {
        let elements: Vec<_> = (1..)
            .zip(items)
            .map(|(n, (role, title))| {
                json!({"n": n, "role": role, "title": title, "x": 0, "y": 10 * n, "w": 40, "h": 8})
            })
            .collect();
        let mut store = freefall_lines::elements::ElementStore::default();
        let value =
            json!({"table": "t1", "frame_seq": 1, "frame": [400, 300], "elements": elements});
        store
            .receive(value.as_object().expect("an object"))
            .expect("a table");
        store.for_frame(400, 300).expect("a table").clone()
    }

    #[test]
    fn the_dots_of_a_menu_are_not_said() {
        assert_eq!(normalize("Create Folder..."), normalize("create  folder"));
        assert_eq!(normalize("Open…"), "open");
    }

    #[test]
    fn a_label_does_not_compete_with_the_field_it_names() {
        let screen = table(&[("field", "Name"), ("button", "Press me"), ("text", "Name")]);
        assert_eq!(find_unique(Some(&screen), "name"), UiaMatch::Unique(1));
        let labels = table(&[("text", "Name"), ("text", "Name")]);
        assert_eq!(find_unique(Some(&labels), "Name"), UiaMatch::Ambiguous);
        let buttons = table(&[("button", "OK"), ("button", "OK"), ("text", "OK")]);
        assert_eq!(find_unique(Some(&buttons), "OK"), UiaMatch::Ambiguous);
        let words = table(&[("text", "Continue")]);
        assert_eq!(find_unique(Some(&words), "Continue"), UiaMatch::Unique(1));
    }
}
