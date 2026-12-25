//! Windows backend: documented user32 / dwmapi / shcore calls only. No
//! hooks, no injection, nothing that touches another process's memory.

use crate::desktop::{Desktop, DesktopError, Monitor, MoveError, Window, WindowId, WindowState};
use crate::geometry::Rect;
use crate::workspace::Hotkey;
use std::ffi::c_void;
use std::marker::PhantomData;
use std::mem::size_of;
use std::sync::OnceLock;
use windows::core::{BOOL, PWSTR};
use windows::Win32::Devices::Display::{
    DisplayConfigGetDeviceInfo, GetDisplayConfigBufferSizes, QueryDisplayConfig,
    DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME, DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME,
    DISPLAYCONFIG_MODE_INFO, DISPLAYCONFIG_PATH_INFO, DISPLAYCONFIG_SOURCE_DEVICE_NAME,
    DISPLAYCONFIG_TARGET_DEVICE_NAME, QDC_ONLY_ACTIVE_PATHS,
};
use windows::Win32::Foundation::{
    CloseHandle, ERROR_ACCESS_DENIED, ERROR_INVALID_WINDOW_HANDLE, ERROR_SUCCESS, HANDLE, HWND,
    LPARAM, RECT,
};
use windows::Win32::Graphics::Dwm::{
    DwmGetWindowAttribute, DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS,
};
use windows::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, MonitorFromWindow, HDC, HMONITOR, MONITORINFO,
    MONITORINFOEXW, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::Security::{GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY};
use windows::Win32::Storage::EnhancedStorage::PKEY_AppUserModel_ID;
use windows::Win32::Storage::Packaging::Appx::GetApplicationUserModelId;
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::System::Com::StructuredStorage::PropVariantToStringAlloc;
use windows::Win32::System::Threading::{
    GetCurrentProcess, OpenProcess, OpenProcessToken, QueryFullProcessImageNameW,
    PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::HiDpi::{
    GetDpiForMonitor, SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT,
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, MDT_EFFECTIVE_DPI,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    RegisterHotKey, UnregisterHotKey, HOT_KEY_MODIFIERS,
};
use windows::Win32::UI::Shell::PropertiesSystem::{IPropertyStore, SHGetPropertyStoreForWindow};
use windows::Win32::UI::Shell::{SHQueryUserNotificationState, QUNS_RUNNING_D3D_FULL_SCREEN};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetClassNameW, GetForegroundWindow, GetWindow, GetWindowLongPtrW,
    GetWindowPlacement, GetWindowRect, GetWindowTextW, GetWindowThreadProcessId, IsHungAppWindow,
    IsIconic, IsWindow, IsWindowVisible, IsZoomed, SetWindowPlacement, SetWindowPos, GWL_EXSTYLE,
    GWL_STYLE, GW_OWNER, SWP_NOACTIVATE, SWP_NOOWNERZORDER, SWP_NOZORDER, SW_SHOWMAXIMIZED,
    SW_SHOWMINIMIZED, SW_SHOWMINNOACTIVE, SW_SHOWNORMAL, WINDOWPLACEMENT, WS_CAPTION,
    WS_EX_TOOLWINDOW,
};

/// The real desktop. Every call runs per-monitor-DPI-aware (v2) so all
/// rectangles are physical pixels, whatever the host process declared.
#[derive(Debug, Default)]
pub struct WindowsDesktop;

impl WindowsDesktop {
    pub fn new() -> Self {
        Self
    }
}

struct DpiScope(DPI_AWARENESS_CONTEXT);
impl DpiScope {
    fn enter() -> Self {
        Self(unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) })
    }
}
impl Drop for DpiScope {
    fn drop(&mut self) {
        if !self.0 .0.is_null() {
            unsafe { SetThreadDpiAwarenessContext(self.0) };
        }
    }
}

fn rect(r: RECT) -> Rect {
    Rect::new(r.left, r.top, r.right, r.bottom)
}

fn wide(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end])
}

fn hwnd(id: WindowId) -> HWND {
    HWND(id.0 as usize as *mut c_void)
}

fn os(e: windows::core::Error) -> DesktopError {
    DesktopError::Os(e.to_string())
}

/// Visible frame without the invisible resize borders.
fn frame_of(h: HWND) -> Option<Rect> {
    let mut r = RECT::default();
    unsafe {
        DwmGetWindowAttribute(
            h,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            &mut r as *mut _ as *mut c_void,
            size_of::<RECT>() as u32,
        )
        .or_else(|_| GetWindowRect(h, &mut r))
        .ok()?;
    }
    Some(rect(r))
}

fn monitor_info(m: HMONITOR) -> Option<MONITORINFOEXW> {
    let mut mi = MONITORINFOEXW::default();
    mi.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
    unsafe { GetMonitorInfoW(m, &mut mi as *mut _ as *mut MONITORINFO) }
        .as_bool()
        .then_some(mi)
}

/// GDI name (\\.\DISPLAY1) -> stable monitorDevicePath, from QueryDisplayConfig.
fn device_paths() -> Vec<(String, String)> {
    let (mut np, mut nm) = (0u32, 0u32);
    unsafe {
        if GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut np, &mut nm) != ERROR_SUCCESS {
            return Vec::new();
        }
        let mut paths = vec![DISPLAYCONFIG_PATH_INFO::default(); np as usize];
        let mut modes = vec![DISPLAYCONFIG_MODE_INFO::default(); nm as usize];
        if QueryDisplayConfig(
            QDC_ONLY_ACTIVE_PATHS,
            &mut np,
            paths.as_mut_ptr(),
            &mut nm,
            modes.as_mut_ptr(),
            None,
        ) != ERROR_SUCCESS
        {
            return Vec::new();
        }
        paths.truncate(np as usize);
        paths
            .iter()
            .filter_map(|p| {
                let mut src = DISPLAYCONFIG_SOURCE_DEVICE_NAME::default();
                src.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME;
                src.header.size = size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>() as u32;
                src.header.adapterId = p.sourceInfo.adapterId;
                src.header.id = p.sourceInfo.id;
                let mut tgt = DISPLAYCONFIG_TARGET_DEVICE_NAME::default();
                tgt.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME;
                tgt.header.size = size_of::<DISPLAYCONFIG_TARGET_DEVICE_NAME>() as u32;
                tgt.header.adapterId = p.targetInfo.adapterId;
                tgt.header.id = p.targetInfo.id;
                (DisplayConfigGetDeviceInfo(&mut src.header) == 0
                    && DisplayConfigGetDeviceInfo(&mut tgt.header) == 0)
                    .then(|| (wide(&src.viewGdiDeviceName), wide(&tgt.monitorDevicePath)))
            })
            .collect()
    }
}

unsafe extern "system" fn push_monitor(m: HMONITOR, _: HDC, _: *mut RECT, out: LPARAM) -> BOOL {
    (*(out.0 as *mut Vec<HMONITOR>)).push(m);
    true.into()
}

unsafe extern "system" fn push_window(h: HWND, out: LPARAM) -> BOOL {
    (*(out.0 as *mut Vec<HWND>)).push(h);
    true.into()
}

fn is_elevated(process: HANDLE) -> bool {
    let mut token = HANDLE::default();
    unsafe {
        if OpenProcessToken(process, TOKEN_QUERY, &mut token).is_err() {
            return true;
        }
        let mut e = TOKEN_ELEVATION::default();
        let mut ret = 0u32;
        let ok = GetTokenInformation(
            token,
            TokenElevation,
            Some(&mut e as *mut _ as *mut c_void),
            size_of::<TOKEN_ELEVATION>() as u32,
            &mut ret,
        );
        let _ = CloseHandle(token);
        ok.is_err() || e.TokenIsElevated != 0
    }
}

/// Then Windows lets us move elevated windows too. As the built-in
/// administrator, or with UAC off, every window is elevated.
fn we_are_elevated() -> bool {
    static OURS: OnceLock<bool> = OnceLock::new();
    *OURS.get_or_init(|| is_elevated(unsafe { GetCurrentProcess() }))
}

/// (exe path, elevated above us). When Windows will not let us look, report
/// the window as elevated so it is skipped rather than guessed at.
fn process_of(h: HWND) -> (String, bool) {
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) };
    let Ok(p) = (unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }) else {
        return (String::new(), true);
    };
    let mut buf = [0u16; 1024];
    let mut len = buf.len() as u32;
    let exe = unsafe {
        QueryFullProcessImageNameW(p, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len)
    }
    .map(|_| String::from_utf16_lossy(&buf[..len as usize]))
    .unwrap_or_default();
    let elevated = is_elevated(p) && !we_are_elevated();
    let _ = unsafe { CloseHandle(p) };
    (exe, elevated)
}

/// The id that starts a Store app. Other programs are started by their path.
fn app_id_of(h: HWND, exe: &str) -> Option<String> {
    let exe = exe.to_lowercase();
    if exe.ends_with("\\applicationframehost.exe") {
        // One Windows process draws the frames of many Store apps; the window
        // itself says which app is inside.
        return unsafe {
            let store: IPropertyStore = SHGetPropertyStoreForWindow(h).ok()?;
            let id = PropVariantToStringAlloc(&store.GetValue(&PKEY_AppUserModel_ID).ok()?).ok()?;
            let text = id.to_string().ok();
            CoTaskMemFree(Some(id.0.cast()));
            text.filter(|text| !text.is_empty())
        };
    }
    if !exe.contains("\\windowsapps\\") {
        return None;
    }
    let mut pid = 0;
    unsafe {
        GetWindowThreadProcessId(h, Some(&mut pid));
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 256];
        let mut len = buf.len() as u32;
        let found = GetApplicationUserModelId(process, &mut len, Some(PWSTR(buf.as_mut_ptr())));
        let _ = CloseHandle(process);
        (found == ERROR_SUCCESS).then(|| wide(&buf))
    }
}

impl Desktop for WindowsDesktop {
    fn exclusive_fullscreen_active(&self) -> Result<bool, DesktopError> {
        Ok(unsafe { SHQueryUserNotificationState() }.map_err(os)? == QUNS_RUNNING_D3D_FULL_SCREEN)
    }

    fn monitors(&self) -> Result<Vec<Monitor>, DesktopError> {
        let _dpi = DpiScope::enter();
        let mut handles: Vec<HMONITOR> = Vec::new();
        let ok = unsafe {
            EnumDisplayMonitors(
                None,
                None,
                Some(push_monitor),
                LPARAM(&mut handles as *mut _ as isize),
            )
        };
        if !ok.as_bool() {
            return Err(DesktopError::Os("EnumDisplayMonitors failed".into()));
        }
        let paths = device_paths();
        Ok(handles
            .into_iter()
            .filter_map(|m| {
                let mi = monitor_info(m)?;
                let gdi = wide(&mi.szDevice);
                let (mut dx, mut dy) = (96, 96);
                let _ = unsafe { GetDpiForMonitor(m, MDT_EFFECTIVE_DPI, &mut dx, &mut dy) };
                // shortcut: mirrored or odd setups without a target path fall
                // back to the GDI name, which is not stable across reboots.
                let device_path = paths
                    .iter()
                    .find(|(g, _)| g.eq_ignore_ascii_case(&gdi))
                    .map(|(_, p)| p.clone())
                    .unwrap_or(gdi);
                Some(Monitor {
                    device_path,
                    bounds: rect(mi.monitorInfo.rcMonitor),
                    work_area: rect(mi.monitorInfo.rcWork),
                    dpi: dx,
                    primary: mi.monitorInfo.dwFlags & 1 != 0, // MONITORINFOF_PRIMARY
                })
            })
            .collect())
    }

    fn foreground(&self) -> Option<WindowId> {
        let h = unsafe { GetForegroundWindow() };
        (!h.is_invalid()).then_some(WindowId(h.0 as usize as u64))
    }

    fn windows(&self) -> Result<Vec<Window>, DesktopError> {
        let _dpi = DpiScope::enter();
        let mut handles: Vec<HWND> = Vec::new();
        unsafe { EnumWindows(Some(push_window), LPARAM(&mut handles as *mut _ as isize)) }
            .map_err(os)?;
        Ok(handles
            .into_iter()
            .filter_map(|h| unsafe {
                if !IsWindowVisible(h).as_bool() {
                    return None;
                }
                if matches!(GetWindow(h, GW_OWNER), Ok(o) if !o.is_invalid()) {
                    return None; // dialogs and popups follow their owner
                }
                if GetWindowLongPtrW(h, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW.0 != 0 {
                    return None;
                }
                let mut cloaked = 0u32;
                let _ = DwmGetWindowAttribute(
                    h,
                    DWMWA_CLOAKED,
                    &mut cloaked as *mut _ as *mut c_void,
                    4,
                );
                if cloaked != 0 {
                    return None; // on another virtual desktop, or a hidden UWP shell window
                }
                let frame = frame_of(h)?;
                if frame.width() <= 0 || frame.height() <= 0 {
                    return None;
                }
                let mut buf = [0u16; 512];
                let n = GetClassNameW(h, &mut buf);
                let class = String::from_utf16_lossy(&buf[..n.max(0) as usize]);
                let n = GetWindowTextW(h, &mut buf);
                let title = String::from_utf16_lossy(&buf[..n.max(0) as usize]);
                let captioned =
                    GetWindowLongPtrW(h, GWL_STYLE) as u32 & WS_CAPTION.0 == WS_CAPTION.0;
                let fullscreen = !captioned
                    && monitor_info(MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST))
                        .is_some_and(|mi| frame.contains(&rect(mi.monitorInfo.rcMonitor)));
                let (exe, elevated) = process_of(h);
                let app_id = app_id_of(h, &exe);
                Some(Window {
                    id: WindowId(h.0 as usize as u64),
                    app_id,
                    exe,
                    class,
                    title,
                    frame,
                    fullscreen,
                    elevated,
                    state: state_of(h),
                    responding: !IsHungAppWindow(h).as_bool(),
                })
            })
            .collect())
    }

    fn move_window(&mut self, id: WindowId, frame: Rect) -> Result<(), MoveError> {
        let _dpi = DpiScope::enter();
        let h = hwnd(id);
        unsafe {
            if !IsWindow(Some(h)).as_bool() {
                return Err(MoveError::Gone);
            }
            let mut wp = WINDOWPLACEMENT {
                length: size_of::<WINDOWPLACEMENT>() as u32,
                ..Default::default()
            };
            if GetWindowPlacement(h, &mut wp).is_ok()
                && (wp.showCmd == SW_SHOWMAXIMIZED.0 as u32
                    || wp.showCmd == SW_SHOWMINIMIZED.0 as u32)
            {
                wp.showCmd = SW_SHOWNORMAL.0 as u32;
                SetWindowPlacement(h, &wp).map_err(move_err)?;
            }
            // SetWindowPos takes the outer rectangle; add back the invisible borders.
            let mut outer = RECT::default();
            GetWindowRect(h, &mut outer).map_err(move_err)?;
            let visible = frame_of(h).ok_or(MoveError::Gone)?;
            let (l, t) = (
                frame.left - (visible.left - outer.left),
                frame.top - (visible.top - outer.top),
            );
            let (r, b) = (
                frame.right + (outer.right - visible.right),
                frame.bottom + (outer.bottom - visible.bottom),
            );
            SetWindowPos(
                h,
                None,
                l,
                t,
                r - l,
                b - t,
                SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOOWNERZORDER,
            )
            .map_err(move_err)
        }
    }

    fn frame(&self, id: WindowId) -> Result<Rect, MoveError> {
        let _dpi = DpiScope::enter();
        let h = hwnd(id);
        if !unsafe { IsWindow(Some(h)) }.as_bool() {
            return Err(MoveError::Gone);
        }
        frame_of(h).ok_or(MoveError::Gone)
    }

    fn state(&self, id: WindowId) -> Result<WindowState, MoveError> {
        let h = hwnd(id);
        if !unsafe { IsWindow(Some(h)) }.as_bool() {
            return Err(MoveError::Gone);
        }
        Ok(state_of(h))
    }

    fn set_state(&mut self, id: WindowId, state: WindowState) -> Result<(), MoveError> {
        let _dpi = DpiScope::enter();
        let h = hwnd(id);
        unsafe {
            if !IsWindow(Some(h)).as_bool() {
                return Err(MoveError::Gone);
            }
            let mut wp = WINDOWPLACEMENT {
                length: size_of::<WINDOWPLACEMENT>() as u32,
                ..Default::default()
            };
            GetWindowPlacement(h, &mut wp).map_err(move_err)?;
            wp.showCmd = match state {
                WindowState::Normal => SW_SHOWNORMAL,
                WindowState::Maximized => SW_SHOWMAXIMIZED,
                // Minimise without stealing focus.
                WindowState::Minimized => SW_SHOWMINNOACTIVE,
            }
            .0 as u32;
            SetWindowPlacement(h, &wp).map_err(move_err)
        }
    }
}

fn state_of(h: HWND) -> WindowState {
    unsafe {
        if IsIconic(h).as_bool() {
            WindowState::Minimized
        } else if IsZoomed(h).as_bool() {
            WindowState::Maximized
        } else {
            WindowState::Normal
        }
    }
}

fn move_err(e: windows::core::Error) -> MoveError {
    if e.code() == ERROR_ACCESS_DENIED.to_hresult() {
        MoveError::AccessDenied
    } else if e.code() == ERROR_INVALID_WINDOW_HANDLE.to_hresult() {
        MoveError::Gone
    } else {
        MoveError::Other(e.to_string())
    }
}

/// A registered global hotkey; unregistered on drop. Thread-bound: the
/// WM_HOTKEY message goes to the thread that registered it, so register,
/// pump messages and drop on that same thread.
pub struct HotkeyGuard {
    id: i32,
    _not_send: PhantomData<*const ()>,
}

pub fn register_hotkey(id: i32, key: Hotkey) -> Result<HotkeyGuard, DesktopError> {
    unsafe { RegisterHotKey(None, id, HOT_KEY_MODIFIERS(key.modifiers), key.vk) }.map_err(os)?;
    Ok(HotkeyGuard {
        id,
        _not_send: PhantomData,
    })
}

impl Drop for HotkeyGuard {
    fn drop(&mut self) {
        let _ = unsafe { UnregisterHotKey(None, self.id) };
    }
}
