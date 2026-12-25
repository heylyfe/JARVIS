pub mod contract;
pub mod games;
#[cfg(feature = "network-adapter")]
mod network;
pub mod policy;
pub mod replay;
pub mod sensor;
pub mod signal;
pub mod threshold;

pub use contract::{
    AckStatus, AppMessage, CapabilityV1, DirectiveAckV1, DirectiveKind, DirectiveV1, EngineMessage,
    JarvisMessage, LoadState, MessageHeader, ModelSlot, OverrideV1, PolicyState, ResidencyAction,
    ResidencyStatusV1, ResidencyTier, TelemetrySnapshotV1, UsageReport, ValidFields,
    CONTRACT_VERSION,
};
pub use games::{is_game_path, GAME_FOLDERS};
#[cfg(feature = "network-adapter")]
pub use network::{
    NetworkHealthAdapter, NetworkHealthSignalV1, NetworkHealthState, NetworkSignalSource,
    NETWORK_ADAPTER_CONTRACT_VERSION,
};
pub use policy::{
    Budgets, LoadConditions, PolicyConfig, PolicyEngine, PolicyError, PolicyOutput, StateBudget,
    StateTransition, TransitionReason,
};
pub use replay::{run_replay, FakeSensorSource, ReplayEvent, ReplayHarness, ReplayReport};
pub use sensor::{SensorError, SensorSource};
pub use signal::{
    ratio_at_least, ratio_at_most, ForegroundSignal, GpuMemorySignal, MemorySignal, PowerSignal,
    SignalSample, Utilization, GIB, MIB,
};
pub use threshold::{
    Cooldowns, DwellState, DwellThreshold, PressureThresholds, Thresholds, UtilizationThreshold,
    WorkerGpuThreshold,
};
