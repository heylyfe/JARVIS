mod backend;
mod error;
mod fake;
mod meeting;
mod model;
mod preset;
mod switching;

#[cfg(windows)]
mod windows;

pub use backend::{
    AudioBackend, AudioCapabilities, EventListener, EventSubscription, SoundSettingsPage,
};
pub use error::{AudioError, AudioResult, IdentityError, VolumeError};
pub use fake::FakeBackend;
pub use meeting::{MeetingModeAction, MeetingModePreset, MeetingModeSession};
pub use model::{
    ApplicationId, ApplicationVolume, AudioEvent, DeviceId, DeviceSnapshot, DeviceState,
    OutputDevice, Volume,
};
pub use preset::{ApplicationPreset, PresetApplyEntry, PresetApplyReport};
pub use switching::{OutputFavorites, SwitchDirection};

#[cfg(windows)]
pub use windows::{MainDevice, MainLevel, WindowsAudioBackend};
