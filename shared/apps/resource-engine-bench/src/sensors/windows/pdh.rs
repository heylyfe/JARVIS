use std::collections::BTreeMap;
use std::mem::size_of;
use std::slice;

use windows::core::PCWSTR;
use windows::Win32::System::Performance::{
    PdhAddEnglishCounterW, PdhCloseQuery, PdhCollectQueryData, PdhGetFormattedCounterArrayW,
    PdhGetFormattedCounterValue, PdhOpenQueryW, PDH_FMT_COUNTERVALUE, PDH_FMT_COUNTERVALUE_ITEM_W,
    PDH_FMT_DOUBLE, PDH_HCOUNTER, PDH_HQUERY, PDH_MORE_DATA,
};

use super::super::group_gpu_engines;

const CPU_PATH: &str = "\\Processor Information(_Total)\\% Processor Utility";
const GPU_PATH: &str = "\\GPU Engine(*)\\Utilization Percentage";

pub struct PdhSample {
    pub cpu_basis_points: Option<u16>,
    pub gpu_basis_points: Option<u16>,
    pub gpu_engines_basis_points: BTreeMap<String, u16>,
    pub warnings: Vec<String>,
}

pub struct PdhSource {
    query: PDH_HQUERY,
    cpu: PDH_HCOUNTER,
    gpu: Option<PDH_HCOUNTER>,
    warnings: Vec<String>,
}

impl PdhSource {
    pub fn new() -> Result<Self, String> {
        let mut source = Self {
            query: PDH_HQUERY::default(),
            cpu: PDH_HCOUNTER::default(),
            gpu: None,
            warnings: Vec::new(),
        };
        let status = unsafe { PdhOpenQueryW(PCWSTR::null(), 0, &mut source.query) };
        if status != 0 {
            return Err(format!("PdhOpenQueryW failed with status {status}"));
        }
        source.cpu = add_counter(source.query, CPU_PATH)?;
        match add_counter(source.query, GPU_PATH) {
            Ok(counter) => source.gpu = Some(counter),
            Err(error) => source.warnings.push(error),
        }
        let status = unsafe { PdhCollectQueryData(source.query) };
        if status != 0 {
            return Err(format!(
                "initial PdhCollectQueryData failed with status {status}"
            ));
        }
        Ok(source)
    }

    pub fn sample(&mut self) -> Result<PdhSample, String> {
        let status = unsafe { PdhCollectQueryData(self.query) };
        if status != 0 {
            return Err(format!("PdhCollectQueryData failed with status {status}"));
        }
        let mut warnings = self.warnings.clone();
        let cpu_basis_points = match format_single(self.cpu) {
            Ok(value) => Some(value),
            Err(error) => {
                warnings.push(error);
                None
            }
        };
        let mut gpu_engines_basis_points = BTreeMap::new();
        let mut gpu_basis_points = None;
        if let Some(counter) = self.gpu {
            match format_array(counter) {
                Ok((engines, skipped)) => {
                    if skipped > 0 {
                        warnings.push(format!(
                            "{skipped} GPU engine counter values were skipped"
                        ));
                    }
                    gpu_basis_points = engines.values().copied().max();
                    gpu_engines_basis_points = engines;
                }
                Err(error) => warnings.push(error),
            }
        }
        Ok(PdhSample {
            cpu_basis_points,
            gpu_basis_points,
            gpu_engines_basis_points,
            warnings,
        })
    }
}

impl Drop for PdhSource {
    fn drop(&mut self) {
        if !self.query.is_invalid() {
            unsafe {
                PdhCloseQuery(self.query);
            }
        }
    }
}

fn add_counter(query: PDH_HQUERY, path: &str) -> Result<PDH_HCOUNTER, String> {
    let wide = wide(path);
    let mut counter = PDH_HCOUNTER::default();
    let status = unsafe { PdhAddEnglishCounterW(query, PCWSTR(wide.as_ptr()), 0, &mut counter) };
    if status != 0 {
        return Err(format!(
            "PdhAddEnglishCounterW failed for {path} with status {status}"
        ));
    }
    Ok(counter)
}

fn format_single(counter: PDH_HCOUNTER) -> Result<u16, String> {
    let mut value = PDH_FMT_COUNTERVALUE::default();
    let status = unsafe { PdhGetFormattedCounterValue(counter, PDH_FMT_DOUBLE, None, &mut value) };
    if status != 0 {
        return Err(format!(
            "PdhGetFormattedCounterValue failed with status {status}"
        ));
    }
    if !counter_status_ok(value.CStatus) {
        return Err(format!("CPU counter status was {}", value.CStatus));
    }
    let double = unsafe { value.Anonymous.doubleValue };
    to_basis_points(double, "CPU")
}

/// PDH_CSTATUS_VALID_DATA (0) and PDH_CSTATUS_NEW_DATA (1) are both usable;
/// a new rate instance is normal for the GPU Engine counter array.
fn counter_status_ok(status: u32) -> bool {
    matches!(status, 0 | 1)
}

fn format_array(counter: PDH_HCOUNTER) -> Result<(BTreeMap<String, u16>, usize), String> {
    let mut buffer_bytes = 0u32;
    let mut item_count = 0u32;
    let status = unsafe {
        PdhGetFormattedCounterArrayW(
            counter,
            PDH_FMT_DOUBLE,
            &mut buffer_bytes,
            &mut item_count,
            None,
        )
    };
    if status == 0 && item_count == 0 {
        return Ok((BTreeMap::new(), 0));
    }
    if status != PDH_MORE_DATA {
        return Err(format!(
            "GPU counter array sizing failed with status {status}"
        ));
    }
    let mut buffer = vec![0u64; (buffer_bytes as usize).div_ceil(size_of::<u64>())];
    let status = unsafe {
        PdhGetFormattedCounterArrayW(
            counter,
            PDH_FMT_DOUBLE,
            &mut buffer_bytes,
            &mut item_count,
            Some(buffer.as_mut_ptr() as *mut PDH_FMT_COUNTERVALUE_ITEM_W),
        )
    };
    if status != 0 {
        return Err(format!(
            "GPU counter array read failed with status {status}"
        ));
    }
    let required = item_count as usize * size_of::<PDH_FMT_COUNTERVALUE_ITEM_W>();
    if required > buffer_bytes as usize || required > buffer.len() * size_of::<u64>() {
        return Err("GPU counter array returned an invalid buffer size".to_string());
    }
    let items = unsafe {
        slice::from_raw_parts(
            buffer.as_ptr() as *const PDH_FMT_COUNTERVALUE_ITEM_W,
            item_count as usize,
        )
    };
    let mut raw = Vec::new();
    let mut skipped = 0usize;
    for item in items {
        if !counter_status_ok(item.FmtValue.CStatus) {
            skipped += 1;
            continue;
        }
        let name = if item.szName.is_null() {
            "<unnamed>".to_string()
        } else {
            match unsafe { PCWSTR(item.szName.0).to_string() } {
                Ok(name) => name,
                Err(_) => {
                    skipped += 1;
                    continue;
                }
            }
        };
        let value = unsafe { item.FmtValue.Anonymous.doubleValue };
        if !value.is_finite() || value < 0.0 {
            skipped += 1;
            continue;
        }
        raw.push((name, value));
    }
    Ok((group_gpu_engines(raw), skipped))
}

fn to_basis_points(value: f64, name: &str) -> Result<u16, String> {
    if !value.is_finite() || value < 0.0 {
        return Err(format!("{name} counter returned invalid value {value}"));
    }
    let scaled = (value * 100.0).round();
    if scaled > u16::MAX as f64 {
        return Err(format!(
            "{name} counter value {value} exceeds recording range"
        ));
    }
    Ok(scaled as u16)
}

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(std::iter::once(0)).collect()
}
