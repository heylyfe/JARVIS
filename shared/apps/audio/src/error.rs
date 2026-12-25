use core::fmt;

use crate::{ApplicationId, DeviceId};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum IdentityError {
    Empty(&'static str),
}

impl fmt::Display for IdentityError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty(name) => write!(formatter, "{name} must not be empty"),
        }
    }
}

impl std::error::Error for IdentityError {}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VolumeError {
    pub value: f32,
}

impl fmt::Display for VolumeError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "volume must be finite and between 0.0 and 1.0; got {}",
            self.value
        )
    }
}

impl std::error::Error for VolumeError {}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AudioError {
    DeviceNotFound(DeviceId),
    DeviceUnavailable(DeviceId),
    SessionNotFound(ApplicationId),
    NoActiveOutput,
    AccessDenied(&'static str),
    Unsupported(&'static str),
    Backend(String),
}

impl fmt::Display for AudioError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::DeviceNotFound(id) => write!(formatter, "output device {id} was not found"),
            Self::DeviceUnavailable(id) => {
                write!(formatter, "output device {id} is not active")
            }
            Self::SessionNotFound(id) => write!(
                formatter,
                "audio session {} for process {} was not found",
                id.session_instance_id(),
                id.process_id()
            ),
            Self::NoActiveOutput => formatter.write_str("no active output device is available"),
            Self::AccessDenied(operation) => write!(formatter, "access denied: {operation}"),
            Self::Unsupported(operation) => write!(formatter, "unsupported operation: {operation}"),
            Self::Backend(message) => formatter.write_str(message),
        }
    }
}

impl std::error::Error for AudioError {}

pub type AudioResult<T> = Result<T, AudioError>;
