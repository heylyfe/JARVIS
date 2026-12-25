use std::error::Error;
use std::fmt;

const MAX_VERSION_CHARS: usize = 128;
const MAX_CHANGES: usize = 5;
const MAX_LINE_CHARS: usize = 200;
const MAX_TOTAL_CHARS: usize = 1000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WhatChangedScreen {
    current_version: String,
    target_version: String,
    changes: Vec<String>,
}

impl WhatChangedScreen {
    pub fn new(
        current_version: &str,
        target_version: &str,
        changes: &[impl AsRef<str>],
    ) -> Result<Self, WhatChangedScreenError> {
        let current_version = validated_version(current_version, "current")?;
        let target_version = validated_version(target_version, "target")?;
        if changes.is_empty() || changes.len() > MAX_CHANGES {
            return Err(WhatChangedScreenError::new(format!(
                "what-changed screens require 1 to {MAX_CHANGES} changes"
            )));
        }
        let mut normalized = Vec::with_capacity(changes.len());
        let mut total_chars = 0usize;
        for change in changes {
            let change = change.as_ref().trim();
            if change.is_empty() {
                return Err(WhatChangedScreenError::new("changes must not be empty"));
            }
            if change.chars().any(char::is_control) {
                return Err(WhatChangedScreenError::new(
                    "changes must not contain control characters",
                ));
            }
            let length = change.chars().count();
            if length > MAX_LINE_CHARS {
                return Err(WhatChangedScreenError::new(format!(
                    "each change must contain at most {MAX_LINE_CHARS} characters"
                )));
            }
            total_chars = total_chars.saturating_add(length);
            normalized.push(change.to_string());
        }
        if total_chars > MAX_TOTAL_CHARS {
            return Err(WhatChangedScreenError::new(format!(
                "changes must contain at most {MAX_TOTAL_CHARS} characters"
            )));
        }
        Ok(Self {
            current_version,
            target_version,
            changes: normalized,
        })
    }

    pub fn title(&self) -> &'static str {
        "What changed"
    }

    pub fn current_version(&self) -> &str {
        &self.current_version
    }

    pub fn target_version(&self) -> &str {
        &self.target_version
    }

    pub fn changes(&self) -> &[String] {
        &self.changes
    }

    pub fn accept_label(&self) -> &'static str {
        "Install update"
    }

    pub fn decline_label(&self) -> &'static str {
        "Not now"
    }

    pub fn render(&self) -> String {
        let mut output = format!(
            "{}\nVersion: {} → {}\nChanges:\n",
            self.title(),
            self.current_version,
            self.target_version
        );
        for change in &self.changes {
            output.push_str(&format!("- {change}\n"));
        }
        output.push_str(&format!(
            "Accept: {}\nDecline: {}",
            self.accept_label(),
            self.decline_label()
        ));
        output
    }
}

fn validated_version(value: &str, role: &str) -> Result<String, WhatChangedScreenError> {
    let value = value.trim();
    if value.is_empty() || value.chars().count() > MAX_VERSION_CHARS {
        return Err(WhatChangedScreenError::new(format!(
            "{role} version must contain 1 to {MAX_VERSION_CHARS} characters"
        )));
    }
    if value.chars().any(char::is_control) {
        return Err(WhatChangedScreenError::new(format!(
            "{role} version must not contain control characters"
        )));
    }
    Ok(value.to_string())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WhatChangedScreenError {
    message: String,
}

impl WhatChangedScreenError {
    fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

impl fmt::Display for WhatChangedScreenError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl Error for WhatChangedScreenError {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn screen_is_plain_language_and_exposes_accessible_fields() {
        let screen = WhatChangedScreen::new(
            " 1.0.0 ",
            "2.0.0",
            &[" Faster startup ", "Clearer settings"],
        )
        .unwrap();
        assert_eq!(screen.title(), "What changed");
        assert_eq!(screen.current_version(), "1.0.0");
        assert_eq!(screen.target_version(), "2.0.0");
        assert_eq!(screen.changes(), &["Faster startup", "Clearer settings"]);
        assert_eq!(screen.accept_label(), "Install update");
        assert_eq!(screen.decline_label(), "Not now");
        assert_eq!(
            screen.render(),
            "What changed\nVersion: 1.0.0 → 2.0.0\nChanges:\n- Faster startup\n- Clearer settings\nAccept: Install update\nDecline: Not now"
        );
    }

    #[test]
    fn screen_rejects_unbounded_or_ambiguous_text() {
        assert!(WhatChangedScreen::new("", "2.0.0", &["Change"]).is_err());
        assert!(WhatChangedScreen::new("1.0.0", "2.0.0", &[] as &[&str]).is_err());
        assert!(WhatChangedScreen::new("1.0.0", "2.0.0", &["bad\0change"]).is_err());
        assert!(WhatChangedScreen::new("1.0.0", "2.0.0", &["x".repeat(201)]).is_err());
        assert!(WhatChangedScreen::new(
            "1.0.0",
            "2.0.0",
            &["one", "two", "three", "four", "five", "six"]
        )
        .is_err());
        assert!(WhatChangedScreen::new(
            "1.0.0",
            "2.0.0",
            &[
                "x".repeat(200),
                "x".repeat(200),
                "x".repeat(200),
                "x".repeat(200),
                "x".repeat(200),
            ]
        )
        .is_ok());
    }
}
