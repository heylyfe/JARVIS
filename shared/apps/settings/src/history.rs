use crate::SettingValue;
use std::fmt;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChangeKind {
    Set,
    Undo,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChangeRecord {
    pub id: u64,
    pub key: String,
    pub kind: ChangeKind,
    pub previous_value: SettingValue,
    pub requested_value: SettingValue,
    pub actual_value: SettingValue,
    pub actual_matches_request: bool,
    pub actual_valid: bool,
    pub undoes: Option<u64>,
}

impl fmt::Display for ChangeRecord {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let operation = match self.kind {
            ChangeKind::Set => "set",
            ChangeKind::Undo => "undo",
        };
        write!(
            formatter,
            "#{} {} {}: {} -> {}",
            self.id, operation, self.key, self.previous_value, self.actual_value
        )?;
        if !self.actual_matches_request {
            write!(formatter, " (requested {})", self.requested_value)?;
        }
        if !self.actual_valid {
            formatter.write_str(" (actual value failed schema validation)")?;
        }
        if let Some(id) = self.undoes {
            write!(formatter, " (undoes #{id})")?;
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PersistenceStatus {
    NotNeeded,
    Saved,
    Failed(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ApplyReport {
    pub change_id: Option<u64>,
    pub key: String,
    pub previous_value: SettingValue,
    pub requested_value: SettingValue,
    pub actual_value: SettingValue,
    pub matches_request: bool,
    pub actual_error: Option<String>,
    pub persistence: PersistenceStatus,
}

impl ApplyReport {
    pub fn is_success(&self) -> bool {
        self.matches_request
            && self.actual_error.is_none()
            && !matches!(self.persistence, PersistenceStatus::Failed(_))
    }
}

impl fmt::Display for ApplyReport {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.change_id {
            Some(id) => write!(
                formatter,
                "#{} {}: {} -> {}",
                id, self.key, self.previous_value, self.actual_value
            )?,
            None => write!(formatter, "{} unchanged at {}", self.key, self.actual_value)?,
        }
        if !self.matches_request {
            write!(formatter, " (requested {})", self.requested_value)?;
        }
        if let Some(error) = &self.actual_error {
            write!(formatter, " (actual value invalid: {error})")?;
        }
        match &self.persistence {
            PersistenceStatus::NotNeeded => Ok(()),
            PersistenceStatus::Saved => formatter.write_str(" (saved)"),
            PersistenceStatus::Failed(error) => write!(formatter, " (persistence failed: {error})"),
        }
    }
}
