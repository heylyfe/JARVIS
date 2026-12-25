use crate::error::{BenchError, Result};

pub const MAX_PRESSURE_ALLOCATION_BYTES: usize = 2 * 1024 * 1024 * 1024;

#[derive(Debug)]
pub struct CappedAllocation {
    bytes: Vec<u8>,
    cap_bytes: usize,
}

impl CappedAllocation {
    pub fn new(cap_bytes: usize, requested_bytes: usize) -> Result<Self> {
        if cap_bytes > MAX_PRESSURE_ALLOCATION_BYTES {
            return Err(BenchError::Allocation(format!(
                "cap {cap_bytes} exceeds hard maximum {MAX_PRESSURE_ALLOCATION_BYTES}"
            )));
        }
        if requested_bytes > cap_bytes {
            return Err(BenchError::Allocation(format!(
                "request {requested_bytes} exceeds cap {cap_bytes}"
            )));
        }
        let mut bytes = Vec::new();
        bytes.try_reserve_exact(requested_bytes).map_err(|error| {
            BenchError::Allocation(format!("reserved allocation failed: {error}"))
        })?;
        bytes.resize(requested_bytes, 0);
        Ok(Self { bytes, cap_bytes })
    }

    pub fn len(&self) -> usize {
        self.bytes.len()
    }

    pub fn cap_bytes(&self) -> usize {
        self.cap_bytes
    }

    pub fn is_empty(&self) -> bool {
        self.bytes.is_empty()
    }
}
