use std::collections::BTreeMap;
use std::error::Error;
use std::fmt;

use crate::Advice;

const HIGH_RESIDUAL_SHARE: f64 = 0.20;
const DOMINANT_APP_SHARE: f64 = 0.50;
const MAX_RENDERED_APPS: usize = 5;
const MAX_RENDER_WIDTH: usize = 256;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct UsageTotals {
    pub bytes_sent: u64,
    pub bytes_received: u64,
}

impl UsageTotals {
    pub const fn new(bytes_sent: u64, bytes_received: u64) -> Self {
        Self {
            bytes_sent,
            bytes_received,
        }
    }

    pub fn total(self) -> u128 {
        self.bytes_sent as u128 + self.bytes_received as u128
    }

    fn checked_add(self, other: Self) -> Option<Self> {
        Some(Self {
            bytes_sent: self.bytes_sent.checked_add(other.bytes_sent)?,
            bytes_received: self.bytes_received.checked_add(other.bytes_received)?,
        })
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AttributedUsage {
    pub id: String,
    pub name: String,
    pub totals: UsageTotals,
}

impl AttributedUsage {
    pub fn new(id: impl Into<String>, name: impl Into<String>, totals: UsageTotals) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            totals,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct UsageWindow {
    pub start_unix_seconds: u64,
    pub end_unix_seconds: u64,
    pub granularity_seconds: u64,
    pub aggregate: UsageTotals,
    pub attributed: Vec<AttributedUsage>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ApplicationUsage {
    pub id: String,
    pub name: String,
    pub totals: UsageTotals,
}

impl ApplicationUsage {
    pub fn total(&self) -> u128 {
        self.totals.total()
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct UsageReconciliation {
    pub aggregate: UsageTotals,
    pub attributed: UsageTotals,
    pub applications: Vec<ApplicationUsage>,
    pub unattributed: UsageTotals,
}

impl UsageReconciliation {
    pub fn render(&self, bar_width: usize) -> String {
        let bar_width = bar_width.min(MAX_RENDER_WIDTH);
        let aggregate_total = self.aggregate.total();
        if aggregate_total == 0 {
            return "no usage recorded\n".to_string();
        }
        let mut output = String::new();
        for application in self.applications.iter().take(MAX_RENDERED_APPS) {
            let name = if application.name.is_empty() {
                &application.id
            } else {
                &application.name
            };
            output.push_str(&render_usage_row(
                name,
                application.totals,
                aggregate_total,
                bar_width,
            ));
        }
        if self.applications.len() > MAX_RENDERED_APPS {
            output.push_str(&format!(
                "... {} more applications\n",
                self.applications.len() - MAX_RENDERED_APPS
            ));
        }
        output.push_str(&render_usage_row(
            "Unattributed",
            self.unattributed,
            aggregate_total,
            bar_width,
        ));
        output
    }

    pub fn advice(&self) -> Advice {
        let aggregate_total = self.aggregate.total();
        if aggregate_total == 0 {
            return Advice::new(
                "No usage was recorded in this closed window; this is not an error.",
                "aggregate bytes_sent=0 bytes_received=0",
            );
        }
        let residual_share = self.unattributed.total() as f64 / aggregate_total as f64;
        let top_application = self.applications.first();
        let top_share = top_application.map_or(0.0, |application| {
            application.total() as f64 / aggregate_total as f64
        });
        let top_name = top_application.map_or("none", |application| {
            if application.name.is_empty() {
                &application.id
            } else {
                &application.name
            }
        });
        let evidence = format!(
            "aggregate={} bytes, attributed={} bytes, unattributed={} bytes ({:.1}%), top app={} ({:.1}%)",
            aggregate_total,
            self.attributed.total(),
            self.unattributed.total(),
            residual_share * 100.0,
            top_name,
            top_share * 100.0
        );
        if residual_share >= HIGH_RESIDUAL_SHARE {
            return Advice::new(
                "Some usage is unattributed; do not assign those bytes to the listed apps.",
                evidence,
            );
        }
        if top_share >= DOMINANT_APP_SHARE {
            return Advice::new(
                format!("{top_name} dominates this window; review its activity before changing settings."),
                evidence,
            );
        }
        Advice::new(
            "No single app dominates this window; compare aligned closed windows before drawing a conclusion.",
            evidence,
        )
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum UsageError {
    InvalidGranularity,
    InvalidWindow,
    OpenWindow,
    MisalignedWindow,
    EmptyAttributionId,
    ConflictingAttributionName(String),
    ArithmeticOverflow,
    AttributedExceedsAggregate,
}

impl fmt::Display for UsageError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidGranularity => write!(formatter, "window granularity must be positive"),
            Self::InvalidWindow => write!(formatter, "window start must be before its end"),
            Self::OpenWindow => write!(formatter, "window is still open"),
            Self::MisalignedWindow => {
                write!(formatter, "window boundaries must align to its granularity")
            }
            Self::EmptyAttributionId => write!(formatter, "attribution ID must not be empty"),
            Self::ConflictingAttributionName(id) => {
                write!(formatter, "attribution ID {id} has conflicting names")
            }
            Self::ArithmeticOverflow => write!(formatter, "usage arithmetic overflowed"),
            Self::AttributedExceedsAggregate => {
                write!(formatter, "attributed usage exceeds aggregate usage")
            }
        }
    }
}

impl Error for UsageError {}

pub fn reconcile_closed_window(
    window: &UsageWindow,
    now_unix_seconds: u64,
) -> Result<UsageReconciliation, UsageError> {
    if window.granularity_seconds == 0 {
        return Err(UsageError::InvalidGranularity);
    }
    if window.start_unix_seconds >= window.end_unix_seconds {
        return Err(UsageError::InvalidWindow);
    }
    if window.end_unix_seconds > now_unix_seconds {
        return Err(UsageError::OpenWindow);
    }
    if !window
        .start_unix_seconds
        .is_multiple_of(window.granularity_seconds)
        || !window
            .end_unix_seconds
            .is_multiple_of(window.granularity_seconds)
    {
        return Err(UsageError::MisalignedWindow);
    }

    let mut grouped = BTreeMap::<String, (String, UsageTotals)>::new();
    for entry in &window.attributed {
        if entry.id.is_empty() {
            return Err(UsageError::EmptyAttributionId);
        }
        if let Some((name, totals)) = grouped.get_mut(&entry.id) {
            if name != &entry.name {
                return Err(UsageError::ConflictingAttributionName(entry.id.clone()));
            }
            *totals = totals
                .checked_add(entry.totals)
                .ok_or(UsageError::ArithmeticOverflow)?;
        } else {
            grouped.insert(entry.id.clone(), (entry.name.clone(), entry.totals));
        }
    }
    let attributed = grouped
        .values()
        .try_fold(UsageTotals::default(), |total, (_, entry)| {
            total.checked_add(*entry)
        })
        .ok_or(UsageError::ArithmeticOverflow)?;
    let unattributed = UsageTotals {
        bytes_sent: window
            .aggregate
            .bytes_sent
            .checked_sub(attributed.bytes_sent)
            .ok_or(UsageError::AttributedExceedsAggregate)?,
        bytes_received: window
            .aggregate
            .bytes_received
            .checked_sub(attributed.bytes_received)
            .ok_or(UsageError::AttributedExceedsAggregate)?,
    };
    let mut applications = grouped
        .into_iter()
        .map(|(id, (name, totals))| ApplicationUsage { id, name, totals })
        .collect::<Vec<_>>();
    applications.sort_by(|left, right| {
        right
            .total()
            .cmp(&left.total())
            .then_with(|| left.id.cmp(&right.id))
    });
    Ok(UsageReconciliation {
        aggregate: window.aggregate,
        attributed,
        applications,
        unattributed,
    })
}

fn render_usage_row(
    name: &str,
    totals: UsageTotals,
    aggregate_total: u128,
    bar_width: usize,
) -> String {
    let share = totals.total() as f64 / aggregate_total as f64;
    let filled = (share * bar_width as f64).round() as usize;
    let filled = filled.min(bar_width);
    format!(
        "{} [{}{}] {:.1}% bytes_sent={} bytes_received={}\n",
        name,
        "#".repeat(filled),
        "-".repeat(bar_width - filled),
        share * 100.0,
        totals.bytes_sent,
        totals.bytes_received
    )
}
