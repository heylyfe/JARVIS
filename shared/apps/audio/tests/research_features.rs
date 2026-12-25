use audio_core::{
    ApplicationId, ApplicationPreset, ApplicationVolume, AudioBackend, AudioCapabilities,
    AudioError, DeviceId, DeviceState, FakeBackend, OutputDevice, OutputFavorites,
    SoundSettingsPage, SwitchDirection, Volume,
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

#[test]
fn favorites_cycle_skips_unavailable_and_wraps() {
    let backend = FakeBackend::new();
    backend.connect_device(device("speakers"));
    backend.connect_device(device("usb"));
    backend.connect_device(device("headphones"));
    backend
        .set_device_state(&device_id("usb"), DeviceState::Unplugged)
        .unwrap();
    backend
        .set_default_device(Some(device_id("speakers")))
        .unwrap();
    let favorites = OutputFavorites::new(vec![
        device_id("speakers"),
        device_id("usb"),
        device_id("headphones"),
        device_id("speakers"),
    ]);
    assert_eq!(favorites.ids().len(), 3);

    let target = backend
        .cycle_default_output(&favorites, SwitchDirection::Next)
        .unwrap();
    assert_eq!(target, device_id("headphones"));
    assert_eq!(
        backend.output_devices().unwrap().default_output_id,
        Some(device_id("headphones"))
    );

    let target = backend
        .cycle_default_output(&favorites, SwitchDirection::Next)
        .unwrap();
    assert_eq!(target, device_id("speakers"));
    let target = backend
        .cycle_default_output(&favorites, SwitchDirection::Previous)
        .unwrap();
    assert_eq!(target, device_id("headphones"));
    assert!(favorites.ids().contains(&device_id("usb")));
}

#[test]
fn cycle_returns_no_active_output_without_changing_default() {
    let backend = FakeBackend::new();
    backend.connect_device(device("speakers"));
    backend.connect_device(device("usb"));
    backend
        .set_device_state(&device_id("usb"), DeviceState::Unplugged)
        .unwrap();
    backend
        .set_default_device(Some(device_id("speakers")))
        .unwrap();
    let favorites = OutputFavorites::new(vec![device_id("usb")]);

    assert_eq!(
        backend.cycle_default_output(&favorites, SwitchDirection::Next),
        Err(AudioError::NoActiveOutput)
    );
    assert_eq!(
        backend.output_devices().unwrap().default_output_id,
        Some(device_id("speakers"))
    );
}

#[test]
fn supported_only_capabilities_block_mutation_and_allow_manual_handoff() {
    let backend = FakeBackend::new();
    backend.connect_device(device("speakers"));
    backend.connect_device(device("headphones"));
    backend
        .set_default_device(Some(device_id("speakers")))
        .unwrap();
    backend.set_capabilities(AudioCapabilities {
        can_set_default_output: false,
        can_open_sound_settings: true,
    });
    let favorites = OutputFavorites::new(vec![device_id("speakers"), device_id("headphones")]);

    assert!(matches!(
        backend.set_default_output(&device_id("headphones")),
        Err(AudioError::Unsupported(_))
    ));
    assert!(matches!(
        backend.cycle_default_output(&favorites, SwitchDirection::Next),
        Err(AudioError::Unsupported(_))
    ));
    assert_eq!(
        backend.output_devices().unwrap().default_output_id,
        Some(device_id("speakers"))
    );

    backend
        .open_sound_settings(SoundSettingsPage::VolumeMixer)
        .unwrap();
    assert_eq!(
        backend.opened_settings_pages(),
        vec![SoundSettingsPage::VolumeMixer]
    );
    backend.set_capabilities(AudioCapabilities::NONE);
    assert!(matches!(
        backend.open_sound_settings(SoundSettingsPage::Sound),
        Err(AudioError::Unsupported(_))
    ));
    assert_eq!(backend.opened_settings_pages().len(), 1);
}

#[test]
fn preset_capture_and_apply_restores_session_values() {
    let backend = FakeBackend::new();
    backend.connect_device(device("speakers"));
    backend
        .add_application(application("speakers", "session-a", 42, 0.25, false))
        .unwrap();
    let preset = ApplicationPreset::capture_for_device(&backend, &device_id("speakers")).unwrap();
    let id = ApplicationId::new(device_id("speakers"), "session-a", 42).unwrap();
    backend
        .set_application_volume(&id, Volume::new(0.9).unwrap())
        .unwrap();
    backend.set_application_mute(&id, true).unwrap();

    let report = preset.apply(&backend);
    assert!(report.is_success());
    assert_eq!(report.len(), 1);
    let restored = ApplicationPreset::capture_for_device(&backend, &device_id("speakers")).unwrap();
    assert_eq!(restored.applications(), preset.applications());
}

#[test]
fn preset_continues_after_stale_session() {
    let backend = FakeBackend::new();
    backend.connect_device(device("speakers"));
    backend
        .add_application(application("speakers", "session-a", 42, 0.1, false))
        .unwrap();
    backend
        .add_application(application("speakers", "session-b", 43, 0.2, false))
        .unwrap();
    let first = application("speakers", "session-a", 42, 0.6, true);
    let stale = application("speakers", "session-b", 43, 0.4, true);
    let preset = ApplicationPreset::new(vec![first.clone(), stale.clone()]);
    assert!(backend.remove_application(&stale.id));

    let report = preset.apply(&backend);
    assert!(!report.is_success());
    assert_eq!(report.len(), 2);
    assert!(report.entries()[0].volume_set.is_ok());
    assert!(report.entries()[0].mute_set.is_ok());
    assert_eq!(
        report.entries()[1].volume_set,
        Err(AudioError::SessionNotFound(stale.id.clone()))
    );
    assert_eq!(
        report.entries()[1].mute_set,
        Err(AudioError::SessionNotFound(stale.id))
    );
    let current = backend.applications(&device_id("speakers")).unwrap();
    assert_eq!(current.len(), 1);
    assert_eq!(current[0].volume, first.volume);
    assert_eq!(current[0].muted, first.muted);
}

#[test]
fn preset_continues_after_unavailable_device() {
    let backend = FakeBackend::new();
    backend.connect_device(device("speakers"));
    backend.connect_device(device("headphones"));
    backend
        .add_application(application("speakers", "session-a", 42, 0.1, false))
        .unwrap();
    backend
        .add_application(application("headphones", "session-b", 43, 0.2, false))
        .unwrap();
    let first = application("speakers", "session-a", 42, 0.7, true);
    let unavailable = application("headphones", "session-b", 43, 0.8, true);
    let preset = ApplicationPreset::new(vec![first.clone(), unavailable.clone()]);
    backend
        .set_device_state(&device_id("headphones"), DeviceState::Disabled)
        .unwrap();

    let report = preset.apply(&backend);
    assert!(!report.is_success());
    assert!(report.entries()[0].volume_set.is_ok());
    assert!(report.entries()[0].mute_set.is_ok());
    assert_eq!(
        report.entries()[1].volume_set,
        Err(AudioError::DeviceUnavailable(device_id("headphones")))
    );
    assert_eq!(
        report.entries()[1].mute_set,
        Err(AudioError::DeviceUnavailable(device_id("headphones")))
    );

    let current = backend.applications(&device_id("speakers")).unwrap();
    assert_eq!(current[0].volume, first.volume);
    assert_eq!(current[0].muted, first.muted);
    backend
        .set_device_state(&device_id("headphones"), DeviceState::Active)
        .unwrap();
    let unchanged = backend.applications(&device_id("headphones")).unwrap();
    assert_eq!(unchanged[0].volume.get(), 0.2);
    assert!(!unchanged[0].muted);
}
