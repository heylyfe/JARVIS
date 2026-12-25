use std::sync::{Arc, Mutex};

use audio_core::{
    ApplicationId, ApplicationVolume, AudioBackend, AudioError, AudioEvent, DeviceId, DeviceState,
    FakeBackend, OutputDevice, Volume,
};

fn device_id(value: &str) -> DeviceId {
    DeviceId::new(value).unwrap()
}

fn device(value: &str, state: DeviceState) -> OutputDevice {
    OutputDevice::new(device_id(value), format!("Device {value}"), state)
}

fn application(device: &str, session: &str, process_id: u32) -> ApplicationVolume {
    ApplicationVolume::new(
        ApplicationId::new(device_id(device), session, process_id).unwrap(),
        format!("Application {session}"),
        Volume::new(0.25).unwrap(),
        false,
    )
}

#[test]
fn validates_volume_and_identity_values() {
    assert_eq!(Volume::new(0.0).unwrap(), Volume::MIN);
    assert_eq!(Volume::new(1.0).unwrap(), Volume::MAX);
    assert!(Volume::new(-0.01).is_err());
    assert!(Volume::new(1.01).is_err());
    assert!(Volume::new(f32::NAN).is_err());
    assert!(Volume::new(f32::INFINITY).is_err());
    assert!(DeviceId::new("  ").is_err());
    assert!(ApplicationId::new(device_id("speakers"), "", 42).is_err());
}

#[test]
fn volume_steps_are_clamped_for_keyboard_controls() {
    let step = Volume::new(0.25).unwrap();
    let volume = Volume::new(0.5).unwrap();
    assert_eq!(volume.step_up(step).get(), 0.75);
    assert_eq!(volume.step_down(step).get(), 0.25);
    assert_eq!(Volume::MAX.step_up(step), Volume::MAX);
    assert_eq!(Volume::MIN.step_down(step), Volume::MIN);
    assert_eq!(Volume::new(0.9).unwrap().step_up(step), Volume::MAX);
    assert_eq!(Volume::new(0.1).unwrap().step_down(step), Volume::MIN);
}

#[test]
fn lists_devices_and_round_trips_application_mixer_state() {
    let backend = FakeBackend::new();
    backend.connect_device(device("speakers", DeviceState::Active));
    backend.connect_device(device("headphones", DeviceState::Active));
    backend
        .set_default_device(Some(device_id("speakers")))
        .unwrap();
    backend
        .add_application(application("speakers", "session-a", 42))
        .unwrap();

    let snapshot = backend.output_devices().unwrap();
    assert_eq!(snapshot.devices.len(), 2);
    assert_eq!(snapshot.default_output_id, Some(device_id("speakers")));

    let id = ApplicationId::new(device_id("speakers"), "session-a", 42).unwrap();
    backend
        .set_application_volume(&id, Volume::new(0.8).unwrap())
        .unwrap();
    backend.set_application_mute(&id, true).unwrap();

    let applications = backend.applications(&device_id("speakers")).unwrap();
    assert_eq!(applications.len(), 1);
    assert_eq!(applications[0].volume.get(), 0.8);
    assert!(applications[0].muted);
    assert!(
        backend
            .applications(&device_id("headphones"))
            .unwrap()
            .is_empty()
    );
}

#[test]
fn switches_default_output_and_rejects_unavailable_devices() {
    let backend = FakeBackend::new();
    backend.connect_device(device("speakers", DeviceState::Active));
    backend.connect_device(device("headphones", DeviceState::Active));
    backend.set_default_output(&device_id("speakers")).unwrap();
    backend
        .set_default_output(&device_id("headphones"))
        .unwrap();
    assert_eq!(
        backend.output_devices().unwrap().default_output_id,
        Some(device_id("headphones"))
    );

    for state in [
        DeviceState::Disabled,
        DeviceState::NotPresent,
        DeviceState::Unplugged,
    ] {
        backend
            .set_device_state(&device_id("headphones"), state)
            .unwrap();
        assert_eq!(
            backend.applications(&device_id("headphones")),
            Err(AudioError::DeviceUnavailable(device_id("headphones")))
        );
        assert_eq!(
            backend.set_default_output(&device_id("headphones")),
            Err(AudioError::DeviceUnavailable(device_id("headphones")))
        );
    }

    assert_eq!(
        backend.applications(&device_id("missing")),
        Err(AudioError::DeviceNotFound(device_id("missing")))
    );
}

#[test]
fn rejects_stale_application_ids_without_touching_other_sessions() {
    let backend = FakeBackend::new();
    backend.connect_device(device("speakers", DeviceState::Active));
    backend
        .add_application(application("speakers", "session-a", 42))
        .unwrap();
    backend
        .add_application(application("speakers", "session-b", 43))
        .unwrap();

    let stale = ApplicationId::new(device_id("speakers"), "session-a", 42).unwrap();
    assert!(backend.remove_application(&stale));
    assert_eq!(
        backend.set_application_mute(&stale, true),
        Err(AudioError::SessionNotFound(stale.clone()))
    );
    assert_eq!(
        backend.set_application_volume(&stale, Volume::MAX),
        Err(AudioError::SessionNotFound(stale))
    );

    let remaining = backend.applications(&device_id("speakers")).unwrap();
    assert_eq!(remaining.len(), 1);
    assert_eq!(remaining[0].id.process_id(), 43);
    assert_eq!(remaining[0].volume.get(), 0.25);
    assert!(!remaining[0].muted);
}

#[test]
fn connecting_a_device_makes_it_active() {
    let backend = FakeBackend::new();
    backend.connect_device(device("speakers", DeviceState::Unplugged));
    let snapshot = backend.output_devices().unwrap();
    assert_eq!(snapshot.devices[0].state, DeviceState::Active);
}

#[test]
fn emits_hotplug_and_default_change_events() {
    let backend = FakeBackend::new();
    let events = Arc::new(Mutex::new(Vec::new()));
    let captured = Arc::clone(&events);
    let _subscription = backend
        .subscribe(Arc::new(move |event| {
            captured.lock().unwrap().push(event);
        }))
        .unwrap();

    backend.connect_device(device("speakers", DeviceState::Active));
    backend
        .set_default_device(Some(device_id("speakers")))
        .unwrap();
    backend
        .set_device_state(&device_id("speakers"), DeviceState::Unplugged)
        .unwrap();
    backend
        .set_device_state(&device_id("speakers"), DeviceState::Unplugged)
        .unwrap();

    assert_eq!(
        *events.lock().unwrap(),
        vec![
            AudioEvent::DeviceConnected(device_id("speakers")),
            AudioEvent::DefaultOutputChanged(Some(device_id("speakers"))),
            AudioEvent::DeviceDisconnected(device_id("speakers")),
            AudioEvent::DefaultOutputChanged(None),
        ]
    );
}

#[test]
fn removing_default_device_clears_default_and_its_sessions() {
    let backend = FakeBackend::new();
    backend.connect_device(device("speakers", DeviceState::Active));
    backend
        .add_application(application("speakers", "session-a", 42))
        .unwrap();
    backend
        .set_default_device(Some(device_id("speakers")))
        .unwrap();

    assert!(backend.remove_device(&device_id("speakers")));
    assert!(!backend.remove_device(&device_id("speakers")));
    let snapshot = backend.output_devices().unwrap();
    assert!(snapshot.devices.is_empty());
    assert_eq!(snapshot.default_output_id, None);
    assert_eq!(
        backend.applications(&device_id("speakers")),
        Err(AudioError::DeviceNotFound(device_id("speakers")))
    );
}

#[test]
fn dropping_subscription_stops_event_delivery() {
    let backend = FakeBackend::new();
    let events = Arc::new(Mutex::new(Vec::new()));
    let captured = Arc::clone(&events);
    let subscription = backend
        .subscribe(Arc::new(move |event| {
            captured.lock().unwrap().push(event);
        }))
        .unwrap();
    assert_eq!(backend.subscriber_count(), 1);

    drop(subscription);
    assert_eq!(backend.subscriber_count(), 0);
    backend.connect_device(device("speakers", DeviceState::Active));
    assert!(events.lock().unwrap().is_empty());
}

#[test]
fn listeners_can_requery_without_deadlocking() {
    let backend = FakeBackend::new();
    let querying_backend = backend.clone();
    let observed = Arc::new(Mutex::new(Vec::new()));
    let captured = Arc::clone(&observed);
    let _subscription = backend
        .subscribe(Arc::new(move |event| {
            let snapshot = querying_backend.output_devices().unwrap();
            captured
                .lock()
                .unwrap()
                .push((event, snapshot.devices.len()));
        }))
        .unwrap();

    backend.connect_device(device("speakers", DeviceState::Active));
    assert_eq!(
        *observed.lock().unwrap(),
        vec![(AudioEvent::DeviceConnected(device_id("speakers")), 1)]
    );
}
