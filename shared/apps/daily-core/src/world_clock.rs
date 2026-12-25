use crate::clock::{ClockError, ClockNow};
use crate::storage::atomic_write;
use chrono::{DateTime, Utc};
use chrono_tz::Tz;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::fs;
use std::io;
use std::path::Path;

const FORMAT_VERSION: u8 = 1;
const MAX_ZONES: usize = 16;
const MAX_FILE_BYTES: usize = 64 * 1024;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct WorldClocks {
    format_version: u8,
    zones: Vec<String>,
}

impl Default for WorldClocks {
    fn default() -> Self {
        Self {
            format_version: FORMAT_VERSION,
            zones: ["UTC", "Asia/Tokyo", "America/New_York"]
                .into_iter()
                .map(str::to_owned)
                .collect(),
        }
    }
}

#[derive(Clone, Debug)]
pub struct WorldClockTime {
    pub zone: Tz,
    pub local: DateTime<Tz>,
}

impl WorldClocks {
    pub fn load(path: &Path) -> Result<Self, ClockError> {
        let bytes = match fs::read(path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(error) => return Err(ClockError::Io(error)),
        };
        if bytes.len() > MAX_FILE_BYTES {
            return Err(ClockError::Format(
                "world-clock state is larger than 64 KiB".into(),
            ));
        }
        let clocks: Self = serde_json::from_slice(&bytes)
            .map_err(|error| ClockError::Format(error.to_string()))?;
        clocks.validate()?;
        Ok(clocks)
    }

    pub fn save(&self, path: &Path) -> Result<(), ClockError> {
        self.validate()?;
        let bytes = serde_json::to_vec_pretty(self)
            .map_err(|error| ClockError::Format(error.to_string()))?;
        atomic_write(path, &bytes).map_err(ClockError::Io)
    }

    pub fn zones(&self) -> impl Iterator<Item = Tz> + '_ {
        self.zones.iter().filter_map(|zone| zone.parse().ok())
    }

    pub fn add_zone(&mut self, name: &str) -> Result<bool, ClockError> {
        let zone = name
            .parse::<Tz>()
            .map_err(|_| ClockError::Invalid(format!("unknown IANA zone {name}")))?;
        let name = zone.name().to_owned();
        if self.zones.contains(&name) {
            return Ok(false);
        }
        if self.zones.len() >= MAX_ZONES {
            return Err(ClockError::Invalid(format!(
                "world clocks are limited to {MAX_ZONES} zones"
            )));
        }
        self.zones.push(name);
        Ok(true)
    }

    pub fn remove_zone(&mut self, name: &str) -> Result<bool, ClockError> {
        let zone = name
            .parse::<Tz>()
            .map_err(|_| ClockError::Invalid(format!("unknown IANA zone {name}")))?;
        let before = self.zones.len();
        self.zones.retain(|candidate| candidate != zone.name());
        Ok(before != self.zones.len())
    }

    pub fn times(&self, now: ClockNow) -> Result<Vec<WorldClockTime>, ClockError> {
        let millis = i64::try_from(now.unix_ms)
            .map_err(|_| ClockError::Invalid("Unix timestamp is too large".into()))?;
        let utc = DateTime::<Utc>::from_timestamp_millis(millis).ok_or_else(|| {
            ClockError::Invalid("Unix timestamp is outside the date range".into())
        })?;
        Ok(self
            .zones()
            .map(|zone| WorldClockTime {
                zone,
                local: utc.with_timezone(&zone),
            })
            .collect())
    }

    fn validate(&self) -> Result<(), ClockError> {
        if self.format_version != FORMAT_VERSION {
            return Err(ClockError::Format(format!(
                "unsupported world-clock version {}",
                self.format_version
            )));
        }
        if self.zones.len() > MAX_ZONES {
            return Err(ClockError::Format(format!(
                "world clocks are limited to {MAX_ZONES} zones"
            )));
        }
        let mut unique = BTreeSet::new();
        for zone in &self.zones {
            let parsed = zone
                .parse::<Tz>()
                .map_err(|_| ClockError::Format(format!("unknown IANA zone {zone}")))?;
            if parsed.name() != zone || !unique.insert(zone) {
                return Err(ClockError::Format(format!(
                    "invalid or duplicate world-clock zone {zone}"
                )));
            }
        }
        Ok(())
    }
}
