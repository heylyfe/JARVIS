use core::ffi::c_void;
use core::ptr;
use std::rc::Rc;

use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
use windows::Win32::Foundation::{E_ACCESSDENIED, E_FAIL, E_NOINTERFACE, S_OK};
use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
use windows::Win32::Media::Audio::{
    DEVICE_STATE, DEVICE_STATE_ACTIVE, DEVICE_STATE_DISABLED, DEVICE_STATE_NOTPRESENT,
    DEVICE_STATE_UNPLUGGED, DEVICE_STATEMASK_ALL, EDataFlow, ERole, IAudioSessionControl,
    IAudioSessionControl2, IAudioSessionManager2, IMMDevice, IMMDeviceEnumerator,
    IMMNotificationClient, IMMNotificationClient_Impl, ISimpleAudioVolume, MMDeviceEnumerator,
    eCapture, eCommunications, eConsole, eMultimedia, eRender,
};
use windows::Win32::System::Com::StructuredStorage::{
    PROPVARIANT, PropVariantClear, PropVariantToStringAlloc,
};
use windows::Win32::System::Com::{
    CLSCTX_ALL, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
    CoTaskMemFree, CoUninitialize, STGM_READ,
};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::{HRESULT, Interface, PCWSTR, PWSTR, Result as WindowsResult, implement};

use crate::{
    ApplicationId, ApplicationVolume, AudioBackend, AudioCapabilities, AudioError, AudioEvent,
    AudioResult, DeviceId, DeviceSnapshot, DeviceState, EventListener, EventSubscription,
    OutputDevice, SoundSettingsPage, Volume,
};

const POLICY_CONFIG_CLIENT: windows::core::GUID =
    windows::core::GUID::from_u128(0x870af99c_171d_4f9e_af0d_e63df40c2bc9);
const HRESULT_NOT_FOUND: HRESULT = HRESULT(0x80070490_u32 as i32);
const HRESULT_DEVICE_NOT_CONNECTED: HRESULT = HRESULT(0x8007016f_u32 as i32);

#[repr(C)]
pub struct IPolicyConfig_Vtbl {
    base__: windows::core::IUnknown_Vtbl,
    unused1: usize,
    unused2: usize,
    unused3: usize,
    unused4: usize,
    unused5: usize,
    unused6: usize,
    unused7: usize,
    unused8: usize,
    get_property_value: usize,
    set_property_value: usize,
    set_default_endpoint: unsafe extern "system" fn(*mut c_void, PCWSTR, ERole) -> HRESULT,
}

windows::core::imp::define_interface!(
    IPolicyConfig,
    IPolicyConfig_Vtbl,
    0xf8679f50_850a_41cf_9c72_430f290290c8
);
windows::core::imp::interface_hierarchy!(IPolicyConfig, windows::core::IUnknown);

impl IPolicyConfig {
    unsafe fn set_default_endpoint(&self, device_id: PCWSTR, role: ERole) -> WindowsResult<()> {
        unsafe {
            (Interface::vtable(self).set_default_endpoint)(Interface::as_raw(self), device_id, role)
                .ok()
        }
    }
}

struct ComApartment;

impl ComApartment {
    fn initialize() -> AudioResult<Self> {
        unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }
            .ok()
            .map_err(|error| map_error("CoInitializeEx", error))?;
        Ok(Self)
    }
}

impl Drop for ComApartment {
    fn drop(&mut self) {
        unsafe { CoUninitialize() };
    }
}

struct WindowsInner {
    enumerator: IMMDeviceEnumerator,
    _apartment: ComApartment,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum DefaultDeviceControl {
    SupportedOnly,
    Undocumented,
}

pub struct WindowsAudioBackend {
    inner: Rc<WindowsInner>,
    default_device_control: DefaultDeviceControl,
}

impl WindowsAudioBackend {
    pub fn new() -> AudioResult<Self> {
        Self::with_default_device_control(DefaultDeviceControl::SupportedOnly)
    }

    pub fn new_with_undocumented_default_control() -> AudioResult<Self> {
        Self::with_default_device_control(DefaultDeviceControl::Undocumented)
    }

    fn with_default_device_control(
        default_device_control: DefaultDeviceControl,
    ) -> AudioResult<Self> {
        let apartment = ComApartment::initialize()?;
        let enumerator =
            unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_INPROC_SERVER) }
                .map_err(|error| map_error("creating IMMDeviceEnumerator", error))?;
        Ok(Self {
            inner: Rc::new(WindowsInner {
                enumerator,
                _apartment: apartment,
            }),
            default_device_control,
        })
    }

    fn open_active_device(&self, device_id: &DeviceId) -> AudioResult<IMMDevice> {
        let wide_id = wide_null(device_id.as_str());
        let device = unsafe { self.inner.enumerator.GetDevice(PCWSTR(wide_id.as_ptr())) }
            .map_err(|error| map_device_error("opening output device", device_id, error))?;
        let state = unsafe { device.GetState() }
            .map_err(|error| map_device_error("reading output device state", device_id, error))?;
        if state != DEVICE_STATE_ACTIVE {
            return Err(AudioError::DeviceUnavailable(device_id.clone()));
        }
        Ok(device)
    }

    fn session_manager(
        &self,
        device: &IMMDevice,
        device_id: &DeviceId,
    ) -> AudioResult<IAudioSessionManager2> {
        unsafe { device.Activate(CLSCTX_ALL, None) }
            .map_err(|error| map_device_error("activating IAudioSessionManager2", device_id, error))
    }

    fn find_session_volume(
        &self,
        application_id: &ApplicationId,
    ) -> AudioResult<ISimpleAudioVolume> {
        let device = self.open_active_device(application_id.device_id())?;
        let manager = self.session_manager(&device, application_id.device_id())?;
        let sessions = unsafe { manager.GetSessionEnumerator() }
            .map_err(|error| map_error("enumerating audio sessions", error))?;
        let count = unsafe { sessions.GetCount() }
            .map_err(|error| map_error("counting audio sessions", error))?;

        for index in 0..count {
            let control = unsafe { sessions.GetSession(index) }.map_err(|error| {
                map_session_error("opening audio session", application_id, error)
            })?;
            let control2: IAudioSessionControl2 = control.cast().map_err(|error| {
                map_session_error("reading audio session identity", application_id, error)
            })?;
            let instance_id = unsafe { control2.GetSessionInstanceIdentifier() }
                .map_err(|error| {
                    map_session_error("reading audio session instance ID", application_id, error)
                })
                .and_then(|value| unsafe {
                    copy_co_task_string(value, "reading audio session instance ID")
                })?;
            if instance_id != application_id.session_instance_id() {
                continue;
            }
            let process_id = unsafe { control2.GetProcessId() }.map_err(|error| {
                map_session_error("reading audio session process ID", application_id, error)
            })?;
            if process_id != application_id.process_id() {
                continue;
            }
            return control.cast::<ISimpleAudioVolume>().map_err(|error| {
                if error.code() == E_NOINTERFACE {
                    AudioError::Unsupported("volume control for the requested audio session")
                } else {
                    map_session_error("opening audio session volume", application_id, error)
                }
            });
        }

        Err(AudioError::SessionNotFound(application_id.clone()))
    }
}

/// Which device a main level belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MainDevice {
    Output,
    Microphone,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MainLevel {
    pub volume: Volume,
    pub muted: bool,
}

/// The level Windows shows in its own volume control.
impl WindowsAudioBackend {
    /// `None` when no such device is connected. The microphone counts as muted
    /// only when every default one is, so it never looks muted while one is live.
    pub fn main_level(&self, device: MainDevice) -> AudioResult<Option<MainLevel>> {
        let mut level: Option<MainLevel> = None;
        for endpoint in self.main_endpoints(device)? {
            let volume = unsafe { endpoint.GetMasterVolumeLevelScalar() }
                .map_err(|error| map_error("reading the main volume", error))?;
            let muted = unsafe { endpoint.GetMute() }
                .map_err(|error| map_error("reading the main mute", error))?
                .as_bool();
            let volume = Volume::new(volume.clamp(0.0, 1.0))
                .map_err(|error| AudioError::Backend(error.to_string()))?;
            level = Some(match level {
                Some(first) => MainLevel {
                    muted: first.muted && muted,
                    ..first
                },
                None => MainLevel { volume, muted },
            });
        }
        Ok(level)
    }

    pub fn set_main_volume(&self, device: MainDevice, volume: Volume) -> AudioResult<()> {
        for endpoint in self.main_endpoints(device)? {
            unsafe { endpoint.SetMasterVolumeLevelScalar(volume.get(), ptr::null()) }
                .map_err(|error| map_error("setting the main volume", error))?;
        }
        Ok(())
    }

    pub fn set_main_mute(&self, device: MainDevice, muted: bool) -> AudioResult<()> {
        for endpoint in self.main_endpoints(device)? {
            unsafe { endpoint.SetMute(muted, ptr::null()) }
                .map_err(|error| map_error("setting the main mute", error))?;
        }
        Ok(())
    }

    /// The default output, or the default microphones: calls can use another
    /// one than the rest of Windows.
    fn main_endpoints(&self, device: MainDevice) -> AudioResult<Vec<IAudioEndpointVolume>> {
        let (flow, roles): (_, &[ERole]) = match device {
            MainDevice::Output => (eRender, &[eConsole]),
            MainDevice::Microphone => (eCapture, &[eConsole, eCommunications]),
        };
        let mut endpoints = Vec::new();
        for role in roles {
            let device = match unsafe { self.inner.enumerator.GetDefaultAudioEndpoint(flow, *role) }
            {
                Ok(device) => device,
                Err(error)
                    if error.code() == HRESULT_NOT_FOUND
                        || error.code() == HRESULT_DEVICE_NOT_CONNECTED =>
                {
                    continue;
                }
                Err(error) => return Err(map_error("reading a default audio device", error)),
            };
            endpoints.push(
                unsafe { device.Activate(CLSCTX_ALL, None) }
                    .map_err(|error| map_error("activating IAudioEndpointVolume", error))?,
            );
        }
        Ok(endpoints)
    }
}

impl AudioBackend for WindowsAudioBackend {
    fn output_devices(&self) -> AudioResult<DeviceSnapshot> {
        let collection = unsafe {
            self.inner
                .enumerator
                .EnumAudioEndpoints(eRender, DEVICE_STATE(DEVICE_STATEMASK_ALL))
        }
        .map_err(|error| map_error("enumerating output devices", error))?;
        let count = unsafe { collection.GetCount() }
            .map_err(|error| map_error("counting output devices", error))?;
        let mut devices = Vec::with_capacity(count as usize);

        for index in 0..count {
            let device = unsafe { collection.Item(index) }
                .map_err(|error| map_error("opening enumerated output device", error))?;
            devices.push(read_output_device(&device)?);
        }

        let default_output_id = match unsafe {
            self.inner
                .enumerator
                .GetDefaultAudioEndpoint(eRender, eConsole)
        } {
            Ok(device) => Some(read_device_id(&device)?),
            Err(error)
                if error.code() == HRESULT_NOT_FOUND
                    || error.code() == HRESULT_DEVICE_NOT_CONNECTED =>
            {
                None
            }
            Err(error) => return Err(map_error("reading default output device", error)),
        };

        Ok(DeviceSnapshot::new(devices, default_output_id))
    }

    fn applications(&self, device_id: &DeviceId) -> AudioResult<Vec<ApplicationVolume>> {
        let device = self.open_active_device(device_id)?;
        let manager = self.session_manager(&device, device_id)?;
        let sessions = unsafe { manager.GetSessionEnumerator() }
            .map_err(|error| map_error("enumerating audio sessions", error))?;
        let count = unsafe { sessions.GetCount() }
            .map_err(|error| map_error("counting audio sessions", error))?;
        let mut applications = Vec::with_capacity(count.max(0) as usize);

        for index in 0..count {
            let control = unsafe { sessions.GetSession(index) }
                .map_err(|error| map_error("opening enumerated audio session", error))?;
            if let Some(application) = read_application_volume(device_id, &control)? {
                applications.push(application);
            }
        }

        Ok(applications)
    }

    fn set_application_volume(
        &self,
        application_id: &ApplicationId,
        volume: Volume,
    ) -> AudioResult<()> {
        let session_volume = self.find_session_volume(application_id)?;
        unsafe { session_volume.SetMasterVolume(volume.get(), ptr::null()) }.map_err(|error| {
            map_session_error("setting audio session volume", application_id, error)
        })
    }

    fn set_application_mute(&self, application_id: &ApplicationId, muted: bool) -> AudioResult<()> {
        let session_volume = self.find_session_volume(application_id)?;
        unsafe { session_volume.SetMute(muted, ptr::null()) }
            .map_err(|error| map_session_error("setting audio session mute", application_id, error))
    }

    fn set_default_output(&self, device_id: &DeviceId) -> AudioResult<()> {
        if self.default_device_control == DefaultDeviceControl::SupportedOnly {
            return Err(AudioError::Unsupported(
                "setting the default output requires explicit undocumented opt-in; open Sound Settings manually",
            ));
        }
        let _device = self.open_active_device(device_id)?;
        let policy: IPolicyConfig =
            unsafe { CoCreateInstance(&POLICY_CONFIG_CLIENT, None, CLSCTX_INPROC_SERVER) }
                .map_err(|error| map_error("creating audio policy config", error))?;
        let wide_id = wide_null(device_id.as_str());
        // Music and films may follow the other one of these two.
        for role in [eConsole, eMultimedia] {
            unsafe { policy.set_default_endpoint(PCWSTR(wide_id.as_ptr()), role) }.map_err(
                |error| map_device_error("setting default output device", device_id, error),
            )?;
        }
        Ok(())
    }

    fn subscribe(&self, listener: EventListener) -> AudioResult<Box<dyn EventSubscription>> {
        let client: IMMNotificationClient = NotificationClient { listener }.into();
        unsafe {
            self.inner
                .enumerator
                .RegisterEndpointNotificationCallback(&client)
        }
        .map_err(|error| map_error("registering audio device notifications", error))?;
        Ok(Box::new(WindowsSubscription {
            client,
            inner: Rc::clone(&self.inner),
        }))
    }

    fn capabilities(&self) -> AudioCapabilities {
        AudioCapabilities {
            can_set_default_output: self.default_device_control
                == DefaultDeviceControl::Undocumented,
            can_open_sound_settings: true,
        }
    }

    fn open_sound_settings(&self, page: SoundSettingsPage) -> AudioResult<()> {
        open_settings_page(page)
    }
}

struct WindowsSubscription {
    client: IMMNotificationClient,
    inner: Rc<WindowsInner>,
}

impl EventSubscription for WindowsSubscription {}

impl Drop for WindowsSubscription {
    fn drop(&mut self) {
        let _ = unsafe {
            self.inner
                .enumerator
                .UnregisterEndpointNotificationCallback(&self.client)
        };
    }
}

#[implement(IMMNotificationClient)]
struct NotificationClient {
    listener: EventListener,
}

impl NotificationClient {
    fn emit(&self, event: AudioEvent) -> WindowsResult<()> {
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| (self.listener)(event)))
            .map_err(|_| windows::core::Error::from(E_FAIL))
    }
}

impl IMMNotificationClient_Impl for NotificationClient_Impl {
    fn OnDeviceStateChanged(
        &self,
        device_id: &PCWSTR,
        new_state: DEVICE_STATE,
    ) -> WindowsResult<()> {
        if let Some(id) = callback_device_id(device_id) {
            let event = if new_state == DEVICE_STATE_ACTIVE {
                AudioEvent::DeviceConnected(id)
            } else {
                AudioEvent::DeviceDisconnected(id)
            };
            self.emit(event)?;
        }
        Ok(())
    }

    fn OnDeviceAdded(&self, device_id: &PCWSTR) -> WindowsResult<()> {
        if let Some(id) = callback_device_id(device_id) {
            self.emit(AudioEvent::DeviceConnected(id))?;
        }
        Ok(())
    }

    fn OnDeviceRemoved(&self, device_id: &PCWSTR) -> WindowsResult<()> {
        if let Some(id) = callback_device_id(device_id) {
            self.emit(AudioEvent::DeviceDisconnected(id))?;
        }
        Ok(())
    }

    fn OnDefaultDeviceChanged(
        &self,
        flow: EDataFlow,
        role: ERole,
        device_id: &PCWSTR,
    ) -> WindowsResult<()> {
        if flow == eRender && role == eConsole {
            let id = callback_device_id(device_id);
            self.emit(AudioEvent::DefaultOutputChanged(id))?;
        }
        Ok(())
    }

    fn OnPropertyValueChanged(
        &self,
        _device_id: &PCWSTR,
        _key: &windows::Win32::Foundation::PROPERTYKEY,
    ) -> WindowsResult<()> {
        Ok(())
    }
}

struct PropertyValue(PROPVARIANT);

impl Drop for PropertyValue {
    fn drop(&mut self) {
        let _ = unsafe { PropVariantClear(&mut self.0) };
    }
}

fn read_output_device(device: &IMMDevice) -> AudioResult<OutputDevice> {
    let id = read_device_id(device)?;
    let raw_state = unsafe { device.GetState() }
        .map_err(|error| map_device_error("reading output device state", &id, error))?;
    let state = device_state(raw_state).ok_or_else(|| {
        AudioError::Backend(format!("unknown output device state: {raw_state:?}"))
    })?;
    let store = unsafe { device.OpenPropertyStore(STGM_READ) }
        .map_err(|error| map_device_error("opening output device properties", &id, error))?;
    let value = PropertyValue(
        unsafe { store.GetValue(&PKEY_Device_FriendlyName) }
            .map_err(|error| map_device_error("reading output device name", &id, error))?,
    );
    let raw_name = unsafe { PropVariantToStringAlloc(&value.0) }
        .map_err(|error| map_device_error("converting output device name", &id, error))?;
    let name = unsafe { copy_co_task_string(raw_name, "converting output device name")? };
    Ok(OutputDevice::new(
        id.clone(),
        if name.is_empty() { id.as_str() } else { &name },
        state,
    ))
}

fn read_device_id(device: &IMMDevice) -> AudioResult<DeviceId> {
    let raw_id =
        unsafe { device.GetId() }.map_err(|error| map_error("reading output device ID", error))?;
    let id = unsafe { copy_co_task_string(raw_id, "reading output device ID")? };
    DeviceId::new(id).map_err(|error| {
        AudioError::Backend(format!("Windows returned an invalid device ID: {error}"))
    })
}

fn read_application_volume(
    device_id: &DeviceId,
    control: &IAudioSessionControl,
) -> AudioResult<Option<ApplicationVolume>> {
    let control2: IAudioSessionControl2 = control
        .cast()
        .map_err(|error| map_error("reading audio session identity", error))?;
    let session_volume = match control.cast::<ISimpleAudioVolume>() {
        Ok(volume) => volume,
        Err(error) if error.code() == E_NOINTERFACE => return Ok(None),
        Err(error) => return Err(map_error("opening audio session volume", error)),
    };
    let instance_id = unsafe { control2.GetSessionInstanceIdentifier() }
        .map_err(|error| map_error("reading audio session instance ID", error))
        .and_then(|value| unsafe {
            copy_co_task_string(value, "reading audio session instance ID")
        })?;
    let process_id = unsafe { control2.GetProcessId() }
        .map_err(|error| map_error("reading audio session process ID", error))?;
    let id = ApplicationId::new(device_id.clone(), instance_id, process_id).map_err(|error| {
        AudioError::Backend(format!("Windows returned an invalid session ID: {error}"))
    })?;
    let mut display_name = unsafe { control2.GetDisplayName() }
        .map_err(|error| map_error("reading audio session display name", error))
        .and_then(|value| unsafe {
            copy_co_task_string(value, "reading audio session display name")
        })?;
    if display_name.is_empty() {
        display_name = if unsafe { control2.IsSystemSoundsSession() } == S_OK {
            "System sounds".to_owned()
        } else {
            format!("Process {process_id}")
        };
    }
    let raw_volume = unsafe { session_volume.GetMasterVolume() }
        .map_err(|error| map_error("reading audio session volume", error))?;
    let normalized_volume = Volume::new(raw_volume).map_err(|_| {
        AudioError::Backend(format!(
            "Windows returned an invalid audio session volume: {raw_volume}"
        ))
    })?;
    let muted = unsafe { session_volume.GetMute() }
        .map_err(|error| map_error("reading audio session mute", error))?
        .as_bool();
    Ok(Some(ApplicationVolume::new(
        id,
        display_name,
        normalized_volume,
        muted,
    )))
}

fn device_state(state: DEVICE_STATE) -> Option<DeviceState> {
    if state == DEVICE_STATE_ACTIVE {
        Some(DeviceState::Active)
    } else if state == DEVICE_STATE_DISABLED {
        Some(DeviceState::Disabled)
    } else if state == DEVICE_STATE_NOTPRESENT {
        Some(DeviceState::NotPresent)
    } else if state == DEVICE_STATE_UNPLUGGED {
        Some(DeviceState::Unplugged)
    } else {
        None
    }
}

fn callback_device_id(value: &PCWSTR) -> Option<DeviceId> {
    if value.is_null() {
        return None;
    }
    let value = String::from_utf16_lossy(unsafe { value.as_wide() });
    DeviceId::new(value).ok()
}

unsafe fn copy_co_task_string(value: PWSTR, operation: &'static str) -> AudioResult<String> {
    if value.is_null() {
        return Err(AudioError::Backend(format!(
            "{operation} returned a null string"
        )));
    }
    let result = String::from_utf16_lossy(unsafe { value.as_wide() });
    unsafe { CoTaskMemFree(Some(value.0.cast())) };
    Ok(result)
}

fn wide_null(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(core::iter::once(0)).collect()
}

fn open_settings_page(page: SoundSettingsPage) -> AudioResult<()> {
    let uri = match page {
        SoundSettingsPage::Sound => "ms-settings:sound",
        SoundSettingsPage::VolumeMixer => "ms-settings:apps-volume",
    };
    let wide_uri = wide_null(uri);
    let result = unsafe {
        ShellExecuteW(
            None,
            PCWSTR::null(),
            PCWSTR(wide_uri.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    let code = result.0 as isize;
    if code <= 32 {
        Err(AudioError::Backend(format!(
            "opening Windows Sound Settings failed with code {code}"
        )))
    } else {
        Ok(())
    }
}

fn map_device_error(
    operation: &'static str,
    device_id: &DeviceId,
    error: windows::core::Error,
) -> AudioError {
    match error.code() {
        HRESULT_NOT_FOUND => AudioError::DeviceNotFound(device_id.clone()),
        HRESULT_DEVICE_NOT_CONNECTED => AudioError::DeviceUnavailable(device_id.clone()),
        _ => map_error(operation, error),
    }
}

fn map_session_error(
    operation: &'static str,
    application_id: &ApplicationId,
    error: windows::core::Error,
) -> AudioError {
    match error.code() {
        HRESULT_NOT_FOUND => AudioError::SessionNotFound(application_id.clone()),
        HRESULT_DEVICE_NOT_CONNECTED => {
            AudioError::DeviceUnavailable(application_id.device_id().clone())
        }
        _ => map_error(operation, error),
    }
}

fn map_error(operation: &'static str, error: windows::core::Error) -> AudioError {
    if error.code() == E_ACCESSDENIED {
        AudioError::AccessDenied(operation)
    } else {
        AudioError::Backend(format!(
            "{operation} failed ({}): {}",
            error.code(),
            error.message()
        ))
    }
}
