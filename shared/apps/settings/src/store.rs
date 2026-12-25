use crate::{
    is_protected_key, ApplyReport, BackendError, BackendKind, ChangeKind, ChangeRecord, Consent,
    Lock, Persistence, PersistenceError, PersistenceStatus, PersistentState, Privilege, Registry,
    SafetyClass, SettingSchema, SettingValue, SettingsBackend, ValidationError,
};
use std::collections::BTreeSet;
use std::error::Error;
use std::fmt;

#[derive(Debug)]
pub enum SettingsError {
    UnknownSetting(String),
    Validation(ValidationError),
    ProtectedSetting(String),
    UnsupportedSetting(String),
    RegistryBackend(String),
    BackendMismatch {
        key: String,
        safety: SafetyClass,
        backend: BackendKind,
    },
    ConsentRequired(String),
    Backend(BackendError),
    Persistence(PersistenceError),
    MissingReadBack(String),
    InvalidBackendValue {
        key: String,
        value: SettingValue,
        error: ValidationError,
    },
    /// Undoing this would replace a newer change of the same setting.
    NewerChange(String),
    InvalidState(String),
}

impl fmt::Display for SettingsError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownSetting(key) => write!(formatter, "unknown setting: {key}"),
            Self::Validation(error) => write!(formatter, "validation failed: {error}"),
            Self::ProtectedSetting(key) => {
                write!(formatter, "protected security setting is disabled: {key}")
            }
            Self::UnsupportedSetting(key) => {
                write!(formatter, "unsupported setting is disabled: {key}")
            }
            Self::RegistryBackend(key) => {
                write!(formatter, "registry backend is disabled: {key}")
            }
            Self::BackendMismatch {
                key,
                safety,
                backend,
            } => write!(
                formatter,
                "backend/class mismatch for {key}: {safety:?} cannot use {backend:?}"
            ),
            Self::ConsentRequired(key) => {
                write!(formatter, "explicit privileged consent is required: {key}")
            }
            Self::Backend(error) => write!(formatter, "backend error: {error}"),
            Self::Persistence(error) => write!(formatter, "persistence error: {error}"),
            Self::MissingReadBack(key) => {
                write!(formatter, "backend returned no read-back value: {key}")
            }
            Self::InvalidBackendValue { key, value, error } => write!(
                formatter,
                "backend returned invalid value for {key}: {value}: {error}"
            ),
            Self::NewerChange(key) => {
                write!(formatter, "undo the newer change of {key} first")
            }
            Self::InvalidState(message) => write!(formatter, "invalid persisted state: {message}"),
        }
    }
}

impl Error for SettingsError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Validation(error) => Some(error),
            Self::Backend(error) => Some(error),
            Self::Persistence(error) => Some(error),
            Self::InvalidBackendValue { error, .. } => Some(error),
            _ => None,
        }
    }
}

impl From<ValidationError> for SettingsError {
    fn from(error: ValidationError) -> Self {
        Self::Validation(error)
    }
}

impl From<BackendError> for SettingsError {
    fn from(error: BackendError) -> Self {
        Self::Backend(error)
    }
}

impl From<PersistenceError> for SettingsError {
    fn from(error: PersistenceError) -> Self {
        Self::Persistence(error)
    }
}

pub struct SettingsStore<B, P> {
    registry: Registry,
    backend: B,
    persistence: P,
    state: PersistentState,
}

impl<B: SettingsBackend, P: Persistence> SettingsStore<B, P> {
    pub fn open(registry: Registry, backend: B, mut persistence: P) -> Result<Self, SettingsError> {
        let state = persistence.load()?.unwrap_or_default();
        validate_state(&registry, &state)?;
        Ok(Self {
            registry,
            backend,
            persistence,
            state,
        })
    }

    pub fn get(&mut self, key: &str) -> Result<SettingValue, SettingsError> {
        let schema = self.registered_schema(key)?;
        self.ensure_access(&schema)?;
        let value = self
            .backend
            .read(key)?
            .unwrap_or_else(|| schema.default_value().clone());
        schema
            .validate(&value)
            .map_err(|error| SettingsError::InvalidBackendValue {
                key: key.to_owned(),
                value: value.clone(),
                error,
            })?;
        Ok(value)
    }

    pub fn set(
        &mut self,
        key: &str,
        value: SettingValue,
        consent: Consent,
    ) -> Result<ApplyReport, SettingsError> {
        let _lock = self.refresh()?;
        self.apply_change(key, value, consent, ChangeKind::Set, None, false)
    }

    /// Reset a setting to its schema default.
    ///
    /// Unlike `set`, this also works when the current stored value fails
    /// validation, which is the repair path for a corrupted value. Every
    /// other rule still applies: protected, unsupported, registry and
    /// mismatched settings are refused, and privileged settings need consent.
    /// The reset is recorded as a normal change and can be undone with
    /// `undo_last`, except that undo refuses to restore a previous value
    /// that fails validation.
    pub fn reset_to_default(
        &mut self,
        key: &str,
        consent: Consent,
    ) -> Result<ApplyReport, SettingsError> {
        let schema = self.registered_schema(key)?;
        let default = schema.default_value().clone();
        let _lock = self.refresh()?;
        self.apply_change(key, default, consent, ChangeKind::Set, None, true)
    }

    pub fn undo_last(&mut self, consent: Consent) -> Result<Option<ApplyReport>, SettingsError> {
        drop(self.refresh()?);
        let Some(id) = self.open_changes().next().map(|change| change.id) else {
            return Ok(None);
        };
        self.undo(id, consent).map(Some)
    }

    /// Undo one change. Refused while a newer change of the same setting
    /// stands, so an old value never replaces a newer one unnoticed.
    pub fn undo(&mut self, id: u64, consent: Consent) -> Result<ApplyReport, SettingsError> {
        let _lock = self.refresh()?;
        let change = self
            .open_changes()
            .find(|change| change.id == id)
            .ok_or_else(|| SettingsError::InvalidState(format!("change {id} is already undone")))?
            .clone();
        if self
            .open_changes()
            .any(|newer| newer.key == change.key && newer.id > id)
        {
            return Err(SettingsError::NewerChange(change.key));
        }
        self.apply_change(
            &change.key,
            change.previous_value,
            consent,
            ChangeKind::Undo,
            Some(id),
            false,
        )
    }

    /// Set changes that are not undone, newest first.
    pub fn open_changes(&self) -> impl Iterator<Item = &ChangeRecord> {
        let undone: BTreeSet<u64> = self
            .state
            .changes
            .iter()
            .filter(|change| {
                change.kind == ChangeKind::Undo
                    && change.actual_matches_request
                    && change.actual_valid
            })
            .filter_map(|change| change.undoes)
            .collect();
        self.state
            .changes
            .iter()
            .rev()
            .filter(move |change| change.kind == ChangeKind::Set && !undone.contains(&change.id))
    }

    /// Apps such as Control Centre save values without this history. Records
    /// each value that differs from the last one known here as a change, so it
    /// can be seen and undone too. Returns how many there were.
    pub fn record_outside_changes(&mut self) -> Result<usize, SettingsError> {
        let _lock = self.refresh()?;
        let schemas: Vec<SettingSchema> = self.registry.schemas().cloned().collect();
        let mut found = 0;
        // Windows' own choices were never ours, so only LyfeOS settings count.
        let ours = |s: &SettingSchema| s.safety() == SafetyClass::AppPreference;
        for schema in schemas.into_iter().filter(ours) {
            // A value that cannot be read is repaired with `reset_to_default`.
            let Ok(value) = self.get(schema.key()) else {
                continue;
            };
            let known = self.state.values.get(schema.key());
            let known = known.unwrap_or(schema.default_value()).clone();
            if value == known {
                continue;
            }
            let id = self.state.next_change_id;
            self.state.next_change_id = id.checked_add(1).ok_or_else(|| {
                SettingsError::InvalidState("change ID space is exhausted".to_owned())
            })?;
            self.state.changes.push(ChangeRecord {
                id,
                key: schema.key().to_owned(),
                kind: ChangeKind::Set,
                previous_value: known,
                requested_value: value.clone(),
                actual_value: value.clone(),
                actual_matches_request: true,
                actual_valid: true,
                undoes: None,
            });
            self.state.values.insert(schema.key().to_owned(), value);
            found += 1;
        }
        if found > 0 {
            self.persistence.save(&self.state)?;
        }
        Ok(found)
    }

    pub fn history(&self) -> &[ChangeRecord] {
        &self.state.changes
    }

    pub fn state(&self) -> &PersistentState {
        &self.state
    }

    pub fn registry(&self) -> &Registry {
        &self.registry
    }

    pub fn backend(&self) -> &B {
        &self.backend
    }

    pub fn persistence(&self) -> &P {
        &self.persistence
    }

    fn apply_change(
        &mut self,
        key: &str,
        requested_value: SettingValue,
        consent: Consent,
        kind: ChangeKind,
        undoes: Option<u64>,
        allow_invalid_previous: bool,
    ) -> Result<ApplyReport, SettingsError> {
        let schema = self.registered_schema(key)?;
        schema.validate(&requested_value)?;
        self.ensure_access(&schema)?;
        self.ensure_consent(&schema, consent)?;

        let previous_value = self
            .backend
            .read(key)?
            .unwrap_or_else(|| schema.default_value().clone());
        if kind == ChangeKind::Set {
            if !allow_invalid_previous {
                schema.validate(&previous_value).map_err(|error| {
                    SettingsError::InvalidBackendValue {
                        key: key.to_owned(),
                        value: previous_value.clone(),
                        error,
                    }
                })?;
            }
            if previous_value == requested_value {
                return Ok(ApplyReport {
                    change_id: None,
                    key: key.to_owned(),
                    previous_value: previous_value.clone(),
                    requested_value,
                    actual_value: previous_value,
                    matches_request: true,
                    actual_error: None,
                    persistence: PersistenceStatus::NotNeeded,
                });
            }
        }

        let change_id = self.state.next_change_id;
        let next_change_id = change_id.checked_add(1).ok_or_else(|| {
            SettingsError::InvalidState("change ID space is exhausted".to_owned())
        })?;
        self.backend.write(
            key,
            &requested_value,
            schema.privilege() == Privilege::Required,
        )?;
        let actual_value = self
            .backend
            .read(key)?
            .ok_or_else(|| SettingsError::MissingReadBack(key.to_owned()))?;
        let actual_result = schema.validate(&actual_value);
        let actual_valid = actual_result.is_ok();
        let actual_error = actual_result.err().map(|error| error.to_string());
        let matches_request = actual_value == requested_value;
        let record = ChangeRecord {
            id: change_id,
            key: key.to_owned(),
            kind,
            previous_value: previous_value.clone(),
            requested_value: requested_value.clone(),
            actual_value: actual_value.clone(),
            actual_matches_request: matches_request,
            actual_valid,
            undoes,
        };
        self.state
            .values
            .insert(key.to_owned(), actual_value.clone());
        self.state.changes.push(record);
        self.state.next_change_id = next_change_id;
        let persistence = self.persist();

        Ok(ApplyReport {
            change_id: Some(change_id),
            key: key.to_owned(),
            previous_value,
            requested_value,
            actual_value,
            matches_request,
            actual_error,
            persistence,
        })
    }

    /// Starts a change from what is saved now, not from what this app read
    /// when it opened. Nobody else saves until the lock is dropped.
    fn refresh(&mut self) -> Result<Option<Lock>, SettingsError> {
        let lock = self.persistence.lock()?;
        let saved = self.persistence.load()?;
        if let Some(state) = saved.filter(|state| *state != self.state) {
            validate_state(&self.registry, &state)?;
            self.state = state;
        }
        self.backend.refresh();
        Ok(lock)
    }

    fn registered_schema(&self, key: &str) -> Result<SettingSchema, SettingsError> {
        self.registry
            .schema(key)
            .cloned()
            .ok_or_else(|| SettingsError::UnknownSetting(key.to_owned()))
    }

    fn ensure_access(&self, schema: &SettingSchema) -> Result<(), SettingsError> {
        let key = schema.key();
        if is_protected_key(key) || schema.safety() == SafetyClass::ProtectedSecurity {
            return Err(SettingsError::ProtectedSetting(key.to_owned()));
        }
        if schema.safety() == SafetyClass::Unsupported {
            return Err(SettingsError::UnsupportedSetting(key.to_owned()));
        }
        let backend = self.backend.kind_of(key);
        if backend == BackendKind::Registry {
            return Err(SettingsError::RegistryBackend(key.to_owned()));
        }
        let matches = matches!(
            (schema.safety(), backend),
            (SafetyClass::AppPreference, BackendKind::AppPreferences)
                | (
                    SafetyClass::WindowsPreference,
                    BackendKind::WindowsPreferences
                )
                | (
                    SafetyClass::SupportedSystem,
                    BackendKind::SupportedSystemApi
                )
        );
        if !matches {
            return Err(SettingsError::BackendMismatch {
                key: key.to_owned(),
                safety: schema.safety(),
                backend,
            });
        }
        Ok(())
    }

    fn ensure_consent(
        &self,
        schema: &SettingSchema,
        consent: Consent,
    ) -> Result<(), SettingsError> {
        if schema.privilege() == Privilege::Required && consent == Consent::NotGranted {
            return Err(SettingsError::ConsentRequired(schema.key().to_owned()));
        }
        Ok(())
    }

    fn persist(&mut self) -> PersistenceStatus {
        match self.persistence.save(&self.state) {
            Ok(()) => PersistenceStatus::Saved,
            Err(error) => PersistenceStatus::Failed(error.to_string()),
        }
    }
}

fn validate_state(registry: &Registry, state: &PersistentState) -> Result<(), SettingsError> {
    if state.next_change_id == 0 {
        return Err(SettingsError::InvalidState(
            "next change ID must not be zero".to_owned(),
        ));
    }
    for (key, value) in &state.values {
        if is_protected_key(key) {
            return Err(SettingsError::ProtectedSetting(key.clone()));
        }
        // Another app's setting, in the history that they share. It is kept.
        let Some(schema) = registry.schema(key) else {
            continue;
        };
        if schema.safety() == SafetyClass::ProtectedSecurity {
            return Err(SettingsError::ProtectedSetting(key.clone()));
        }
        schema.validate(value)?;
    }
    let mut ids = BTreeSet::new();
    let mut maximum_id = 0;
    for change in &state.changes {
        if change.id == 0 || !ids.insert(change.id) {
            return Err(SettingsError::InvalidState(format!(
                "invalid or duplicate change ID: {}",
                change.id
            )));
        }
        if change.actual_matches_request != (change.requested_value == change.actual_value) {
            return Err(SettingsError::InvalidState(format!(
                "change {} has an inconsistent result flag",
                change.id
            )));
        }
        maximum_id = maximum_id.max(change.id);
    }
    if state.next_change_id <= maximum_id {
        return Err(SettingsError::InvalidState(
            "next change ID does not follow history".to_owned(),
        ));
    }
    Ok(())
}
