use std::cell::RefCell;

use audio_core::{
    ApplicationId, ApplicationVolume, AudioBackend, AudioCapabilities, AudioError, AudioResult,
    DeviceId, DeviceSnapshot, DeviceState, EventListener, EventSubscription, FakeBackend,
    MeetingModeAction, MeetingModePreset, OutputDevice, Volume,
};

fn device_id(value: &str) -> DeviceId {
    DeviceId::new(value).unwrap()
}

fn device(value: &str) -> OutputDevice {
    OutputDevice::new(
        device_id(value),
        format!("Device {value}"),
        DeviceState::Active,
    )
}

fn application(
    device: &str,
    session: &str,
    process_id: u32,
    volume: f32,
    muted: bool,
) -> ApplicationVolume {
    ApplicationVolume::new(
        ApplicationId::new(device_id(device), session, process_id).unwrap(),
        format!("Application {session}"),
        Volume::new(volume).unwrap(),
        muted,
    )
}

fn application_id(application: &ApplicationVolume) -> ApplicationId {
    application.id.clone()
}

fn assert_application(backend: &dyn AudioBackend, expected: &ApplicationVolume) {
    let actual = backend
        .applications(expected.id.device_id())
        .unwrap()
        .into_iter()
        .find(|application| application.id == expected.id)
        .unwrap();
    assert_eq!(actual, *expected);
}

fn add_applications(backend: &FakeBackend, applications: &[ApplicationVolume]) {
    for application in applications {
        backend.add_application(application.clone()).unwrap();
    }
}

#[test]
fn meeting_mute_spares_call_app_and_restores_with_supported_only_capabilities() {
    let backend = FakeBackend::new();
    backend.connect_device(device("speakers"));
    backend
        .set_default_device(Some(device_id("speakers")))
        .unwrap();
    backend.set_capabilities(AudioCapabilities::NONE);
    let call = application("speakers", "call", 10, 0.7, false);
    let music = application("speakers", "music", 11, 0.8, false);
    let game = application("speakers", "game", 12, 0.4, true);
    add_applications(&backend, &[call.clone(), music.clone(), game.clone()]);

    let session = MeetingModePreset::enter_for_device(
        &backend,
        &device_id("speakers"),
        &application_id(&call),
        MeetingModeAction::Mute,
    )
    .unwrap();

    assert!(session.enter_report().is_success());
    assert_eq!(session.enter_report().len(), 2);
    assert_application(&backend, &call);
    assert_application(&backend, &application("speakers", "music", 11, 0.8, true));
    assert_application(&backend, &game);
    assert!(
        session
            .preset()
            .meeting_preset()
            .applications()
            .iter()
            .all(|application| application.id != call.id)
    );
    assert!(
        session
            .preset()
            .restore_preset()
            .applications()
            .iter()
            .all(|application| application.id != call.id)
    );

    let adjusted_call = application("speakers", "call", 10, 0.9, false);
    backend
        .set_application_volume(&call.id, adjusted_call.volume)
        .unwrap();
    let restore_report = session.restore(&backend);
    assert!(restore_report.is_success());
    assert_eq!(restore_report.len(), 2);
    assert_application(&backend, &adjusted_call);
    assert_application(&backend, &music);
    assert_application(&backend, &game);
    assert_eq!(
        backend.output_devices().unwrap().default_output_id,
        Some(device_id("speakers"))
    );
}

#[test]
fn meeting_lower_caps_volume_without_raising_or_unmuting() {
    let backend = FakeBackend::new();
    backend.connect_device(device("speakers"));
    let call = application("speakers", "call", 10, 0.6, false);
    let loud = application("speakers", "loud", 11, 0.9, false);
    let quiet = application("speakers", "quiet", 12, 0.1, false);
    let muted = application("speakers", "muted", 13, 0.5, true);
    add_applications(
        &backend,
        &[call.clone(), loud.clone(), quiet.clone(), muted.clone()],
    );

    let session = MeetingModePreset::enter_for_device(
        &backend,
        &device_id("speakers"),
        &application_id(&call),
        MeetingModeAction::Lower(Volume::new(0.3).unwrap()),
    )
    .unwrap();

    assert!(session.enter_report().is_success());
    assert_eq!(session.enter_report().len(), 3);
    assert_application(&backend, &call);
    assert_application(&backend, &application("speakers", "loud", 11, 0.3, false));
    assert_application(&backend, &quiet);
    assert_application(&backend, &application("speakers", "muted", 13, 0.3, true));

    assert!(session.restore(&backend).is_success());
    assert_application(&backend, &call);
    assert_application(&backend, &loud);
    assert_application(&backend, &quiet);
    assert_application(&backend, &muted);
}

#[test]
fn meeting_mode_rejects_missing_call_app_without_mutating_other_apps() {
    let backend = FakeBackend::new();
    backend.connect_device(device("speakers"));
    let other = application("speakers", "music", 11, 0.8, false);
    backend.add_application(other.clone()).unwrap();
    let missing_call = application_id(&application("speakers", "missing-call", 10, 0.7, false));

    assert_eq!(
        MeetingModePreset::enter_for_device(
            &backend,
            &device_id("speakers"),
            &missing_call,
            MeetingModeAction::Mute,
        )
        .unwrap_err(),
        AudioError::SessionNotFound(missing_call)
    );
    assert_application(&backend, &other);
}

#[test]
fn meeting_enter_reports_independent_setter_failure_and_continues() {
    let backend = FailingVolumeBackend::new();
    backend.inner.connect_device(device("speakers"));
    let call = application("speakers", "call", 10, 0.7, false);
    let music = application("speakers", "music", 11, 0.8, false);
    let other = application("speakers", "other", 12, 0.5, false);
    add_applications(
        &backend.inner,
        &[call.clone(), music.clone(), other.clone()],
    );
    backend.fail_volume_for(application_id(&music));

    let session = MeetingModePreset::enter_for_device(
        &backend,
        &device_id("speakers"),
        &application_id(&call),
        MeetingModeAction::Mute,
    )
    .unwrap();

    assert!(!session.enter_report().is_success());
    assert_eq!(session.enter_report().len(), 2);
    let music_result = session
        .enter_report()
        .entries()
        .iter()
        .find(|entry| entry.application_id == music.id)
        .unwrap();
    assert_eq!(
        music_result.volume_set,
        Err(AudioError::AccessDenied("injected volume failure"))
    );
    assert_eq!(music_result.mute_set, Ok(()));
    let other_result = session
        .enter_report()
        .entries()
        .iter()
        .find(|entry| entry.application_id == other.id)
        .unwrap();
    assert_eq!(other_result.volume_set, Ok(()));
    assert_eq!(other_result.mute_set, Ok(()));
    assert_application(&backend, &call);
    assert_application(&backend, &application("speakers", "music", 11, 0.8, true));
    assert_application(&backend, &application("speakers", "other", 12, 0.5, true));

    backend.clear_volume_failure();
    assert!(session.restore(&backend).is_success());
    assert_application(&backend, &call);
    assert_application(&backend, &music);
    assert_application(&backend, &other);
}

#[test]
fn meeting_restore_continues_after_stale_session() {
    let backend = FakeBackend::new();
    backend.connect_device(device("speakers"));
    let call = application("speakers", "call", 10, 0.7, false);
    let music = application("speakers", "music", 11, 0.8, false);
    let stale = application("speakers", "stale", 12, 0.5, false);
    add_applications(&backend, &[call.clone(), music.clone(), stale.clone()]);
    let session = MeetingModePreset::enter_for_device(
        &backend,
        &device_id("speakers"),
        &application_id(&call),
        MeetingModeAction::Mute,
    )
    .unwrap();
    assert!(session.enter_report().is_success());
    assert!(backend.remove_application(&stale.id));

    let report = session.restore(&backend);

    assert!(!report.is_success());
    assert_eq!(report.len(), 2);
    let stale_result = report
        .entries()
        .iter()
        .find(|entry| entry.application_id == stale.id)
        .unwrap();
    assert_eq!(
        stale_result.volume_set,
        Err(AudioError::SessionNotFound(stale.id.clone()))
    );
    assert_eq!(
        stale_result.mute_set,
        Err(AudioError::SessionNotFound(stale.id.clone()))
    );
    let music_result = report
        .entries()
        .iter()
        .find(|entry| entry.application_id == music.id)
        .unwrap();
    assert_eq!(music_result.volume_set, Ok(()));
    assert_eq!(music_result.mute_set, Ok(()));
    assert_application(&backend, &call);
    assert_application(&backend, &music);
}

#[test]
fn meeting_mode_handles_unavailable_devices_before_during_and_after_enter() {
    let backend = FakeBackend::new();
    backend.connect_device(device("speakers"));
    let call = application("speakers", "call", 10, 0.7, false);
    let music = application("speakers", "music", 11, 0.8, false);
    add_applications(&backend, &[call.clone(), music.clone()]);
    let call_id = application_id(&call);

    backend
        .set_device_state(&device_id("speakers"), DeviceState::Disabled)
        .unwrap();
    assert_eq!(
        MeetingModePreset::enter_for_device(
            &backend,
            &device_id("speakers"),
            &call_id,
            MeetingModeAction::Mute,
        )
        .unwrap_err(),
        AudioError::DeviceUnavailable(device_id("speakers"))
    );
    backend
        .set_device_state(&device_id("speakers"), DeviceState::Active)
        .unwrap();
    assert_application(&backend, &call);
    assert_application(&backend, &music);

    let preset = MeetingModePreset::capture_for_device(
        &backend,
        &device_id("speakers"),
        &call_id,
        MeetingModeAction::Mute,
    )
    .unwrap();
    backend
        .set_device_state(&device_id("speakers"), DeviceState::Unplugged)
        .unwrap();
    let apply_report = preset.apply(&backend);
    assert!(!apply_report.is_success());
    assert_eq!(apply_report.len(), 1);
    assert_eq!(
        apply_report.entries()[0].volume_set,
        Err(AudioError::DeviceUnavailable(device_id("speakers")))
    );
    assert_eq!(
        apply_report.entries()[0].mute_set,
        Err(AudioError::DeviceUnavailable(device_id("speakers")))
    );
    backend
        .set_device_state(&device_id("speakers"), DeviceState::Active)
        .unwrap();
    assert_application(&backend, &call);
    assert_application(&backend, &music);

    let session = MeetingModePreset::enter_for_device(
        &backend,
        &device_id("speakers"),
        &call_id,
        MeetingModeAction::Mute,
    )
    .unwrap();
    assert!(session.enter_report().is_success());
    backend
        .set_device_state(&device_id("speakers"), DeviceState::NotPresent)
        .unwrap();
    let restore_report = session.restore(&backend);
    assert!(!restore_report.is_success());
    assert_eq!(
        restore_report.entries()[0].volume_set,
        Err(AudioError::DeviceUnavailable(device_id("speakers")))
    );
    assert_eq!(
        restore_report.entries()[0].mute_set,
        Err(AudioError::DeviceUnavailable(device_id("speakers")))
    );
    backend
        .set_device_state(&device_id("speakers"), DeviceState::Active)
        .unwrap();
    assert_application(&backend, &application("speakers", "music", 11, 0.8, true));
    assert_application(&backend, &call);

    assert!(session.restore(&backend).is_success());
    assert_application(&backend, &call);
    assert_application(&backend, &music);
}

#[test]
fn meeting_global_enter_covers_all_active_outputs_and_restores() {
    let backend = FakeBackend::new();
    backend.connect_device(device("speakers"));
    backend.connect_device(device("headphones"));
    let call = application("speakers", "call", 10, 0.7, false);
    let music = application("speakers", "music", 11, 0.8, false);
    let game = application("headphones", "game", 12, 0.5, false);
    add_applications(&backend, &[call.clone(), music.clone(), game.clone()]);
    backend.set_capabilities(AudioCapabilities::NONE);

    let session =
        MeetingModePreset::enter(&backend, &application_id(&call), MeetingModeAction::Mute)
            .unwrap();

    assert!(session.enter_report().is_success());
    assert_eq!(session.enter_report().len(), 2);
    assert_application(&backend, &call);
    assert_application(&backend, &application("speakers", "music", 11, 0.8, true));
    assert_application(&backend, &application("headphones", "game", 12, 0.5, true));

    assert!(session.restore(&backend).is_success());
    assert_application(&backend, &call);
    assert_application(&backend, &music);
    assert_application(&backend, &game);
}

#[test]
fn meeting_global_capture_and_restore_handle_unavailable_devices() {
    let backend = FakeBackend::new();
    backend.connect_device(device("speakers"));
    backend.connect_device(device("usb"));
    let call = application("speakers", "call", 10, 0.7, false);
    let music = application("speakers", "music", 11, 0.8, false);
    let game = application("usb", "game", 12, 0.5, false);
    add_applications(&backend, &[call.clone(), music.clone(), game.clone()]);
    let call_id = application_id(&call);

    backend
        .set_device_state(&device_id("speakers"), DeviceState::Disabled)
        .unwrap();
    assert_eq!(
        MeetingModePreset::enter(&backend, &call_id, MeetingModeAction::Mute).unwrap_err(),
        AudioError::DeviceUnavailable(device_id("speakers"))
    );
    assert_application(&backend, &game);
    backend
        .set_device_state(&device_id("speakers"), DeviceState::Active)
        .unwrap();
    assert_application(&backend, &call);
    assert_application(&backend, &music);

    let session = MeetingModePreset::enter(&backend, &call_id, MeetingModeAction::Mute).unwrap();
    assert!(session.enter_report().is_success());
    backend
        .set_device_state(&device_id("usb"), DeviceState::Unplugged)
        .unwrap();

    let report = session.restore(&backend);

    assert!(!report.is_success());
    assert_eq!(report.len(), 2);
    let music_result = report
        .entries()
        .iter()
        .find(|entry| entry.application_id == music.id)
        .unwrap();
    assert_eq!(music_result.volume_set, Ok(()));
    assert_eq!(music_result.mute_set, Ok(()));
    let game_result = report
        .entries()
        .iter()
        .find(|entry| entry.application_id == game.id)
        .unwrap();
    assert_eq!(
        game_result.volume_set,
        Err(AudioError::DeviceUnavailable(device_id("usb")))
    );
    assert_eq!(
        game_result.mute_set,
        Err(AudioError::DeviceUnavailable(device_id("usb")))
    );
    assert_application(&backend, &call);
    assert_application(&backend, &music);
    backend
        .set_device_state(&device_id("usb"), DeviceState::Active)
        .unwrap();
    assert_application(&backend, &application("usb", "game", 12, 0.5, true));

    assert!(session.restore(&backend).is_success());
    assert_application(&backend, &call);
    assert_application(&backend, &music);
    assert_application(&backend, &game);
}

struct FailingVolumeBackend {
    inner: FakeBackend,
    fail_volume_for: RefCell<Option<ApplicationId>>,
}

impl FailingVolumeBackend {
    fn new() -> Self {
        Self {
            inner: FakeBackend::new(),
            fail_volume_for: RefCell::new(None),
        }
    }

    fn fail_volume_for(&self, application_id: ApplicationId) {
        *self.fail_volume_for.borrow_mut() = Some(application_id);
    }

    fn clear_volume_failure(&self) {
        *self.fail_volume_for.borrow_mut() = None;
    }
}

impl AudioBackend for FailingVolumeBackend {
    fn output_devices(&self) -> AudioResult<DeviceSnapshot> {
        self.inner.output_devices()
    }

    fn applications(&self, device_id: &DeviceId) -> AudioResult<Vec<ApplicationVolume>> {
        self.inner.applications(device_id)
    }

    fn set_application_volume(
        &self,
        application_id: &ApplicationId,
        volume: Volume,
    ) -> AudioResult<()> {
        if self.fail_volume_for.borrow().as_ref() == Some(application_id) {
            Err(AudioError::AccessDenied("injected volume failure"))
        } else {
            self.inner.set_application_volume(application_id, volume)
        }
    }

    fn set_application_mute(&self, application_id: &ApplicationId, muted: bool) -> AudioResult<()> {
        self.inner.set_application_mute(application_id, muted)
    }

    fn set_default_output(&self, device_id: &DeviceId) -> AudioResult<()> {
        self.inner.set_default_output(device_id)
    }

    fn subscribe(&self, listener: EventListener) -> AudioResult<Box<dyn EventSubscription>> {
        self.inner.subscribe(listener)
    }
}
