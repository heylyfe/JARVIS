use std::fmt;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::{GamingHealthSnapshot, GamingHealthState, ProbeOutcome};

use super::{format_rfc3339_utc, monitor_line_for, TimeError};

pub const HISTORY_RETENTION: Duration = Duration::from_secs(7 * 86_400);
pub const HISTORY_MAX_BYTES: u64 = 8 * 1024 * 1024;
pub const HISTORY_QUERY_LOOKBACK: Duration = Duration::from_secs(5 * 60);
pub const ABSOLUTE_HISTORY_MAX_BYTES: u64 = 64 * 1024 * 1024;

const HISTORY_HEADER: &str = "NETWORK-HEALTH-HISTORY\t1\n";
const HISTORY_FIELD_COUNT: usize = 19;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct HistoryLimits {
    pub retention: Duration,
    pub max_bytes: u64,
    pub query_lookback: Duration,
}

impl Default for HistoryLimits {
    fn default() -> Self {
        Self {
            retention: HISTORY_RETENTION,
            max_bytes: HISTORY_MAX_BYTES,
            query_lookback: HISTORY_QUERY_LOOKBACK,
        }
    }
}

impl HistoryLimits {
    pub fn validate(self) -> Result<(), HistoryError> {
        if self.retention.is_zero()
            || self.retention > HISTORY_RETENTION
            || self.retention.subsec_nanos() != 0
        {
            return Err(HistoryError::new(
                HistoryErrorKind::Limits,
                "retention must be a whole-second duration between 1 second and 7 days",
            ));
        }
        if !(1024..=ABSOLUTE_HISTORY_MAX_BYTES).contains(&self.max_bytes) {
            return Err(HistoryError::new(
                HistoryErrorKind::Limits,
                "history byte limit must be between 1024 and 64 MiB",
            ));
        }
        if self.query_lookback.is_zero()
            || self.query_lookback > self.retention
            || self.query_lookback.subsec_nanos() != 0
        {
            return Err(HistoryError::new(
                HistoryErrorKind::Limits,
                "query lookback must be a whole-second duration between 1 second and retention",
            ));
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum HistoryErrorKind {
    Io,
    Format,
    Limits,
    NonMonotonic,
    AlreadyExists,
    EntryTooLarge,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct HistoryError {
    pub kind: HistoryErrorKind,
    pub message: String,
}

impl HistoryError {
    fn new(kind: HistoryErrorKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
        }
    }
}

impl fmt::Display for HistoryError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for HistoryError {}

impl From<io::Error> for HistoryError {
    fn from(error: io::Error) -> Self {
        Self::new(HistoryErrorKind::Io, error.to_string())
    }
}

impl From<TimeError> for HistoryError {
    fn from(error: TimeError) -> Self {
        Self::new(HistoryErrorKind::Format, error.to_string())
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct HealthHistoryEntry {
    pub recorded_at_unix_seconds: i64,
    pub sequence: u64,
    pub observed_at: Duration,
    pub target: String,
    pub resolved_target: Option<IpAddr>,
    pub state: Option<GamingHealthState>,
    pub reason: String,
    pub fresh: bool,
    pub samples: usize,
    pub replies: usize,
    pub timeouts: usize,
    pub errors: usize,
    pub mean_rtt: Option<Duration>,
    pub p95_rtt: Option<Duration>,
    pub jitter: Option<Duration>,
    pub timeout_ratio: Option<f64>,
    pub error_ratio: Option<f64>,
    pub last_outcome: Option<ProbeOutcome>,
    pub last_error: Option<String>,
}

impl HealthHistoryEntry {
    pub fn from_snapshot(snapshot: &GamingHealthSnapshot, recorded_at_unix_seconds: i64) -> Self {
        Self {
            recorded_at_unix_seconds,
            sequence: snapshot.sequence,
            observed_at: snapshot.observed_at,
            target: snapshot.target.to_string(),
            resolved_target: snapshot.resolved_target,
            state: snapshot.state,
            reason: snapshot.reason.clone(),
            fresh: snapshot.fresh,
            samples: snapshot.samples,
            replies: snapshot.replies,
            timeouts: snapshot.timeouts,
            errors: snapshot.errors,
            mean_rtt: snapshot.mean_rtt,
            p95_rtt: snapshot.p95_rtt,
            jitter: snapshot.jitter,
            timeout_ratio: snapshot.timeout_ratio,
            error_ratio: snapshot.error_ratio,
            last_outcome: snapshot.last_outcome,
            last_error: snapshot.last_error.clone(),
        }
    }

    pub fn monitor_line(&self) -> String {
        monitor_line_for(self.state, &self.reason)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct HealthSummary {
    pub query_at_unix_seconds: i64,
    pub selected: Option<HealthHistoryEntry>,
    pub line: String,
    pub evidence: String,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct HistoryAppend {
    pub retained: usize,
    pub removed: usize,
    pub rewritten: bool,
    pub bytes: u64,
}

#[derive(Clone, Debug)]
pub struct HealthHistory {
    path: PathBuf,
    limits: HistoryLimits,
    entries: Vec<HealthHistoryEntry>,
    encoded_bytes: usize,
    require_new_file: bool,
    write_sequence: u64,
    write_poisoned: bool,
}

impl HealthHistory {
    pub fn create_new(
        path: impl Into<PathBuf>,
        limits: HistoryLimits,
    ) -> Result<Self, HistoryError> {
        limits.validate()?;
        let path = path.into();
        if path.exists() {
            return Err(HistoryError::new(
                HistoryErrorKind::AlreadyExists,
                format!(
                    "refusing to overwrite existing history file {}",
                    path.display()
                ),
            ));
        }
        Ok(Self::empty(path, limits, true))
    }

    pub fn open(path: impl Into<PathBuf>, limits: HistoryLimits) -> Result<Self, HistoryError> {
        limits.validate()?;
        let path = path.into();
        if path.exists() {
            Self::load(path, limits)
        } else {
            Ok(Self::empty(path, limits, true))
        }
    }

    pub fn load(path: impl Into<PathBuf>, limits: HistoryLimits) -> Result<Self, HistoryError> {
        limits.validate()?;
        let path = path.into();
        let metadata = fs::metadata(&path)?;
        if metadata.len() > ABSOLUTE_HISTORY_MAX_BYTES {
            return Err(HistoryError::new(
                HistoryErrorKind::Format,
                "history file exceeds the absolute 64 MiB loader limit",
            ));
        }
        let bytes = fs::read(&path)?;
        if bytes.len() as u64 > ABSOLUTE_HISTORY_MAX_BYTES {
            return Err(HistoryError::new(
                HistoryErrorKind::Format,
                "history file exceeds the absolute 64 MiB loader limit",
            ));
        }
        Self::parse(path, limits, &bytes)
    }

    pub fn entries(&self) -> &[HealthHistoryEntry] {
        &self.entries
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn append_snapshot(
        &mut self,
        snapshot: &GamingHealthSnapshot,
        recorded_at_unix_seconds: i64,
    ) -> Result<HistoryAppend, HistoryError> {
        self.append_entry(HealthHistoryEntry::from_snapshot(
            snapshot,
            recorded_at_unix_seconds,
        ))
    }

    pub fn append_entry(
        &mut self,
        entry: HealthHistoryEntry,
    ) -> Result<HistoryAppend, HistoryError> {
        if self.write_poisoned {
            return Err(HistoryError::new(
                HistoryErrorKind::Io,
                "history writer must be reloaded after a failed write",
            ));
        }
        if entry.recorded_at_unix_seconds < 0 {
            return Err(HistoryError::new(
                HistoryErrorKind::Format,
                "history timestamp must not be before 1970",
            ));
        }
        format_rfc3339_utc(entry.recorded_at_unix_seconds)?;
        if self.entries.last().is_some_and(|previous| {
            previous.recorded_at_unix_seconds > entry.recorded_at_unix_seconds
        }) {
            return Err(HistoryError::new(
                HistoryErrorKind::NonMonotonic,
                "history timestamps must be nondecreasing",
            ));
        }
        let encoded_entry = encode_entry(&entry)?;
        if HISTORY_HEADER.len() + encoded_entry.len() > self.limits.max_bytes as usize {
            return Err(HistoryError::new(
                HistoryErrorKind::EntryTooLarge,
                "one history entry exceeds the configured byte limit",
            ));
        }

        let previous_entries = self.entries.clone();
        let previous_encoded_bytes = self.encoded_bytes;
        let previous_require_new = self.require_new_file;
        let mut write_started = false;
        let result = (|| {
            self.entries.push(entry);
            self.encoded_bytes += encoded_entry.len();
            let now = self
                .entries
                .last()
                .map(|entry| entry.recorded_at_unix_seconds)
                .unwrap_or_default();
            let mut removed = self.prune_retention(now)?;
            let mut rewritten = removed != 0;
            if self.encoded_len() as u64 > self.limits.max_bytes {
                rewritten = true;
                let chunk = (self.entries.len() / 10).max(1);
                while self.encoded_len() as u64 > self.limits.max_bytes && !self.entries.is_empty()
                {
                    let count = chunk.min(self.entries.len());
                    for expired in self.entries.drain(0..count) {
                        self.encoded_bytes -= encode_entry(&expired)?.len();
                        removed += 1;
                    }
                }
            }

            write_started = true;
            if self.require_new_file {
                self.write_new_file(&encoded_entry)?;
            } else if rewritten {
                self.rewrite()?;
            } else {
                self.append_line(&encoded_entry)?;
            }
            self.require_new_file = false;
            Ok(HistoryAppend {
                retained: self.entries.len(),
                removed,
                rewritten,
                bytes: self.encoded_len() as u64,
            })
        })();
        if result.is_err() {
            self.entries = previous_entries;
            self.encoded_bytes = previous_encoded_bytes;
            self.require_new_file = previous_require_new;
            if write_started {
                self.write_poisoned = true;
                self.entries.clear();
                self.encoded_bytes = HISTORY_HEADER.len();
            }
        }
        result
    }

    pub fn summary_at(&self, query_at_unix_seconds: i64) -> Result<HealthSummary, HistoryError> {
        if self.write_poisoned {
            return Err(HistoryError::new(
                HistoryErrorKind::Io,
                "history writer must be reloaded after a failed write",
            ));
        }
        let query_text = format_rfc3339_utc(query_at_unix_seconds)?;
        let lookback = self.limits.query_lookback.as_secs() as i64;
        let selected = self
            .entries
            .iter()
            .rfind(|entry| {
                entry.recorded_at_unix_seconds <= query_at_unix_seconds
                    && query_at_unix_seconds.saturating_sub(entry.recorded_at_unix_seconds)
                        <= lookback
            })
            .cloned();
        if let Some(entry) = selected.clone() {
            let state = entry
                .state
                .map(|state| state.to_string())
                .unwrap_or_else(|| "unknown".to_string());
            let line = format!(
                "At {query_text}, connection health was {state} for {}. {}",
                one_line(&entry.target),
                entry.monitor_line()
            );
            let evidence = format!(
                "recorded_at={}; sequence={}; target={}; resolved_target={}",
                format_rfc3339_utc(entry.recorded_at_unix_seconds)?,
                entry.sequence,
                one_line(&entry.target),
                entry
                    .resolved_target
                    .map(|address| address.to_string())
                    .unwrap_or_else(|| "unknown".to_string())
            );
            Ok(HealthSummary {
                query_at_unix_seconds,
                selected: Some(entry),
                line,
                evidence,
            })
        } else {
            Ok(HealthSummary {
                query_at_unix_seconds,
                selected: None,
                line: format!(
                    "At {query_text}, connection health was unknown: no history snapshot was recorded within {lookback} seconds before that time."
                ),
                evidence: "selected=null".to_string(),
            })
        }
    }

    fn empty(path: PathBuf, limits: HistoryLimits, require_new_file: bool) -> Self {
        Self {
            path,
            limits,
            entries: Vec::new(),
            encoded_bytes: HISTORY_HEADER.len(),
            require_new_file,
            write_sequence: 0,
            write_poisoned: false,
        }
    }

    fn parse(path: PathBuf, limits: HistoryLimits, bytes: &[u8]) -> Result<Self, HistoryError> {
        let text = std::str::from_utf8(bytes)
            .map_err(|error| HistoryError::new(HistoryErrorKind::Format, error.to_string()))?;
        let body = text.strip_prefix(HISTORY_HEADER).ok_or_else(|| {
            HistoryError::new(
                HistoryErrorKind::Format,
                "unsupported history header or version",
            )
        })?;
        if body.is_empty() {
            return Ok(Self {
                path,
                limits,
                entries: Vec::new(),
                encoded_bytes: HISTORY_HEADER.len(),
                require_new_file: false,
                write_sequence: 0,
                write_poisoned: false,
            });
        }
        if !body.ends_with('\n') {
            return Err(HistoryError::new(
                HistoryErrorKind::Format,
                "history record must end with a newline",
            ));
        }
        let mut entries = Vec::new();
        let mut encoded_bytes = HISTORY_HEADER.len();
        for (index, line) in body.split_terminator('\n').enumerate() {
            if line.is_empty() {
                return Err(HistoryError::new(
                    HistoryErrorKind::Format,
                    format!("empty history record at line {}", index + 2),
                ));
            }
            let entry = decode_entry(line).map_err(|error| {
                HistoryError::new(
                    error.kind,
                    format!(
                        "invalid history record at line {}: {}",
                        index + 2,
                        error.message
                    ),
                )
            })?;
            if entries.last().is_some_and(|previous: &HealthHistoryEntry| {
                previous.recorded_at_unix_seconds > entry.recorded_at_unix_seconds
            }) {
                return Err(HistoryError::new(
                    HistoryErrorKind::NonMonotonic,
                    "history file timestamps are not nondecreasing",
                ));
            }
            let canonical = encode_entry(&entry)?;
            if canonical != format!("{line}\n") {
                return Err(HistoryError::new(
                    HistoryErrorKind::Format,
                    format!("noncanonical history record at line {}", index + 2),
                ));
            }
            encoded_bytes += canonical.len();
            entries.push(entry);
        }
        Ok(Self {
            path,
            limits,
            entries,
            encoded_bytes,
            require_new_file: false,
            write_sequence: 0,
            write_poisoned: false,
        })
    }

    fn prune_retention(&mut self, now: i64) -> Result<usize, HistoryError> {
        let retention = self.limits.retention.as_secs() as i64;
        let mut removed = 0;
        while self
            .entries
            .first()
            .is_some_and(|entry| now.saturating_sub(entry.recorded_at_unix_seconds) > retention)
        {
            if let Some(expired) = self.entries.drain(0..1).next() {
                self.encoded_bytes -= encode_entry(&expired)?.len();
                removed += 1;
            }
        }
        Ok(removed)
    }

    fn encoded_len(&self) -> usize {
        self.encoded_bytes
    }

    fn append_line(&self, encoded_entry: &str) -> Result<(), HistoryError> {
        let mut file = OpenOptions::new().append(true).open(&self.path)?;
        file.write_all(encoded_entry.as_bytes())?;
        file.sync_data()?;
        Ok(())
    }

    fn write_new_file(&self, encoded_entry: &str) -> Result<(), HistoryError> {
        let mut file = create_new_options().open(&self.path)?;
        file.write_all(HISTORY_HEADER.as_bytes())?;
        file.write_all(encoded_entry.as_bytes())?;
        file.sync_all()?;
        Ok(())
    }

    fn rewrite(&mut self) -> Result<(), HistoryError> {
        let mut contents = String::from(HISTORY_HEADER);
        for entry in &self.entries {
            contents.push_str(&encode_entry(entry)?);
        }
        self.write_sequence = self.write_sequence.checked_add(1).ok_or_else(|| {
            HistoryError::new(
                HistoryErrorKind::Io,
                "history temporary-file sequence overflowed",
            )
        })?;
        let file_name = self.path.file_name().ok_or_else(|| {
            HistoryError::new(HistoryErrorKind::Format, "history path has no file name")
        })?;
        let temporary = self.path.with_file_name(format!(
            ".{}.{}.{}.tmp",
            file_name.to_string_lossy(),
            std::process::id(),
            self.write_sequence
        ));
        let mut file = create_new_options().open(&temporary)?;
        let result = (|| {
            file.write_all(contents.as_bytes())?;
            file.sync_all()?;
            replace_file(&temporary, &self.path)?;
            Ok(())
        })();
        if result.is_err() {
            let _ = fs::remove_file(&temporary);
        }
        result
    }
}

fn create_new_options() -> OpenOptions {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options
}

#[cfg(not(windows))]
fn replace_file(temporary: &Path, destination: &Path) -> io::Result<()> {
    fs::rename(temporary, destination)
}

#[cfg(windows)]
fn replace_file(temporary: &Path, destination: &Path) -> io::Result<()> {
    crate::windows::replace_file(temporary, destination)
}

fn encode_entry(entry: &HealthHistoryEntry) -> Result<String, HistoryError> {
    if entry.target.is_empty() {
        return Err(HistoryError::new(
            HistoryErrorKind::Format,
            "history target must not be empty",
        ));
    }
    validate_ratio(entry.timeout_ratio)?;
    validate_ratio(entry.error_ratio)?;
    validate_counts(entry.samples, entry.replies, entry.timeouts, entry.errors)?;
    let fields = vec![
        entry.recorded_at_unix_seconds.to_string(),
        entry.sequence.to_string(),
        duration_micros(entry.observed_at)?.to_string(),
        encode_string(&entry.target),
        encode_optional_string(
            entry
                .resolved_target
                .map(|address| address.to_string())
                .as_deref(),
        ),
        encode_state(entry.state).to_string(),
        if entry.fresh { "1" } else { "0" }.to_string(),
        encode_string(&entry.reason),
        entry.samples.to_string(),
        entry.replies.to_string(),
        entry.timeouts.to_string(),
        entry.errors.to_string(),
        encode_optional_duration(entry.mean_rtt)?,
        encode_optional_duration(entry.p95_rtt)?,
        encode_optional_duration(entry.jitter)?,
        encode_optional_ratio(entry.timeout_ratio)?,
        encode_optional_ratio(entry.error_ratio)?,
        encode_outcome(entry.last_outcome)?,
        encode_optional_string(entry.last_error.as_deref()),
    ];
    Ok(fields.join("\t") + "\n")
}

fn decode_entry(line: &str) -> Result<HealthHistoryEntry, HistoryError> {
    let fields = line.split('\t').collect::<Vec<_>>();
    if fields.len() != HISTORY_FIELD_COUNT {
        return Err(HistoryError::new(
            HistoryErrorKind::Format,
            format!(
                "expected {HISTORY_FIELD_COUNT} fields, found {}",
                fields.len()
            ),
        ));
    }
    let recorded_at_unix_seconds = parse_number(fields[0], "recorded timestamp")?;
    if recorded_at_unix_seconds < 0 {
        return Err(HistoryError::new(
            HistoryErrorKind::Format,
            "history timestamp must not be before 1970",
        ));
    }
    format_rfc3339_utc(recorded_at_unix_seconds)?;
    let target = decode_string(fields[3])?;
    if target.is_empty() {
        return Err(HistoryError::new(
            HistoryErrorKind::Format,
            "history target must not be empty",
        ));
    }
    let resolved_target = decode_optional_string(fields[4])?
        .map(|value| {
            value
                .parse::<IpAddr>()
                .map_err(|error| HistoryError::new(HistoryErrorKind::Format, error.to_string()))
        })
        .transpose()?;
    let timeout_ratio = decode_optional_ratio(fields[15])?;
    let error_ratio = decode_optional_ratio(fields[16])?;
    validate_ratio(timeout_ratio)?;
    validate_ratio(error_ratio)?;
    let entry = HealthHistoryEntry {
        recorded_at_unix_seconds,
        sequence: parse_number(fields[1], "sequence")?,
        observed_at: Duration::from_micros(parse_number(fields[2], "observed_at")?),
        target,
        resolved_target,
        state: decode_state(fields[5])?,
        fresh: match fields[6] {
            "0" => false,
            "1" => true,
            _ => {
                return Err(HistoryError::new(
                    HistoryErrorKind::Format,
                    "fresh must be 0 or 1",
                ));
            }
        },
        reason: decode_string(fields[7])?,
        samples: parse_number(fields[8], "samples")?,
        replies: parse_number(fields[9], "replies")?,
        timeouts: parse_number(fields[10], "timeouts")?,
        errors: parse_number(fields[11], "errors")?,
        mean_rtt: decode_optional_duration(fields[12])?,
        p95_rtt: decode_optional_duration(fields[13])?,
        jitter: decode_optional_duration(fields[14])?,
        timeout_ratio,
        error_ratio,
        last_outcome: decode_outcome(fields[17])?,
        last_error: decode_optional_string(fields[18])?,
    };
    validate_counts(entry.samples, entry.replies, entry.timeouts, entry.errors)?;
    Ok(entry)
}

fn validate_counts(
    samples: usize,
    replies: usize,
    timeouts: usize,
    errors: usize,
) -> Result<(), HistoryError> {
    let outcomes = replies
        .checked_add(timeouts)
        .and_then(|count| count.checked_add(errors))
        .ok_or_else(|| HistoryError::new(HistoryErrorKind::Format, "outcome counts overflowed"))?;
    if outcomes != samples {
        return Err(HistoryError::new(
            HistoryErrorKind::Format,
            "replies + timeouts + errors must equal samples",
        ));
    }
    Ok(())
}

fn parse_number<T>(field: &str, label: &str) -> Result<T, HistoryError>
where
    T: std::str::FromStr,
    T::Err: fmt::Display,
{
    field.parse::<T>().map_err(|error| {
        HistoryError::new(
            HistoryErrorKind::Format,
            format!("invalid {label}: {error}"),
        )
    })
}

fn duration_micros(duration: Duration) -> Result<u64, HistoryError> {
    u64::try_from(duration.as_micros()).map_err(|_| {
        HistoryError::new(
            HistoryErrorKind::Format,
            "history duration exceeds the supported microsecond range",
        )
    })
}

fn encode_optional_duration(duration: Option<Duration>) -> Result<String, HistoryError> {
    match duration {
        Some(value) => Ok(duration_micros(value)?.to_string()),
        None => Ok("~".to_string()),
    }
}

fn decode_optional_duration(field: &str) -> Result<Option<Duration>, HistoryError> {
    if field == "~" {
        Ok(None)
    } else {
        Ok(Some(Duration::from_micros(parse_number(
            field, "duration",
        )?)))
    }
}

fn validate_ratio(ratio: Option<f64>) -> Result<(), HistoryError> {
    if ratio.is_some_and(|value| !value.is_finite() || !(0.0..=1.0).contains(&value)) {
        return Err(HistoryError::new(
            HistoryErrorKind::Format,
            "history ratios must be finite and between 0 and 1",
        ));
    }
    Ok(())
}

fn encode_optional_ratio(ratio: Option<f64>) -> Result<String, HistoryError> {
    validate_ratio(ratio)?;
    Ok(ratio.map_or_else(|| "~".to_string(), |value| value.to_string()))
}

fn decode_optional_ratio(field: &str) -> Result<Option<f64>, HistoryError> {
    if field == "~" {
        Ok(None)
    } else {
        Ok(Some(parse_number(field, "ratio")?))
    }
}

fn encode_state(state: Option<GamingHealthState>) -> &'static str {
    match state {
        Some(GamingHealthState::Good) => "good",
        Some(GamingHealthState::Unstable) => "unstable",
        Some(GamingHealthState::Bad) => "bad",
        None => "unknown",
    }
}

fn decode_state(field: &str) -> Result<Option<GamingHealthState>, HistoryError> {
    match field {
        "good" => Ok(Some(GamingHealthState::Good)),
        "unstable" => Ok(Some(GamingHealthState::Unstable)),
        "bad" => Ok(Some(GamingHealthState::Bad)),
        "unknown" => Ok(None),
        _ => Err(HistoryError::new(
            HistoryErrorKind::Format,
            "invalid health state",
        )),
    }
}

fn encode_outcome(outcome: Option<ProbeOutcome>) -> Result<String, HistoryError> {
    Ok(match outcome {
        Some(ProbeOutcome::Reply(duration)) => format!("r{}", duration_micros(duration)?),
        Some(ProbeOutcome::Timeout) => "t".to_string(),
        Some(ProbeOutcome::Error) => "e".to_string(),
        None => "~".to_string(),
    })
}

fn decode_outcome(field: &str) -> Result<Option<ProbeOutcome>, HistoryError> {
    match field {
        "~" => Ok(None),
        "t" => Ok(Some(ProbeOutcome::Timeout)),
        "e" => Ok(Some(ProbeOutcome::Error)),
        _ => field
            .strip_prefix('r')
            .ok_or_else(|| HistoryError::new(HistoryErrorKind::Format, "invalid last outcome"))
            .and_then(|value| {
                Ok(Some(ProbeOutcome::Reply(Duration::from_micros(
                    parse_number(value, "reply RTT")?,
                ))))
            }),
    }
}

fn encode_optional_string(value: Option<&str>) -> String {
    value.map_or_else(
        || "~".to_string(),
        |value| format!("={}", encode_string(value)),
    )
}

fn decode_optional_string(field: &str) -> Result<Option<String>, HistoryError> {
    if field == "~" {
        Ok(None)
    } else if let Some(value) = field.strip_prefix('=') {
        Ok(Some(decode_string(value)?))
    } else {
        Err(HistoryError::new(
            HistoryErrorKind::Format,
            "optional string must start with = or be ~",
        ))
    }
}

fn encode_string(value: &str) -> String {
    let mut encoded = String::new();
    for byte in value.as_bytes() {
        if (b' '..=b'~').contains(byte) && *byte != b'%' {
            encoded.push(*byte as char);
        } else {
            encoded.push_str(&format!("%{byte:02X}"));
        }
    }
    encoded
}

fn decode_string(field: &str) -> Result<String, HistoryError> {
    let bytes = field.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] != b'%' {
            if !(b' '..=b'~').contains(&bytes[index]) {
                return Err(HistoryError::new(
                    HistoryErrorKind::Format,
                    "raw string bytes must be printable ASCII or percent-encoded",
                ));
            }
            decoded.push(bytes[index]);
            index += 1;
            continue;
        }
        if index + 2 >= bytes.len() {
            return Err(HistoryError::new(
                HistoryErrorKind::Format,
                "incomplete percent escape",
            ));
        }
        let high = hex_value(bytes[index + 1])?;
        let low = hex_value(bytes[index + 2])?;
        decoded.push(high * 16 + low);
        index += 3;
    }
    String::from_utf8(decoded)
        .map_err(|error| HistoryError::new(HistoryErrorKind::Format, error.to_string()))
}

fn hex_value(byte: u8) -> Result<u8, HistoryError> {
    match byte {
        b'0'..=b'9' => Ok(byte - b'0'),
        b'a'..=b'f' => Ok(byte - b'a' + 10),
        b'A'..=b'F' => Ok(byte - b'A' + 10),
        _ => Err(HistoryError::new(
            HistoryErrorKind::Format,
            "invalid percent escape",
        )),
    }
}

fn one_line(value: &str) -> String {
    value
        .chars()
        .map(|character| {
            if character.is_control() || character.is_whitespace() {
                ' '
            } else {
                character
            }
        })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(256)
        .collect()
}
