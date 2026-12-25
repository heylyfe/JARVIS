use std::collections::VecDeque;

use crate::{DiagnosticError, NetworkDiagnostics, Snapshot};

#[derive(Debug, Default)]
pub struct FakeDiagnostics {
    samples: VecDeque<Result<Snapshot, DiagnosticError>>,
}

impl FakeDiagnostics {
    pub fn new(snapshot: Snapshot) -> Self {
        Self::from_results([Ok(snapshot)])
    }

    pub fn from_samples(samples: impl IntoIterator<Item = Snapshot>) -> Self {
        Self::from_results(samples.into_iter().map(Ok))
    }

    pub fn from_results(
        samples: impl IntoIterator<Item = Result<Snapshot, DiagnosticError>>,
    ) -> Self {
        Self {
            samples: samples.into_iter().collect(),
        }
    }

    pub fn push_sample(&mut self, snapshot: Snapshot) {
        self.samples.push_back(Ok(snapshot));
    }

    pub fn push_error(&mut self, error: DiagnosticError) {
        self.samples.push_back(Err(error));
    }
}

impl NetworkDiagnostics for FakeDiagnostics {
    fn sample(&mut self) -> Result<Snapshot, DiagnosticError> {
        self.samples.pop_front().unwrap_or_else(|| {
            Err(DiagnosticError::new(
                "FakeDiagnostics::sample",
                0,
                "no fake sample remains",
            ))
        })
    }
}
