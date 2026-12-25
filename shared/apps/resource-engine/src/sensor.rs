use std::error::Error;
use std::fmt::{Display, Formatter};

use crate::signal::SignalSample;

pub trait SensorSource {
    fn next_sample(&mut self) -> Result<Option<SignalSample>, SensorError>;
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SensorError {
    Unavailable,
    InvalidData(&'static str),
}

impl Display for SensorError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unavailable => write!(formatter, "sensor unavailable"),
            Self::InvalidData(message) => write!(formatter, "invalid sensor data: {message}"),
        }
    }
}

impl Error for SensorError {}
