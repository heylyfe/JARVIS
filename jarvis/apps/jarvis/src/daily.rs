use daily_core::{
    app::Config,
    time::{system_now, system_zone},
    today::{today, TodayEntryKind},
};

use crate::{
    adapters::{DailyBrief, DailyEntry, DailyEntryKind, DailyPort},
    cancellation::CancelToken,
    error::{CoreError, Result},
};

#[derive(Clone, Debug)]
pub struct LocalDaily {
    config: Config,
}

impl LocalDaily {
    pub fn new(config: Config) -> Self {
        Self { config }
    }

    pub fn for_user() -> Self {
        Self::new(Config::for_user())
    }
}

impl DailyPort for LocalDaily {
    fn today(&self, cancel: &CancelToken) -> Result<DailyBrief> {
        cancel.check()?;
        let timezone = system_zone().map_err(|error| {
            CoreError::ToolUnavailable(format!("Daily timezone is unavailable: {error}"))
        })?;
        let entries = today(&self.config, system_now(), timezone)
            .map_err(|error| CoreError::ToolFailed(format!("Daily brief failed: {error}")))?;
        cancel.check()?;
        Ok(DailyBrief {
            entries: entries
                .into_iter()
                .map(|entry| DailyEntry {
                    id: entry.id,
                    title: entry.title,
                    subtitle: entry.subtitle,
                    kind: match entry.kind {
                        TodayEntryKind::Event => DailyEntryKind::Event,
                        TodayEntryKind::Alarm => DailyEntryKind::Alarm,
                    },
                    start_unix_ms: entry.start_unix_ms,
                })
                .collect(),
            synthetic: false,
        })
    }
}
