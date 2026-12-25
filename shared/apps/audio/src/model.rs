use core::fmt;

use crate::{IdentityError, VolumeError};

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct DeviceId(String);

impl DeviceId {
    pub fn new(value: impl Into<String>) -> Result<Self, IdentityError> {
        let value = value.into();
        if value.trim().is_empty() {
            return Err(IdentityError::Empty("device ID"));
        }
        Ok(Self(value))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for DeviceId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ApplicationId {
    device_id: DeviceId,
    session_instance_id: String,
    process_id: u32,
}

impl ApplicationId {
    pub fn new(
        device_id: DeviceId,
        session_instance_id: impl Into<String>,
        process_id: u32,
    ) -> Result<Self, IdentityError> {
        let session_instance_id = session_instance_id.into();
        if session_instance_id.trim().is_empty() {
            return Err(IdentityError::Empty("session instance ID"));
        }
        Ok(Self {
            device_id,
            session_instance_id,
            process_id,
        })
    }

    pub fn device_id(&self) -> &DeviceId {
        &self.device_id
    }

    pub fn session_instance_id(&self) -> &str {
        &self.session_instance_id
    }

    pub fn process_id(&self) -> u32 {
        self.process_id
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeviceState {
    Active,
    Disabled,
    NotPresent,
    Unplugged,
}

impl DeviceState {
    pub const fn is_active(self) -> bool {
        matches!(self, Self::Active)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OutputDevice {
    pub id: DeviceId,
    pub name: String,
    pub state: DeviceState,
}

impl OutputDevice {
    pub fn new(id: DeviceId, name: impl Into<String>, state: DeviceState) -> Self {
        Self {
            id,
            name: name.into(),
            state,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeviceSnapshot {
    pub devices: Vec<OutputDevice>,
    pub default_output_id: Option<DeviceId>,
}

impl DeviceSnapshot {
    pub fn new(devices: Vec<OutputDevice>, default_output_id: Option<DeviceId>) -> Self {
        Self {
            devices,
            default_output_id,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, PartialOrd)]
pub struct Volume(f32);

impl Volume {
    pub const MIN: Self = Self(0.0);
    pub const MAX: Self = Self(1.0);

    pub fn new(value: f32) -> Result<Self, VolumeError> {
        if value.is_finite() && (0.0..=1.0).contains(&value) {
            Ok(Self(value))
        } else {
            Err(VolumeError { value })
        }
    }

    pub const fn get(self) -> f32 {
        self.0
    }

    pub fn step_up(self, amount: Self) -> Self {
        Self((self.0 + amount.0).min(1.0))
    }

    pub fn step_down(self, amount: Self) -> Self {
        Self((self.0 - amount.0).max(0.0))
    }
}

impl TryFrom<f32> for Volume {
    type Error = VolumeError;

    fn try_from(value: f32) -> Result<Self, Self::Error> {
        Self::new(value)
    }
}

impl From<Volume> for f32 {
    fn from(value: Volume) -> Self {
        value.get()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ApplicationVolume {
    pub id: ApplicationId,
    pub display_name: String,
    pub volume: Volume,
    pub muted: bool,
}

impl ApplicationVolume {
    pub fn new(
        id: ApplicationId,
        display_name: impl Into<String>,
        volume: Volume,
        muted: bool,
    ) -> Self {
        Self {
            id,
            display_name: display_name.into(),
            volume,
            muted,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AudioEvent {
    DeviceConnected(DeviceId),
    DeviceDisconnected(DeviceId),
    DefaultOutputChanged(Option<DeviceId>),
}
