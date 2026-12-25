use std::error::Error;
use std::fmt;
use std::net::IpAddr;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum MeteredStatus {
    Metered,
    Unmetered,
    #[default]
    Unknown,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Snapshot {
    pub adapters: Vec<Adapter>,
    pub connectivity: Connectivity,
    pub dns: DnsProbe,
    pub issues: Vec<CollectionIssue>,
    pub metered: MeteredStatus,
}

impl Snapshot {
    pub fn new(adapters: Vec<Adapter>, connectivity: Connectivity, dns: DnsProbe) -> Self {
        Self {
            adapters,
            connectivity,
            dns,
            issues: Vec::new(),
            metered: MeteredStatus::Unknown,
        }
    }

    pub fn with_metered(mut self, metered: MeteredStatus) -> Self {
        self.metered = metered;
        self
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Adapter {
    pub id: String,
    pub name: String,
    pub description: String,
    pub kind: AdapterKind,
    pub state: AdapterState,
    pub mtu: Option<u32>,
    pub transmit_link_speed_bps: Option<u64>,
    pub receive_link_speed_bps: Option<u64>,
    pub addresses: Vec<IpAddr>,
    pub gateways: Vec<IpAddr>,
    pub dns_servers: Vec<IpAddr>,
    pub performance: AdapterPerformance,
}

impl Adapter {
    pub fn new(id: impl Into<String>, name: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            description: String::new(),
            kind: AdapterKind::Other(0),
            state: AdapterState::Unknown,
            mtu: None,
            transmit_link_speed_bps: None,
            receive_link_speed_bps: None,
            addresses: Vec::new(),
            gateways: Vec::new(),
            dns_servers: Vec::new(),
            performance: AdapterPerformance::default(),
        }
    }

    pub fn is_up(&self) -> bool {
        self.state == AdapterState::Up
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AdapterKind {
    Ethernet,
    Wireless,
    Tunnel,
    Loopback,
    Other(u32),
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum AdapterState {
    Up,
    Down,
    Testing,
    Dormant,
    NotPresent,
    LowerLayerDown,
    #[default]
    Unknown,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct AdapterPerformance {
    pub bytes_received_per_second: Option<f64>,
    pub bytes_sent_per_second: Option<f64>,
    pub output_queue_length: Option<u32>,
}

impl AdapterPerformance {
    pub fn is_empty(&self) -> bool {
        self.bytes_received_per_second.is_none()
            && self.bytes_sent_per_second.is_none()
            && self.output_queue_length.is_none()
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Connectivity {
    raw: u32,
}

impl Connectivity {
    pub const IPV4_NO_TRAFFIC: u32 = 0x0000_0001;
    pub const IPV6_NO_TRAFFIC: u32 = 0x0000_0002;
    pub const IPV4_SUBNET: u32 = 0x0000_0010;
    pub const IPV4_LOCAL_NETWORK: u32 = 0x0000_0020;
    pub const IPV4_INTERNET: u32 = 0x0000_0040;
    pub const IPV6_SUBNET: u32 = 0x0000_0100;
    pub const IPV6_LOCAL_NETWORK: u32 = 0x0000_0200;
    pub const IPV6_INTERNET: u32 = 0x0000_0400;

    pub const fn new(raw: u32) -> Self {
        Self { raw }
    }

    pub const fn bits(self) -> u32 {
        self.raw
    }

    pub const fn has_ipv4_internet(self) -> bool {
        self.raw & Self::IPV4_INTERNET != 0
    }

    pub const fn has_ipv6_internet(self) -> bool {
        self.raw & Self::IPV6_INTERNET != 0
    }

    pub const fn has_internet(self) -> bool {
        self.has_ipv4_internet() || self.has_ipv6_internet()
    }

    pub const fn has_local_connectivity(self) -> bool {
        self.raw
            & (Self::IPV4_SUBNET
                | Self::IPV4_LOCAL_NETWORK
                | Self::IPV6_SUBNET
                | Self::IPV6_LOCAL_NETWORK)
            != 0
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DnsProbe {
    pub name: String,
    pub outcome: DnsOutcome,
}

impl DnsProbe {
    pub fn success(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            outcome: DnsOutcome::Success,
        }
    }

    pub fn failed(name: impl Into<String>, status: u32) -> Self {
        Self {
            name: name.into(),
            outcome: DnsOutcome::Failed { status },
        }
    }

    pub fn not_configured() -> Self {
        Self {
            name: String::new(),
            outcome: DnsOutcome::NotConfigured,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DnsOutcome {
    Success,
    Failed { status: u32 },
    NotConfigured,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CollectionIssue {
    pub adapter_id: Option<String>,
    pub operation: String,
    pub status: u32,
    pub message: String,
}

impl CollectionIssue {
    pub fn new(
        adapter_id: Option<String>,
        operation: impl Into<String>,
        status: u32,
        message: impl Into<String>,
    ) -> Self {
        Self {
            adapter_id,
            operation: operation.into(),
            status,
            message: message.into(),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DiagnosticError {
    pub operation: String,
    pub status: u32,
    pub message: String,
}

impl DiagnosticError {
    pub fn new(operation: impl Into<String>, status: u32, message: impl Into<String>) -> Self {
        Self {
            operation: operation.into(),
            status,
            message: message.into(),
        }
    }
}

impl fmt::Display for DiagnosticError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "{} failed with status {}: {}",
            self.operation, self.status, self.message
        )
    }
}

impl Error for DiagnosticError {}
