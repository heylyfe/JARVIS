use crate::{SettingValue, ValueType};
use std::collections::BTreeSet;
use std::error::Error;
use std::fmt;

pub const PROTECTED_KEY_PREFIXES: [&str; 4] = [
    "windows.defender",
    "windows.secure_boot",
    "windows.tpm",
    "windows.update",
];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SafetyClass {
    #[default]
    AppPreference,
    SupportedSystem,
    /// This user's own choice in Windows, which needs no administrator.
    WindowsPreference,
    ProtectedSecurity,
    Unsupported,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Privilege {
    #[default]
    NotRequired,
    Required,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SettingRule {
    Boolean,
    Integer {
        min: Option<i64>,
        max: Option<i64>,
    },
    String {
        max_length: Option<usize>,
    },
    StringList {
        max_items: Option<usize>,
        max_item_length: Option<usize>,
    },
    Choice {
        options: Vec<String>,
    },
}

impl SettingRule {
    pub fn value_type(&self) -> ValueType {
        match self {
            Self::Boolean => ValueType::Boolean,
            Self::Integer { .. } => ValueType::Integer,
            Self::String { .. } | Self::Choice { .. } => ValueType::String,
            Self::StringList { .. } => ValueType::StringList,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SchemaError {
    pub message: String,
}

impl SchemaError {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

impl fmt::Display for SchemaError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl Error for SchemaError {}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ValidationError {
    pub key: String,
    pub message: String,
}

impl ValidationError {
    fn new(key: &str, message: impl Into<String>) -> Self {
        Self {
            key: key.to_owned(),
            message: message.into(),
        }
    }
}

impl fmt::Display for ValidationError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}: {}", self.key, self.message)
    }
}

impl Error for ValidationError {}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SettingSchema {
    key: String,
    default_value: SettingValue,
    rule: SettingRule,
    safety: SafetyClass,
    privilege: Privilege,
}

impl SettingSchema {
    pub fn new(
        key: impl Into<String>,
        default_value: SettingValue,
        rule: SettingRule,
    ) -> Result<Self, SchemaError> {
        let key = key.into();
        validate_key(&key)?;
        let schema = Self {
            key,
            default_value,
            rule,
            safety: SafetyClass::AppPreference,
            privilege: Privilege::NotRequired,
        };
        schema.validate_rule()?;
        schema
            .validate(&schema.default_value)
            .map_err(|error| SchemaError::new(error.message))?;
        Ok(schema)
    }

    pub fn with_safety(mut self, safety: SafetyClass) -> Self {
        self.safety = safety;
        self
    }

    pub fn with_privilege(mut self, privilege: Privilege) -> Self {
        self.privilege = privilege;
        self
    }

    pub fn key(&self) -> &str {
        &self.key
    }

    pub fn default_value(&self) -> &SettingValue {
        &self.default_value
    }

    pub fn rule(&self) -> &SettingRule {
        &self.rule
    }

    pub fn safety(&self) -> SafetyClass {
        self.safety
    }

    pub fn privilege(&self) -> Privilege {
        self.privilege
    }

    pub fn validate(&self, value: &SettingValue) -> Result<(), ValidationError> {
        if value.value_type() != self.rule.value_type() {
            return Err(ValidationError::new(
                &self.key,
                format!(
                    "expected {}, got {}",
                    self.rule.value_type(),
                    value.value_type()
                ),
            ));
        }

        match (&self.rule, value) {
            (
                SettingRule::Integer {
                    min: Some(minimum), ..
                },
                SettingValue::Integer(value),
            ) if value < minimum => {
                return Err(ValidationError::new(
                    &self.key,
                    format!("{value} is below the allowed minimum {minimum}"),
                ));
            }
            (
                SettingRule::Integer {
                    max: Some(maximum), ..
                },
                SettingValue::Integer(value),
            ) if value > maximum => {
                return Err(ValidationError::new(
                    &self.key,
                    format!("{value} exceeds the allowed maximum {maximum}"),
                ));
            }
            (
                SettingRule::String {
                    max_length: Some(maximum),
                },
                SettingValue::String(value),
            ) if value.chars().count() > *maximum => {
                let length = value.chars().count();
                return Err(ValidationError::new(
                    &self.key,
                    format!("length {length} exceeds the allowed maximum {maximum}"),
                ));
            }
            (SettingRule::StringList { max_items, .. }, SettingValue::StringList(values))
                if max_items.is_some_and(|maximum| values.len() > maximum) =>
            {
                return Err(ValidationError::new(
                    &self.key,
                    format!(
                        "item count {} exceeds the allowed maximum {}",
                        values.len(),
                        max_items.unwrap()
                    ),
                ));
            }
            (
                SettingRule::StringList {
                    max_item_length: Some(maximum),
                    ..
                },
                SettingValue::StringList(values),
            ) if values.iter().any(|value| value.chars().count() > *maximum) => {
                return Err(ValidationError::new(
                    &self.key,
                    format!("a list item exceeds the allowed maximum length {maximum}"),
                ));
            }
            (SettingRule::StringList { .. }, SettingValue::StringList(values))
                if values.iter().any(|value| value.trim().is_empty()) =>
            {
                return Err(ValidationError::new(
                    &self.key,
                    "list items must not be empty",
                ));
            }
            (SettingRule::Choice { options }, SettingValue::String(value))
                if !options.contains(value) =>
            {
                return Err(ValidationError::new(
                    &self.key,
                    format!("{value:?} is not an allowed choice"),
                ));
            }
            _ => {}
        }
        Ok(())
    }

    fn validate_rule(&self) -> Result<(), SchemaError> {
        match &self.rule {
            SettingRule::Integer { min, max } => {
                if let (Some(minimum), Some(maximum)) = (min, max) {
                    if minimum > maximum {
                        return Err(SchemaError::new(format!(
                            "{} has a minimum above its maximum",
                            self.key
                        )));
                    }
                }
            }
            SettingRule::Choice { options } => {
                if options.is_empty() {
                    return Err(SchemaError::new(format!(
                        "{} has no allowed choices",
                        self.key
                    )));
                }
                let unique: BTreeSet<_> = options.iter().collect();
                if unique.len() != options.len() {
                    return Err(SchemaError::new(format!(
                        "{} has duplicate choices",
                        self.key
                    )));
                }
            }
            SettingRule::Boolean | SettingRule::String { .. } | SettingRule::StringList { .. } => {}
        }
        Ok(())
    }
}

pub fn validate_key(key: &str) -> Result<(), SchemaError> {
    if key.is_empty() || key.len() > 128 {
        return Err(SchemaError::new("setting keys must contain 1 to 128 bytes"));
    }
    for segment in key.split('.') {
        let mut characters = segment.chars();
        let Some(first) = characters.next() else {
            return Err(SchemaError::new(format!("invalid setting key: {key}")));
        };
        if !first.is_ascii_lowercase()
            || !characters.all(|character| {
                character.is_ascii_lowercase()
                    || character.is_ascii_digit()
                    || character == '-'
                    || character == '_'
            })
        {
            return Err(SchemaError::new(format!("invalid setting key: {key}")));
        }
    }
    Ok(())
}

pub fn is_protected_key(key: &str) -> bool {
    PROTECTED_KEY_PREFIXES.iter().any(|prefix| {
        key == *prefix
            || key
                .strip_prefix(prefix)
                .is_some_and(|remainder| remainder.starts_with('.'))
    })
}
