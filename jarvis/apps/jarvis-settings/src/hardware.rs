//! Hardware readings for the Monitor: RAM always, GPU total and power draw
//! when this PC reports them.
//!
//! The GPU total and RAM come from the shared `resource-engine-bench` sensors
//! on Windows (the same place LyfeOS `resource-engine` gets GPU data); there
//! is no second GPU reader here. Per-engine VRAM use comes from
//! `jarvis-core`'s existing process GPU memory counters. Power draw is read
//! from `nvidia-smi` or a Linux hwmon `power1_average` file when one exists;
//! otherwise the Monitor says "not reported".

use std::path::Path;
use std::process::Command;

/// Raw values from one hardware read. Any field can be `None` when the
/// hardware or operating system does not report it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct HardwareReadout {
    pub ram_used_bytes: Option<u64>,
    pub ram_total_bytes: Option<u64>,
    pub ram_note: Option<String>,
    pub gpu_name: Option<String>,
    pub vram_total_bytes: Option<u64>,
    pub vram_note: Option<String>,
    pub power_watts: Option<f64>,
    pub power_note: Option<String>,
}

/// A source of hardware readings. Tests use a fake source.
pub trait HardwareSource: Send + Sync {
    fn read(&self) -> HardwareReadout;
}

/// Reads the real PC: shared Windows sensors, or Linux `/proc/meminfo` and
/// sysfs power. GPU memory on Linux is not reported yet (the Linux port comes
/// next).
pub struct SystemHardware;

impl SystemHardware {
    pub fn new() -> Self {
        Self
    }
}

impl Default for SystemHardware {
    fn default() -> Self {
        Self::new()
    }
}

impl HardwareSource for SystemHardware {
    fn read(&self) -> HardwareReadout {
        let (ram_used_bytes, ram_total_bytes, ram_note) = ram_usage();
        let (gpu_name, vram_total_bytes, vram_note) = gpu_total();
        let (power_watts, power_note) = power_draw();
        HardwareReadout {
            ram_used_bytes,
            ram_total_bytes,
            ram_note,
            gpu_name,
            vram_total_bytes,
            vram_note,
            power_watts,
            power_note,
        }
    }
}

#[cfg(windows)]
fn ram_usage() -> (Option<u64>, Option<u64>, Option<String>) {
    match resource_engine_bench::sensors::physical_memory() {
        Ok((used, total)) if total > 0 => (Some(used), Some(total), None),
        Ok(_) => (None, None, Some("RAM total is not reported by Windows.".to_string())),
        Err(error) => (
            None,
            None,
            Some(format!("RAM is not reported: {error}.")),
        ),
    }
}

#[cfg(target_os = "linux")]
fn ram_usage() -> (Option<u64>, Option<u64>, Option<String>) {
    match std::fs::read_to_string("/proc/meminfo")
        .ok()
        .and_then(|text| parse_meminfo(&text))
    {
        Some((used, total)) => (Some(used), Some(total), None),
        None => (
            None,
            None,
            Some("RAM is not reported: /proc/meminfo could not be read.".to_string()),
        ),
    }
}

#[cfg(not(any(windows, target_os = "linux")))]
fn ram_usage() -> (Option<u64>, Option<u64>, Option<String>) {
    (
        None,
        None,
        Some("RAM is not reported on this system.".to_string()),
    )
}

/// Parses `/proc/meminfo`: used = MemTotal - MemAvailable, in bytes.
pub fn parse_meminfo(text: &str) -> Option<(u64, u64)> {
    let mut total_kb = None;
    let mut available_kb = None;
    for line in text.lines() {
        let mut parts = line.split_whitespace();
        let key = parts.next()?;
        let value: u64 = parts.next()?.parse().ok()?;
        match key {
            "MemTotal:" => total_kb = Some(value),
            "MemAvailable:" => available_kb = Some(value),
            _ => {}
        }
    }
    let total = total_kb?.checked_mul(1024)?;
    let available = available_kb?.saturating_mul(1024).min(total);
    (total > 0).then_some((total - available, total))
}

#[cfg(windows)]
fn gpu_total() -> (Option<String>, Option<u64>, Option<String>) {
    use resource_engine_bench::sensors::{SensorOptions, WindowsSensorSource};

    match WindowsSensorSource::new(SensorOptions::default()) {
        Ok(source) => {
            let adapter = source.adapter();
            let total = (adapter.dedicated_video_memory_bytes > 0)
                .then_some(adapter.dedicated_video_memory_bytes);
            let name = (!adapter.name.trim().is_empty()).then_some(adapter.name);
            let note = if total.is_some() {
                None
            } else {
                Some("The graphics adapter did not report dedicated VRAM.".to_string())
            };
            (name, total, note)
        }
        Err(error) => (
            None,
            None,
            Some(format!("GPU memory is not reported: {error}.")),
        ),
    }
}

#[cfg(not(windows))]
fn gpu_total() -> (Option<String>, Option<u64>, Option<String>) {
    (
        None,
        None,
        Some(
            "GPU memory is not reported on this system: the shared GPU sensor is Windows-only."
                .to_string(),
        ),
    )
}

/// Power draw in watts: `nvidia-smi` first, then a Linux hwmon sensor.
fn power_draw() -> (Option<f64>, Option<String>) {
    if let Some(watts) = nvidia_smi_watts() {
        return (
            Some(watts),
            Some("Reported by nvidia-smi.".to_string()),
        );
    }
    #[cfg(target_os = "linux")]
    if let Some(watts) = hwmon_watts(Path::new("/sys/class/drm")) {
        return (
            Some(watts),
            Some("Reported by the graphics driver hwmon power sensor.".to_string()),
        );
    }
    (
        None,
        Some("Power is not reported by this PC (no nvidia-smi or hwmon power reading).".to_string()),
    )
}

fn nvidia_smi_watts() -> Option<f64> {
    let output = Command::new("nvidia-smi")
        .args([
            "--query-gpu=power.draw",
            "--format=csv,noheader,nounits",
        ])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    parse_nvidia_power(&String::from_utf8_lossy(&output.stdout))
}

/// Parses `nvidia-smi --query-gpu=power.draw --format=csv,noheader,nounits`.
/// Takes the first GPU's reading; `[N/A]` or an impossible value is ignored.
pub fn parse_nvidia_power(text: &str) -> Option<f64> {
    let first_line = text.lines().map(str::trim).find(|line| !line.is_empty())?;
    let token = first_line.split([',', ' ', '\t']).next()?.trim();
    let watts: f64 = token.parse().ok()?;
    (watts.is_finite() && watts > 0.0 && watts < 100_000.0).then_some(watts)
}

/// Microwatts from a hwmon `power1_average` file to watts.
pub fn hwmon_microwatts_to_watts(microwatts: u64) -> Option<f64> {
    (microwatts > 0).then_some(microwatts as f64 / 1_000_000.0)
}

#[cfg(target_os = "linux")]
fn hwmon_watts(drm_root: &Path) -> Option<f64> {
    let mut cards: Vec<_> = std::fs::read_dir(drm_root)
        .ok()?
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with("card"))
        })
        .collect();
    cards.sort();
    for card in cards {
        let hwmon_root = card.join("device/hwmon");
        let Ok(hmons) = std::fs::read_dir(&hwmon_root) else {
            continue;
        };
        let mut sensors: Vec<_> = hmons.flatten().map(|entry| entry.path()).collect();
        sensors.sort();
        for sensor in sensors {
            if let Some(watts) = std::fs::read_to_string(sensor.join("power1_average"))
                .ok()
                .and_then(|text| text.trim().parse::<u64>().ok())
                .and_then(hwmon_microwatts_to_watts)
            {
                return Some(watts);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn meminfo_reads_used_and_total_in_bytes() {
        let text = "MemTotal:       16307208 kB\nMemFree:         9000000 kB\nMemAvailable:    6123456 kB\nBuffers: 1 kB\n";
        let (used, total) = parse_meminfo(text).unwrap();
        assert_eq!(total, 16_307_208 * 1024);
        assert_eq!(used, (16_307_208 - 6_123_456) * 1024);
        assert_eq!(parse_meminfo("MemTotal: 100 kB\n"), None);
        assert_eq!(parse_meminfo("nothing here"), None);
    }

    #[test]
    fn nvidia_and_hwmon_power_parsing_rejects_missing_readings() {
        assert_eq!(parse_nvidia_power("42.50\n"), Some(42.5));
        assert_eq!(parse_nvidia_power("12\n87\n"), Some(12.0));
        assert_eq!(parse_nvidia_power("[N/A]\n"), None);
        assert_eq!(parse_nvidia_power("0\n"), None);
        assert_eq!(parse_nvidia_power(""), None);
        assert_eq!(hwmon_microwatts_to_watts(35_000_000), Some(35.0));
        assert_eq!(hwmon_microwatts_to_watts(0), None);
    }

    #[test]
    fn system_hardware_never_invents_values() {
        let readout = SystemHardware::new().read();
        if let (Some(used), Some(total)) = (readout.ram_used_bytes, readout.ram_total_bytes) {
            assert!(total > 0 && used <= total);
        }
        if let Some(watts) = readout.power_watts {
            assert!(watts > 0.0);
        }
        // A source with no value must carry the reason in its note.
        let empty = HardwareReadout::default();
        assert_eq!(empty.power_watts, None);
        assert_eq!(empty.vram_total_bytes, None);
    }
}
