use serde::{Deserialize, Serialize};
#[cfg(target_os = "linux")]
use std::fs;
#[cfg(target_os = "linux")]
use std::process::Command;
use std::sync::OnceLock;

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct ResourceUsage {
    pub peak_rss_bytes_sampled: Option<u64>,
    pub cpu_time_ms_sampled: Option<u64>,
    pub rss_before_bytes: Option<u64>,
    pub rss_after_bytes: Option<u64>,
    pub process_high_water_mark_bytes: Option<u64>,
    pub sample_count: u64,
    pub cpu_tick_hz: Option<u64>,
    pub gpu_utilization_percent: Option<f32>,
    pub gpu_memory_bytes: Option<u64>,
    pub gpu_collection: String,
    pub scope: String,
}

impl ResourceUsage {
    pub fn unavailable(scope: impl Into<String>) -> Self {
        Self {
            gpu_collection: "not_collected".to_string(),
            scope: scope.into(),
            ..Self::default()
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct ProcessSample {
    pub rss_bytes: Option<u64>,
    pub cpu_ticks: Option<u64>,
}

pub(crate) struct ResourceSampler {
    usage: ResourceUsage,
    last_cpu_ticks: Option<u64>,
}

impl ResourceSampler {
    pub(crate) fn new(scope: impl Into<String>) -> Self {
        Self {
            usage: ResourceUsage::unavailable(scope),
            last_cpu_ticks: None,
        }
    }

    pub(crate) fn sample(&mut self, pid: u32) {
        let Some(sample) = sample_process_tree(pid) else {
            return;
        };
        self.usage.sample_count += 1;
        if let Some(rss) = sample.rss_bytes {
            self.usage.peak_rss_bytes_sampled = Some(
                self.usage
                    .peak_rss_bytes_sampled
                    .unwrap_or(0)
                    .max(rss),
            );
            self.usage.rss_after_bytes = Some(rss);
        }
        if let Some(ticks) = sample.cpu_ticks {
            self.last_cpu_ticks = Some(ticks);
            self.usage.cpu_tick_hz = clock_ticks();
        }
    }

    pub(crate) fn finish(mut self) -> ResourceUsage {
        self.usage.cpu_time_ms_sampled = self
            .last_cpu_ticks
            .and_then(|ticks| cpu_ticks_to_ms(ticks));
        self.usage
    }
}

pub(crate) fn sample_process_tree(pid: u32) -> Option<ProcessSample> {
    #[cfg(target_os = "linux")]
    {
        let mut pids = Vec::new();
        collect_children(pid, &mut pids, 0);
        if pids.is_empty() {
            return None;
        }
        let mut rss = 0_u64;
        let mut ticks = 0_u64;
        let mut rss_found = false;
        let mut ticks_found = false;
        for pid in pids {
            if let Some(value) = process_rss(pid) {
                rss += value;
                rss_found = true;
            }
            if let Some(value) = process_cpu_ticks(pid) {
                ticks += value;
                ticks_found = true;
            }
        }
        return Some(ProcessSample {
            rss_bytes: rss_found.then_some(rss),
            cpu_ticks: ticks_found.then_some(ticks),
        });
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = pid;
        None
    }
}

pub(crate) fn process_high_water_mark(pid: u32) -> Option<u64> {
    #[cfg(target_os = "linux")]
    {
        let status = fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
        status_value(&status, "VmHWM:")
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = pid;
        None
    }
}

pub(crate) fn cpu_ticks_to_ms(ticks: u64) -> Option<u64> {
    let hz = clock_ticks()?;
    Some(((u128::from(ticks) * 1000) / u128::from(hz)) as u64)
}

pub(crate) fn clock_ticks() -> Option<u64> {
    static TICKS: OnceLock<Option<u64>> = OnceLock::new();
    *TICKS.get_or_init(|| {
        #[cfg(target_os = "linux")]
        {
            let output = Command::new("getconf").arg("CLK_TCK").output().ok()?;
            if !output.status.success() {
                return None;
            }
            String::from_utf8(output.stdout).ok()?.trim().parse().ok()
        }
        #[cfg(not(target_os = "linux"))]
        {
            None
        }
    })
}

#[cfg(target_os = "linux")]
fn collect_children(pid: u32, output: &mut Vec<u32>, depth: usize) {
    if depth > 16 || output.contains(&pid) {
        return;
    }
    output.push(pid);
    let Ok(children) = fs::read_to_string(format!("/proc/{pid}/task/{pid}/children")) else {
        return;
    };
    for child in children.split_whitespace().filter_map(|value| value.parse().ok()) {
        collect_children(child, output, depth + 1);
    }
}

#[cfg(target_os = "linux")]
fn process_rss(pid: u32) -> Option<u64> {
    let status = fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
    status_value(&status, "VmRSS:")
}

#[cfg(target_os = "linux")]
fn status_value(status: &str, key: &str) -> Option<u64> {
    let line = status.lines().find(|line| line.starts_with(key))?;
    let value = line[key.len()..].trim().split_whitespace().next()?;
    let kb = value.parse::<u64>().ok()?;
    Some(kb.saturating_mul(1024))
}

#[cfg(target_os = "linux")]
fn process_cpu_ticks(pid: u32) -> Option<u64> {
    let stat = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let closing = stat.rfind(')')?;
    let fields: Vec<&str> = stat[closing + 1..].split_whitespace().collect();
    let user = fields.get(11)?.parse::<u64>().ok()?;
    let system = fields.get(12)?.parse::<u64>().ok()?;
    Some(user.saturating_add(system))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn linux_status_parser_uses_bytes() {
        #[cfg(target_os = "linux")]
        {
            let status = "Name:\ttest\nVmRSS:\t 12 kB\nVmHWM:\t 20 kB\n";
            assert_eq!(status_value(status, "VmRSS:"), Some(12_288));
            assert_eq!(status_value(status, "VmHWM:"), Some(20_480));
        }
    }

    #[test]
    fn unavailable_gpu_is_explicit() {
        let usage = ResourceUsage::unavailable("test");
        assert_eq!(usage.gpu_collection, "not_collected");
        assert_eq!(usage.gpu_utilization_percent, None);
    }
}
