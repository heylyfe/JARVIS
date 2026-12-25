#[cfg(target_os = "linux")]
use std::fs;
use std::time::Duration;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ProcessMemory {
    pub resident_bytes: Option<u64>,
    pub peak_resident_bytes: Option<u64>,
    pub private_resident_bytes: Option<u64>,
    pub shared_resident_bytes: Option<u64>,
    pub private_commit_bytes: Option<u64>,
    pub virtual_bytes: Option<u64>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ProcessCpuTime {
    pub user: Duration,
    pub kernel: Duration,
}

impl ProcessCpuTime {
    pub fn total(self) -> Duration {
        self.user.saturating_add(self.kernel)
    }
}

pub fn current_process_memory() -> ProcessMemory {
    process_memory(std::process::id())
}

pub fn process_memory(pid: u32) -> ProcessMemory {
    platform_memory(pid)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GpuMemory {
    pub dedicated_bytes: u64,
    pub shared_bytes: u64,
}

/// Graphics memory of one process, from the counters Task Manager shows.
/// None when it cannot be measured, and always off Windows.
pub fn process_gpu_memory(pid: u32) -> Option<GpuMemory> {
    platform_gpu_memory(pid)
}

/// One process with dedicated graphics memory, as the GPU counters report it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GpuProcess {
    pub name: Option<String>,
    pub pid: u32,
    pub dedicated_bytes: u64,
}

/// The process using the most dedicated GPU memory. None when it cannot be
/// measured, and always off Windows. The name is None when Windows refuses
/// to open that process; the pid and bytes still come from the counters.
pub fn top_gpu_process() -> Option<GpuProcess> {
    platform_top_gpu_process()
}

/// Reads `pid_1234_luid_...` from a GPU Process Memory counter instance name.
#[cfg_attr(not(windows), allow(dead_code))]
fn gpu_instance_pid(instance: &str) -> Option<u32> {
    let rest = instance.strip_prefix("pid_")?;
    let digits = rest.split('_').next()?;
    digits.parse::<u32>().ok().filter(|pid| *pid > 0)
}

pub fn process_cpu_time(pid: u32) -> Option<ProcessCpuTime> {
    platform_cpu_time(pid)
}

#[cfg(target_os = "linux")]
fn platform_memory(pid: u32) -> ProcessMemory {
    let mut memory = fs::read_to_string(format!("/proc/{pid}/status"))
        .ok()
        .map(|status| parse_linux_status(&status))
        .unwrap_or_default();
    let mut totals = fs::read_to_string(format!("/proc/{pid}/smaps_rollup"))
        .ok()
        .map(|smaps| parse_linux_smaps(&smaps))
        .unwrap_or_default();
    if totals.resident_bytes.is_none()
        || totals.private_resident_bytes.is_none()
        || totals.shared_resident_bytes.is_none()
    {
        if let Ok(smaps) = fs::read_to_string(format!("/proc/{pid}/smaps")) {
            let full = parse_linux_smaps(&smaps);
            if full.resident_bytes.is_some() {
                totals.resident_bytes = full.resident_bytes;
            }
            if full.private_resident_bytes.is_some() {
                totals.private_resident_bytes = full.private_resident_bytes;
            }
            if full.shared_resident_bytes.is_some() {
                totals.shared_resident_bytes = full.shared_resident_bytes;
            }
        }
    }
    if totals.resident_bytes.is_some() {
        memory.resident_bytes = totals.resident_bytes;
    }
    memory.private_resident_bytes = totals.private_resident_bytes;
    memory.shared_resident_bytes = totals.shared_resident_bytes;
    memory
}

#[cfg(target_os = "linux")]
pub fn parse_linux_status(status: &str) -> ProcessMemory {
    let mut memory = ProcessMemory::default();
    for (key, value) in linux_kb_fields(status) {
        match key {
            "VmRSS:" => memory.resident_bytes = Some(value),
            "VmHWM:" => memory.peak_resident_bytes = Some(value),
            "VmSize:" => memory.virtual_bytes = Some(value),
            _ => {}
        }
    }
    memory
}

#[cfg(target_os = "linux")]
#[derive(Default)]
struct LinuxSmapsTotals {
    resident_bytes: Option<u64>,
    private_resident_bytes: Option<u64>,
    shared_resident_bytes: Option<u64>,
}

#[cfg(target_os = "linux")]
fn parse_linux_smaps(smaps: &str) -> LinuxSmapsTotals {
    const RSS: usize = 0;
    const PRIVATE_CLEAN: usize = 1;
    const PRIVATE_DIRTY: usize = 2;
    const SHARED_CLEAN: usize = 3;
    const SHARED_DIRTY: usize = 4;

    let mut mappings = 0_u64;
    let mut counts = [0_u64; 5];
    let mut sums = [0_u64; 5];
    for line in smaps.lines() {
        if is_linux_smaps_header(line) {
            mappings = mappings.saturating_add(1);
            continue;
        }
        for (key, value) in linux_kb_fields(line) {
            let index = match key {
                "Rss:" => RSS,
                "Private_Clean:" => PRIVATE_CLEAN,
                "Private_Dirty:" => PRIVATE_DIRTY,
                "Shared_Clean:" => SHARED_CLEAN,
                "Shared_Dirty:" => SHARED_DIRTY,
                _ => continue,
            };
            counts[index] = counts[index].saturating_add(1);
            sums[index] = sums[index].saturating_add(value);
        }
    }
    let measurement = |index: usize| {
        (mappings > 0 && counts[index] == mappings).then_some(sums[index])
    };
    let pair = |first: usize, second: usize| match (measurement(first), measurement(second)) {
        (Some(first), Some(second)) => Some(first.saturating_add(second)),
        _ => None,
    };
    LinuxSmapsTotals {
        resident_bytes: measurement(RSS),
        private_resident_bytes: pair(PRIVATE_CLEAN, PRIVATE_DIRTY),
        shared_resident_bytes: pair(SHARED_CLEAN, SHARED_DIRTY),
    }
}

#[cfg(target_os = "linux")]
fn is_linux_smaps_header(line: &str) -> bool {
    let Some(key) = line.split_whitespace().next() else {
        return false;
    };
    let Some((start, end)) = key.split_once('-') else {
        return false;
    };
    !start.is_empty()
        && !end.is_empty()
        && start.chars().all(|character| character.is_ascii_hexdigit())
        && end.chars().all(|character| character.is_ascii_hexdigit())
}

#[cfg(target_os = "linux")]
fn linux_kb_fields(text: &str) -> impl Iterator<Item = (&str, u64)> {
    text.lines().filter_map(|line| {
        let mut fields = line.split_whitespace();
        let key = fields.next()?;
        let value = fields.next()?.parse::<u64>().ok()?.saturating_mul(1024);
        (fields.next() == Some("kB")).then_some((key, value))
    })
}

#[cfg(target_os = "linux")]
fn platform_cpu_time(pid: u32) -> Option<ProcessCpuTime> {
    use std::sync::OnceLock;

    extern "C" {
        fn sysconf(name: i32) -> i64;
    }

    static TICKS_PER_SECOND: OnceLock<u64> = OnceLock::new();
    let stat = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let closing_paren = stat.rfind(')')?;
    let fields = stat
        .get(closing_paren + 1..)?
        .split_whitespace()
        .collect::<Vec<_>>();
    let user_ticks = fields.get(11)?.parse::<u64>().ok()?;
    let kernel_ticks = fields.get(12)?.parse::<u64>().ok()?;
    let ticks_per_second = *TICKS_PER_SECOND.get_or_init(|| {
        let value = unsafe { sysconf(2) };
        u64::try_from(value)
            .ok()
            .filter(|value| *value > 0)
            .unwrap_or(100)
    });
    Some(ProcessCpuTime {
        user: ticks_duration(user_ticks, ticks_per_second),
        kernel: ticks_duration(kernel_ticks, ticks_per_second),
    })
}

#[cfg(target_os = "linux")]
fn ticks_duration(ticks: u64, ticks_per_second: u64) -> Duration {
    Duration::from_secs(ticks / ticks_per_second)
        + Duration::from_nanos(
            (ticks % ticks_per_second).saturating_mul(1_000_000_000) / ticks_per_second,
        )
}

pub fn windows_memory(
    working_set: u64,
    peak_working_set: u64,
    private_usage: u64,
) -> ProcessMemory {
    ProcessMemory {
        resident_bytes: Some(working_set),
        peak_resident_bytes: Some(peak_working_set),
        private_resident_bytes: None,
        shared_resident_bytes: None,
        private_commit_bytes: Some(private_usage),
        virtual_bytes: None,
    }
}

#[cfg(windows)]
fn platform_memory(pid: u32) -> ProcessMemory {
    use std::{ffi::c_void, mem::size_of};

    #[allow(dead_code)]
    #[repr(C)]
    struct ProcessMemoryCountersEx {
        cb: u32,
        page_fault_count: u32,
        peak_working_set_size: usize,
        working_set_size: usize,
        quota_peak_paged_pool_usage: usize,
        quota_paged_pool_usage: usize,
        quota_peak_non_paged_pool_usage: usize,
        quota_non_paged_pool_usage: usize,
        pagefile_usage: usize,
        peak_pagefile_usage: usize,
        private_usage: usize,
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn OpenProcess(access: u32, inherit: i32, pid: u32) -> *mut c_void;
        fn CloseHandle(handle: *mut c_void) -> i32;
    }

    #[link(name = "psapi")]
    extern "system" {
        fn GetProcessMemoryInfo(
            process: *mut c_void,
            counters: *mut ProcessMemoryCountersEx,
            size: u32,
        ) -> i32;
    }

    unsafe {
        let handle = OpenProcess(0x1000, 0, pid);
        if handle.is_null() {
            return ProcessMemory::default();
        }
        let mut counters = ProcessMemoryCountersEx {
            cb: size_of::<ProcessMemoryCountersEx>() as u32,
            page_fault_count: 0,
            peak_working_set_size: 0,
            working_set_size: 0,
            quota_peak_paged_pool_usage: 0,
            quota_paged_pool_usage: 0,
            quota_peak_non_paged_pool_usage: 0,
            quota_non_paged_pool_usage: 0,
            pagefile_usage: 0,
            peak_pagefile_usage: 0,
            private_usage: 0,
        };
        let ok = GetProcessMemoryInfo(
            handle,
            &mut counters,
            size_of::<ProcessMemoryCountersEx>() as u32,
        );
        CloseHandle(handle);
        if ok == 0 {
            return ProcessMemory::default();
        }
        windows_memory(
            counters.working_set_size as u64,
            counters.peak_working_set_size as u64,
            counters.private_usage as u64,
        )
    }
}

#[cfg(windows)]
fn platform_gpu_memory(pid: u32) -> Option<GpuMemory> {
    use std::{ffi::c_void, mem::size_of, ptr::null_mut};

    const PDH_MORE_DATA: u32 = 0x8000_07D2;
    const PDH_FMT_LARGE: u32 = 0x0000_0400;

    #[repr(C)]
    struct CounterItem {
        name: *const u16,
        status: u32,
        // A union of 8-byte values in the header, so it sits on 8 bytes.
        value: i64,
    }

    #[link(name = "pdh")]
    extern "system" {
        fn PdhOpenQueryW(source: *const u16, user: usize, query: *mut *mut c_void) -> u32;
        fn PdhAddEnglishCounterW(
            query: *mut c_void,
            path: *const u16,
            user: usize,
            counter: *mut *mut c_void,
        ) -> u32;
        fn PdhCollectQueryData(query: *mut c_void) -> u32;
        fn PdhGetFormattedCounterArrayW(
            counter: *mut c_void,
            format: u32,
            bytes: *mut u32,
            items: *mut u32,
            buffer: *mut CounterItem,
        ) -> u32;
        fn PdhCloseQuery(query: *mut c_void) -> u32;
    }

    struct Query(*mut c_void);
    impl Drop for Query {
        fn drop(&mut self) {
            // SAFETY: opened below and closed once.
            unsafe { PdhCloseQuery(self.0) };
        }
    }

    /// The sum over the graphics cards of this process, None if it has no row.
    unsafe fn sum(counter: *mut c_void, owner: &str) -> Option<u64> {
        let (mut bytes, mut count) = (0, 0);
        let status = PdhGetFormattedCounterArrayW(
            counter,
            PDH_FMT_LARGE,
            &mut bytes,
            &mut count,
            null_mut(),
        );
        if status != PDH_MORE_DATA {
            return None;
        }
        let mut buffer = vec![0u64; (bytes as usize).div_ceil(size_of::<u64>())];
        let items = buffer.as_mut_ptr().cast::<CounterItem>();
        if PdhGetFormattedCounterArrayW(counter, PDH_FMT_LARGE, &mut bytes, &mut count, items) != 0
            || count as usize * size_of::<CounterItem>() > buffer.len() * size_of::<u64>()
        {
            return None;
        }
        let mut total = None;
        for item in std::slice::from_raw_parts(items, count as usize) {
            if item.name.is_null() {
                continue;
            }
            let length = (0..512).take_while(|&at| *item.name.add(at) != 0).count();
            let name = String::from_utf16_lossy(std::slice::from_raw_parts(item.name, length));
            if name.starts_with(owner) {
                if item.status > 1 {
                    return None;
                }
                total = Some(total.unwrap_or(0) + u64::try_from(item.value).ok()?);
            }
        }
        total
    }

    let wide = |text: &str| text.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let owner = format!("pid_{pid}_");
    // SAFETY: every pointer is to a live local, each status is checked, and the
    // buffer has the size PDH asked for and the alignment of its items.
    unsafe {
        let mut query = null_mut();
        if PdhOpenQueryW(null_mut(), 0, &mut query) != 0 {
            return None;
        }
        let query = Query(query);
        let mut counters = [null_mut(); 2];
        for (counter, kind) in counters.iter_mut().zip(["Dedicated Usage", "Shared Usage"]) {
            let path = wide(&format!("\\GPU Process Memory(*)\\{kind}"));
            if PdhAddEnglishCounterW(query.0, path.as_ptr(), 0, counter) != 0 {
                return None;
            }
        }
        if PdhCollectQueryData(query.0) != 0 {
            return None;
        }
        Some(GpuMemory {
            dedicated_bytes: sum(counters[0], &owner)?,
            shared_bytes: sum(counters[1], &owner)?,
        })
    }
}

#[cfg(not(windows))]
fn platform_gpu_memory(_pid: u32) -> Option<GpuMemory> {
    None
}

#[cfg(windows)]
fn platform_top_gpu_process() -> Option<GpuProcess> {
    use std::collections::BTreeMap;
    use std::{ffi::c_void, mem::size_of, ptr::null_mut};

    const PDH_MORE_DATA: u32 = 0x8000_07D2;
    const PDH_FMT_LARGE: u32 = 0x0000_0400;

    #[repr(C)]
    struct CounterItem {
        name: *const u16,
        status: u32,
        value: i64,
    }

    #[link(name = "pdh")]
    extern "system" {
        fn PdhOpenQueryW(source: *const u16, user: usize, query: *mut *mut c_void) -> u32;
        fn PdhAddEnglishCounterW(
            query: *mut c_void,
            path: *const u16,
            user: usize,
            counter: *mut *mut c_void,
        ) -> u32;
        fn PdhCollectQueryData(query: *mut c_void) -> u32;
        fn PdhGetFormattedCounterArrayW(
            counter: *mut c_void,
            format: u32,
            bytes: *mut u32,
            items: *mut u32,
            buffer: *mut CounterItem,
        ) -> u32;
        fn PdhCloseQuery(query: *mut c_void) -> u32;
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn OpenProcess(access: u32, inherit: i32, pid: u32) -> *mut c_void;
        fn CloseHandle(handle: *mut c_void) -> i32;
        fn QueryFullProcessImageNameW(
            process: *mut c_void,
            flags: u32,
            buffer: *mut u16,
            size: *mut u32,
        ) -> i32;
    }

    struct Query(*mut c_void);
    impl Drop for Query {
        fn drop(&mut self) {
            // SAFETY: opened below and closed once.
            let _ = unsafe { PdhCloseQuery(self.0) };
        }
    }

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain([0]).collect()
    }

    unsafe fn process_name(pid: u32) -> Option<String> {
        const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() {
            return None;
        }
        let mut buffer = [0u16; 512];
        let mut size = buffer.len() as u32;
        let ok = QueryFullProcessImageNameW(handle, 0, buffer.as_mut_ptr(), &mut size);
        CloseHandle(handle);
        if ok == 0 || size == 0 {
            return None;
        }
        let path = String::from_utf16_lossy(&buffer[..size as usize]);
        Some(path.rsplit('\\').next()?.to_string())
    }

    // SAFETY: every pointer is to a live local, each status is checked, and the
    // buffer has the size PDH asked for and the alignment of its items.
    unsafe {
        let mut query = null_mut();
        if PdhOpenQueryW(null_mut(), 0, &mut query) != 0 {
            return None;
        }
        let query = Query(query);
        let mut counter = null_mut();
        let path = wide("\\GPU Process Memory(*)\\Dedicated Usage");
        if PdhAddEnglishCounterW(query.0, path.as_ptr(), 0, &mut counter) != 0 {
            return None;
        }
        if PdhCollectQueryData(query.0) != 0 {
            return None;
        }
        let (mut bytes, mut count) = (0, 0);
        let status = PdhGetFormattedCounterArrayW(
            counter,
            PDH_FMT_LARGE,
            &mut bytes,
            &mut count,
            null_mut(),
        );
        if status != PDH_MORE_DATA {
            return None;
        }
        let mut buffer = vec![0u64; (bytes as usize).div_ceil(size_of::<u64>())];
        let items = buffer.as_mut_ptr().cast::<CounterItem>();
        if PdhGetFormattedCounterArrayW(
            counter,
            PDH_FMT_LARGE,
            &mut bytes,
            &mut count,
            items,
        ) != 0
            || count as usize * size_of::<CounterItem>() > buffer.len() * size_of::<u64>()
        {
            return None;
        }
        let mut per_pid: BTreeMap<u32, u64> = BTreeMap::new();
        for item in std::slice::from_raw_parts(items, count as usize) {
            if item.name.is_null() || item.status > 1 || item.value < 0 {
                continue;
            }
            let length = (0..512).take_while(|&at| *item.name.add(at) != 0).count();
            let instance =
                String::from_utf16_lossy(std::slice::from_raw_parts(item.name, length));
            let Some(pid) = gpu_instance_pid(&instance) else {
                continue;
            };
            let value = item.value as u64;
            if value > 0 {
                *per_pid.entry(pid).or_insert(0) += value;
            }
        }
        let (pid, dedicated_bytes) = per_pid
            .into_iter()
            .max_by_key(|(_, bytes)| *bytes)
            .filter(|(_, bytes)| *bytes > 0)?;
        Some(GpuProcess {
            name: process_name(pid),
            pid,
            dedicated_bytes,
        })
    }
}

#[cfg(not(windows))]
fn platform_top_gpu_process() -> Option<GpuProcess> {
    None
}

#[cfg(windows)]
fn platform_cpu_time(pid: u32) -> Option<ProcessCpuTime> {
    use std::ffi::c_void;

    #[repr(C)]
    struct FileTime {
        low: u32,
        high: u32,
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn OpenProcess(access: u32, inherit: i32, pid: u32) -> *mut c_void;
        fn CloseHandle(handle: *mut c_void) -> i32;
        fn GetProcessTimes(
            process: *mut c_void,
            created: *mut FileTime,
            exited: *mut FileTime,
            kernel: *mut FileTime,
            user: *mut FileTime,
        ) -> i32;
    }

    fn duration(time: FileTime) -> Duration {
        let ticks = ((time.high as u64) << 32) | time.low as u64;
        Duration::from_nanos(ticks.saturating_mul(100))
    }

    unsafe {
        let handle = OpenProcess(0x1000, 0, pid);
        if handle.is_null() {
            return None;
        }
        let mut created = FileTime { low: 0, high: 0 };
        let mut exited = FileTime { low: 0, high: 0 };
        let mut kernel = FileTime { low: 0, high: 0 };
        let mut user = FileTime { low: 0, high: 0 };
        let ok = GetProcessTimes(handle, &mut created, &mut exited, &mut kernel, &mut user);
        CloseHandle(handle);
        (ok != 0).then(|| ProcessCpuTime {
            user: duration(user),
            kernel: duration(kernel),
        })
    }
}

#[cfg(not(any(target_os = "linux", windows)))]
fn platform_memory(_pid: u32) -> ProcessMemory {
    ProcessMemory::default()
}

#[cfg(not(any(target_os = "linux", windows)))]
fn platform_cpu_time(_pid: u32) -> Option<ProcessCpuTime> {
    None
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    #[test]
    fn smaps_separates_private_shared_resident_and_virtual_measurements() {
        let status = parse_linux_status(
            "VmSize:\t 900 kB\nVmRSS:\t 100 kB\nVmHWM:\t 120 kB\nRssAnon:\t 90 kB\n",
        );
        assert_eq!(status.resident_bytes, Some(100 * 1024));
        assert_eq!(status.virtual_bytes, Some(900 * 1024));
        assert_eq!(status.private_resident_bytes, None);

        let totals = parse_linux_smaps(
            "00400000-00452000 r--p 00000000 00:00 0 [rollup]\nRss: 100 kB\nPrivate_Clean: 20 kB\nPrivate_Dirty: 30 kB\nShared_Clean: 10 kB\nShared_Dirty: 40 kB\nAnonymous: 90 kB\n",
        );
        assert_eq!(totals.resident_bytes, Some(100 * 1024));
        assert_eq!(totals.private_resident_bytes, Some(50 * 1024));
        assert_eq!(totals.shared_resident_bytes, Some(50 * 1024));
        assert_ne!(totals.private_resident_bytes, Some(90 * 1024));
    }

    #[test]
    fn full_smaps_is_summed_and_missing_split_stays_unavailable() {
        let totals = parse_linux_smaps(
            "00400000-00401000 r--p 00000000 00:00 0\nRss: 10 kB\nPrivate_Clean: 1 kB\nPrivate_Dirty: 2 kB\nShared_Clean: 3 kB\nShared_Dirty: 4 kB\n\n00401000-00402000 rw-p 00000000 00:00 0\nRss: 20 kB\nPrivate_Clean: 5 kB\nPrivate_Dirty: 6 kB\nShared_Clean: 7 kB\nShared_Dirty: 8 kB\n",
        );
        assert_eq!(totals.resident_bytes, Some(30 * 1024));
        assert_eq!(totals.private_resident_bytes, Some(14 * 1024));
        assert_eq!(totals.shared_resident_bytes, Some(22 * 1024));

        let missing = parse_linux_smaps(
            "00400000-00401000 r--p 00000000 00:00 0\nRss: 10 kB\nAnonymous: 10 kB\n",
        );
        assert_eq!(missing.resident_bytes, Some(10 * 1024));
        assert_eq!(missing.private_resident_bytes, None);
        assert_eq!(missing.shared_resident_bytes, None);

        let partial = parse_linux_smaps(
            "00400000-00401000 r--p 00000000 00:00 0\nRss: 10 kB\nPrivate_Clean: 4 kB\nPrivate_Dirty: 6 kB\nShared_Clean: 2 kB\n\n00401000-00402000 rw-p 00000000 00:00 0\nRss: 20 kB\nPrivate_Clean: 8 kB\nPrivate_Dirty: 12 kB\nShared_Clean: 4 kB\nShared_Dirty: 4 kB\n",
        );
        assert_eq!(partial.resident_bytes, Some(30 * 1024));
        assert_eq!(partial.private_resident_bytes, Some(30 * 1024));
        assert_eq!(partial.shared_resident_bytes, None);
    }
}

#[cfg(test)]
mod gpu_tests {
    use super::*;

    #[test]
    fn gpu_instance_pid_reads_the_counter_instance_name() {
        assert_eq!(
            gpu_instance_pid("pid_4242_luid_0x00000000_0x00012345_phys_0"),
            Some(4242)
        );
        assert_eq!(gpu_instance_pid("pid_0_luid_0x0"), None);
        assert_eq!(gpu_instance_pid("pid__luid"), None);
        assert_eq!(gpu_instance_pid("not_a_gpu_row"), None);
    }
}
