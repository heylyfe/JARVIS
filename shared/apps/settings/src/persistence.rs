use crate::save::{atomic_write, Lock};
use crate::{ChangeKind, ChangeRecord, SettingValue};
use std::collections::BTreeMap;
use std::error::Error;
use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

const MAGIC: &[u8] = b"SETTINGS\x01";
const MAX_STRING_BYTES: usize = 64 * 1024;
const MAX_COLLECTION_LEN: usize = 1_000_000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PersistentState {
    pub values: BTreeMap<String, SettingValue>,
    pub changes: Vec<ChangeRecord>,
    pub next_change_id: u64,
}

impl Default for PersistentState {
    fn default() -> Self {
        Self {
            values: BTreeMap::new(),
            changes: Vec::new(),
            next_change_id: 1,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PersistenceError {
    pub message: String,
}

impl PersistenceError {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

impl fmt::Display for PersistenceError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl Error for PersistenceError {}

impl From<io::Error> for PersistenceError {
    fn from(error: io::Error) -> Self {
        Self::new(error.to_string())
    }
}

pub trait Persistence {
    fn load(&mut self) -> Result<Option<PersistentState>, PersistenceError>;
    fn save(&mut self, state: &PersistentState) -> Result<(), PersistenceError>;

    /// Keeps other apps from saving while this is held. `None` when nobody
    /// else can.
    fn lock(&self) -> Result<Option<Lock>, PersistenceError> {
        Ok(None)
    }
}

#[derive(Default)]
pub struct MemoryPersistence {
    state: Option<PersistentState>,
}

impl MemoryPersistence {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_state(state: PersistentState) -> Self {
        Self { state: Some(state) }
    }

    pub fn state(&self) -> Option<&PersistentState> {
        self.state.as_ref()
    }
}

impl Persistence for MemoryPersistence {
    fn load(&mut self) -> Result<Option<PersistentState>, PersistenceError> {
        Ok(self.state.clone())
    }

    fn save(&mut self, state: &PersistentState) -> Result<(), PersistenceError> {
        self.state = Some(state.clone());
        Ok(())
    }
}

pub struct FilePersistence {
    path: PathBuf,
}

impl FilePersistence {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    fn save_to_path(&self, state: &PersistentState) -> Result<(), PersistenceError> {
        let bytes = encode_state(state)?;
        atomic_write(&self.path, &bytes).map_err(|error| {
            PersistenceError::new(format!("cannot save {}: {error}", self.path.display()))
        })
    }
}

impl Persistence for FilePersistence {
    fn load(&mut self) -> Result<Option<PersistentState>, PersistenceError> {
        match fs::read(&self.path) {
            Ok(bytes) => decode_state(&bytes).map(Some).map_err(|error| {
                PersistenceError::new(format!("cannot load {}: {error}", self.path.display()))
            }),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(PersistenceError::new(format!(
                "cannot load {}: {error}",
                self.path.display()
            ))),
        }
    }

    fn save(&mut self, state: &PersistentState) -> Result<(), PersistenceError> {
        self.save_to_path(state)
    }

    fn lock(&self) -> Result<Option<Lock>, PersistenceError> {
        Lock::of(&self.path).map(Some).map_err(|error| {
            PersistenceError::new(format!("cannot save {}: {error}", self.path.display()))
        })
    }
}

fn encode_state(state: &PersistentState) -> Result<Vec<u8>, PersistenceError> {
    if state.next_change_id == 0 {
        return Err(PersistenceError::new("next change ID must not be zero"));
    }
    let mut output = Vec::new();
    output.extend_from_slice(MAGIC);
    push_u64(&mut output, state.next_change_id);
    push_len(&mut output, state.values.len())?;
    for (key, value) in &state.values {
        push_string(&mut output, key)?;
        push_value(&mut output, value)?;
    }
    push_len(&mut output, state.changes.len())?;
    for change in &state.changes {
        push_u64(&mut output, change.id);
        push_string(&mut output, &change.key)?;
        output.push(match change.kind {
            ChangeKind::Set => 0,
            ChangeKind::Undo => 1,
        });
        push_value(&mut output, &change.previous_value)?;
        push_value(&mut output, &change.requested_value)?;
        push_value(&mut output, &change.actual_value)?;
        output.push(u8::from(change.actual_matches_request));
        output.push(u8::from(change.actual_valid));
        push_optional_id(&mut output, change.undoes);
    }
    Ok(output)
}

fn decode_state(bytes: &[u8]) -> Result<PersistentState, PersistenceError> {
    let mut decoder = Decoder::new(bytes);
    if decoder.take(MAGIC.len())? != MAGIC {
        return Err(PersistenceError::new("unsupported persistence header"));
    }
    let next_change_id = decoder.read_u64()?;
    if next_change_id == 0 {
        return Err(PersistenceError::new("next change ID must not be zero"));
    }
    let value_count = decoder.read_len()?;
    let mut values = BTreeMap::new();
    for _ in 0..value_count {
        let key = decoder.read_string()?;
        let value = decoder.read_value()?;
        if values.insert(key.clone(), value).is_some() {
            return Err(PersistenceError::new(format!(
                "duplicate persisted key: {key}"
            )));
        }
    }
    let change_count = decoder.read_len()?;
    let mut changes = Vec::with_capacity(change_count.min(4096));
    let mut maximum_id = 0;
    for _ in 0..change_count {
        let id = decoder.read_u64()?;
        let key = decoder.read_string()?;
        let kind = match decoder.read_u8()? {
            0 => ChangeKind::Set,
            1 => ChangeKind::Undo,
            value => {
                return Err(PersistenceError::new(format!(
                    "unknown change kind: {value}"
                )))
            }
        };
        let previous_value = decoder.read_value()?;
        let requested_value = decoder.read_value()?;
        let actual_value = decoder.read_value()?;
        let actual_matches_request = decoder.read_bool()?;
        let actual_valid = decoder.read_bool()?;
        let undoes = decoder.read_optional_id()?;
        maximum_id = maximum_id.max(id);
        changes.push(ChangeRecord {
            id,
            key,
            kind,
            previous_value,
            requested_value,
            actual_value,
            actual_matches_request,
            actual_valid,
            undoes,
        });
    }
    if decoder.remaining() != 0 {
        return Err(PersistenceError::new("trailing persistence data"));
    }
    if next_change_id <= maximum_id {
        return Err(PersistenceError::new(
            "next change ID does not follow the change history",
        ));
    }
    Ok(PersistentState {
        values,
        changes,
        next_change_id,
    })
}

fn push_len(output: &mut Vec<u8>, length: usize) -> Result<(), PersistenceError> {
    if length > MAX_COLLECTION_LEN {
        return Err(PersistenceError::new("persistence collection is too large"));
    }
    let length = u32::try_from(length)
        .map_err(|_| PersistenceError::new("persistence collection is too large"))?;
    output.extend_from_slice(&length.to_le_bytes());
    Ok(())
}

fn push_string(output: &mut Vec<u8>, value: &str) -> Result<(), PersistenceError> {
    if value.len() > MAX_STRING_BYTES {
        return Err(PersistenceError::new("persisted string is too large"));
    }
    let length = u32::try_from(value.len())
        .map_err(|_| PersistenceError::new("persisted string is too large"))?;
    output.extend_from_slice(&length.to_le_bytes());
    output.extend_from_slice(value.as_bytes());
    Ok(())
}

fn push_value(output: &mut Vec<u8>, value: &SettingValue) -> Result<(), PersistenceError> {
    match value {
        SettingValue::Bool(value) => {
            output.push(0);
            output.push(u8::from(*value));
        }
        SettingValue::Integer(value) => {
            output.push(1);
            push_u64(output, *value as u64);
        }
        SettingValue::String(value) => {
            output.push(2);
            push_string(output, value)?;
        }
        SettingValue::StringList(values) => {
            output.push(3);
            push_len(output, values.len())?;
            for value in values {
                push_string(output, value)?;
            }
        }
    }
    Ok(())
}

fn push_u64(output: &mut Vec<u8>, value: u64) {
    output.extend_from_slice(&value.to_le_bytes());
}

fn push_optional_id(output: &mut Vec<u8>, value: Option<u64>) {
    output.push(u8::from(value.is_some()));
    if let Some(value) = value {
        push_u64(output, value);
    }
}

struct Decoder<'a> {
    bytes: &'a [u8],
    offset: usize,
}

impl<'a> Decoder<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, offset: 0 }
    }

    fn take(&mut self, length: usize) -> Result<&'a [u8], PersistenceError> {
        let end = self
            .offset
            .checked_add(length)
            .ok_or_else(|| PersistenceError::new("persistence length overflow"))?;
        if end > self.bytes.len() {
            return Err(PersistenceError::new("truncated persistence data"));
        }
        let result = &self.bytes[self.offset..end];
        self.offset = end;
        Ok(result)
    }

    fn read_u8(&mut self) -> Result<u8, PersistenceError> {
        Ok(self.take(1)?[0])
    }

    fn read_bool(&mut self) -> Result<bool, PersistenceError> {
        match self.read_u8()? {
            0 => Ok(false),
            1 => Ok(true),
            value => Err(PersistenceError::new(format!(
                "invalid boolean value: {value}"
            ))),
        }
    }

    fn read_u64(&mut self) -> Result<u64, PersistenceError> {
        let bytes: [u8; 8] = self
            .take(8)?
            .try_into()
            .map_err(|_| PersistenceError::new("cannot read a 64-bit persistence value"))?;
        Ok(u64::from_le_bytes(bytes))
    }

    fn read_len(&mut self) -> Result<usize, PersistenceError> {
        let bytes: [u8; 4] = self
            .take(4)?
            .try_into()
            .map_err(|_| PersistenceError::new("cannot read a persistence collection length"))?;
        let length = u32::from_le_bytes(bytes) as usize;
        if length > MAX_COLLECTION_LEN {
            return Err(PersistenceError::new("persistence collection is too large"));
        }
        Ok(length)
    }

    fn read_string(&mut self) -> Result<String, PersistenceError> {
        let length = self.read_len()?;
        if length > MAX_STRING_BYTES {
            return Err(PersistenceError::new("persisted string is too large"));
        }
        let value = std::str::from_utf8(self.take(length)?)
            .map_err(|error| PersistenceError::new(format!("invalid UTF-8: {error}")))?;
        Ok(value.to_owned())
    }

    fn read_value(&mut self) -> Result<SettingValue, PersistenceError> {
        match self.read_u8()? {
            0 => Ok(SettingValue::Bool(self.read_bool()?)),
            1 => Ok(SettingValue::Integer(self.read_u64()? as i64)),
            2 => Ok(SettingValue::String(self.read_string()?)),
            3 => {
                let length = self.read_len()?;
                let mut values = Vec::with_capacity(length.min(4096));
                for _ in 0..length {
                    values.push(self.read_string()?);
                }
                Ok(SettingValue::StringList(values))
            }
            value => Err(PersistenceError::new(format!(
                "unknown setting value tag: {value}"
            ))),
        }
    }

    fn read_optional_id(&mut self) -> Result<Option<u64>, PersistenceError> {
        if self.read_bool()? {
            Ok(Some(self.read_u64()?))
        } else {
            Ok(None)
        }
    }

    fn remaining(&self) -> usize {
        self.bytes.len() - self.offset
    }
}
