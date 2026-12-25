use crate::{ApplicationId, ApplicationVolume, AudioBackend, AudioResult, DeviceId};

#[derive(Clone, Debug, PartialEq)]
pub struct ApplicationPreset {
    applications: Vec<ApplicationVolume>,
}

impl ApplicationPreset {
    pub fn new(applications: Vec<ApplicationVolume>) -> Self {
        Self { applications }
    }

    pub fn applications(&self) -> &[ApplicationVolume] {
        &self.applications
    }

    pub fn capture_for_device(
        backend: &dyn AudioBackend,
        device_id: &DeviceId,
    ) -> AudioResult<Self> {
        Ok(Self::new(backend.applications(device_id)?))
    }

    pub fn apply(&self, backend: &dyn AudioBackend) -> PresetApplyReport {
        let entries = self
            .applications
            .iter()
            .map(|application| {
                let volume_set =
                    backend.set_application_volume(&application.id, application.volume);
                let mute_set = backend.set_application_mute(&application.id, application.muted);
                PresetApplyEntry {
                    application_id: application.id.clone(),
                    volume_set,
                    mute_set,
                }
            })
            .collect();
        PresetApplyReport { entries }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PresetApplyEntry {
    pub application_id: ApplicationId,
    pub volume_set: AudioResult<()>,
    pub mute_set: AudioResult<()>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PresetApplyReport {
    entries: Vec<PresetApplyEntry>,
}

impl PresetApplyReport {
    pub fn entries(&self) -> &[PresetApplyEntry] {
        &self.entries
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn is_success(&self) -> bool {
        self.entries
            .iter()
            .all(|entry| entry.volume_set.is_ok() && entry.mute_set.is_ok())
    }
}
