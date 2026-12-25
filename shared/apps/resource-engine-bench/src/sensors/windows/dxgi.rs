use windows::core::Interface;
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, IDXGIAdapter3, IDXGIFactory1, DXGI_MEMORY_SEGMENT_GROUP,
    DXGI_MEMORY_SEGMENT_GROUP_LOCAL, DXGI_MEMORY_SEGMENT_GROUP_NON_LOCAL,
    DXGI_QUERY_VIDEO_MEMORY_INFO,
};

use crate::model::{AdapterRecord, GpuMemoryRecord, SegmentRecord};

pub struct DxgiSample {
    pub record: GpuMemoryRecord,
    pub budgets: (u64, u64),
}

pub struct DxgiSource {
    adapter: IDXGIAdapter3,
    record: AdapterRecord,
    process_id: u32,
    process_name: String,
    node_index: u32,
}

struct Candidate {
    adapter: IDXGIAdapter3,
    record: AdapterRecord,
}

impl DxgiSource {
    pub fn new(adapter_index: Option<u32>, node_index: u32) -> Result<Self, String> {
        let factory: IDXGIFactory1 = unsafe { CreateDXGIFactory1() }
            .map_err(|error| format!("CreateDXGIFactory1 failed: {error}"))?;
        let mut candidates = Vec::new();
        for index in 0..u32::MAX {
            let Ok(adapter) = (unsafe { factory.EnumAdapters1(index) }) else {
                break;
            };
            let description = unsafe { adapter.GetDesc1() }
                .map_err(|error| format!("IDXGIAdapter1::GetDesc1 failed: {error}"))?;
            let adapter = adapter
                .cast::<IDXGIAdapter3>()
                .map_err(|error| format!("IDXGIAdapter3 query failed: {error}"))?;
            let name = String::from_utf16_lossy(
                &description
                    .Description
                    .iter()
                    .copied()
                    .take_while(|value| *value != 0)
                    .collect::<Vec<_>>(),
            );
            let record = AdapterRecord {
                index,
                name,
                luid: format!(
                    "{:08x}-{:08x}",
                    description.AdapterLuid.HighPart as u32, description.AdapterLuid.LowPart
                ),
                dedicated_video_memory_bytes: description.DedicatedVideoMemory as u64,
            };
            candidates.push(Candidate { adapter, record });
        }
        if candidates.is_empty() {
            return Err("DXGI enumerated no adapters".to_string());
        }
        let selected = match adapter_index {
            Some(index) => candidates
                .into_iter()
                .nth(index as usize)
                .ok_or_else(|| format!("DXGI adapter index {index} does not exist"))?,
            None => {
                let mut selected = None;
                for candidate in candidates {
                    if selected.as_ref().is_none_or(|current: &Candidate| {
                        candidate.record.dedicated_video_memory_bytes
                            > current.record.dedicated_video_memory_bytes
                    }) {
                        selected = Some(candidate);
                    }
                }
                selected.expect("non-empty adapter candidates")
            }
        };
        let process_name = std::env::current_exe()
            .ok()
            .and_then(|path| {
                path.file_stem()
                    .map(|stem| stem.to_string_lossy().into_owned())
            })
            .unwrap_or_else(|| "unknown".to_string());
        Ok(Self {
            adapter: selected.adapter,
            record: selected.record,
            process_id: std::process::id(),
            process_name,
            node_index,
        })
    }

    pub fn adapter(&self) -> AdapterRecord {
        self.record.clone()
    }

    pub fn sample(&self, previous_budgets: Option<(u64, u64)>) -> Result<DxgiSample, String> {
        let local = self.query(DXGI_MEMORY_SEGMENT_GROUP_LOCAL)?;
        let non_local = self.query(DXGI_MEMORY_SEGMENT_GROUP_NON_LOCAL)?;
        let budgets = (local.Budget, non_local.Budget);
        let record = GpuMemoryRecord {
            adapter: self.record.clone(),
            process_id: self.process_id,
            process_name: self.process_name.clone(),
            node_index: self.node_index,
            local: segment(local),
            non_local: segment(non_local),
            budget_changed: previous_budgets.is_some_and(|previous| previous != budgets),
        };
        Ok(DxgiSample { record, budgets })
    }

    fn query(
        &self,
        group: DXGI_MEMORY_SEGMENT_GROUP,
    ) -> Result<DXGI_QUERY_VIDEO_MEMORY_INFO, String> {
        let mut info = unsafe { std::mem::zeroed::<DXGI_QUERY_VIDEO_MEMORY_INFO>() };
        unsafe {
            self.adapter
                .QueryVideoMemoryInfo(self.node_index, group, &mut info)
        }
        .map_err(|error| format!("QueryVideoMemoryInfo failed for group {group:?}: {error}"))?;
        Ok(info)
    }
}

fn segment(info: DXGI_QUERY_VIDEO_MEMORY_INFO) -> SegmentRecord {
    SegmentRecord {
        usage_bytes: Some(info.CurrentUsage),
        budget_bytes: Some(info.Budget),
        available_for_reservation_bytes: Some(info.AvailableForReservation),
        current_reservation_bytes: Some(info.CurrentReservation),
    }
}
