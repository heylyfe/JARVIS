use std::net::IpAddr;

use crate::{Adapter, DnsOutcome, Snapshot};

#[derive(Clone, Debug, PartialEq)]
pub struct Summary {
    pub findings: Vec<Finding>,
    pub issue_count: usize,
}

impl Summary {
    pub fn headline(&self) -> String {
        let mut headline = if self.findings.is_empty() {
            "No targeted network fault was detected in this sample.".to_string()
        } else {
            self.findings
                .iter()
                .map(Finding::message)
                .collect::<Vec<_>>()
                .join(" ")
        };
        if self.issue_count != 0 {
            headline.push_str(" Some diagnostic data is unavailable.");
        }
        headline
    }

    pub fn evidence_report(&self) -> Vec<String> {
        let mut lines = self
            .findings
            .iter()
            .map(|finding| {
                format!(
                    "{} Evidence: {}",
                    finding.message(),
                    finding.evidence_summary()
                )
            })
            .collect::<Vec<_>>();
        if self.issue_count != 0 {
            lines.push(format!(
                "Collection issues: {}; see Snapshot::issues for operation and status evidence.",
                self.issue_count
            ));
        }
        lines
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Finding {
    NoAdapter {
        adapter_count: usize,
    },
    NoGateway {
        adapters: Vec<AdapterEvidence>,
        gateway_count: usize,
    },
    DnsNotConfigured {
        adapters: Vec<AdapterEvidence>,
    },
    DnsFailing {
        query: String,
        status: u32,
    },
    CaptivePortalSuspected {
        connectivity_flags: u32,
        gateways: Vec<IpAddr>,
        dns_query: String,
    },
}

impl Finding {
    pub fn message(&self) -> String {
        match self {
            Self::NoAdapter { .. } => {
                "No network adapter was reported in this snapshot.".to_string()
            }
            Self::NoGateway { .. } => {
                "No gateway is configured on any connected adapter.".to_string()
            }
            Self::DnsNotConfigured { .. } => {
                "No DNS server is configured on any connected adapter.".to_string()
            }
            Self::DnsFailing { query, status } => {
                format!("DNS query for {query} failed with status {status}.")
            }
            Self::CaptivePortalSuspected { .. } => {
                "Captive portal suspected, but upstream, routing, firewall, or NLM detection failures are also possible."
                    .to_string()
            }
        }
    }

    pub fn evidence_summary(&self) -> String {
        match self {
            Self::NoAdapter { adapter_count } => {
                format!("observed adapter count: {adapter_count}.")
            }
            Self::NoGateway {
                adapters,
                gateway_count,
            } => format!(
                "up adapters: {}; gateway count: {gateway_count}.",
                format_adapters(adapters)
            ),
            Self::DnsNotConfigured { adapters } => format!(
                "up adapters with no DNS servers: {}.",
                format_adapters(adapters)
            ),
            Self::DnsFailing { query, status } => {
                format!("query name: {query}; raw DNS status: {status}.")
            }
            Self::CaptivePortalSuspected {
                connectivity_flags,
                gateways,
                dns_query,
            } => format!(
                "NLM flags: 0x{connectivity_flags:X}; gateways: {}; successful DNS query: {dns_query}.",
                format_addresses(gateways)
            ),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AdapterEvidence {
    pub id: String,
    pub name: String,
}

impl From<&Adapter> for AdapterEvidence {
    fn from(adapter: &Adapter) -> Self {
        Self {
            id: adapter.id.clone(),
            name: adapter.name.clone(),
        }
    }
}

pub fn summarize(snapshot: &Snapshot) -> Summary {
    let mut findings = Vec::new();
    let up_adapters = snapshot
        .adapters
        .iter()
        .filter(|adapter| adapter.is_up())
        .collect::<Vec<_>>();

    if snapshot.adapters.is_empty() {
        findings.push(Finding::NoAdapter { adapter_count: 0 });
    }

    let gateway_count = up_adapters
        .iter()
        .map(|adapter| adapter.gateways.len())
        .sum::<usize>();
    if !up_adapters.is_empty() && gateway_count == 0 {
        findings.push(Finding::NoGateway {
            adapters: up_adapters
                .iter()
                .map(|adapter| AdapterEvidence::from(*adapter))
                .collect(),
            gateway_count,
        });
    }

    if !up_adapters.is_empty()
        && up_adapters
            .iter()
            .all(|adapter| adapter.dns_servers.is_empty())
        && snapshot.dns.outcome == DnsOutcome::NotConfigured
    {
        findings.push(Finding::DnsNotConfigured {
            adapters: up_adapters
                .iter()
                .map(|adapter| AdapterEvidence::from(*adapter))
                .collect(),
        });
    }

    if let DnsOutcome::Failed { status } = snapshot.dns.outcome {
        findings.push(Finding::DnsFailing {
            query: snapshot.dns.name.clone(),
            status,
        });
    }

    let mut gateways = up_adapters
        .iter()
        .flat_map(|adapter| adapter.gateways.iter().copied())
        .collect::<Vec<_>>();
    gateways.sort();
    gateways.dedup();
    if snapshot.connectivity.has_local_connectivity()
        && !snapshot.connectivity.has_internet()
        && !gateways.is_empty()
        && snapshot.dns.outcome == DnsOutcome::Success
    {
        findings.push(Finding::CaptivePortalSuspected {
            connectivity_flags: snapshot.connectivity.bits(),
            gateways,
            dns_query: snapshot.dns.name.clone(),
        });
    }

    Summary {
        findings,
        issue_count: snapshot.issues.len(),
    }
}

fn format_adapters(adapters: &[AdapterEvidence]) -> String {
    if adapters.is_empty() {
        return "none".to_string();
    }
    adapters
        .iter()
        .map(|adapter| format!("{} ({})", adapter.name, adapter.id))
        .collect::<Vec<_>>()
        .join(", ")
}

fn format_addresses(addresses: &[IpAddr]) -> String {
    if addresses.is_empty() {
        return "none".to_string();
    }
    addresses
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(", ")
}
