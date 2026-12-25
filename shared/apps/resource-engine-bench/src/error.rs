use std::error::Error;
use std::fmt::{Display, Formatter};

use resource_engine::PolicyError;

#[derive(Debug)]
pub enum BenchError {
    Io(std::io::Error),
    Json(serde_json::Error),
    InvalidRecord(String),
    InvalidArguments(String),
    Replay(PolicyError),
    UnsupportedPlatform(String),
    Sensor(String),
    Allocation(String),
}

pub type Result<T> = std::result::Result<T, BenchError>;

impl Display for BenchError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(error) => write!(formatter, "I/O error: {error}"),
            Self::Json(error) => write!(formatter, "JSON error: {error}"),
            Self::InvalidRecord(message) => write!(formatter, "invalid record: {message}"),
            Self::InvalidArguments(message) => write!(formatter, "invalid arguments: {message}"),
            Self::Replay(error) => write!(formatter, "replay error: {error}"),
            Self::UnsupportedPlatform(message) => {
                write!(formatter, "unsupported platform: {message}")
            }
            Self::Sensor(message) => write!(formatter, "sensor error: {message}"),
            Self::Allocation(message) => write!(formatter, "allocation error: {message}"),
        }
    }
}

impl Error for BenchError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Io(error) => Some(error),
            Self::Json(error) => Some(error),
            Self::Replay(error) => Some(error),
            _ => None,
        }
    }
}

impl From<std::io::Error> for BenchError {
    fn from(error: std::io::Error) -> Self {
        Self::Io(error)
    }
}

impl From<serde_json::Error> for BenchError {
    fn from(error: serde_json::Error) -> Self {
        Self::Json(error)
    }
}

impl From<PolicyError> for BenchError {
    fn from(error: PolicyError) -> Self {
        Self::Replay(error)
    }
}
