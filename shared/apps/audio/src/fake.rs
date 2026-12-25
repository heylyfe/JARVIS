use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};

use crate::{
    ApplicationId, ApplicationVolume, AudioBackend, AudioCapabilities, AudioError, AudioEvent,
    AudioResult, DeviceId, DeviceSnapshot, DeviceState, EventListener, EventSubscription,
    OutputDevice, SoundSettingsPage, Volume,
};

struct FakeState {
    devices: BTreeMap<DeviceId, OutputDevice>,
    applications: BTreeMap<ApplicationId, ApplicationVolume>,
    default_output_id: Option<DeviceId>,
    capabilities: AudioCapabilities,
    opened_settings_pages: Vec<SoundSettingsPage>,
    listeners: BTreeMap<u64, EventListener>,
    next_listener_id: u64,
}

struct FakeInner {
    state: Mutex<FakeState>,
}

#[derive(Clone)]
pub struct FakeBackend {
    inner: Arc<FakeInner>,
}

impl FakeBackend {
    pub fn new() -> Self {
        Self {
            inner: Arc::new(FakeInner {
                state: Mutex::new(FakeState {
                    devices: BTreeMap::new(),
                    applications: BTreeMap::new(),
                    default_output_id: None,
                    capabilities: AudioCapabilities {
                        can_set_default_output: true,
                        can_open_sound_settings: true,
                    },
                    opened_settings_pages: Vec::new(),
                    listeners: BTreeMap::new(),
                    next_listener_id: 1,
                }),
            }),
        }
    }

    pub fn connect_device(&self, mut device: OutputDevice) {
        device.state = DeviceState::Active;
        let mut state = self.lock_state();
        let id = device.id.clone();
        state.devices.insert(id.clone(), device);
        drop(state);
        self.emit(&[AudioEvent::DeviceConnected(id)]);
    }

    pub fn remove_device(&self, device_id: &DeviceId) -> bool {
        let mut state = self.lock_state();
        if state.devices.remove(device_id).is_none() {
            return false;
        }
        state
            .applications
            .retain(|application_id, _| application_id.device_id() != device_id);
        let mut events = vec![AudioEvent::DeviceDisconnected(device_id.clone())];
        if state.default_output_id.as_ref() == Some(device_id) {
            state.default_output_id = None;
            events.push(AudioEvent::DefaultOutputChanged(None));
        }
        drop(state);
        self.emit(&events);
        true
    }

    pub fn set_device_state(
        &self,
        device_id: &DeviceId,
        device_state: DeviceState,
    ) -> AudioResult<()> {
        let mut state = self.lock_state();
        let device = state
            .devices
            .get_mut(device_id)
            .ok_or_else(|| AudioError::DeviceNotFound(device_id.clone()))?;
        if device.state == device_state {
            return Ok(());
        }
        device.state = device_state;
        let mut events = vec![if device_state.is_active() {
            AudioEvent::DeviceConnected(device_id.clone())
        } else {
            AudioEvent::DeviceDisconnected(device_id.clone())
        }];
        if !device_state.is_active() && state.default_output_id.as_ref() == Some(device_id) {
            state.default_output_id = None;
            events.push(AudioEvent::DefaultOutputChanged(None));
        }
        drop(state);
        self.emit(&events);
        Ok(())
    }

    pub fn set_default_device(&self, device_id: Option<DeviceId>) -> AudioResult<()> {
        let mut state = self.lock_state();
        if let Some(id) = device_id.as_ref() {
            ensure_active_device(&state, id)?;
        }
        if state.default_output_id == device_id {
            return Ok(());
        }
        state.default_output_id = device_id.clone();
        drop(state);
        self.emit(&[AudioEvent::DefaultOutputChanged(device_id)]);
        Ok(())
    }

    pub fn add_application(&self, application: ApplicationVolume) -> AudioResult<()> {
        let mut state = self.lock_state();
        ensure_active_device(&state, application.id.device_id())?;
        state
            .applications
            .insert(application.id.clone(), application);
        Ok(())
    }

    pub fn remove_application(&self, application_id: &ApplicationId) -> bool {
        self.lock_state()
            .applications
            .remove(application_id)
            .is_some()
    }

    pub fn subscriber_count(&self) -> usize {
        self.lock_state().listeners.len()
    }

    pub fn set_capabilities(&self, capabilities: AudioCapabilities) {
        self.lock_state().capabilities = capabilities;
    }

    pub fn opened_settings_pages(&self) -> Vec<SoundSettingsPage> {
        self.lock_state().opened_settings_pages.clone()
    }

    fn lock_state(&self) -> MutexGuard<'_, FakeState> {
        self.inner
            .state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    fn emit(&self, events: &[AudioEvent]) {
        let listeners: Vec<EventListener> = self.lock_state().listeners.values().cloned().collect();
        for event in events {
            for listener in &listeners {
                listener(event.clone());
            }
        }
    }
}

impl Default for FakeBackend {
    fn default() -> Self {
        Self::new()
    }
}

impl AudioBackend for FakeBackend {
    fn output_devices(&self) -> AudioResult<DeviceSnapshot> {
        let state = self.lock_state();
        Ok(DeviceSnapshot::new(
            state.devices.values().cloned().collect(),
            state.default_output_id.clone(),
        ))
    }

    fn applications(&self, device_id: &DeviceId) -> AudioResult<Vec<ApplicationVolume>> {
        let state = self.lock_state();
        ensure_active_device(&state, device_id)?;
        Ok(state
            .applications
            .values()
            .filter(|application| application.id.device_id() == device_id)
            .cloned()
            .collect())
    }

    fn set_application_volume(
        &self,
        application_id: &ApplicationId,
        volume: Volume,
    ) -> AudioResult<()> {
        let mut state = self.lock_state();
        ensure_active_device(&state, application_id.device_id())?;
        let application = state
            .applications
            .get_mut(application_id)
            .ok_or_else(|| AudioError::SessionNotFound(application_id.clone()))?;
        application.volume = volume;
        Ok(())
    }

    fn set_application_mute(&self, application_id: &ApplicationId, muted: bool) -> AudioResult<()> {
        let mut state = self.lock_state();
        ensure_active_device(&state, application_id.device_id())?;
        let application = state
            .applications
            .get_mut(application_id)
            .ok_or_else(|| AudioError::SessionNotFound(application_id.clone()))?;
        application.muted = muted;
        Ok(())
    }

    fn set_default_output(&self, device_id: &DeviceId) -> AudioResult<()> {
        if !self.capabilities().can_set_default_output {
            return Err(AudioError::Unsupported(
                "setting the default output is disabled in the fake capabilities",
            ));
        }
        self.set_default_device(Some(device_id.clone()))
    }

    fn capabilities(&self) -> AudioCapabilities {
        self.lock_state().capabilities
    }

    fn open_sound_settings(&self, page: SoundSettingsPage) -> AudioResult<()> {
        let mut state = self.lock_state();
        if !state.capabilities.can_open_sound_settings {
            return Err(AudioError::Unsupported(
                "opening Sound Settings is disabled in the fake capabilities",
            ));
        }
        state.opened_settings_pages.push(page);
        Ok(())
    }

    fn subscribe(&self, listener: EventListener) -> AudioResult<Box<dyn EventSubscription>> {
        let mut state = self.lock_state();
        let id = state.next_listener_id;
        state.next_listener_id = state.next_listener_id.wrapping_add(1);
        state.listeners.insert(id, listener);
        drop(state);
        Ok(Box::new(FakeSubscription {
            inner: Arc::downgrade(&self.inner),
            id,
        }))
    }
}

struct FakeSubscription {
    inner: Weak<FakeInner>,
    id: u64,
}

impl EventSubscription for FakeSubscription {}

impl Drop for FakeSubscription {
    fn drop(&mut self) {
        if let Some(inner) = self.inner.upgrade() {
            inner
                .state
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .listeners
                .remove(&self.id);
        }
    }
}

fn ensure_active_device(state: &FakeState, device_id: &DeviceId) -> AudioResult<()> {
    match state.devices.get(device_id) {
        None => Err(AudioError::DeviceNotFound(device_id.clone())),
        Some(device) if !device.state.is_active() => {
            Err(AudioError::DeviceUnavailable(device_id.clone()))
        }
        Some(_) => Ok(()),
    }
}
