use std::time::Duration;

use crate::signal::SignalSample;

pub const CONTRACT_VERSION: u16 = 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PolicyState {
    Normal,
    Gaming,
    Pressure,
    Standby,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResidencyTier {
    CoreAndSpecialists,
    CoreOnly,
    Deterministic,
    Unloaded,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResidencyAction {
    Maintain,
    ReloadPermitted,
    UnloadSpecialists,
    UnloadAll,
    CancelAndUnloadAll,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DirectiveKind {
    BackgroundScan,
    PrivateCommit,
    TotalGpu,
    LocalGpu,
    NonLocalGpu,
    Residency,
    CancelInFlight,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AckStatus {
    Applied,
    Degraded,
    Rejected,
    Expired,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModelSlot {
    Core,
    Specialist,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LoadState {
    Unloaded,
    Loading,
    Resident,
    Unloading,
    Failed,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MessageHeader {
    pub contract_version: u16,
    pub message_id: u64,
    pub sender_identity: u64,
    pub sent_at: Duration,
}

impl MessageHeader {
    pub fn new(message_id: u64, sender_identity: u64, sent_at: Duration) -> Self {
        Self {
            contract_version: CONTRACT_VERSION,
            message_id,
            sender_identity,
            sent_at,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CapabilityV1 {
    pub header: MessageHeader,
    pub app_id: String,
    pub app_version: String,
    pub process_identity: u64,
    pub supported_directives: Vec<DirectiveKind>,
    pub minimum_scan_interval: Duration,
    pub ack_timeout: Duration,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ValidFields {
    pub cpu: bool,
    pub gpu: bool,
    pub gpu_memory: bool,
    pub process: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TelemetrySnapshotV1 {
    pub header: MessageHeader,
    pub sequence: u64,
    pub sample: SignalSample,
    pub valid_fields: ValidFields,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct UsageReport {
    pub private_commit_bytes: Option<u64>,
    pub local_gpu_bytes: Option<u64>,
    pub non_local_gpu_bytes: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DirectiveV1 {
    pub header: MessageHeader,
    pub directive_id: u64,
    pub state: PolicyState,
    pub issued_at: Duration,
    pub expires_at: Duration,
    pub max_background_scan_percent: u8,
    pub max_private_commit_bytes: u64,
    pub max_total_gpu_bytes: u64,
    pub max_local_gpu_bytes: Option<u64>,
    pub max_non_local_gpu_bytes: Option<u64>,
    pub residency_tier: ResidencyTier,
    pub residency_action: ResidencyAction,
    pub allow_specialist_load: bool,
    pub cancel_in_flight: bool,
    pub grace_deadline_at: Option<Duration>,
}

impl DirectiveV1 {
    pub fn is_expired(&self, now: Duration) -> bool {
        now >= self.expires_at
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DirectiveAckV1 {
    pub header: MessageHeader,
    pub directive_id: u64,
    pub status: AckStatus,
    pub applied_at: Duration,
    pub reason: Option<String>,
    pub usage: UsageReport,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResidencyStatusV1 {
    pub header: MessageHeader,
    pub worker_identity: u64,
    pub slot: ModelSlot,
    pub load_state: LoadState,
    pub in_flight_count: u32,
    pub usage: UsageReport,
    pub last_transition_at: Duration,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OverrideV1 {
    pub header: MessageHeader,
    pub requested_state: Option<PolicyState>,
    pub reason: Option<String>,
    pub expires_at: Option<Duration>,
    pub emergency_stop: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AppMessage {
    Capability(CapabilityV1),
    Directive(DirectiveV1),
    DirectiveAck(DirectiveAckV1),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum JarvisMessage {
    ResidencyStatus(ResidencyStatusV1),
    Directive(DirectiveV1),
    DirectiveAck(DirectiveAckV1),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EngineMessage {
    Telemetry(TelemetrySnapshotV1),
    Override(OverrideV1),
    Directive(DirectiveV1),
}
