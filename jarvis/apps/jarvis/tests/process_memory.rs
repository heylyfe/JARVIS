#[cfg(target_os = "linux")]
use jarvis_core::diagnostics::parse_linux_status;
use jarvis_core::diagnostics::windows_memory;

#[cfg(target_os = "linux")]
const STATUS: &str = "Name:\tllama-server\nVmPeak:\t 3000000 kB\nVmSize:\t 2900000 kB\nVmHWM:\t 1300000 kB\nVmRSS:\t 1200000 kB\nRssAnon:\t  200000 kB\nRssFile:\t  999000 kB\nRssShmem:\t    1000 kB\nThreads:\t8\n";

#[cfg(target_os = "linux")]
#[test]
fn linux_status_keeps_resident_and_private_split_distinct() {
    let memory = parse_linux_status(STATUS);
    assert_eq!(memory.resident_bytes, Some(1_200_000 * 1024));
    assert_eq!(memory.peak_resident_bytes, Some(1_300_000 * 1024));
    assert_eq!(memory.virtual_bytes, Some(2_900_000 * 1024));
    assert_eq!(memory.private_resident_bytes, None);
    assert_eq!(memory.shared_resident_bytes, None);
    assert_eq!(memory.private_commit_bytes, None);
}

#[cfg(target_os = "linux")]
#[test]
fn linux_status_alone_does_not_invent_a_private_split() {
    for status in [
        "VmRSS:\t 1200000 kB\nVmHWM:\t 1300000 kB\n",
        "VmRSS:\t 1200000 kB\nRssAnon:\t 200000 kB\n",
    ] {
        let memory = parse_linux_status(status);
        assert_eq!(memory.resident_bytes, Some(1_200_000 * 1024));
        assert_eq!(memory.private_resident_bytes, None);
        assert_eq!(memory.shared_resident_bytes, None);
        assert_eq!(memory.private_commit_bytes, None);
    }
}

#[test]
fn windows_private_commit_does_not_invent_a_working_set_split() {
    let memory = windows_memory(1_200, 1_300, 200);
    assert_eq!(memory.resident_bytes, Some(1_200));
    assert_eq!(memory.peak_resident_bytes, Some(1_300));
    assert_eq!(memory.private_commit_bytes, Some(200));
    assert_eq!(memory.private_resident_bytes, None);
    assert_eq!(memory.shared_resident_bytes, None);
    assert_eq!(memory.virtual_bytes, None);

    let paged_out = windows_memory(100, 1_300, 500);
    assert_eq!(paged_out.private_commit_bytes, Some(500));
    assert_eq!(paged_out.private_resident_bytes, None);
    assert_eq!(paged_out.shared_resident_bytes, None);
}

#[cfg(target_os = "linux")]
#[test]
fn real_linux_process_smaps_split_reconciles_with_resident() {
    let memory = jarvis_core::diagnostics::current_process_memory();
    let private = memory.private_resident_bytes.expect("private smaps fields");
    let shared = memory.shared_resident_bytes.expect("shared smaps fields");
    let resident = memory.resident_bytes.expect("VmRSS or smaps Rss");
    assert!(private > 0);
    assert!(shared > 0, "the test binary itself is file-backed");
    assert!(private < resident);
    let sum = private.saturating_add(shared);
    let drift = sum.abs_diff(resident);
    assert!(drift <= 4 * 1024 * 1024, "split {sum} vs rss {resident}");
}
