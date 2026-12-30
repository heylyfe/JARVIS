//! Hardware readings for the Monitor: RAM always, GPU memory and power draw
//! when this PC reports them.
//!
//! On Windows the GPU total and RAM come from the shared `resource-engine-bench`
//! sensors (the same place LyfeOS `resource-engine` gets GPU data); there is
//! no second GPU reader there. On Linux the kernel's sysfs files report AMD
//! (`amdgpu`) VRAM used and total, and Intel (`i915`) when it reports them;
//! NVIDIA is read with `nvidia-smi`. Power comes from `nvidia-smi` or hwmon
//! `power1_average`. When a machine reports nothing, the Monitor says "not
//! reported" and no value is guessed.

#[cfg(target_os = "linux")]
use std::path::{Path, PathBuf};
use std::process::Command;

/// Raw values from one hardware read. Any field can be `None` when the
/// hardware or operating system does not report it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct HardwareReadout {
    pub ram_used_bytes: Option<u64>,
    pub ram_total_bytes: Option<u64>,
    pub ram_note: Option<String>,
    pub gpu_name: Option<String>,
    /// System-wide VRAM used, when the graphics driver reports it (Linux
    /// sysfs or `nvidia-smi`). Windows leaves this `None` and the Monitor
    /// sums the running engine processes instead.
    pub vram_used_bytes: Option<u64>,
    pub vram_total_bytes: Option<u64>,
    pub vram_note: Option<String>,
    pub power_watts: Option<f64>,
    pub power_note: Option<String>,
}

/// A source of hardware readings. Tests use a fake source.
pub trait HardwareSource: Send + Sync {
    fn read(&self) -> HardwareReadout;
}

/// Reads the real PC: shared Windows sensors, or Linux `/proc/meminfo`, sysfs
/// and `nvidia-smi`.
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
        let gpu = gpu_reading();
        let (power_watts, power_note) = match (gpu.power_watts, gpu.power_note) {
            (Some(watts), note) => (
                Some(watts),
                Some(note.unwrap_or_else(|| "Reported by the hardware.".to_string())),
            ),
            (None, Some(note)) => (None, Some(note)),
            (None, None) => (
                None,
                Some("Power is not reported by this PC (no nvidia-smi or hwmon power reading).".to_string()),
            ),
        };
        let has_vram_total = gpu.total_bytes.is_some();
        HardwareReadout {
            ram_used_bytes,
            ram_total_bytes,
            ram_note,
            gpu_name: gpu.name,
            vram_used_bytes: gpu.used_bytes,
            vram_total_bytes: gpu.total_bytes,
            vram_note: gpu.note.or_else(|| {
                (!has_vram_total)
                    .then(|| "GPU memory is not reported on this system.".to_string())
            }),
            power_watts,
            power_note,
        }
    }
}

/// What one platform could read about the GPU and its power.
#[derive(Clone, Debug, Default, PartialEq)]
struct GpuReading {
    name: Option<String>,
    used_bytes: Option<u64>,
    total_bytes: Option<u64>,
    note: Option<String>,
    power_watts: Option<f64>,
    power_note: Option<String>,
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
fn gpu_reading() -> GpuReading {
    // DXGI only: the Monitor reads this on every refresh, so do not open PDH
    // queries or a low-memory handle just to learn the adapter total.
    let (name, total, note) = match resource_engine_bench::sensors::probe_adapter(None, 0) {
        Ok(adapter) => {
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
    };
    let (power_watts, power_note) = match nvidia_smi_watts() {
        Some(watts) => (
            Some(watts),
            Some("Reported by nvidia-smi.".to_string()),
        ),
        None => (None, None),
    };
    GpuReading {
        name,
        used_bytes: None,
        total_bytes: total,
        note,
        power_watts,
        power_note,
    }
}

#[cfg(target_os = "linux")]
fn gpu_reading() -> GpuReading {
    let sys = sysfs_gpu_reading(Path::new("/sys/class/drm"), Path::new("/sys/class/hwmon"));
    let nvidia = nvidia_smi_gpu();
    if sys.total_bytes.is_some() {
        let mut gpu = sys;
        if gpu.power_watts.is_none() {
            if let Some(nvidia) = nvidia {
                if let Some(watts) = nvidia.power_watts {
                    gpu.power_watts = Some(watts);
                    gpu.power_note = Some("Reported by nvidia-smi.".to_string());
                }
            }
        }
        return gpu;
    }
    if let Some(nvidia) = nvidia {
        let (power_watts, power_note) = match nvidia.power_watts {
            Some(watts) => (Some(watts), Some("Reported by nvidia-smi.".to_string())),
            None => (sys.power_watts, sys.power_note),
        };
        return GpuReading {
            name: nvidia.name,
            used_bytes: Some(nvidia.used_bytes),
            total_bytes: Some(nvidia.total_bytes),
            note: Some("Reported by nvidia-smi.".to_string()),
            power_watts,
            power_note,
        };
    }
    GpuReading {
        power_watts: sys.power_watts,
        power_note: sys.power_note,
        note: Some(
            "GPU memory is not reported on this system (no amdgpu/i915 sysfs memory files and no nvidia-smi reading)."
                .to_string(),
        ),
        ..Default::default()
    }
}

#[cfg(not(any(windows, target_os = "linux")))]
fn gpu_reading() -> GpuReading {
    GpuReading {
        note: Some("GPU memory is not reported on this system.".to_string()),
        power_note: Some(
            "Power is not reported on this system (no nvidia-smi or hwmon power reading)."
                .to_string(),
        ),
        ..Default::default()
    }
}

/// One fake or real sysfs tree read: the GPU memory files under
/// `/sys/class/drm` and hwmon power under the DRM hwmon folders, then
/// `/sys/class/hwmon`.
#[cfg(target_os = "linux")]
fn sysfs_gpu_reading(drm_root: &Path, sys_hwmon_root: &Path) -> GpuReading {
    let sys = sysfs_gpu(drm_root);
    let power = hwmon_watts(drm_root, Some(sys_hwmon_root));
    GpuReading {
        name: sys.name,
        used_bytes: sys.used_bytes,
        total_bytes: sys.total_bytes,
        note: sys.note,
        power_watts: power,
        power_note: power.map(|_| "Reported by the hwmon power sensor.".to_string()),
    }
}

#[cfg(target_os = "linux")]
#[derive(Clone, Debug, Default, PartialEq)]
struct SysfsGpu {
    name: Option<String>,
    used_bytes: Option<u64>,
    total_bytes: Option<u64>,
    note: Option<String>,
}

/// The `card*` folders, the card with the most memory first. A Ryzen with
/// built-in graphics lists that small GPU beside the real card, in any order.
#[cfg(target_os = "linux")]
fn drm_cards(drm_root: &Path) -> Vec<PathBuf> {
    let mut cards: Vec<PathBuf> = std::fs::read_dir(drm_root)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .and_then(|name| name.strip_prefix("card"))
                .is_some_and(|rest| {
                    !rest.is_empty() && rest.chars().all(|ch| ch.is_ascii_digit())
                })
        })
        .collect();
    cards.sort();
    cards.sort_by_key(|card| {
        std::cmp::Reverse(read_u64_file(&card.join("device/mem_info_vram_total")).unwrap_or(0))
    });
    cards
}

/// AMD `amdgpu` (and any driver that exposes the same files, such as Intel
/// `i915` when it reports them): `mem_info_vram_used` and `mem_info_vram_total`
/// under `/sys/class/drm/card*/device/`. A card without both readable values
/// is skipped, so nothing is invented.
#[cfg(target_os = "linux")]
fn sysfs_gpu(drm_root: &Path) -> SysfsGpu {
    let cards = drm_cards(drm_root);
    for card in cards {
        let device = card.join("device");
        let vendor = read_trimmed(&device.join("vendor"));
        let driver = read_uevent_driver(&device.join("uevent"));
        let Some(total) = read_u64_file(&device.join("mem_info_vram_total")).filter(|v| *v > 0)
        else {
            continue;
        };
        let Some(used) = read_u64_file(&device.join("mem_info_vram_used")) else {
            continue;
        };
        let name = gpu_name(vendor.as_deref());
        let note = match driver {
            Some(driver) => format!(
                "Used and total are reported by the kernel graphics driver ({driver})."
            ),
            None => "Used and total are reported by the kernel graphics driver (sysfs).".to_string(),
        };
        return SysfsGpu {
            name,
            used_bytes: Some(used),
            total_bytes: Some(total),
            note: Some(note),
        };
    }
    SysfsGpu::default()
}

/// The GPU name from the PCI vendor id. The model name is not guessed.
#[cfg(target_os = "linux")]
fn gpu_name(vendor: Option<&str>) -> Option<String> {
    match vendor.map(str::to_ascii_lowercase).as_deref() {
        Some("0x1002") => Some("AMD Radeon".to_string()),
        Some("0x8086") => Some("Intel GPU".to_string()),
        Some("0x10de") => Some("NVIDIA GPU".to_string()),
        _ => None,
    }
}

#[cfg(target_os = "linux")]
fn read_trimmed(path: &Path) -> Option<String> {
    std::fs::read_to_string(path)
        .ok()
        .map(|text| text.trim().to_string())
        .filter(|text| !text.is_empty())
}

#[cfg(target_os = "linux")]
fn read_u64_file(path: &Path) -> Option<u64> {
    read_trimmed(path)?.parse::<u64>().ok()
}

#[cfg(target_os = "linux")]
fn read_uevent_driver(path: &Path) -> Option<String> {
    let text = std::fs::read_to_string(path).ok()?;
    text.lines().find_map(|line| {
        line.strip_prefix("DRIVER=")
            .map(str::trim)
            .filter(|driver| !driver.is_empty())
            .map(str::to_string)
    })
}

/// Power draw in watts from `nvidia-smi` (Windows power path; Linux uses
/// the single `nvidia-smi` GPU query).
/// Runs `nvidia-smi` without opening a console window on Windows.
fn nvidia_smi() -> Command {
    #[cfg_attr(not(windows), allow(unused_mut))]
    let mut command = Command::new("nvidia-smi");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
}

#[cfg_attr(not(windows), allow(dead_code))]
fn nvidia_smi_watts() -> Option<f64> {
    let output = nvidia_smi()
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

/// NVIDIA GPU readings from `nvidia-smi`: name, used, total and power.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
#[derive(Clone, Debug, PartialEq)]
pub struct NvidiaGpu {
    pub name: Option<String>,
    pub used_bytes: u64,
    pub total_bytes: u64,
    pub power_watts: Option<f64>,
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn nvidia_smi_gpu() -> Option<NvidiaGpu> {
    let output = nvidia_smi()
        .args([
            "--query-gpu=name,memory.used,memory.total,power.draw",
            "--format=csv,noheader,nounits",
        ])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    parse_nvidia_gpu(&String::from_utf8_lossy(&output.stdout))
}

/// Parses `nvidia-smi --query-gpu=name,memory.used,memory.total,power.draw
/// --format=csv,noheader,nounits`. Memory is in MiB and becomes bytes. The
/// first GPU is used; a missing power value (`[N/A]`) is `None`, and any
/// unreadable or zero memory value rejects the whole reading.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub fn parse_nvidia_gpu(text: &str) -> Option<NvidiaGpu> {
    let first_line = text.lines().map(str::trim).find(|line| !line.is_empty())?;
    let mut parts = first_line.split(',').map(str::trim);
    let name = parts.next()?;
    let used_mib = parts.next()?;
    let total_mib = parts.next()?;
    let power_text = parts.next()?;
    if name.is_empty() || name == "[N/A]" {
        return None;
    }
    let name = Some(name.to_string());
    let to_bytes = |text: &str| -> Option<u64> {
        let mib: f64 = text.parse().ok()?;
        (mib.is_finite() && mib >= 0.0 && mib < 1_000_000_000.0)
            .then(|| (mib * 1024.0 * 1024.0).round() as u64)
    };
    let used_bytes = to_bytes(used_mib)?;
    let total_bytes = to_bytes(total_mib)?;
    if total_bytes == 0 {
        return None;
    }
    let power_watts = power_text
        .parse::<f64>()
        .ok()
        .filter(|watts| watts.is_finite() && *watts > 0.0 && *watts < 100_000.0);
    Some(NvidiaGpu {
        name,
        used_bytes,
        total_bytes,
        power_watts,
    })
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

/// Looks for `power1_average` in the DRM card hwmon folders first, then in
/// `/sys/class/hwmon/hwmon*`.
#[cfg(target_os = "linux")]
fn hwmon_watts(drm_root: &Path, sys_hwmon_root: Option<&Path>) -> Option<f64> {
    let cards = drm_cards(drm_root);
    for card in cards {
        let hwmon_root = card.join("device/hwmon");
        if let Some(watts) = sensor_power(&hwmon_root, "hwmon") {
            return Some(watts);
        }
    }
    let sys_root = sys_hwmon_root?;
    sensor_power(sys_root, "hwmon")
}

/// Reads `power1_average` in the `hwmon*` folders under one root.
#[cfg(target_os = "linux")]
fn sensor_power(root: &Path, prefix: &str) -> Option<f64> {
    let Ok(entries) = std::fs::read_dir(root) else {
        return None;
    };
    let mut sensors: Vec<_> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with(prefix))
        })
        .collect();
    sensors.sort();
    for sensor in sensors {
        let Some(text) = read_trimmed(&sensor.join("power1_average")) else {
            continue;
        };
        if let Ok(microwatts) = text.parse::<u64>() {
            if let Some(watts) = hwmon_microwatts_to_watts(microwatts) {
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
    fn nvidia_smi_gpu_parsing_converts_mib_and_keeps_missing_power_none() {
        let gpu = parse_nvidia_gpu("NVIDIA GeForce RTX 3060, 1024, 12288, 35.50\n").unwrap();
        assert_eq!(gpu.name.as_deref(), Some("NVIDIA GeForce RTX 3060"));
        assert_eq!(gpu.used_bytes, 1024 * 1024 * 1024);
        assert_eq!(gpu.total_bytes, 12_288 * 1024 * 1024);
        assert_eq!(gpu.power_watts, Some(35.5));

        let no_power = parse_nvidia_gpu("NVIDIA A100, 2048, 40960, [N/A]\n").unwrap();
        assert_eq!(no_power.used_bytes, 2048 * 1024 * 1024);
        assert_eq!(no_power.power_watts, None);

        assert_eq!(parse_nvidia_gpu(""), None);
        assert_eq!(parse_nvidia_gpu("NVIDIA A100, [N/A], 40960, 10\n"), None);
        assert_eq!(parse_nvidia_gpu("NVIDIA A100, 100, 0, 10\n"), None);
        assert_eq!(parse_nvidia_gpu("NVIDIA A100, 100, 40960\n"), None);
        assert_eq!(parse_nvidia_gpu("[N/A], 100, 40960, 10\n"), None);
        // A second GPU line never leaks into the first reading.
        let two = parse_nvidia_gpu("GPU A, 100, 8192, 20\nGPU B, 900, 16384, 90\n").unwrap();
        assert_eq!(two.total_bytes, 8192 * 1024 * 1024);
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
        if let Some(total) = readout.vram_total_bytes {
            assert!(total > 0);
            #[cfg(not(windows))]
            assert!(readout.vram_used_bytes.is_some());
            #[cfg(windows)]
            assert_eq!(
                readout.vram_used_bytes, None,
                "Windows sums running engine usage in the Monitor"
            );
        } else {
            assert!(
                readout.vram_note.is_some(),
                "a missing VRAM total needs a reason"
            );
        }
        // A source with no value must carry the reason in its note.
        let empty = HardwareReadout::default();
        assert_eq!(empty.power_watts, None);
        assert_eq!(empty.vram_total_bytes, None);
    }

    #[cfg(target_os = "linux")]
    mod linux {
        use super::*;

        fn write(path: &Path, text: &str) {
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }

        fn amd_tree(root: &Path) -> (PathBuf, PathBuf) {
            let drm = root.join("drm");
            let hwmon = root.join("hwmon");
            std::fs::create_dir_all(&drm).unwrap();
            std::fs::create_dir_all(&hwmon).unwrap();
            // A connector and a card without VRAM files come first.
            std::fs::create_dir_all(drm.join("card0-DP-1/device")).unwrap();
            std::fs::create_dir_all(drm.join("card1/device")).unwrap();
            let device = drm.join("card2/device");
            write(&device.join("vendor"), "0x1002\n");
            write(&device.join("uevent"), "DRIVER=amdgpu\nPCI_ID=1002:7550\n");
            write(&device.join("mem_info_vram_used"), "1500000000\n");
            write(&device.join("mem_info_vram_total"), "8573157376\n");
            write(&device.join("hwmon/hwmon3/power1_average"), "42500000\n");
            (drm, hwmon)
        }

        #[test]
        fn fake_amd_sysfs_tree_reports_used_total_name_and_power() {
            let dir = tempfile::tempdir().unwrap();
            let (drm, hwmon) = amd_tree(dir.path());
            let gpu = sysfs_gpu_reading(&drm, &hwmon);
            assert_eq!(gpu.name.as_deref(), Some("AMD Radeon"));
            assert_eq!(gpu.used_bytes, Some(1_500_000_000));
            assert_eq!(gpu.total_bytes, Some(8_573_157_376));
            assert_eq!(gpu.power_watts, Some(42.5));
            assert!(gpu.note.as_deref().unwrap().contains("amdgpu"));
            assert!(gpu.power_note.as_deref().unwrap().contains("hwmon"));
        }

        #[test]
        fn the_graphics_card_wins_over_a_ryzens_built_in_gpu() {
            let dir = tempfile::tempdir().unwrap();
            let (drm, hwmon) = amd_tree(dir.path());
            let built_in = drm.join("card0/device");
            write(&built_in.join("vendor"), "0x1002\n");
            write(&built_in.join("mem_info_vram_used"), "40000000\n");
            write(&built_in.join("mem_info_vram_total"), "536870912\n");
            write(&built_in.join("hwmon/hwmon1/power1_average"), "9000000\n");
            let gpu = sysfs_gpu_reading(&drm, &hwmon);
            assert_eq!(gpu.total_bytes, Some(8_573_157_376));
            assert_eq!(gpu.used_bytes, Some(1_500_000_000));
            assert_eq!(gpu.power_watts, Some(42.5));
        }

        #[test]
        fn fake_hwmon_only_tree_reports_power_without_gpu_values() {
            let dir = tempfile::tempdir().unwrap();
            let drm = dir.path().join("drm");
            let hwmon = dir.path().join("hwmon");
            std::fs::create_dir_all(&drm).unwrap();
            // A zero or broken sensor is skipped, then a real one is used.
            write(&hwmon.join("hwmon0/power1_average"), "0\n");
            write(&hwmon.join("hwmon1/power1_average"), "not a number\n");
            write(&hwmon.join("hwmon2/power1_average"), "18000000\n");
            let gpu = sysfs_gpu_reading(&drm, &hwmon);
            assert_eq!(gpu.power_watts, Some(18.0));
            assert_eq!(gpu.name, None);
            assert_eq!(gpu.used_bytes, None);
            assert_eq!(gpu.total_bytes, None);
            assert_eq!(gpu.note, None);
        }

        #[test]
        fn missing_or_malformed_sysfs_files_give_no_vram() {
            let dir = tempfile::tempdir().unwrap();
            let (drm, hwmon) = amd_tree(dir.path());
            // Used file missing: the whole reading is skipped.
            std::fs::remove_file(drm.join("card2/device/mem_info_vram_used")).unwrap();
            let gpu = sysfs_gpu(&drm);
            assert_eq!(gpu, SysfsGpu::default());
            // Malformed total and zero total are skipped too.
            for bad in ["not-a-number", "0", "-5", ""] {
                write(&drm.join("card2/device/mem_info_vram_used"), "100\n");
                write(&drm.join("card2/device/mem_info_vram_total"), bad);
                assert_eq!(sysfs_gpu(&drm), SysfsGpu::default(), "{bad:?}");
            }
            // The fake hwmon reading still works on its own.
            assert_eq!(sysfs_gpu_reading(&drm, &hwmon).power_watts, Some(42.5));
        }

        #[test]
        fn intel_is_named_and_reported_only_when_the_driver_gives_values() {
            let dir = tempfile::tempdir().unwrap();
            let drm = dir.path().join("drm");
            let hwmon = dir.path().join("hwmon");
            std::fs::create_dir_all(&hwmon).unwrap();
            let device = drm.join("card0/device");
            write(&device.join("vendor"), "0x8086\n");
            write(&device.join("uevent"), "DRIVER=i915\n");
            assert_eq!(sysfs_gpu(&drm), SysfsGpu::default());
            write(&device.join("mem_info_vram_used"), "256000000\n");
            write(&device.join("mem_info_vram_total"), "4294967296\n");
            let gpu = sysfs_gpu_reading(&drm, &hwmon);
            assert_eq!(gpu.name.as_deref(), Some("Intel GPU"));
            assert_eq!(gpu.used_bytes, Some(256_000_000));
            assert_eq!(gpu.total_bytes, Some(4_294_967_296));
        }

        #[test]
        fn unknown_vendor_with_amd_files_has_no_invented_name() {
            let dir = tempfile::tempdir().unwrap();
            let drm = dir.path().join("drm");
            let device = drm.join("card0/device");
            write(&device.join("vendor"), "0x1234\n");
            write(&device.join("mem_info_vram_used"), "10\n");
            write(&device.join("mem_info_vram_total"), "100\n");
            let gpu = sysfs_gpu_reading(&drm, &dir.path().join("hwmon"));
            assert_eq!(gpu.name, None);
            assert_eq!(gpu.used_bytes, Some(10));
            assert_eq!(gpu.total_bytes, Some(100));
            assert!(gpu.note.as_deref().unwrap().contains("kernel graphics driver"));
        }
    }
}
