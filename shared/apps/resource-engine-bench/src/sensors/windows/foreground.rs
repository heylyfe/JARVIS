use windows::core::PWSTR;
use windows::Win32::Foundation::{CloseHandle, RECT};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_FORMAT, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::Shell::SHQueryUserNotificationState;
use windows::Win32::UI::WindowsAndMessaging::{
    GetForegroundWindow, GetWindowRect, GetWindowThreadProcessId,
};

use crate::model::{ForegroundRecord, RectRecord};

pub fn capture(allowlist: &[String]) -> (ForegroundRecord, Vec<String>) {
    let mut warnings = Vec::new();
    let mut record = ForegroundRecord {
        valid: false,
        process_id: None,
        executable_path: None,
        allowlist_match: false,
        quns: None,
        window_rect: None,
        monitor_rect: None,
        fullscreen_width_basis_points: None,
        fullscreen_height_basis_points: None,
        game_evidence: false,
    };
    let hwnd = unsafe { GetForegroundWindow() };
    if hwnd.0.is_null() {
        return (record, warnings);
    }
    record.valid = true;
    match unsafe { SHQueryUserNotificationState() } {
        Ok(state) => record.quns = Some(state.0 as u32),
        Err(error) => warnings.push(format!("SHQueryUserNotificationState failed: {error}")),
    }
    let mut process_id = 0u32;
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut process_id)) };
    if process_id != 0 {
        record.process_id = Some(process_id);
        match process_path(process_id) {
            Ok(path) => {
                // Games outside the usual folders come from the list.
                record.allowlist_match = allowlist.contains(&path.to_lowercase())
                    || resource_engine::is_game_path(&path);
                record.executable_path = Some(path);
            }
            Err(error) => warnings.push(error),
        }
    }
    let mut window = RECT::default();
    if let Err(error) = unsafe { GetWindowRect(hwnd, &mut window) } {
        warnings.push(format!("GetWindowRect failed: {error}"));
    } else {
        record.window_rect = Some(rect(window));
    }
    let monitor = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
    if monitor.0.is_null() {
        warnings.push("MonitorFromWindow returned no monitor".to_string());
    } else {
        let mut info = MONITORINFO::default();
        info.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        if !unsafe { GetMonitorInfoW(monitor, &mut info) }.as_bool() {
            warnings.push("GetMonitorInfoW failed".to_string());
        } else {
            record.monitor_rect = Some(rect(info.rcMonitor));
        }
    }
    if let (Some(window), Some(monitor)) = (record.window_rect, record.monitor_rect) {
        record.fullscreen_width_basis_points = ratio_basis_points(window.width(), monitor.width());
        record.fullscreen_height_basis_points =
            ratio_basis_points(window.height(), monitor.height());
    }
    let fullscreen = record
        .fullscreen_width_basis_points
        .is_some_and(|value| value >= 9_900)
        && record
            .fullscreen_height_basis_points
            .is_some_and(|value| value >= 9_900);
    record.game_evidence =
        record.valid && record.allowlist_match && (record.quns == Some(3) || fullscreen);
    (record, warnings)
}

fn process_path(process_id: u32) -> Result<String, String> {
    let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, process_id) }
        .map_err(|error| format!("OpenProcess({process_id}) failed: {error}"))?;
    let mut buffer = vec![0u16; 1024];
    let mut length = buffer.len() as u32;
    let result = unsafe {
        QueryFullProcessImageNameW(
            process,
            PROCESS_NAME_FORMAT(0),
            PWSTR(buffer.as_mut_ptr()),
            &mut length,
        )
    };
    let close_result = unsafe { CloseHandle(process) };
    result.map_err(|error| format!("QueryFullProcessImageNameW({process_id}) failed: {error}"))?;
    close_result.map_err(|error| format!("CloseHandle({process_id}) failed: {error}"))?;
    buffer.truncate(length as usize);
    Ok(String::from_utf16_lossy(&buffer))
}

fn rect(value: RECT) -> RectRecord {
    RectRecord {
        left: value.left,
        top: value.top,
        right: value.right,
        bottom: value.bottom,
    }
}

fn ratio_basis_points(part: i32, whole: i32) -> Option<u16> {
    if whole <= 0 {
        return None;
    }
    let value = (part as i64 * 10_000)
        .div_euclid(whole as i64)
        .clamp(0, u16::MAX as i64);
    Some(value as u16)
}
