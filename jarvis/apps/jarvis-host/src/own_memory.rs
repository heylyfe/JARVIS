//! JARVIS's own models must not look like other programs taking memory.
//!
//! Loading LFM and Pocket TTS costs about 2 to 3 GB. On a 16 GB PC with 3 GB
//! free that alone crossed Resource Engine's low-memory line, so the models
//! were unloaded, the memory came back, and they loaded again. What the
//! engines JARVIS started hold now counts as free. Very low memory does not.

use resource_engine::{MemorySignal, SensorError, SensorSource, SignalSample, GIB, MIB};
use std::sync::{Arc, Mutex};

/// Under this much free memory, or over this much committed, the PC is out of
/// memory whoever holds it.
const FLOOR_BYTES: u64 = 512 * MIB;
const FLOOR_COMMIT_PERCENT: u64 = 95;

/// Bytes in RAM and bytes committed.
type Held = (u64, u64);

/// The memory as the sensors saw it last.
#[derive(Clone, Default)]
pub struct SeenMemory(Arc<Mutex<Option<MemorySignal>>>);

impl SeenMemory {
    pub(crate) fn describe(&self) -> Option<String> {
        let memory = (*self.0.lock().ok()?)?;
        Some(format!(
            "{:.1} GB free, {}% committed",
            memory.available_bytes as f64 / GIB as f64,
            memory.commit_bytes.saturating_mul(100) / memory.commit_limit_bytes.max(1)
        ))
    }
}

/// Sensors that leave out what JARVIS's own engines hold.
pub struct OwnEngines<S, H> {
    sensors: S,
    held: H,
    seen: SeenMemory,
}

impl<S: SensorSource, H: FnMut() -> Held> OwnEngines<S, H> {
    pub fn new(sensors: S, held: H) -> Self {
        Self {
            sensors,
            held,
            seen: SeenMemory::default(),
        }
    }

    pub fn seen(&self) -> SeenMemory {
        self.seen.clone()
    }
}

impl<S: SensorSource, H: FnMut() -> Held> SensorSource for OwnEngines<S, H> {
    fn next_sample(&mut self) -> Result<Option<SignalSample>, SensorError> {
        let Some(mut sample) = self.sensors.next_sample()? else {
            return Ok(None);
        };
        if let Ok(mut seen) = self.seen.0.lock() {
            *seen = Some(sample.memory);
        }
        sample.memory = without(sample.memory, (self.held)());
        Ok(Some(sample))
    }
}

fn without(mut memory: MemorySignal, (resident, committed): Held) -> MemorySignal {
    let full = memory.commit_bytes.saturating_mul(100)
        >= memory
            .commit_limit_bytes
            .saturating_mul(FLOOR_COMMIT_PERCENT);
    if memory.low_memory_event || memory.available_bytes < FLOOR_BYTES || full {
        return memory;
    }
    memory.available_bytes = memory.available_bytes.saturating_add(resident);
    memory.commit_bytes = memory.commit_bytes.saturating_sub(committed);
    memory
}

/// What the programs among `engines` that this process started hold now, and
/// what they started themselves. Echo's model, and apps JARVIS opened for the
/// person, are not among them.
#[cfg(windows)]
pub fn engines_memory(engines: &[std::path::PathBuf]) -> (u64, u64) {
    let names: Vec<String> = engines
        .iter()
        .filter_map(|path| Some(path.file_name()?.to_string_lossy().to_lowercase()))
        .collect();
    ours(&processes(), std::process::id(), &names)
        .into_iter()
        .filter_map(process_memory)
        .fold((0, 0), |sum, one| (sum.0 + one.0, sum.1 + one.1))
}

/// (id, parent id, lower-case program name)
#[cfg_attr(not(windows), allow(dead_code))]
fn ours(processes: &[(u32, u32, String)], host: u32, names: &[String]) -> Vec<u32> {
    let mut found: Vec<u32> = processes
        .iter()
        .filter(|(_, parent, name)| *parent == host && names.contains(name))
        .map(|(id, _, _)| *id)
        .collect();
    let mut next = 0;
    while let Some(&parent) = found.get(next) {
        for (id, of, _) in processes {
            if *of == parent && !found.contains(id) {
                found.push(*id);
            }
        }
        next += 1;
    }
    found
}

#[cfg(windows)]
#[allow(unsafe_code)]
fn processes() -> Vec<(u32, u32, String)> {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };
    let mut all = Vec::new();
    // SAFETY: the entry has its size set, and the snapshot is closed here.
    unsafe {
        let Ok(snapshot) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
            return all;
        };
        let mut entry = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..PROCESSENTRY32W::default()
        };
        let mut more = Process32FirstW(snapshot, &mut entry).is_ok();
        while more {
            let name = entry.szExeFile.split(|unit| *unit == 0).next();
            all.push((
                entry.th32ProcessID,
                entry.th32ParentProcessID,
                String::from_utf16_lossy(name.unwrap_or_default()).to_lowercase(),
            ));
            more = Process32NextW(snapshot, &mut entry).is_ok();
        }
        let _ = CloseHandle(snapshot);
    }
    all
}

#[cfg(windows)]
#[allow(unsafe_code)]
fn process_memory(id: u32) -> Option<Held> {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::ProcessStatus::{
        GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX,
    };
    use windows::Win32::System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
    // SAFETY: the counters are as large as the size given, and the handle is
    // closed here.
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, id).ok()?;
        let mut counters = PROCESS_MEMORY_COUNTERS_EX::default();
        let read = GetProcessMemoryInfo(
            process,
            (&mut counters as *mut PROCESS_MEMORY_COUNTERS_EX).cast::<PROCESS_MEMORY_COUNTERS>(),
            std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32,
        );
        let _ = CloseHandle(process);
        read.ok()?;
        Some((counters.WorkingSetSize as u64, counters.PrivateUsage as u64))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use resource_engine::{
        FakeSensorSource, ForegroundSignal, GpuMemorySignal, PolicyConfig, PolicyEngine,
        PolicyState, PowerSignal,
    };
    use std::time::Duration;

    fn memory(available: u64, commit: u64) -> MemorySignal {
        MemorySignal {
            commit_bytes: commit,
            commit_limit_bytes: 36 * GIB,
            available_bytes: available,
            low_memory_event: false,
        }
    }

    fn states(available: u64, held: Held) -> Vec<PolicyState> {
        let samples = (0..10).map(|second| SignalSample {
            at: Duration::from_secs(second),
            memory: memory(available, 26 * GIB),
            cpu_utilization: None,
            gpu_utilization: None,
            gpu_memory: GpuMemorySignal {
                local_usage_bytes: None,
                local_budget_bytes: None,
                non_local_usage_bytes: None,
                non_local_budget_bytes: None,
                budget_changed: false,
            },
            foreground: ForegroundSignal::NoGameEvidence,
            power: PowerSignal::Ac,
            idle_profile: false,
        });
        let samples: Vec<_> = samples.collect();
        let mut sensors = OwnEngines::new(FakeSensorSource::new(samples), move || held);
        let mut engine = PolicyEngine::new(PolicyConfig::default()).unwrap();
        std::iter::from_fn(|| engine.step(&mut sensors, None).unwrap())
            .map(|output| output.state)
            .collect()
    }

    #[test]
    fn its_own_models_do_not_put_the_pc_under_pressure() {
        // 3 GB were free before 2 GB of models.
        let left = GIB;
        assert_eq!(states(left, (0, 0)).last(), Some(&PolicyState::Pressure));
        assert!(states(left, (2 * GIB, 2 * GIB))
            .iter()
            .all(|state| *state == PolicyState::Normal));
        // Others took the memory.
        assert_eq!(
            states(GIB, (512 * MIB, GIB)).last(),
            Some(&PolicyState::Pressure)
        );
    }

    #[test]
    fn a_pc_out_of_memory_counts_the_models_too() {
        let held = (2 * GIB, 2 * GIB);
        for out in [
            memory(256 * MIB, 26 * GIB),
            memory(4 * GIB, 35 * GIB),
            MemorySignal {
                low_memory_event: true,
                ..memory(4 * GIB, 26 * GIB)
            },
        ] {
            assert_eq!(without(out, held), out);
        }
    }

    #[test]
    fn only_the_engines_this_host_started_are_its_own() {
        let process = |id, parent, name: &str| (id, parent, name.to_string());
        let all = [
            process(10, 1, "llama-server.exe"),
            process(20, 5, "llama-server.exe"),
            process(11, 1, "brave.exe"),
            process(30, 10, "helper.exe"),
        ];
        assert_eq!(ours(&all, 1, &["llama-server.exe".to_string()]), [10, 30]);
    }

    #[cfg(windows)]
    #[test]
    fn a_running_process_holds_memory() {
        let (resident, committed) = process_memory(std::process::id()).unwrap();
        assert!(resident > 0 && committed > 0);
        assert!(processes().iter().any(|(id, ..)| *id == std::process::id()));
    }
}
