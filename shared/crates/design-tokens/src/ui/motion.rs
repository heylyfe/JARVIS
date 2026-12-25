use crate::TokenSet;

#[cfg(windows)]
use std::ffi::c_void;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Durations {
    pub fast: u64,
    pub normal: u64,
    pub slow: u64,
}

fn read_durations(reduced: bool) -> Durations {
    let tokens = TokenSet::embedded();
    let motion = &tokens.root()["motion"];
    let block = if reduced {
        &motion["reducedMotion"]["duration"]
    } else {
        &motion["duration"]
    };
    let read = |name: &str| {
        block[name]
            .as_str()
            .and_then(|value| value.strip_suffix("ms"))
            .and_then(|value| value.parse::<u64>().ok())
            .unwrap_or_else(|| panic!("embedded motion duration {name} must be an ms string"))
    };
    Durations {
        fast: read("fast"),
        normal: read("normal"),
        slow: read("slow"),
    }
}

pub fn durations_for(reduced: bool) -> Durations {
    read_durations(reduced)
}

pub fn durations() -> Durations {
    durations_for(reduced_motion())
}

#[cfg(windows)]
pub fn reduced_motion() -> bool {
    let mut enabled = 0_i32;
    let result = unsafe {
        windows_sys::Win32::UI::WindowsAndMessaging::SystemParametersInfoW(
            windows_sys::Win32::UI::WindowsAndMessaging::SPI_GETCLIENTAREAANIMATION,
            0,
            &mut enabled as *mut i32 as *mut c_void,
            0,
        )
    };
    result == 0 || enabled == 0
}

#[cfg(not(windows))]
pub fn reduced_motion() -> bool {
    false
}

fn curve(t: f64, a: f64, b: f64) -> f64 {
    let inverse = 1.0 - t;
    3.0 * a * t * inverse * inverse + 3.0 * b * t * t * inverse + t * t * t
}

pub fn ease_standard(t: f64) -> f64 {
    if t.is_nan() || t <= 0.0 {
        return 0.0;
    }
    if t >= 1.0 {
        return 1.0;
    }
    let mut low = 0.0;
    let mut high = 1.0;
    for _ in 0..32 {
        let candidate = (low + high) / 2.0;
        if curve(candidate, 0.2, 0.0) < t {
            low = candidate;
        } else {
            high = candidate;
        }
    }
    curve((low + high) / 2.0, 0.0, 1.0)
}

pub fn shake_offset_px_for(elapsed_ms: f64, dpi: u32, reduced: bool) -> i32 {
    const DURATION_MS: f64 = 280.0;
    const AMPLITUDE_PX: i32 = 4;
    if reduced || !elapsed_ms.is_finite() || !(0.0..DURATION_MS).contains(&elapsed_ms) {
        return 0;
    }
    let progress = elapsed_ms / DURATION_MS;
    let amplitude = super::Metrics::scale(AMPLITUDE_PX, dpi) as f64;
    (amplitude * (progress * std::f64::consts::TAU).sin()).round() as i32
}

pub fn shake_offset_px_dpi(elapsed_ms: f64, dpi: u32) -> i32 {
    shake_offset_px_for(elapsed_ms, dpi, reduced_motion())
}

pub fn shake_offset_px(elapsed_ms: f64) -> i32 {
    shake_offset_px_dpi(elapsed_ms, 96)
}
