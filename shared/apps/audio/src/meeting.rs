use crate::{
    ApplicationId, ApplicationPreset, ApplicationVolume, AudioBackend, AudioError, AudioResult,
    DeviceId, PresetApplyReport, Volume,
};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MeetingModeAction {
    Mute,
    Lower(Volume),
}

#[derive(Clone, Debug, PartialEq)]
pub struct MeetingModePreset {
    call_application: ApplicationVolume,
    meeting: ApplicationPreset,
    restore: ApplicationPreset,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MeetingModeSession {
    preset: MeetingModePreset,
    enter_report: PresetApplyReport,
}

impl MeetingModePreset {
    pub fn enter(
        backend: &dyn AudioBackend,
        call_application_id: &ApplicationId,
        action: MeetingModeAction,
    ) -> AudioResult<MeetingModeSession> {
        let preset = Self::capture(backend, call_application_id, action)?;
        let enter_report = preset.apply(backend);
        Ok(MeetingModeSession {
            preset,
            enter_report,
        })
    }

    pub fn enter_for_device(
        backend: &dyn AudioBackend,
        device_id: &DeviceId,
        call_application_id: &ApplicationId,
        action: MeetingModeAction,
    ) -> AudioResult<MeetingModeSession> {
        let preset = Self::capture_for_device(backend, device_id, call_application_id, action)?;
        let enter_report = preset.apply(backend);
        Ok(MeetingModeSession {
            preset,
            enter_report,
        })
    }

    pub fn capture(
        backend: &dyn AudioBackend,
        call_application_id: &ApplicationId,
        action: MeetingModeAction,
    ) -> AudioResult<Self> {
        let snapshot = backend.output_devices()?;
        match snapshot
            .devices
            .iter()
            .find(|device| device.id == *call_application_id.device_id())
        {
            Some(device) if !device.state.is_active() => {
                return Err(AudioError::DeviceUnavailable(device.id.clone()));
            }
            Some(_) => {}
            None => {
                return Err(AudioError::DeviceNotFound(
                    call_application_id.device_id().clone(),
                ));
            }
        }
        let mut applications = Vec::new();
        for device in snapshot
            .devices
            .iter()
            .filter(|device| device.state.is_active())
        {
            applications.extend(backend.applications(&device.id)?);
        }
        Self::from_captured(
            ApplicationPreset::new(applications),
            call_application_id,
            action,
        )
    }

    pub fn capture_for_device(
        backend: &dyn AudioBackend,
        device_id: &DeviceId,
        call_application_id: &ApplicationId,
        action: MeetingModeAction,
    ) -> AudioResult<Self> {
        let captured = ApplicationPreset::capture_for_device(backend, device_id)?;
        Self::from_captured(captured, call_application_id, action)
    }

    fn from_captured(
        captured: ApplicationPreset,
        call_application_id: &ApplicationId,
        action: MeetingModeAction,
    ) -> AudioResult<Self> {
        let call_application = captured
            .applications()
            .iter()
            .find(|application| application.id == *call_application_id)
            .cloned()
            .ok_or_else(|| AudioError::SessionNotFound(call_application_id.clone()))?;
        let mut meeting = Vec::new();
        let mut restore = Vec::new();
        for application in captured.applications() {
            if application.id == *call_application_id {
                continue;
            }
            restore.push(application.clone());
            let mut changed = application.clone();
            match action {
                MeetingModeAction::Mute => changed.muted = true,
                MeetingModeAction::Lower(cap) => {
                    if cap.get() < changed.volume.get() {
                        changed.volume = cap;
                    }
                }
            }
            meeting.push(changed);
        }
        Ok(Self {
            call_application,
            meeting: ApplicationPreset::new(meeting),
            restore: ApplicationPreset::new(restore),
        })
    }

    pub fn apply(&self, backend: &dyn AudioBackend) -> PresetApplyReport {
        self.meeting.apply(backend)
    }

    pub fn restore(&self, backend: &dyn AudioBackend) -> PresetApplyReport {
        self.restore.apply(backend)
    }

    pub fn call_application(&self) -> &ApplicationVolume {
        &self.call_application
    }

    pub fn meeting_preset(&self) -> &ApplicationPreset {
        &self.meeting
    }

    pub fn restore_preset(&self) -> &ApplicationPreset {
        &self.restore
    }
}

impl MeetingModeSession {
    pub fn preset(&self) -> &MeetingModePreset {
        &self.preset
    }

    pub fn enter_report(&self) -> &PresetApplyReport {
        &self.enter_report
    }

    pub fn restore(&self, backend: &dyn AudioBackend) -> PresetApplyReport {
        self.preset.restore(backend)
    }
}
