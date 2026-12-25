use crate::color::{ParseColorError, Rgb};
use crate::EMBEDDED_JSON;
use serde_json::Value;
use std::fmt;
use std::sync::OnceLock;

const MAX_RESOLUTION_DEPTH: usize = 16;

#[derive(Debug)]
pub enum TokenError {
    Parse(serde_json::Error),
    MissingPointer(String),
    InvalidReference(String),
    ReferenceCycle(String),
    InvalidColor(String),
    InvalidPair(String),
}

impl fmt::Display for TokenError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Parse(e) => write!(f, "invalid token JSON: {e}"),
            Self::MissingPointer(p) => write!(f, "token pointer not found: {p}"),
            Self::InvalidReference(r) => write!(f, "reference does not resolve to a value: {r}"),
            Self::ReferenceCycle(r) => write!(f, "reference cycle or excessive depth: {r}"),
            Self::InvalidColor(c) => write!(f, "token is not a valid color: {c}"),
            Self::InvalidPair(p) => write!(f, "invalid contrast pair: {p}"),
        }
    }
}

impl std::error::Error for TokenError {}

impl From<serde_json::Error> for TokenError {
    fn from(e: serde_json::Error) -> Self {
        Self::Parse(e)
    }
}

impl From<ParseColorError> for TokenError {
    fn from(e: ParseColorError) -> Self {
        Self::InvalidColor(e.0)
    }
}

#[derive(Debug, Clone)]
pub struct ContrastPair {
    pub theme: Option<String>,
    pub usage: String,
    pub foreground: Rgb,
    pub background: Rgb,
    pub min_ratio: f64,
}

#[derive(Debug)]
pub struct TokenSet {
    root: Value,
}

impl TokenSet {
    pub fn from_str(json: &str) -> Result<Self, TokenError> {
        Ok(Self {
            root: serde_json::from_str(json)?,
        })
    }

    pub fn embedded() -> &'static Self {
        static SET: OnceLock<TokenSet> = OnceLock::new();
        SET.get_or_init(|| {
            TokenSet::from_str(EMBEDDED_JSON).expect("embedded design tokens must be valid JSON")
        })
    }

    pub fn root(&self) -> &Value {
        &self.root
    }

    pub fn version(&self) -> Result<&str, TokenError> {
        self.root
            .get("version")
            .and_then(Value::as_str)
            .ok_or_else(|| TokenError::MissingPointer("version".to_string()))
    }

    pub fn palette_names(&self) -> Vec<&str> {
        match self.root.get("palette") {
            Some(Value::Object(p)) => p.keys().map(String::as_str).collect(),
            _ => Vec::new(),
        }
    }

    pub fn theme_names(&self) -> Vec<&str> {
        match self.root.get("themes") {
            Some(Value::Object(t)) => t.keys().map(String::as_str).collect(),
            _ => Vec::new(),
        }
    }

    pub fn palette_color(&self, name: &str) -> Result<Rgb, TokenError> {
        self.color_at(&format!("palette.{name}"))
    }

    pub fn theme_color(&self, theme: &str, role: &str) -> Result<Rgb, TokenError> {
        self.color_at(&format!("themes.{theme}.colors.{role}"))
    }

    /// Colour for a code-highlighting scope (see [`crate::SYNTAX_SCOPES`]).
    pub fn syntax_color(&self, theme: &str, scope: &str) -> Result<Rgb, TokenError> {
        self.color_at(&format!("themes.{theme}.syntax.{scope}"))
    }

    /// Colour for a terminal scheme slot (see [`crate::TERMINAL_SLOTS`]);
    /// `scheme` is `dark` or `light`.
    pub fn terminal_color(&self, scheme: &str, slot: &str) -> Result<Rgb, TokenError> {
        self.color_at(&format!("terminal.{scheme}.{slot}"))
    }

    pub fn color_at(&self, pointer: &str) -> Result<Rgb, TokenError> {
        let alias = if pointer.starts_with('{') {
            pointer.to_string()
        } else {
            format!("{{{pointer}}}")
        };
        let resolved = self.resolve_str(&alias)?;
        Ok(Rgb::from_hex(&resolved)?)
    }

    /// Resolves a string that may be a `{pointer.to.token}` alias. Palette
    /// entries are objects with a `value` field, so aliases may point at
    /// either a raw string or a palette entry. Non-alias strings pass through.
    pub fn resolve_str(&self, s: &str) -> Result<String, TokenError> {
        self.resolve_str_depth(s, 0)
    }

    fn resolve_str_depth(&self, s: &str, depth: usize) -> Result<String, TokenError> {
        if depth > MAX_RESOLUTION_DEPTH {
            return Err(TokenError::ReferenceCycle(s.to_string()));
        }
        let Some(inner) = s.strip_prefix('{').and_then(|rest| rest.strip_suffix('}')) else {
            return Ok(s.to_string());
        };
        let node = self.pointer(inner)?;
        match node {
            Value::String(next) => self.resolve_str_depth(next, depth + 1),
            Value::Object(obj) => match obj.get("value") {
                Some(Value::String(next)) => self.resolve_str_depth(next, depth + 1),
                _ => Err(TokenError::InvalidReference(s.to_string())),
            },
            _ => Err(TokenError::InvalidReference(s.to_string())),
        }
    }

    fn pointer(&self, pointer: &str) -> Result<&Value, TokenError> {
        let mut node = &self.root;
        for segment in pointer.split('.') {
            node = node
                .get(segment)
                .ok_or_else(|| TokenError::MissingPointer(pointer.to_string()))?;
        }
        Ok(node)
    }

    /// Every declared contrast pair: top-level palette pairs plus each
    /// theme's pairs, with all aliases resolved to concrete colors.
    pub fn contrast_pairs(&self) -> Result<Vec<ContrastPair>, TokenError> {
        let mut pairs = Vec::new();
        if let Some(Value::Array(declared)) = self.root.get("contrastPairs") {
            for pair in declared {
                pairs.push(self.parse_pair(pair, None)?);
            }
        }
        if let Some(Value::Object(themes)) = self.root.get("themes") {
            for (theme, body) in themes {
                if let Some(Value::Array(declared)) = body.get("contrastPairs") {
                    for pair in declared {
                        pairs.push(self.parse_pair(pair, Some(theme.clone()))?);
                    }
                }
            }
        }
        Ok(pairs)
    }

    fn parse_pair(&self, pair: &Value, theme: Option<String>) -> Result<ContrastPair, TokenError> {
        let invalid = || TokenError::InvalidPair(pair.to_string());
        let foreground = pair
            .get("foreground")
            .and_then(Value::as_str)
            .ok_or_else(invalid)?;
        let background = pair
            .get("background")
            .and_then(Value::as_str)
            .ok_or_else(invalid)?;
        let min_ratio = pair
            .get("minRatio")
            .and_then(Value::as_f64)
            .ok_or_else(invalid)?;
        let usage = pair
            .get("usage")
            .and_then(Value::as_str)
            .unwrap_or("unspecified")
            .to_string();
        Ok(ContrastPair {
            theme,
            usage,
            foreground: self.color_at(foreground)?,
            background: self.color_at(background)?,
            min_ratio,
        })
    }
}
