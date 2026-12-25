mod adapters;
mod connectivity;
mod cost;
mod dns;
mod gaming;
mod history;
mod performance;

use windows::core::Error;

use crate::{
    Adapter, CollectionIssue, Connectivity, DiagnosticError, DnsProbe, MeteredStatus,
    NetworkDiagnostics, Snapshot,
};

use performance::PerformanceCounters;

pub use gaming::WindowsPingProbe;
pub(crate) use history::replace_file;

pub struct WindowsDiagnostics {
    dns_query: String,
    performance: PerformanceCounters,
}

impl WindowsDiagnostics {
    pub fn new() -> Self {
        Self::with_dns_query("example.com").expect("the static DNS query name is valid")
    }

    pub fn with_dns_query(name: impl Into<String>) -> Result<Self, DiagnosticError> {
        let name = name.into();
        if name.is_empty() || name.contains('\0') {
            return Err(DiagnosticError::new(
                "WindowsDiagnostics::with_dns_query",
                87,
                "DNS query name must be non-empty and contain no null characters",
            ));
        }
        Ok(Self {
            dns_query: name,
            performance: PerformanceCounters::new(),
        })
    }
}

/// Adapters and Windows' own view of the connection. Unlike
/// [`NetworkDiagnostics::sample`] this sends nothing on the network.
pub fn connection() -> Result<(Vec<Adapter>, Connectivity), DiagnosticError> {
    Ok((adapters::collect()?, connectivity::collect()?))
}

impl Default for WindowsDiagnostics {
    fn default() -> Self {
        Self::new()
    }
}

impl NetworkDiagnostics for WindowsDiagnostics {
    fn sample(&mut self) -> Result<Snapshot, DiagnosticError> {
        let mut adapters = adapters::collect()?;
        let connectivity = connectivity::collect()?;
        let has_dns_server = adapters
            .iter()
            .filter(|adapter| adapter.is_up())
            .any(|adapter| !adapter.dns_servers.is_empty());
        let dns = if has_dns_server {
            dns::probe(&self.dns_query)
        } else {
            DnsProbe::not_configured()
        };
        let mut issues = Vec::new();
        self.performance.sample(&mut adapters, &mut issues);
        let metered = match cost::collect() {
            Ok(status) => status,
            Err(error) => {
                issues.push(CollectionIssue::new(
                    None,
                    error.operation,
                    error.status,
                    error.message,
                ));
                MeteredStatus::Unknown
            }
        };
        Ok(Snapshot {
            adapters,
            connectivity,
            dns,
            issues,
            metered,
        })
    }
}

fn win32_error(operation: &str, status: u32) -> DiagnosticError {
    DiagnosticError::new(operation, status, format!("Windows status {status}"))
}

fn hresult_error(operation: &str, error: Error) -> DiagnosticError {
    DiagnosticError::new(operation, error.code().0 as u32, error.to_string())
}

fn collection_issue(adapter_id: Option<String>, operation: &str, status: u32) -> CollectionIssue {
    CollectionIssue::new(
        adapter_id,
        operation,
        status,
        format!("Windows status {status}"),
    )
}
