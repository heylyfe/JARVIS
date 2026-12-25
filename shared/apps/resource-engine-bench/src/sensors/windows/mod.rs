mod dxgi;
mod foreground;
mod pdh;

use std::time::{Instant, SystemTime, UNIX_EPOCH};

use resource_engine::{SensorError, SensorSource, SignalSample};
use windows::core::BOOL;
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::System::Memory::{
    CreateMemoryResourceNotification, LowMemoryResourceNotification,
    QueryMemoryResourceNotification,
};
use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
use windows::Win32::System::ProcessStatus::{GetPerformanceInfo, PERFORMANCE_INFORMATION};
use windows::Win32::System::SystemInformation::{
    GetTickCount64, GlobalMemoryStatusEx, MEMORYSTATUSEX,
};
use windows::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};

use super::{pages_to_bytes, SensorOptions};
use crate::model::{AdapterRecord, BenchRecord, MemoryRecord, PowerRecord, JSONL_SCHEMA_VERSION};
use dxgi::DxgiSource;
use pdh::PdhSource;

pub struct WindowsSensorSource {
    pdh: PdhSource,
    dxgi: DxgiSource,
    low_memory: Handle,
    allowlist: Vec<String>,
    idle_timeout_seconds: u64,
    started: Instant,
    sequence: u64,
    previous_budgets: Option<(u64, u64)>,
    last_record: Option<BenchRecord>,
    last_error: Option<String>,
}

struct Handle(HANDLE);

impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

impl WindowsSensorSource {
    pub fn new(options: SensorOptions) -> Result<Self, String> {
        // A host may already have set DPI awareness (manifest or an earlier
        // reader); Windows then returns ERROR_ACCESS_DENIED. Sensors do not
        // draw, so keep going instead of failing every later reading.
        let _ = unsafe {
            SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2)
        };
        let low_memory = Handle(
            unsafe { CreateMemoryResourceNotification(LowMemoryResourceNotification) }
                .map_err(|error| format!("CreateMemoryResourceNotification failed: {error}"))?,
        );
        let pdh = PdhSource::new()?;
        let dxgi = DxgiSource::new(options.adapter_index, options.node_index)?;
        let allowlist = options
            .game_allowlist
            .iter()
            .map(|path| path.to_lowercase())
            .collect();
        Ok(Self {
            pdh,
            dxgi,
            low_memory,
            allowlist,
            idle_timeout_seconds: options.idle_timeout_seconds,
            started: Instant::now(),
            sequence: 0,
            previous_budgets: None,
            last_record: None,
            last_error: None,
        })
    }

    pub fn last_record(&self) -> Option<&BenchRecord> {
        self.last_record.as_ref()
    }

    pub fn last_error(&self) -> Option<&str> {
        self.last_error.as_deref()
    }

    pub fn adapter(&self) -> Option<AdapterRecord> {
        Some(self.dxgi.adapter())
    }

    pub fn allowlist_entries(&self) -> usize {
        self.allowlist.len()
    }

    fn sample(&mut self) -> Result<SignalSample, String> {
        self.sequence += 1;
        let pdh = self.pdh.sample()?;
        let dxgi = self.dxgi.sample(self.previous_budgets)?;
        self.previous_budgets = Some(dxgi.budgets);
        let (foreground, foreground_warnings) = foreground::capture(&self.allowlist);
        let memory = memory_sample(&self.low_memory)?;
        let power = power_sample()?;
        let idle_seconds = idle_sample()?;
        let recorded_at_unix_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|error| format!("system clock is before Unix epoch: {error}"))?
            .as_millis() as i64;
        let mut warnings = pdh.warnings;
        warnings.extend(foreground_warnings);
        let record = BenchRecord {
            schema_version: JSONL_SCHEMA_VERSION,
            sequence: self.sequence,
            recorded_at_unix_ms,
            monotonic_ms: self.started.elapsed().as_millis() as u64,
            memory,
            cpu_utilization_basis_points: pdh.cpu_basis_points,
            gpu_utilization_basis_points: pdh.gpu_basis_points,
            gpu_engine_utilization_basis_points: pdh.gpu_engines_basis_points,
            gpu_memory: dxgi.record,
            foreground,
            power,
            idle_seconds,
            idle_timeout_seconds: self.idle_timeout_seconds,
            idle_profile: self.idle_timeout_seconds > 0
                && idle_seconds >= self.idle_timeout_seconds,
            sensor_warnings: warnings,
        };
        let sample = record
            .to_signal_sample()
            .map_err(|error| format!("converted sensor sample is invalid: {error}"))?;
        self.last_record = Some(record);
        self.last_error = None;
        Ok(sample)
    }
}

impl SensorSource for WindowsSensorSource {
    fn next_sample(&mut self) -> Result<Option<SignalSample>, SensorError> {
        match self.sample() {
            Ok(sample) => Ok(Some(sample)),
            Err(error) => {
                eprintln!("resource-engine-bench: Windows sensor capture failed: {error}");
                self.last_error = Some(error);
                Err(SensorError::InvalidData("Windows sensor capture failed"))
            }
        }
    }
}

/// Reads the chosen graphics adapter through DXGI only. It does not change
/// DPI awareness, open PDH queries or create a low-memory handle, so the
/// settings Monitor can call it on every refresh.
pub fn probe_adapter(adapter_index: Option<u32>, node_index: u32) -> Result<AdapterRecord, String> {
    Ok(DxgiSource::new(adapter_index, node_index)?.adapter())
}

/// Physical RAM in use and installed, from the same GlobalMemoryStatusEx
/// call as the memory sensor. Returns `(used_bytes, total_bytes)`.
pub fn physical_memory() -> Result<(u64, u64), String> {
    let mut status = unsafe { std::mem::zeroed::<MEMORYSTATUSEX>() };
    status.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
    unsafe { GlobalMemoryStatusEx(&mut status) }
        .map_err(|error| format!("GlobalMemoryStatusEx failed: {error}"))?;
    Ok((
        status.ullTotalPhys.saturating_sub(status.ullAvailPhys),
        status.ullTotalPhys,
    ))
}

fn memory_sample(low_memory: &Handle) -> Result<MemoryRecord, String> {
    let mut performance = unsafe { std::mem::zeroed::<PERFORMANCE_INFORMATION>() };
    performance.cb = std::mem::size_of::<PERFORMANCE_INFORMATION>() as u32;
    unsafe { GetPerformanceInfo(&mut performance, performance.cb) }
        .map_err(|error| format!("GetPerformanceInfo failed: {error}"))?;
    let mut status = unsafe { std::mem::zeroed::<MEMORYSTATUSEX>() };
    status.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
    unsafe { GlobalMemoryStatusEx(&mut status) }
        .map_err(|error| format!("GlobalMemoryStatusEx failed: {error}"))?;
    let mut low = BOOL::default();
    unsafe { QueryMemoryResourceNotification(low_memory.0, &mut low) }
        .map_err(|error| format!("QueryMemoryResourceNotification failed: {error}"))?;
    let page_size = performance.PageSize;
    Ok(MemoryRecord {
        commit_bytes: pages_to_bytes(performance.CommitTotal, page_size),
        commit_limit_bytes: pages_to_bytes(performance.CommitLimit, page_size),
        available_bytes: pages_to_bytes(performance.PhysicalAvailable, page_size),
        low_memory_event: low.as_bool(),
        global_available_bytes: Some(status.ullAvailPhys),
    })
}

fn power_sample() -> Result<PowerRecord, String> {
    let mut status = SYSTEM_POWER_STATUS::default();
    unsafe { GetSystemPowerStatus(&mut status) }
        .map_err(|error| format!("GetSystemPowerStatus failed: {error}"))?;
    Ok(match status.ACLineStatus {
        0 => PowerRecord::Dc,
        1 => PowerRecord::Ac,
        _ => PowerRecord::Unknown,
    })
}

fn idle_sample() -> Result<u64, String> {
    let mut input = unsafe { std::mem::zeroed::<LASTINPUTINFO>() };
    input.cbSize = std::mem::size_of::<LASTINPUTINFO>() as u32;
    if !unsafe { GetLastInputInfo(&mut input) }.as_bool() {
        return Err("GetLastInputInfo failed".to_string());
    }
    let now = unsafe { GetTickCount64() } as u32;
    Ok(now.wrapping_sub(input.dwTime) as u64 / 1000)
}
