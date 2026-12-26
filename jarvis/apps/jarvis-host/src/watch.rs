//! Watches files written by the settings server: quiet hours in the Jarvis
//! settings file, and short pill notices in `pill-events.jsonl`.
//!
//! The host reads the settings file again about once a second, so a switch in
//! Settings applies without a restart. Pill notices are read only from lines
//! appended after the host starts; older lines never replay.

use chrono::{Local, Timelike};
use jarvis_settings::settings::{JarvisSettings, Paths};
use std::io::{Read, Seek, SeekFrom};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// How often the host re-reads quiet hours and new pill notices.
pub const WATCH_POLL: Duration = Duration::from_secs(1);

/// What one poll found: the quiet-hours state and any new pill notices.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WatchUpdate {
    pub quiet: bool,
    pub notices: Vec<String>,
}

pub struct HostWatch {
    paths: Paths,
    clock: Box<dyn Fn() -> u16 + Send>,
    quiet_flag: Option<Arc<AtomicBool>>,
    offset: u64,
    started: bool,
    next_poll: Option<Instant>,
    quiet: bool,
    last_error: Option<String>,
}

impl HostWatch {
    /// Watches the real settings file with the PC's local clock.
    pub fn new(paths: Paths) -> Self {
        Self {
            paths,
            clock: Box::new(local_minute_of_day),
            quiet_flag: None,
            offset: 0,
            started: false,
            next_poll: None,
            quiet: false,
            last_error: None,
        }
    }

    /// Fixed local minute of day (0..1439), for tests.
    pub fn with_fixed_minute(mut self, minute: u16) -> Self {
        self.clock = Box::new(move || minute.min(24 * 60 - 1));
        self
    }

    /// Minute source for tests that move the clock, such as across midnight.
    pub fn with_clock<F>(mut self, clock: F) -> Self
    where
        F: Fn() -> u16 + Send + 'static,
    {
        self.clock = Box::new(clock);
        self
    }

    /// The host TTS wrapper reads this flag to mute speech in quiet hours.
    pub fn with_quiet_flag(mut self, flag: Arc<AtomicBool>) -> Self {
        self.quiet_flag = Some(flag);
        self
    }

    pub fn current_quiet(&self) -> bool {
        self.quiet
    }

    /// Checks quiet hours and new pill notices, at most once per `WATCH_POLL`.
    pub fn poll(&mut self, now: Instant) -> WatchUpdate {
        if !self.started {
            self.started = true;
            // Start at the current end of the notice file so old notices do
            // not replay when the host starts.
            self.offset = std::fs::metadata(&self.paths.pill_events)
                .map(|meta| meta.len())
                .unwrap_or(0);
        }
        if self.next_poll.is_some_and(|at| now < at) {
            return WatchUpdate {
                quiet: self.quiet,
                notices: Vec::new(),
            };
        }
        self.next_poll = Some(now + WATCH_POLL);
        let minute = (self.clock)();
        self.quiet = self.read_quiet(minute);
        if let Some(flag) = &self.quiet_flag {
            flag.store(self.quiet, Ordering::Release);
        }
        let notices = self.read_new_notices();
        WatchUpdate {
            quiet: self.quiet,
            notices,
        }
    }

    fn read_quiet(&mut self, minute: u16) -> bool {
        match JarvisSettings::load(&self.paths) {
            Ok((settings, _)) => {
                self.last_error = None;
                settings.quiet_hours.is_quiet_minute(minute)
            }
            Err(error) => {
                if self.last_error.as_deref() != Some(error.as_str()) {
                    eprintln!("jarvis-host: could not read settings for quiet hours: {error}");
                    self.last_error = Some(error);
                }
                self.quiet
            }
        }
    }

    fn read_new_notices(&mut self) -> Vec<String> {
        let Ok(mut file) = std::fs::File::open(&self.paths.pill_events) else {
            return Vec::new();
        };
        let len = file.metadata().map(|meta| meta.len()).unwrap_or(0);
        if len < self.offset {
            self.offset = 0;
        }
        if len == self.offset {
            return Vec::new();
        }
        if file.seek(SeekFrom::Start(self.offset)).is_err() {
            return Vec::new();
        }
        let mut text = String::new();
        if file.read_to_string(&mut text).is_err() {
            return Vec::new();
        }
        // Consume only complete lines; a line still being written waits for
        // the next poll.
        let complete = text.rfind('\n').map(|at| at + 1).unwrap_or(0);
        if complete == 0 {
            return Vec::new();
        }
        self.offset += complete as u64;
        text[..complete]
            .lines()
            .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
            .filter_map(|value| {
                value
                    .get("text")
                    .and_then(serde_json::Value::as_str)
                    .map(|text| text.trim().to_string())
            })
            .filter(|text| !text.is_empty())
            .collect()
    }
}

/// Local time as minutes after midnight, 0..1439.
pub fn local_minute_of_day() -> u16 {
    let now = Local::now();
    (now.hour() * 60 + now.minute()) as u16
}

#[cfg(test)]
mod tests {
    use super::*;
    use jarvis_settings::settings::QuietHoursConfig;

    fn temp_paths() -> (Paths, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::custom(
            dir.path().join("Jarvis/settings.json"),
            dir.path().join("Jarvis/models"),
            None,
        );
        (paths, dir)
    }

    fn set_quiet(paths: &Paths, quiet: QuietHoursConfig) {
        let (mut settings, _) = JarvisSettings::load(paths).unwrap();
        settings.quiet_hours = quiet;
        settings.save(paths).unwrap();
    }

    #[test]
    fn watch_reads_quiet_hours_and_only_new_notices() {
        let (paths, _dir) = temp_paths();
        set_quiet(
            &paths,
            QuietHoursConfig {
                enabled: true,
                start: "22:00".to_string(),
                end: "07:00".to_string(),
            },
        );
        // Old notice written before the host starts must not replay.
        std::fs::write(&paths.pill_events, "{\"text\":\"Old notice\"}\n").unwrap();
        let flag = Arc::new(AtomicBool::new(false));
        let mut watch = HostWatch::new(paths.clone())
            .with_fixed_minute(23 * 60)
            .with_quiet_flag(Arc::clone(&flag));

        let t0 = Instant::now();
        let first = watch.poll(t0);
        assert!(first.quiet, "23:00 is inside 22:00-07:00");
        assert!(first.notices.is_empty(), "old notice is skipped");
        assert!(flag.load(Ordering::Acquire), "quiet flag follows quiet hours");

        let mut file = std::fs::OpenOptions::new()
            .append(true)
            .open(&paths.pill_events)
            .unwrap();
        use std::io::Write;
        writeln!(file, "{{\"text\":\"Download finished\"}}").unwrap();
        writeln!(file, "{{\"text\":\"llama.cpp restarted once\"}}").unwrap();
        // A line without a newline is not consumed yet.
        write!(file, "{{\"text\":\"Half written\"}}").unwrap();
        drop(file);

        assert!(
            watch.poll(t0 + Duration::from_millis(500)).notices.is_empty(),
            "poll is throttled to once a second"
        );
        let second = watch.poll(t0 + WATCH_POLL);
        assert_eq!(
            second.notices,
            vec![
                "Download finished".to_string(),
                "llama.cpp restarted once".to_string()
            ]
        );
        assert!(second.notices.iter().all(|text| text != "Old notice"));

        let mut file = std::fs::OpenOptions::new()
            .append(true)
            .open(&paths.pill_events)
            .unwrap();
        writeln!(file).unwrap();
        drop(file);
        let third = watch.poll(t0 + WATCH_POLL * 2);
        assert_eq!(third.notices, vec!["Half written".to_string()]);
        assert!(watch
            .poll(t0 + WATCH_POLL * 3)
            .notices
            .is_empty());

        // Turning quiet hours off applies at the next poll.
        set_quiet(
            &paths,
            QuietHoursConfig {
                enabled: false,
                start: "22:00".to_string(),
                end: "07:00".to_string(),
            },
        );
        let fourth = watch.poll(t0 + WATCH_POLL * 4);
        assert!(!fourth.quiet);
        assert!(!flag.load(Ordering::Acquire));
        assert!((0..1440).contains(&local_minute_of_day()));
    }

    #[test]
    fn quiet_hours_crossing_midnight_follow_the_clock_and_clear_at_the_end() {
        use std::sync::atomic::AtomicU16;

        let (paths, _dir) = temp_paths();
        set_quiet(
            &paths,
            QuietHoursConfig {
                enabled: true,
                start: "22:00".to_string(),
                end: "07:00".to_string(),
            },
        );
        let minute = Arc::new(AtomicU16::new(21 * 60 + 59));
        let flag = Arc::new(AtomicBool::new(false));
        let clock = Arc::clone(&minute);
        let mut watch = HostWatch::new(paths)
            .with_clock(move || clock.load(Ordering::SeqCst))
            .with_quiet_flag(Arc::clone(&flag));
        let t0 = Instant::now();

        assert!(!watch.poll(t0).quiet, "21:59 is before quiet hours");
        assert!(!flag.load(Ordering::Acquire));
        let steps = [
            (22 * 60, true),
            (23 * 60 + 59, true),
            (0, true),
            (6 * 60 + 59, true),
            (7 * 60, false),
            (12 * 60, false),
            (0, true),
        ];
        for (step, (minute_of_day, want)) in steps.into_iter().enumerate() {
            minute.store(minute_of_day, Ordering::SeqCst);
            let update = watch.poll(t0 + WATCH_POLL * (step as u32 + 1));
            assert_eq!(update.quiet, want, "quiet state at minute {minute_of_day}");
            assert_eq!(
                flag.load(Ordering::Acquire),
                want,
                "speech flag at minute {minute_of_day}"
            );
            assert!(update.notices.is_empty());
        }
    }

    #[test]
    fn guard_stop_message_follows_quiet_hours() {
        use crate::QuietTts;
        use lyfe_voice::contract::Language;
        use lyfe_voice::tts::{MockTtsProvider, TtsProvider};
        use lyfe_voice::{CancellationToken, TtsRequest};

        let (paths, _dir) = temp_paths();
        set_quiet(
            &paths,
            QuietHoursConfig {
                enabled: true,
                start: "22:00".to_string(),
                end: "07:00".to_string(),
            },
        );
        let flag = Arc::new(AtomicBool::new(false));
        let mut watch = HostWatch::new(paths.clone())
            .with_fixed_minute(23 * 60)
            .with_quiet_flag(Arc::clone(&flag));
        let t0 = Instant::now();
        assert!(watch.poll(t0).quiet);

        let provider = QuietTts::new(Arc::new(MockTtsProvider::default()), Arc::clone(&flag));
        let request = TtsRequest::new(
            1,
            "I could not find a working way to do that. I was about to press return again, so I stopped."
                .to_string(),
            Language::English,
        );
        let cancel = CancellationToken::new();
        let muted = provider.synthesize(&request, &cancel).unwrap();
        assert_eq!(muted.duration_ms(), 10, "the guard message is silent in quiet hours");
        assert!(muted.samples.iter().all(|sample| *sample == 0.0));

        set_quiet(
            &paths,
            QuietHoursConfig {
                enabled: false,
                start: "22:00".to_string(),
                end: "07:00".to_string(),
            },
        );
        assert!(!watch.poll(t0 + WATCH_POLL).quiet);
        let spoken = provider.synthesize(&request, &cancel).unwrap();
        assert!(spoken.duration_ms() >= 120, "the guard message is spoken after quiet hours");
        assert!(spoken.samples.iter().any(|sample| sample.abs() > 0.0));
    }
}
