use resource_engine_bench::{CappedAllocation, MAX_PRESSURE_ALLOCATION_BYTES};

#[test]
fn capped_allocator_enforces_request_and_hard_cap() {
    assert!(CappedAllocation::new(MAX_PRESSURE_ALLOCATION_BYTES + 1, 0).is_err());
    assert!(CappedAllocation::new(1024, 1025).is_err());
    let allocation = CappedAllocation::new(4096, 2048).expect("capped allocation");
    assert_eq!(allocation.len(), 2048);
    assert_eq!(allocation.cap_bytes(), 4096);
    assert!(!allocation.is_empty());
    drop(allocation);
    let empty = CappedAllocation::new(0, 0).expect("empty allocation");
    assert!(empty.is_empty());
}
