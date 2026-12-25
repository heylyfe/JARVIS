use std::sync::Arc;

use crate::{
    ApplicationId, ApplicationVolume, AudioError, AudioEvent, AudioResult, DeviceId,
    DeviceSnapshot, OutputFavorites, SwitchDirection, Volume,
};

pub type EventListener = Arc<dyn Fn(AudioEvent) + Send + Sync + 'static>;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AudioCapabilities {
    pub can_set_default_output: bool,
    pub can_open_sound_settings: bool,
}

impl AudioCapabilities {
    pub const NONE: Self = Self {
        can_set_default_output: false,
        can_open_sound_settings: false,
    };
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SoundSettingsPage {
    Sound,
    VolumeMixer,
}

pub trait EventSubscription {}

pub trait AudioBackend {
    fn output_devices(&self) -> AudioResult<DeviceSnapshot>;

    fn applications(&self, device_id: &DeviceId) -> AudioResult<Vec<ApplicationVolume>>;

    fn set_application_volume(
        &self,
        application_id: &ApplicationId,
        volume: Volume,
    ) -> AudioResult<()>;

    fn set_application_mute(&self, application_id: &ApplicationId, muted: bool) -> AudioResult<()>;

    fn set_default_output(&self, device_id: &DeviceId) -> AudioResult<()>;

    fn subscribe(&self, listener: EventListener) -> AudioResult<Box<dyn EventSubscription>>;

    fn capabilities(&self) -> AudioCapabilities {
        AudioCapabilities::NONE
    }

    fn open_sound_settings(&self, _page: SoundSettingsPage) -> AudioResult<()> {
        Err(AudioError::Unsupported(
            "opening Windows Sound Settings is not available",
        ))
    }

    fn cycle_default_output(
        &self,
        favorites: &OutputFavorites,
        direction: SwitchDirection,
    ) -> AudioResult<DeviceId> {
        if !self.capabilities().can_set_default_output {
            return Err(AudioError::Unsupported(
                "setting the default output is unavailable; open Sound Settings manually",
            ));
        }
        let snapshot = self.output_devices()?;
        let target = favorites
            .next_active(&snapshot, snapshot.default_output_id.as_ref(), direction)
            .ok_or(AudioError::NoActiveOutput)?;
        if snapshot.default_output_id.as_ref() == Some(&target) {
            return Ok(target);
        }
        self.set_default_output(&target)?;
        let actual = self.output_devices()?.default_output_id;
        if actual.as_ref() != Some(&target) {
            return Err(AudioError::Backend(format!(
                "default output readback did not match {target}"
            )));
        }
        Ok(target)
    }
}
