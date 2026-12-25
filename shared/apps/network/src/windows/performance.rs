use std::collections::HashMap;
use std::time::{Duration, Instant};

use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::System::Performance::{
    PdhAddEnglishCounterW, PdhCloseQuery, PdhCollectQueryData, PdhGetFormattedCounterValue,
    PdhMakeCounterPathW, PdhOpenQueryW, PdhRemoveCounter, PDH_COUNTER_PATH_ELEMENTS_W,
    PDH_CSTATUS_NEW_DATA, PDH_CSTATUS_VALID_DATA, PDH_FMT_COUNTERVALUE, PDH_FMT_DOUBLE,
    PDH_FMT_LONG, PDH_INVALID_DATA, PDH_MAX_COUNTER_PATH, PDH_PATH_WBEM_NONE,
};

use crate::{Adapter, AdapterPerformance, CollectionIssue};

use super::collection_issue;

const MIN_SAMPLE_INTERVAL: Duration = Duration::from_secs(1);

pub(super) struct PerformanceCounters {
    counters: HashMap<String, AdapterCounters>,
    query: Option<PdhQuery>,
    initialization_error: Option<CollectionIssue>,
}

impl PerformanceCounters {
    pub(super) fn new() -> Self {
        match PdhQuery::open() {
            Ok(query) => Self {
                counters: HashMap::new(),
                query: Some(query),
                initialization_error: None,
            },
            Err(error) => Self {
                counters: HashMap::new(),
                query: None,
                initialization_error: Some(CollectionIssue::new(
                    None,
                    error.operation,
                    error.status,
                    error.message,
                )),
            },
        }
    }

    pub(super) fn sample(&mut self, adapters: &mut [Adapter], issues: &mut Vec<CollectionIssue>) {
        for adapter in adapters.iter_mut() {
            adapter.performance = AdapterPerformance::default();
        }
        if let Some(error) = &self.initialization_error {
            issues.push(error.clone());
            return;
        }
        let Some(query) = &self.query else {
            return;
        };
        let query_handle = query.handle;
        self.remove_stale_counters(adapters);
        self.add_new_counters(query_handle, adapters, issues);
        if self.counters.is_empty() {
            return;
        }
        let status = unsafe { PdhCollectQueryData(query_handle) };
        if status != ERROR_SUCCESS.0 {
            issues.push(collection_issue(None, "PdhCollectQueryData", status));
            return;
        }
        let collected_at = Instant::now();
        for adapter in adapters.iter_mut() {
            let Some(counters) = self.counters.get_mut(&adapter.id) else {
                continue;
            };
            let mut performance = AdapterPerformance::default();
            let rates_ready = counters.last_collection.is_some_and(|last_collection| {
                collected_at.duration_since(last_collection) >= MIN_SAMPLE_INTERVAL
            });
            if rates_ready {
                performance.bytes_received_per_second =
                    match counters.read_double(CounterKind::BytesReceived, &adapter.id) {
                        Ok(value) => Some(value),
                        Err(issue) => {
                            issues.push(issue);
                            None
                        }
                    };
                performance.bytes_sent_per_second =
                    match counters.read_double(CounterKind::BytesSent, &adapter.id) {
                        Ok(value) => Some(value),
                        Err(issue) => {
                            issues.push(issue);
                            None
                        }
                    };
            }
            performance.output_queue_length = match counters.read_queue_length(&adapter.id) {
                Ok(value) => Some(value),
                Err(issue) => {
                    issues.push(issue);
                    None
                }
            };
            adapter.performance = performance;
            counters.last_collection = Some(collected_at);
        }
    }

    fn remove_stale_counters(&mut self, adapters: &[Adapter]) {
        let stale = self
            .counters
            .iter()
            .filter(|(id, counters)| {
                !adapters
                    .iter()
                    .any(|adapter| &adapter.id == *id && adapter.name == counters.instance)
            })
            .map(|(id, _)| id.clone())
            .collect::<Vec<_>>();
        for id in stale {
            self.counters.remove(&id);
        }
    }

    fn add_new_counters(
        &mut self,
        query: isize,
        adapters: &[Adapter],
        issues: &mut Vec<CollectionIssue>,
    ) {
        for adapter in adapters {
            if self.counters.contains_key(&adapter.id) {
                continue;
            }
            match AdapterCounters::add(query, adapter) {
                Ok(counters) => {
                    self.counters.insert(adapter.id.clone(), counters);
                }
                Err(issue) => issues.push(issue),
            }
        }
    }
}

struct PdhQuery {
    handle: isize,
}

impl PdhQuery {
    fn open() -> Result<Self, crate::DiagnosticError> {
        let mut handle = 0;
        let status = unsafe { PdhOpenQueryW(PCWSTR::null(), 0, &mut handle) };
        if status == ERROR_SUCCESS.0 {
            Ok(Self { handle })
        } else {
            Err(super::win32_error("PdhOpenQuery", status))
        }
    }
}

impl Drop for PdhQuery {
    fn drop(&mut self) {
        unsafe { PdhCloseQuery(self.handle) };
    }
}

struct PdhCounter {
    handle: isize,
}

impl Drop for PdhCounter {
    fn drop(&mut self) {
        unsafe { PdhRemoveCounter(self.handle) };
    }
}

struct AdapterCounters {
    instance: String,
    bytes_received: PdhCounter,
    bytes_sent: PdhCounter,
    output_queue: PdhCounter,
    last_collection: Option<Instant>,
}

impl AdapterCounters {
    fn add(query: isize, adapter: &Adapter) -> Result<Self, CollectionIssue> {
        if adapter.name.is_empty() {
            return Err(collection_issue(
                Some(adapter.id.clone()),
                "PdhMakeCounterPathW",
                87,
            ));
        }
        Ok(Self {
            instance: adapter.name.clone(),
            bytes_received: add_counter(query, adapter, CounterKind::BytesReceived)?,
            bytes_sent: add_counter(query, adapter, CounterKind::BytesSent)?,
            output_queue: add_counter(query, adapter, CounterKind::OutputQueue)?,
            last_collection: None,
        })
    }

    fn read_double(&self, kind: CounterKind, adapter_id: &str) -> Result<f64, CollectionIssue> {
        let counter = match kind {
            CounterKind::BytesReceived => &self.bytes_received,
            CounterKind::BytesSent => &self.bytes_sent,
            CounterKind::OutputQueue => unreachable!(),
        };
        let mut value = PDH_FMT_COUNTERVALUE::default();
        let status = unsafe {
            PdhGetFormattedCounterValue(counter.handle, PDH_FMT_DOUBLE, None, &mut value)
        };
        if status != ERROR_SUCCESS.0 {
            return Err(collection_issue(
                Some(adapter_id.to_string()),
                kind.operation(),
                status,
            ));
        }
        if value.CStatus != PDH_CSTATUS_VALID_DATA && value.CStatus != PDH_CSTATUS_NEW_DATA {
            return Err(collection_issue(
                Some(adapter_id.to_string()),
                kind.operation(),
                value.CStatus,
            ));
        }
        let value = unsafe { value.Anonymous.doubleValue };
        if !value.is_finite() || value < 0.0 {
            return Err(collection_issue(
                Some(adapter_id.to_string()),
                kind.operation(),
                PDH_INVALID_DATA,
            ));
        }
        Ok(value)
    }

    fn read_queue_length(&self, adapter_id: &str) -> Result<u32, CollectionIssue> {
        let mut value = PDH_FMT_COUNTERVALUE::default();
        let status = unsafe {
            PdhGetFormattedCounterValue(self.output_queue.handle, PDH_FMT_LONG, None, &mut value)
        };
        if status != ERROR_SUCCESS.0 {
            return Err(collection_issue(
                Some(adapter_id.to_string()),
                CounterKind::OutputQueue.operation(),
                status,
            ));
        }
        if value.CStatus != PDH_CSTATUS_VALID_DATA && value.CStatus != PDH_CSTATUS_NEW_DATA {
            return Err(collection_issue(
                Some(adapter_id.to_string()),
                CounterKind::OutputQueue.operation(),
                value.CStatus,
            ));
        }
        let value = unsafe { value.Anonymous.longValue };
        u32::try_from(value).map_err(|_| {
            collection_issue(
                Some(adapter_id.to_string()),
                CounterKind::OutputQueue.operation(),
                PDH_INVALID_DATA,
            )
        })
    }
}

#[derive(Clone, Copy)]
enum CounterKind {
    BytesReceived,
    BytesSent,
    OutputQueue,
}

impl CounterKind {
    fn counter_name(self) -> &'static str {
        match self {
            Self::BytesReceived => "Bytes Received/sec",
            Self::BytesSent => "Bytes Sent/sec",
            Self::OutputQueue => "Output Queue Length",
        }
    }

    fn operation(self) -> &'static str {
        match self {
            Self::BytesReceived => "PdhGetFormattedCounterValue(Bytes Received/sec)",
            Self::BytesSent => "PdhGetFormattedCounterValue(Bytes Sent/sec)",
            Self::OutputQueue => "PdhGetFormattedCounterValue(Output Queue Length)",
        }
    }
}

fn add_counter(
    query: isize,
    adapter: &Adapter,
    kind: CounterKind,
) -> Result<PdhCounter, CollectionIssue> {
    let object = wide("Network Interface");
    let instance = wide(&adapter.name);
    let counter_name = wide(kind.counter_name());
    let elements = PDH_COUNTER_PATH_ELEMENTS_W {
        szMachineName: PWSTR::null(),
        szObjectName: PWSTR(object.as_ptr().cast_mut()),
        szInstanceName: PWSTR(instance.as_ptr().cast_mut()),
        szParentInstance: PWSTR::null(),
        dwInstanceIndex: 0,
        szCounterName: PWSTR(counter_name.as_ptr().cast_mut()),
    };
    let mut path = vec![0u16; PDH_MAX_COUNTER_PATH as usize];
    let mut path_length = path.len() as u32;
    let status = unsafe {
        PdhMakeCounterPathW(
            &elements,
            PWSTR(path.as_mut_ptr()),
            &mut path_length,
            PDH_PATH_WBEM_NONE,
        )
    };
    if status != ERROR_SUCCESS.0 {
        return Err(collection_issue(
            Some(adapter.id.clone()),
            "PdhMakeCounterPathW",
            status,
        ));
    }
    let mut handle = 0;
    let status = unsafe { PdhAddEnglishCounterW(query, PCWSTR(path.as_ptr()), 0, &mut handle) };
    if status != ERROR_SUCCESS.0 {
        return Err(collection_issue(
            Some(adapter.id.clone()),
            "PdhAddEnglishCounterW",
            status,
        ));
    }
    Ok(PdhCounter { handle })
}

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(Some(0)).collect()
}
