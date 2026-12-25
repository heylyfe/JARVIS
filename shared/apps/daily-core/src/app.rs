use crate::calculator::{self, Category, Mode};
use crate::calendar::{
    datetime_from_ms, Calendar, CalendarError, CalendarView, DayView, Event, EventTime, Frequency,
    Recurrence, RecurrenceRule,
};
use crate::clock::{
    AlarmRepeat, Clock, ClockError, ClockNow, Fired, FiredKind, TimerStatus, FOCUS_TIMER_MS,
};
use crate::notes::{Note, Notes, NotesError};
use crate::schedule::HandedOff;
use crate::time::{self, TimeError};
use crate::world_clock::WorldClocks;
use chrono::{NaiveDate, NaiveDateTime};
use chrono_tz::Tz;
use notifications_core::{DeliveryBackend, Notifier};
use std::collections::BTreeSet;
use std::fmt;
use std::path::PathBuf;

#[derive(Clone, Debug)]
pub struct Config {
    pub data_dir: PathBuf,
    pub notes_root: PathBuf,
}

impl Config {
    pub fn for_user() -> Self {
        #[cfg(windows)]
        {
            let app_data = std::env::var_os("APPDATA")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from("."));
            let profile = std::env::var_os("USERPROFILE")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from("."));
            Self {
                data_dir: app_data.join("LyfeOS").join("Daily"),
                notes_root: profile
                    .join("Documents")
                    .join("LyfeOS Notes")
                    .join("Sticky Notes"),
            }
        }
        #[cfg(not(windows))]
        {
            let data_home = std::env::var_os("XDG_DATA_HOME")
                .map(PathBuf::from)
                .or_else(|| {
                    std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share"))
                })
                .unwrap_or_else(|| PathBuf::from("."));
            Self {
                data_dir: data_home.join("lyfeos").join("daily"),
                notes_root: data_home
                    .join("lyfeos")
                    .join("LyfeOS Notes")
                    .join("Sticky Notes"),
            }
        }
    }

    pub fn clock_path(&self) -> PathBuf {
        self.data_dir.join("clock.json")
    }

    pub fn calendar_root(&self) -> PathBuf {
        self.data_dir.join("calendar").join("events")
    }

    pub fn reminder_path(&self) -> PathBuf {
        self.data_dir.join("calendar-reminders.json")
    }

    pub fn clock_handed_path(&self) -> PathBuf {
        self.data_dir.join("clock-scheduled.json")
    }

    pub fn calendar_handed_path(&self) -> PathBuf {
        self.data_dir.join("calendar-scheduled.json")
    }

    pub fn sheet_path(&self) -> PathBuf {
        self.data_dir.join("sums.txt")
    }

    pub fn world_clocks_path(&self) -> PathBuf {
        self.data_dir.join("world-clocks.json")
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Command {
    Calculate {
        mode: Mode,
        expression: String,
    },
    Convert {
        category: Category,
        value: String,
        from: String,
        to: String,
    },
    TimerStart {
        label: String,
        duration_ms: u64,
    },
    TimerPause(u64),
    TimerResume(u64),
    TimerCancel(u64),
    StopwatchStart,
    StopwatchPause,
    StopwatchReset,
    AlarmAdd {
        label: String,
        when: String,
    },
    AlarmRepeat {
        label: String,
        repeat: AlarmRepeat,
    },
    AlarmCancel(u64),
    WorldAdd(String),
    WorldRemove(String),
    WorldList,
    CalendarToday,
    CalendarWeek(NaiveDate),
    CalendarMonth(i32, u32),
    CalendarImport(PathBuf),
    CalendarExport(PathBuf),
    EventAdd {
        start: NaiveDateTime,
        end: NaiveDateTime,
        timezone: Tz,
        summary: String,
    },
    /// A typed sentence such as `dentist Tuesday 3pm`.
    EventNew {
        text: String,
    },
    EventRepeat {
        uid: String,
        frequency: Frequency,
        interval: u32,
    },
    EventReminder {
        uid: String,
        minutes: u32,
    },
    EventDelete {
        uid: String,
    },
    Tick,
    Status,
    NotesList,
    NoteNew {
        title: String,
    },
    NoteCapture,
    NoteInbox {
        path: String,
    },
    NoteOpen {
        path: String,
    },
    NoteSave {
        path: String,
    },
    NoteDelete {
        path: String,
    },
    Help,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Response {
    pub lines: Vec<String>,
    pub editor: Option<Note>,
}

impl Response {
    fn lines(lines: Vec<String>) -> Self {
        Self {
            lines,
            editor: None,
        }
    }

    fn one(line: impl Into<String>) -> Self {
        Self::lines(vec![line.into()])
    }
}

#[derive(Debug)]
pub struct DailyError(pub String);

impl fmt::Display for DailyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for DailyError {}

impl From<calculator::CalculatorError> for DailyError {
    fn from(error: calculator::CalculatorError) -> Self {
        Self(error.to_string())
    }
}

impl From<CalendarError> for DailyError {
    fn from(error: CalendarError) -> Self {
        Self(error.to_string())
    }
}

impl From<ClockError> for DailyError {
    fn from(error: ClockError) -> Self {
        Self(error.to_string())
    }
}

impl From<NotesError> for DailyError {
    fn from(error: NotesError) -> Self {
        Self(error.to_string())
    }
}

impl From<TimeError> for DailyError {
    fn from(error: TimeError) -> Self {
        Self(error.to_string())
    }
}

impl From<String> for DailyError {
    fn from(error: String) -> Self {
        Self(error)
    }
}

pub struct Daily<B: DeliveryBackend> {
    config: Config,
    calendar: Calendar,
    clock: Clock,
    notes: Notes,
    notifier: Notifier<B>,
    last_reminder_minute: Option<u64>,
    clock_handed: HandedOff,
    calendar_handed: HandedOff,
}

impl<B: DeliveryBackend> Daily<B> {
    pub fn load(config: Config, notifier: Notifier<B>) -> Result<Self, DailyError> {
        let calendar = Calendar::open(config.calendar_root(), config.reminder_path())?;
        let clock = Clock::load(&config.clock_path())?;
        let notes = Notes::new(config.notes_root.clone());
        Ok(Self {
            clock_handed: HandedOff::load(&config.clock_handed_path()),
            calendar_handed: HandedOff::load(&config.calendar_handed_path()),
            config,
            calendar,
            clock,
            notes,
            notifier,
            last_reminder_minute: None,
        })
    }

    pub fn calendar(&self) -> &Calendar {
        &self.calendar
    }

    pub fn clock(&self) -> &Clock {
        &self.clock
    }

    pub fn notes(&self) -> &Notes {
        &self.notes
    }

    pub fn notifier(&self) -> &Notifier<B> {
        &self.notifier
    }

    pub fn execute(
        &mut self,
        command: Command,
        note_text: &str,
        now: ClockNow,
    ) -> Result<Response, DailyError> {
        let timezone = time::system_zone().unwrap_or(chrono_tz::Tz::UTC);
        self.execute_with_zone(command, note_text, now, timezone)
    }

    pub fn execute_with_zone(
        &mut self,
        command: Command,
        note_text: &str,
        now: ClockNow,
        timezone: Tz,
    ) -> Result<Response, DailyError> {
        let clock = matches!(
            command,
            Command::TimerStart { .. }
                | Command::TimerPause(_)
                | Command::TimerResume(_)
                | Command::TimerCancel(_)
                | Command::AlarmAdd { .. }
                | Command::AlarmRepeat { .. }
                | Command::AlarmCancel(_)
        );
        let calendar = matches!(
            command,
            Command::EventAdd { .. }
                | Command::EventNew { .. }
                | Command::EventRepeat { .. }
                | Command::EventReminder { .. }
                | Command::EventDelete { .. }
                | Command::CalendarImport(_)
        );
        let mut response = self.run(command, note_text, now, timezone)?;
        if clock {
            response.lines.extend(self.schedule_clock(now));
        }
        if calendar {
            response.lines.extend(self.schedule_calendar(now, timezone));
        }
        Ok(response)
    }

    fn run(
        &mut self,
        command: Command,
        note_text: &str,
        now: ClockNow,
        timezone: Tz,
    ) -> Result<Response, DailyError> {
        match command {
            Command::Calculate { mode, expression } => {
                Ok(Response::one(calculator::evaluate_text(&expression, mode)?))
            }
            Command::Convert {
                category,
                value,
                from,
                to,
            } => Ok(Response::one(calculator::convert_text(
                category, &value, &from, &to,
            )?)),
            Command::TimerStart { label, duration_ms } => {
                let id = self.update_clock(|clock| clock.start_timer(&label, duration_ms, now))?;
                Ok(Response::one(format!("timer {id} started")))
            }
            Command::TimerPause(id) => {
                self.update_clock(|clock| clock.pause_timer(id, now))?;
                Ok(Response::one(format!("timer {id} paused")))
            }
            Command::TimerResume(id) => {
                self.update_clock(|clock| clock.resume_timer(id, now))?;
                Ok(Response::one(format!("timer {id} resumed")))
            }
            Command::TimerCancel(id) => {
                self.update_clock(|clock| clock.cancel_timer(id))?;
                Ok(Response::one(format!("timer {id} cancelled")))
            }
            Command::StopwatchStart => {
                self.update_clock(|clock| clock.start_stopwatch(now))?;
                Ok(Response::one("stopwatch started"))
            }
            Command::StopwatchPause => {
                self.update_clock(|clock| clock.pause_stopwatch(now))?;
                Ok(Response::one(format!(
                    "stopwatch paused at {}",
                    format_duration(self.clock.stopwatch().elapsed(now.unix_ms))
                )))
            }
            Command::StopwatchReset => {
                self.update_clock(|clock| {
                    clock.reset_stopwatch();
                    Ok(())
                })?;
                Ok(Response::one("stopwatch reset"))
            }
            Command::AlarmAdd { label, when } => {
                let at_unix_ms = time::parse_when(&when)?;
                let id = self.update_clock(|clock| clock.add_alarm(&label, at_unix_ms, now))?;
                Ok(Response::one(format!("alarm {id} set for {when}")))
            }
            Command::AlarmRepeat { label, repeat } => {
                let id =
                    self.update_clock(|clock| clock.add_repeating_alarm(&label, repeat, now))?;
                Ok(Response::one(format!("repeating alarm {id} set")))
            }
            Command::AlarmCancel(id) => {
                self.update_clock(|clock| clock.cancel_alarm(id))?;
                Ok(Response::one(format!("alarm {id} cancelled")))
            }
            Command::WorldAdd(zone) => {
                let mut clocks = WorldClocks::load(&self.config.world_clocks_path())?;
                let added = clocks.add_zone(&zone)?;
                if added {
                    clocks.save(&self.config.world_clocks_path())?;
                }
                Ok(Response::one(if added {
                    format!("added world clock {zone}")
                } else {
                    format!("world clock {zone} already exists")
                }))
            }
            Command::WorldRemove(zone) => {
                let mut clocks = WorldClocks::load(&self.config.world_clocks_path())?;
                let removed = clocks.remove_zone(&zone)?;
                if removed {
                    clocks.save(&self.config.world_clocks_path())?;
                }
                Ok(Response::one(if removed {
                    format!("removed world clock {zone}")
                } else {
                    format!("world clock {zone} was not present")
                }))
            }
            Command::WorldList => {
                let clocks = WorldClocks::load(&self.config.world_clocks_path())?;
                Ok(Response::lines(
                    clocks
                        .times(now)?
                        .into_iter()
                        .map(|clock| {
                            format!(
                                "{} — {} {}",
                                clock.zone.name(),
                                clock.local.format("%Y-%m-%d %H:%M:%S %Z"),
                                clock.local.format("%:z")
                            )
                        })
                        .collect(),
                ))
            }
            Command::CalendarToday => {
                self.calendar.reload()?;
                let date = datetime_from_ms(now.unix_ms)?
                    .with_timezone(&timezone)
                    .date_naive();
                let day = self.calendar.day(date, timezone)?;
                Ok(Response::lines(format_day(&day, timezone)))
            }
            Command::CalendarWeek(start) => {
                self.calendar.reload()?;
                let view = self.calendar.week(start, timezone)?;
                Ok(Response::lines(format_view(&view)))
            }
            Command::CalendarMonth(year, month) => {
                self.calendar.reload()?;
                let view = self.calendar.month(year, month, timezone)?;
                Ok(Response::lines(format_view(&view)))
            }
            Command::CalendarImport(path) => {
                let report = self
                    .calendar
                    .import_file(&path, datetime_from_ms(now.unix_ms)?)?;
                let mut line = format!(
                    "imported {} event(s); {} duplicate(s) skipped",
                    report.imported, report.duplicates
                );
                if let Some(first) = report.skipped.first() {
                    line.push_str(&format!(
                        "; {} not imported ({first})",
                        report.skipped.len()
                    ));
                }
                Ok(Response::one(line))
            }
            Command::CalendarExport(path) => {
                self.calendar.reload()?;
                self.calendar
                    .export_file(&path, datetime_from_ms(now.unix_ms)?)?;
                Ok(Response::one(format!("exported {}", path.display())))
            }
            Command::EventAdd {
                start,
                end,
                timezone: event_timezone,
                summary,
            } => {
                let event = Event::new(
                    Event::generate_uid(),
                    summary,
                    EventTime::Local(start, event_timezone),
                    EventTime::Local(end, event_timezone),
                );
                let uid = event.uid.clone();
                self.calendar
                    .add_event(event, datetime_from_ms(now.unix_ms)?)?;
                Ok(Response::one(format!("created event {uid}")))
            }
            Command::EventNew { text } => {
                // Launcher adds events too, and all of them are rescheduled below.
                self.calendar.reload()?;
                let current = datetime_from_ms(now.unix_ms)?;
                let quick = crate::quick::parse(
                    &text,
                    current.with_timezone(&timezone).naive_local(),
                    timezone,
                )
                .ok_or_else(|| {
                    DailyError("add a day or a time, such as: dentist Tuesday 3pm".into())
                })?;
                let line = format!("Added “{}” · {}", quick.summary, quick.when());
                self.calendar.add_event(quick.into_event(), current)?;
                Ok(Response::one(line))
            }
            Command::EventRepeat {
                uid,
                frequency,
                interval,
            } => {
                let mut event = self.event(&uid)?;
                let mut rule = match event.recurrence.clone() {
                    Recurrence::Repeating { rule, .. } => rule,
                    Recurrence::Once => RecurrenceRule::default(),
                };
                rule.interval = interval;
                event.recurrence = Recurrence::Repeating { frequency, rule };
                self.calendar
                    .replace_event(event, datetime_from_ms(now.unix_ms)?)?;
                Ok(Response::one(format!("updated recurrence for {uid}")))
            }
            Command::EventReminder { uid, minutes } => {
                let mut event = self.event(&uid)?;
                event.reminder_minutes = (minutes != 0).then_some(minutes);
                self.calendar
                    .replace_event(event, datetime_from_ms(now.unix_ms)?)?;
                Ok(Response::one(format!("updated reminder for {uid}")))
            }
            Command::EventDelete { uid } => {
                let event = self.calendar.delete_event(&uid)?;
                Ok(Response::one(format!("Deleted “{}”.", event.summary)))
            }
            Command::Tick => {
                let mut lines = self.tick_clock(now)?;
                lines.extend(self.tick_calendar(now, timezone)?);
                Ok(Response::lines(lines))
            }
            Command::Status => Ok(Response::lines(self.status(now))),
            Command::NotesList => {
                let notes = self.notes.list()?;
                Ok(Response::lines(if notes.is_empty() {
                    vec!["no sticky notes".into()]
                } else {
                    notes
                        .iter()
                        .map(|note| format!("{} — {}", note.path, note.title))
                        .collect()
                }))
            }
            Command::NoteNew { title } => {
                let note = self.notes.create(&title, note_text)?;
                Ok(Response {
                    lines: vec![format!("created {}", note.path)],
                    editor: Some(note),
                })
            }
            Command::NoteCapture => {
                let note = self.notes.quick_capture(now.unix_ms)?;
                Ok(Response {
                    lines: vec![format!("created {}", note.path)],
                    editor: Some(note),
                })
            }
            #[cfg(feature = "notepad-inbox")]
            Command::NoteInbox { path } => {
                let inbox = self.notes.send_to_inbox(&path)?;
                Ok(Response::one(format!(
                    "created {inbox}; original {path} kept"
                )))
            }
            #[cfg(not(feature = "notepad-inbox"))]
            Command::NoteInbox { .. } => Err(DailyError(
                "Notepad Inbox handoff is available only in Notes".into(),
            )),
            Command::NoteOpen { path } => {
                let note = self.notes.open(&path)?;
                Ok(Response {
                    lines: vec![format!("opened {} — {}", note.path, note.title)],
                    editor: Some(note),
                })
            }
            Command::NoteSave { path } => {
                let note = self.notes.save(&path, note_text)?;
                Ok(Response {
                    lines: vec![format!("saved {}", note.path)],
                    editor: Some(note),
                })
            }
            Command::NoteDelete { path } => {
                let trash = self.notes.delete(&path)?;
                Ok(Response::one(format!(
                    "moved {path} to {}",
                    trash.display()
                )))
            }
            Command::Help => Ok(Response::lines(help_lines())),
        }
    }

    pub fn tick_clock(&mut self, now: ClockNow) -> Result<Vec<String>, DailyError> {
        let mut next = self.saved_clock();
        let settled = next.settle(now, &self.clock_handed)?;
        let report = next.tick(now, &mut self.notifier)?;
        if !settled.is_empty() || !report.fired.is_empty() {
            next.save(&self.config.clock_path())?;
        }
        self.clock = next;
        let line = |fired: &Fired, what: &str| {
            format!(
                "{} {} {what}: {}",
                match fired.kind {
                    FiredKind::Timer => "timer",
                    FiredKind::Alarm => "alarm",
                },
                fired.id,
                fired.label
            )
        };
        let mut lines = settled
            .iter()
            .map(|fired| line(fired, "went off while Clock was closed"))
            .chain(report.fired.iter().map(|fired| line(fired, "finished")))
            .collect::<Vec<_>>();
        lines.extend(
            report
                .retry
                .into_iter()
                .map(|label| format!("notification failed; will retry: {label}")),
        );
        lines.extend(self.schedule_clock(now));
        Ok(lines)
    }

    pub fn tick_calendar(
        &mut self,
        now: ClockNow,
        timezone: Tz,
    ) -> Result<Vec<String>, DailyError> {
        let mut lines = Vec::new();
        let minute = now.unix_ms / 60_000;
        if self.last_reminder_minute != Some(minute) {
            let mut next_calendar = self.calendar.clone();
            let reminders =
                next_calendar.tick(now, timezone, &self.calendar_handed, &mut self.notifier)?;
            self.calendar = next_calendar;
            self.last_reminder_minute = Some(minute);
            lines.extend(reminders.settled.into_iter().map(|summary| {
                format!("event reminder came while Calendar was closed: {summary}")
            }));
            lines.extend(
                reminders
                    .notified
                    .into_iter()
                    .map(|summary| format!("event reminder: {summary}")),
            );
            lines.extend(
                reminders
                    .retry
                    .into_iter()
                    .map(|summary| format!("event notification failed; will retry: {summary}")),
            );
            lines.extend(self.schedule_calendar(now, timezone));
        }
        Ok(lines)
    }

    /// Keeps the system's copy of upcoming alerts in step. Problems are
    /// reported, never fatal: alerts still work while the app is open.
    fn schedule_clock(&mut self, now: ClockNow) -> Option<String> {
        let result = self
            .clock
            .upcoming(now)
            .map_err(|error| error.to_string())
            .and_then(|items| {
                self.clock_handed.sync(
                    &self.config.clock_handed_path(),
                    "daily-clock",
                    items,
                    &mut self.notifier,
                )
            });
        schedule_problem(result)
    }

    fn schedule_calendar(&mut self, now: ClockNow, timezone: Tz) -> Option<String> {
        let result = self
            .calendar
            .upcoming(now, timezone)
            .map_err(|error| error.to_string())
            .and_then(|items| {
                self.calendar_handed.sync(
                    &self.config.calendar_handed_path(),
                    "daily-calendar",
                    items,
                    &mut self.notifier,
                )
            });
        schedule_problem(result)
    }

    fn event(&self, uid: &str) -> Result<Event, DailyError> {
        self.calendar
            .events()
            .iter()
            .find(|event| event.uid == uid)
            .cloned()
            .ok_or_else(|| DailyError(format!("unknown event UID {uid}")))
    }

    /// Launcher and Clock both write this file: start from what is saved, or
    /// one would erase the other's timers and alarms.
    fn saved_clock(&self) -> Clock {
        let path = self.config.clock_path();
        match Clock::load(&path) {
            Ok(clock) if path.exists() => clock,
            _ => self.clock.clone(),
        }
    }

    fn update_clock<R>(
        &mut self,
        update: impl FnOnce(&mut Clock) -> Result<R, ClockError>,
    ) -> Result<R, DailyError> {
        let mut next = self.saved_clock();
        let result = update(&mut next)?;
        next.save(&self.config.clock_path())?;
        self.clock = next;
        Ok(result)
    }

    fn status(&self, now: ClockNow) -> Vec<String> {
        let mut lines = Vec::new();
        if self.clock.timers().is_empty() {
            lines.push("no timers".into());
        } else {
            for timer in self.clock.timers() {
                lines.push(format!(
                    "timer {} {}: {} remaining — {}",
                    timer.id,
                    match timer.status {
                        TimerStatus::Running => "running",
                        TimerStatus::Paused => "paused",
                        TimerStatus::Completed => "completed",
                    },
                    format_duration(timer.remaining(now.unix_ms)),
                    timer.label
                ));
            }
        }
        if self.clock.alarms().is_empty() {
            lines.push("no alarms".into());
        } else {
            for alarm in self.clock.alarms() {
                lines.push(format!(
                    "alarm {} @{} {}: {}",
                    alarm.id,
                    alarm.at_unix_ms,
                    if alarm.repeat.is_some() {
                        "repeating"
                    } else if alarm.fired {
                        "fired"
                    } else {
                        "pending"
                    },
                    alarm.label
                ));
            }
        }
        lines.push(format!(
            "stopwatch {}: {}",
            if self.clock.stopwatch().running() {
                "running"
            } else {
                "paused"
            },
            format_duration(self.clock.stopwatch().elapsed(now.unix_ms))
        ));
        lines
    }
}

fn schedule_problem(result: Result<(), String>) -> Option<String> {
    result
        .err()
        .map(|error| format!("alerts only work while this window is open: {error}"))
}

fn format_view(view: &CalendarView) -> Vec<String> {
    view.days
        .iter()
        .flat_map(|day| format_day(day, view.timezone))
        .collect()
}

fn format_day(day: &DayView, timezone: Tz) -> Vec<String> {
    let mut lines = vec![format!("{}:", day.date)];
    if day.events.is_empty() {
        lines.push("  —".into());
    }
    for occurrence in &day.events {
        lines.push(format!(
            "  {} | {} | {}",
            occurrence.when(timezone),
            occurrence.event.summary,
            occurrence.event.uid
        ));
    }
    lines
}

pub fn parse_command(line: &str) -> Result<Command, DailyError> {
    let line = line.trim();
    if line.is_empty() {
        return Err(DailyError("empty command; type help".into()));
    }
    let (name, rest) = line
        .split_once(char::is_whitespace)
        .map(|(name, rest)| (name, rest.trim()))
        .unwrap_or((line, ""));
    let fail = || DailyError(format!("invalid {name} command; type help"));
    match name.to_ascii_lowercase().as_str() {
        "calc" | "calculate" => Ok(Command::Calculate {
            mode: Mode::Standard,
            expression: required(rest, fail)?.to_owned(),
        }),
        "sci" | "scientific" => Ok(Command::Calculate {
            mode: Mode::ScientificDegrees,
            expression: required(rest, fail)?.to_owned(),
        }),
        "convert" => {
            let parts = rest.split_whitespace().collect::<Vec<_>>();
            if parts.len() != 4 {
                return Err(fail());
            }
            Ok(Command::Convert {
                category: Category::parse(parts[0]).ok_or_else(|| {
                    DailyError(
                        "category must be length, mass, temperature, time, data, speed or volume"
                            .into(),
                    )
                })?,
                value: parts[1].to_owned(),
                from: parts[2].to_owned(),
                to: parts[3].to_owned(),
            })
        }
        "timer" => parse_timer(rest).ok_or_else(fail),
        "stopwatch" => match rest {
            "start" => Ok(Command::StopwatchStart),
            "pause" => Ok(Command::StopwatchPause),
            "reset" => Ok(Command::StopwatchReset),
            _ => Err(fail()),
        },
        "alarm" => parse_alarm(rest).ok_or_else(fail),
        "world" => parse_world(rest).ok_or_else(fail),
        "calendar" => parse_calendar(rest).ok_or_else(fail),
        "event" => parse_event(rest).ok_or_else(fail),
        "tick" if rest.is_empty() => Ok(Command::Tick),
        "status" if rest.is_empty() => Ok(Command::Status),
        "note" | "notes" => parse_note(rest).ok_or_else(fail),
        "help" if rest.is_empty() => Ok(Command::Help),
        _ => Err(fail()),
    }
}

fn required(value: &str, fail: impl FnOnce() -> DailyError) -> Result<&str, DailyError> {
    if value.is_empty() {
        Err(fail())
    } else {
        Ok(value)
    }
}

fn parse_timer(rest: &str) -> Option<Command> {
    let (action, tail) = rest
        .split_once(char::is_whitespace)
        .map(|(action, tail)| (action, tail.trim()))
        .unwrap_or((rest, ""));
    match action {
        "pomodoro" | "focus" => Some(Command::TimerStart {
            label: if tail.is_empty() {
                "Pomodoro focus".to_owned()
            } else {
                tail.to_owned()
            },
            duration_ms: FOCUS_TIMER_MS,
        }),
        "pause" | "resume" | "cancel" => {
            let id = parse_id(tail)?;
            match action {
                "pause" => Some(Command::TimerPause(id)),
                "resume" => Some(Command::TimerResume(id)),
                _ => Some(Command::TimerCancel(id)),
            }
        }
        "start" => {
            let (duration, label) = tail
                .split_once(char::is_whitespace)
                .map(|(duration, label)| (duration, label.trim()))
                .unwrap_or((tail, "timer"));
            Some(Command::TimerStart {
                label: label.to_owned(),
                duration_ms: parse_duration(duration)?,
            })
        }
        _ => {
            let (duration, label) = rest
                .split_once(char::is_whitespace)
                .map(|(duration, label)| (duration, label.trim()))
                .unwrap_or((rest, "timer"));
            Some(Command::TimerStart {
                label: label.to_owned(),
                duration_ms: parse_duration(duration)?,
            })
        }
    }
}

fn parse_alarm(rest: &str) -> Option<Command> {
    let (action, tail) = rest
        .split_once(char::is_whitespace)
        .map(|(action, tail)| (action, tail.trim()))
        .unwrap_or((rest, ""));
    if action == "cancel" {
        return Some(Command::AlarmCancel(parse_id(tail)?));
    }
    if action == "repeat" {
        let mut parts = tail.split_whitespace();
        let minute_of_day = parse_local_minute(parts.next()?)?;
        let weekdays = parse_weekdays(parts.next()?)?;
        let timezone = parts.next()?.to_owned();
        let label = parts.collect::<Vec<_>>().join(" ");
        return Some(Command::AlarmRepeat {
            label: if label.is_empty() {
                "alarm".to_owned()
            } else {
                label
            },
            repeat: AlarmRepeat {
                weekdays,
                timezone,
                minute_of_day,
            },
        });
    }
    let (when, label) = if action == "add" {
        tail.split_once(char::is_whitespace)
            .map(|(when, label)| (when, label.trim()))
            .unwrap_or((tail, "alarm"))
    } else {
        rest.split_once(char::is_whitespace)
            .map(|(when, label)| (when, label.trim()))
            .unwrap_or((rest, "alarm"))
    };
    if when.is_empty() {
        return None;
    }
    Some(Command::AlarmAdd {
        label: label.to_owned(),
        when: when.to_owned(),
    })
}

fn parse_local_minute(value: &str) -> Option<u32> {
    let (hour, minute) = value.split_once(':')?;
    let hour = hour.parse::<u32>().ok()?;
    let minute = minute.parse::<u32>().ok()?;
    if hour >= 24 || minute >= 60 {
        return None;
    }
    Some(hour * 60 + minute)
}

fn parse_weekdays(value: &str) -> Option<BTreeSet<u8>> {
    let mut days = BTreeSet::new();
    for part in value.split(',') {
        let day = match part.to_ascii_lowercase().as_str() {
            "mon" | "monday" => 0,
            "tue" | "tuesday" => 1,
            "wed" | "wednesday" => 2,
            "thu" | "thursday" => 3,
            "fri" | "friday" => 4,
            "sat" | "saturday" => 5,
            "sun" | "sunday" => 6,
            _ => return None,
        };
        days.insert(day);
    }
    if days.is_empty() {
        None
    } else {
        Some(days)
    }
}

fn parse_world(rest: &str) -> Option<Command> {
    let (action, zone) = word(rest);
    match action {
        "list" if zone.is_empty() => Some(Command::WorldList),
        "add" if !zone.is_empty() && !zone.contains(char::is_whitespace) => {
            Some(Command::WorldAdd(zone.to_owned()))
        }
        "remove" if !zone.is_empty() && !zone.contains(char::is_whitespace) => {
            Some(Command::WorldRemove(zone.to_owned()))
        }
        _ => None,
    }
}

fn parse_calendar(rest: &str) -> Option<Command> {
    let (action, tail) = word(rest);
    match action {
        "today" if tail.is_empty() => Some(Command::CalendarToday),
        "week" => NaiveDate::parse_from_str(tail, "%Y-%m-%d")
            .ok()
            .map(Command::CalendarWeek),
        "month" => {
            let (year, month) = tail.split_once('-')?;
            let year = year.parse::<i32>().ok()?;
            let month = month.parse::<u32>().ok()?;
            NaiveDate::from_ymd_opt(year, month, 1)?;
            Some(Command::CalendarMonth(year, month))
        }
        "import" if !tail.is_empty() => Some(Command::CalendarImport(PathBuf::from(tail))),
        "export" if !tail.is_empty() => Some(Command::CalendarExport(PathBuf::from(tail))),
        _ => None,
    }
}

fn parse_event(rest: &str) -> Option<Command> {
    let (action, tail) = word(rest);
    match action {
        "add" => {
            let (start, tail) = word(tail);
            let (end, tail) = word(tail);
            let (timezone, summary) = word(tail);
            if summary.is_empty() {
                return None;
            }
            Some(Command::EventAdd {
                start: time::parse_naive(start).ok()?,
                end: time::parse_naive(end).ok()?,
                timezone: timezone.parse::<Tz>().ok()?,
                summary: summary.to_owned(),
            })
        }
        "new" if !tail.is_empty() => Some(Command::EventNew {
            text: tail.to_owned(),
        }),
        "repeat" => {
            let (uid, tail) = word(tail);
            let (frequency, tail) = word(tail);
            let (interval, extra) = word(tail);
            if uid.is_empty() || !extra.is_empty() {
                return None;
            }
            Some(Command::EventRepeat {
                uid: uid.to_owned(),
                frequency: Frequency::parse(frequency)?,
                interval: interval.parse::<u32>().ok()?,
            })
        }
        "reminder" => {
            let (uid, tail) = word(tail);
            let (minutes, extra) = word(tail);
            if uid.is_empty() || !extra.is_empty() {
                return None;
            }
            Some(Command::EventReminder {
                uid: uid.to_owned(),
                minutes: minutes.parse::<u32>().ok()?,
            })
        }
        "delete" if !tail.is_empty() => Some(Command::EventDelete {
            uid: tail.to_owned(),
        }),
        _ => None,
    }
}

fn word(input: &str) -> (&str, &str) {
    let input = input.trim();
    input
        .split_once(char::is_whitespace)
        .map(|(word, rest)| (word, rest.trim()))
        .unwrap_or((input, ""))
}

fn parse_note(rest: &str) -> Option<Command> {
    if rest.is_empty() || rest == "list" {
        return Some(Command::NotesList);
    }
    if rest == "capture" {
        return Some(Command::NoteCapture);
    }
    let (action, value) = rest
        .split_once(char::is_whitespace)
        .map(|(action, value)| (action, value.trim()))
        .unwrap_or((rest, ""));
    if value.is_empty() {
        return None;
    }
    match action {
        "new" => Some(Command::NoteNew {
            title: value.to_owned(),
        }),
        "inbox" => Some(Command::NoteInbox {
            path: value.to_owned(),
        }),
        "open" => Some(Command::NoteOpen {
            path: value.to_owned(),
        }),
        "save" => Some(Command::NoteSave {
            path: value.to_owned(),
        }),
        "delete" => Some(Command::NoteDelete {
            path: value.to_owned(),
        }),
        _ => None,
    }
}

fn parse_id(value: &str) -> Option<u64> {
    value.parse::<u64>().ok().filter(|id| *id != 0)
}

pub fn parse_duration(value: &str) -> Option<u64> {
    if value.is_empty() {
        return None;
    }
    if value.bytes().all(|byte| byte.is_ascii_digit()) {
        return value.parse::<u64>().ok()?.checked_mul(1000);
    }
    let bytes = value.as_bytes();
    let mut position = 0;
    let mut total = 0u64;
    while position < bytes.len() {
        let start = position;
        while position < bytes.len() && bytes[position].is_ascii_digit() {
            position += 1;
        }
        if start == position {
            return None;
        }
        let number = value[start..position].parse::<u64>().ok()?;
        let remaining = &value[position..];
        let (unit, multiplier) = [
            ("ms", 1u64),
            ("s", 1000),
            ("m", 60_000),
            ("h", 3_600_000),
            ("d", 86_400_000),
        ]
        .into_iter()
        .find(|(unit, _)| remaining.starts_with(unit))?;
        position += unit.len();
        total = total.checked_add(number.checked_mul(multiplier)?)?;
    }
    Some(total)
}

pub fn format_duration(milliseconds: u64) -> String {
    let hours = milliseconds / 3_600_000;
    let minutes = (milliseconds / 60_000) % 60;
    let seconds = (milliseconds / 1000) % 60;
    let millis = milliseconds % 1000;
    format!("{hours:02}:{minutes:02}:{seconds:02}.{millis:03}")
}

pub fn help_lines() -> Vec<String> {
    [
        "calc <expression> | sci <expression>",
        "convert <length|mass|temperature|time|data|speed|volume> <value> <from> <to>",
        "timer start <duration> [label] | timer pomodoro|focus [label] | timer pause|resume|cancel <id>",
        "stopwatch start|pause|reset | status | tick",
        "alarm add <YYYY-MM-DDTHH:MM[:SS]|@unix-ms> [label] | alarm repeat <HH:MM> <Mon,Wed,Fri> <IANA-zone> [label] | alarm cancel <id>",
        "world list | world add|remove <IANA-zone>",
        "calendar today | calendar week <YYYY-MM-DD> | calendar month <YYYY-MM>",
        "event add <start> <end> <IANA-zone> <summary> | event repeat <uid> <DAILY|WEEKLY|MONTHLY|YEARLY> <interval>",
        "event new dentist Tuesday 3pm (no time means all day) | event reminder <uid> <minutes; 0 disables> | event delete <uid> | calendar import|export <path.ics>",
        "note list | note new <title> | note capture | note open|save|delete|inbox <file.md>",
        "Durations: 500ms, 30s, 5m, 2h, 1d, 1h30m; a bare number is seconds.",
        "Apps: Calculator accepts typed convert commands; CLI note save reads stdin. No currency conversion.",
    ]
    .into_iter()
    .map(str::to_owned)
    .collect()
}
