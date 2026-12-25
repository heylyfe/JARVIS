mod advice;
mod check;
#[cfg(any(windows, test))]
mod cost;
mod fake;
mod gaming;
mod latency;
mod model;
mod summary;
mod usage;

#[cfg(windows)]
mod windows;

pub use advice::Advice;
pub use check::*;
pub use fake::FakeDiagnostics;
pub use gaming::*;
pub use latency::*;
pub use model::*;
pub use summary::*;
pub use usage::*;

#[cfg(windows)]
pub use windows::{connection, WindowsDiagnostics, WindowsPingProbe};

pub trait NetworkDiagnostics {
    fn sample(&mut self) -> Result<Snapshot, DiagnosticError>;
}
