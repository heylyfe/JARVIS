use crate::{SchemaError, SettingSchema};
use std::collections::BTreeMap;
use std::error::Error;
use std::fmt;

pub trait SettingsProvider {
    fn settings(&self) -> Vec<SettingSchema>;
}

#[derive(Debug)]
pub enum RegistryError {
    InvalidSchema(SchemaError),
    DuplicateKey(String),
}

impl fmt::Display for RegistryError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidSchema(error) => write!(formatter, "invalid schema: {error}"),
            Self::DuplicateKey(key) => write!(formatter, "duplicate setting key: {key}"),
        }
    }
}

impl Error for RegistryError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::InvalidSchema(error) => Some(error),
            Self::DuplicateKey(_) => None,
        }
    }
}

impl From<SchemaError> for RegistryError {
    fn from(error: SchemaError) -> Self {
        Self::InvalidSchema(error)
    }
}

#[derive(Default)]
pub struct Registry {
    schemas: BTreeMap<String, SettingSchema>,
}

impl Registry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register(&mut self, schema: SettingSchema) -> Result<(), RegistryError> {
        let key = schema.key().to_owned();
        if self.schemas.contains_key(&key) {
            return Err(RegistryError::DuplicateKey(key));
        }
        self.schemas.insert(key, schema);
        Ok(())
    }

    pub fn register_provider(
        &mut self,
        provider: &dyn SettingsProvider,
    ) -> Result<(), RegistryError> {
        for schema in provider.settings() {
            self.register(schema)?;
        }
        Ok(())
    }

    pub fn schema(&self, key: &str) -> Option<&SettingSchema> {
        self.schemas.get(key)
    }

    pub fn schemas(&self) -> impl Iterator<Item = &SettingSchema> {
        self.schemas.values()
    }

    pub fn len(&self) -> usize {
        self.schemas.len()
    }

    pub fn is_empty(&self) -> bool {
        self.schemas.is_empty()
    }
}
