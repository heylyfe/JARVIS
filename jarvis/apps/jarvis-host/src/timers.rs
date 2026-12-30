//! Timers, alarms, reminders and the stopwatch by voice. They go into Clock's
//! own file, which its window reads again every second, and to Windows, which
//! rings them with Clock closed.

use crate::quick_answers::{asked, clock_en, clock_fr, digits};
use chrono::{DateTime, Days, TimeZone, Utc};
use chrono_tz::Tz;
use daily_core::app::{Command, Daily};
use daily_core::calendar::resolve_local;
use daily_core::clock::{Clock, ClockNow, FiredKind, TimerStatus};
use lyfe_voice::contract::Language::{self, English, French};
use notifications_core::{
    DeliveryBackend, FakeBackend, FixedActivity, FixedPresence, Notifier, PolicyState,
    SystemPresence,
};
use std::path::Path;

use crate::voice_timers::TimerAlert;

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Ask {
    Timer {
        ms: u64,
        label: String,
    },
    Alarm {
        at: DateTime<Tz>,
        label: String,
        remind: bool,
    },
    CancelTimers {
        all: bool,
    },
    CancelAlarms {
        all: bool,
    },
    PauseTimer,
    ResumeTimer,
    TimeLeft,
    Alarms,
    StartStopwatch,
    StopStopwatch,
    /// A timer or a reminder, but not for when.
    Unclear {
        timer: bool,
    },
}

const MINUTE: u64 = 60_000;
const HOUR: u64 = 60 * MINUTE;
const LONGEST: u64 = 365 * 24 * HOUR;

#[rustfmt::skip]
const FIXED: &[(Ask, Language, &[&str])] = &[
    (Ask::CancelTimers { all: false }, English, &[
        "cancel timer", "cancel the timer", "cancel my timer", "stop the timer", "stop timer",
        "delete the timer",
    ]),
    (Ask::CancelTimers { all: false }, French, &[
        "annule le minuteur", "arrête le minuteur", "annule le timer", "arrête le timer",
        "supprime le minuteur",
    ]),
    (Ask::CancelTimers { all: true }, English, &[
        "cancel all timers", "cancel all my timers", "cancel the timers", "stop all timers",
    ]),
    (Ask::CancelTimers { all: true }, French, &[
        "annule tous les minuteurs", "annule les minuteurs", "arrête tous les minuteurs",
    ]),
    (Ask::CancelAlarms { all: false }, English, &[
        "cancel the alarm", "cancel my alarm", "cancel alarm", "cancel the reminder",
        "cancel my reminder",
    ]),
    (Ask::CancelAlarms { all: false }, French, &[
        "annule l'alarme", "annule le réveil", "annule le rappel", "annule mon réveil",
    ]),
    (Ask::CancelAlarms { all: true }, English, &[
        "cancel all alarms", "cancel all my alarms", "cancel all reminders",
        "cancel all my reminders",
    ]),
    (Ask::CancelAlarms { all: true }, French, &[
        "annule toutes les alarmes", "annule tous les rappels", "annule tous les réveils",
    ]),
    (Ask::PauseTimer, English, &["pause the timer", "pause timer", "pause my timer"]),
    (Ask::PauseTimer, French, &["mets le minuteur en pause", "pause le minuteur"]),
    (Ask::ResumeTimer, English, &[
        "resume the timer", "resume timer", "resume my timer", "continue the timer",
    ]),
    (Ask::ResumeTimer, French, &["reprends le minuteur", "relance le minuteur"]),
    (Ask::TimeLeft, English, &[
        "how much time is left", "how much time is left on the timer", "how long is left",
        "how much time left", "time left", "how much longer", "what are my timers",
        "show my timers",
    ]),
    (Ask::TimeLeft, French, &[
        "combien de temps il reste", "combien de temps reste-t-il", "il reste combien de temps",
        "temps restant",
    ]),
    (Ask::Alarms, English, &[
        "what are my alarms", "what are my reminders", "when is my alarm", "my alarms",
        "my reminders", "when is my next alarm", "do i have an alarm",
    ]),
    (Ask::Alarms, French, &[
        "quelles sont mes alarmes", "quels sont mes rappels", "mes alarmes", "mes rappels",
        "quand sonne mon réveil",
    ]),
    (Ask::StartStopwatch, English, &["start the stopwatch", "start stopwatch", "start a stopwatch"]),
    (Ask::StartStopwatch, French, &["lance le chronomètre", "démarre le chronomètre", "lance le chrono"]),
    (Ask::StopStopwatch, English, &["stop the stopwatch", "stop stopwatch", "pause the stopwatch"]),
    (Ask::StopStopwatch, French, &["arrête le chronomètre", "arrête le chrono"]),
];

/// None when this is about something else.
pub(crate) fn parse(text: &str, now: DateTime<Tz>) -> Option<(Ask, Language)> {
    let said = asked(text);
    if let Some((ask, language, _)) = FIXED
        .iter()
        .find(|(_, _, phrases)| phrases.contains(&said.as_str()))
    {
        return Some((ask.clone(), *language));
    }
    let in_original = |label: &str| as_said(text, label);
    if let Some((ask, language)) = reminder(&said, now, &in_original) {
        return Some((ask, language));
    }
    if let Some((ask, language)) = alarm(&said, now) {
        return Some((ask, language));
    }
    timer(&said, &in_original)
}

fn strip<'a>(said: &'a str, starts: &[&str]) -> Option<&'a str> {
    starts
        .iter()
        .find_map(|start| said.strip_prefix(start))
        .map(str::trim)
}

fn timer(said: &str, in_original: &dyn Fn(&str) -> String) -> Option<(Ask, Language)> {
    for (names, verbs, articles, joins, label_joins, language) in [
        (
            &["timer"][..],
            &["set ", "start ", "make ", "create ", "give me ", "put on "][..],
            &["a ", "an ", "the ", "me a ", "another "][..],
            &["for ", "of "][..],
            &["for ", "called ", "named ", "to "][..],
            English,
        ),
        (
            &["minuteur", "minuterie", "timer"],
            &[
                "mets-moi ",
                "mets ",
                "lance ",
                "démarre ",
                "règle ",
                "crée ",
                "programme ",
            ],
            &["un ", "une ", "le ", "la "],
            &["de ", "pour ", "d'"],
            &["pour ", "appelé ", "nommé "],
            French,
        ),
    ] {
        let verb = strip(said, verbs);
        // "Timer" is a French word too, so it needs a French verb there.
        if verb.is_none() && language == French && said.contains("timer") {
            continue;
        }
        let rest = verb.unwrap_or(said);
        let rest = strip(rest, articles).unwrap_or(rest);
        let padded = format!(" {rest} ");
        let Some((before, after)) = names
            .iter()
            .find_map(|name| padded.split_once(&format!(" {name} ")))
        else {
            continue;
        };
        let (before, after) = (before.trim(), after.trim());
        let after = strip(after, joins).unwrap_or(after);
        let found = if before.is_empty() {
            // "timer for 5 minutes for the pasta"
            split_where(after, |time, label| {
                let ms = duration(time, language)?;
                let label = if label.is_empty() {
                    ""
                } else {
                    strip(label, label_joins)?
                };
                Some((ms, label.to_string()))
            })
        } else if let Some(ms) = duration(before, language) {
            Some((ms, after.to_string()))
        } else {
            duration(after, language).map(|ms| (ms, before.to_string()))
        };
        return match found {
            Some((ms, label)) => Some((
                Ask::Timer {
                    ms,
                    label: in_original(&label),
                },
                language,
            )),
            // "What is a timer" is a question; "set a timer" is not.
            None if verb.is_some() => Some((Ask::Unclear { timer: true }, language)),
            None => continue,
        };
    }
    None
}

/// Tries every place between two words, the longest first part first.
fn split_where<T>(said: &str, found: impl Fn(&str, &str) -> Option<T>) -> Option<T> {
    let ends = said
        .match_indices(' ')
        .map(|(at, _)| at)
        .collect::<Vec<_>>();
    std::iter::once(said.len())
        .chain(ends.into_iter().rev())
        .find_map(|at| found(said[..at].trim(), said[at..].trim()))
}

fn alarm(said: &str, now: DateTime<Tz>) -> Option<(Ask, Language)> {
    for (starts, waking, language) in [
        (
            &[
                "set an alarm",
                "set the alarm",
                "set my alarm",
                "set alarm",
                "alarm for ",
                "alarm at ",
            ][..],
            false,
            English,
        ),
        (&["wake me up", "wake me"], true, English),
        (
            &[
                "mets une alarme",
                "mets un réveil",
                "mets le réveil",
                "mets mon réveil",
                "règle une alarme",
            ],
            false,
            French,
        ),
        (&["réveille-moi", "réveille moi"], true, French),
    ] {
        let Some(when) = strip(said, starts) else {
            continue;
        };
        let ask = match moment(when, now, waking || said.contains("réveil"), language) {
            Some(at) => Ask::Alarm {
                at,
                label: String::new(),
                remind: false,
            },
            None => Ask::Unclear { timer: false },
        };
        return Some((ask, language));
    }
    None
}

fn reminder(
    said: &str,
    now: DateTime<Tz>,
    in_original: &dyn Fn(&str) -> String,
) -> Option<(Ask, Language)> {
    let (rest, language) = match strip(said, &["remind me ", "set a reminder "]) {
        Some(rest) => (rest, English),
        None => (
            strip(said, &["rappelle-moi ", "rappelle moi ", "rappelez-moi "])?,
            French,
        ),
    };
    let (whats, whens): (&[&str], &[&str]) = match language {
        French => (
            &["de ", "d'", "que ", "qu'"],
            &["dans ", "à ", "demain", "ce soir", "aujourd'hui"],
        ),
        _ => (
            &["to ", "that ", "about ", "for "],
            &["in ", "at ", "tomorrow", "tonight", "today", "this "],
        ),
    };
    let is_when = |text: &str| whens.iter().any(|start| text.starts_with(start));
    let at = |text: &str| moment(text, now, false, language).filter(|_| is_when(text));
    let found = if let Some(what) = strip(rest, whats).filter(|_| !is_when(rest)) {
        // The first place where all the rest is a time: "... tomorrow at 9".
        what.match_indices(' ')
            .find_map(|(space, _)| Some((at(what[space..].trim())?, what[..space].trim())))
    } else if is_when(rest) {
        rest.match_indices(' ')
            .rev()
            .find_map(|(space, _)| Some((at(&rest[..space])?, strip(rest[space..].trim(), whats)?)))
    } else {
        // "Remind me what a black hole is" is a question.
        return None;
    };
    let ask = match found {
        // "on Monday at 9" must not ring today.
        Some((at, what)) if !names_a_day(what) => Ask::Alarm {
            at,
            label: in_original(what.trim_end_matches(',')),
            remind: true,
        },
        _ => Ask::Unclear { timer: false },
    };
    Some((ask, language))
}

fn names_a_day(text: &str) -> bool {
    const DAYS: &[&str] = &[
        "monday",
        "tuesday",
        "wednesday",
        "thursday",
        "friday",
        "saturday",
        "sunday",
        "weekend",
        "week",
        "month",
        "every",
        "daily",
        "lundi",
        "mardi",
        "mercredi",
        "jeudi",
        "vendredi",
        "samedi",
        "dimanche",
        "semaine",
        "mois",
        "chaque",
        "tous",
        "toutes",
        "tomorrow",
        "demain",
        "today",
        "aujourd'hui",
    ];
    text.split([' ', ',']).any(|word| DAYS.contains(&word))
}

/// "in 10 minutes", "at 5 pm", "tomorrow at 7:30". None for a time that has
/// passed or that is not all understood.
fn moment(said: &str, now: DateTime<Tz>, waking: bool, language: Language) -> Option<DateTime<Tz>> {
    if let Some(ms) = strip(said, &["in ", "dans "]).and_then(|rest| duration(rest, language)) {
        return Some(now + chrono::TimeDelta::milliseconds(ms as i64));
    }
    // What a word says: tomorrow or today, and morning or afternoon.
    type Hint = (&'static str, Option<u64>, Option<bool>);
    const HINTS: &[Hint] = &[
        ("tomorrow morning", Some(1), Some(false)),
        ("tomorrow afternoon", Some(1), Some(true)),
        ("tomorrow evening", Some(1), Some(true)),
        ("tomorrow", Some(1), None),
        ("this morning", Some(0), Some(false)),
        ("this afternoon", Some(0), Some(true)),
        ("this evening", Some(0), Some(true)),
        ("tonight", Some(0), Some(true)),
        ("today", Some(0), None),
        ("in the morning", None, Some(false)),
        ("in the afternoon", None, Some(true)),
        ("in the evening", None, Some(true)),
        ("demain matin", Some(1), Some(false)),
        ("demain après-midi", Some(1), Some(true)),
        ("demain soir", Some(1), Some(true)),
        ("demain", Some(1), None),
        ("ce matin", Some(0), Some(false)),
        ("cet après-midi", Some(0), Some(true)),
        ("ce soir", Some(0), Some(true)),
        ("aujourd'hui", Some(0), None),
        ("du matin", None, Some(false)),
        ("de l'après-midi", None, Some(true)),
        ("du soir", None, Some(true)),
        ("pm", None, Some(true)),
        ("am", None, Some(false)),
    ];
    let clean = said
        .replace("p.m", "pm")
        .replace("a.m", "am")
        .replace("pm.", "pm")
        .replace("am.", "am");
    let clean = apart(&clean);
    let mut rest = clean.trim();
    let (mut day, mut afternoon) = (None, None);
    'more: loop {
        rest = rest.trim_matches([' ', ',']);
        for word in ["at ", "for ", "à ", "pour "] {
            if let Some(less) = rest.strip_prefix(word) {
                rest = less;
                continue 'more;
            }
        }
        for (word, which, half) in HINTS {
            let less = rest
                .strip_prefix(word)
                .filter(|less| less.starts_with([' ', ',']))
                .or_else(|| {
                    rest.strip_suffix(word)
                        .filter(|less| less.ends_with([' ', ',']))
                });
            if let Some(less) = less {
                // Said twice, such as "tomorrow at 5 pm today".
                if (which.is_some() && day.is_some()) || (half.is_some() && afternoon.is_some()) {
                    return None;
                }
                (day, afternoon) = (day.or(*which), afternoon.or(*half));
                rest = less;
                continue 'more;
            }
        }
        break;
    }
    let (hour, minute, exact) = clock_time(rest, language)?;
    let hours = match afternoon {
        _ if exact || hour == 0 || hour > 12 => vec![hour],
        Some(half) => vec![hour % 12 + if half { 12 } else { 0 }],
        None if waking => vec![hour],
        // "Tomorrow at 5" is not in the night.
        None if day == Some(1) => vec![if hour < 7 { hour + 12 } else { hour }],
        None => vec![hour % 12, hour % 12 + 12],
    };
    let days = day.map_or(0..=1, |day| day..=day);
    days.flat_map(|days| hours.iter().map(move |hour| (days, *hour)))
        .filter_map(|(days, hour)| {
            let date = now.date_naive().checked_add_days(Days::new(days))?;
            let at = resolve_local(date.and_hms_opt(hour, minute, 0)?, now.timezone()).ok()?;
            Some(at.with_timezone(&now.timezone()))
        })
        .find(|at| *at > now)
}

/// Hour, minute, and whether it can only mean that hour.
fn clock_time(said: &str, language: Language) -> Option<(u32, u32, bool)> {
    match said {
        "noon" | "midday" | "midi" => return Some((12, 0, true)),
        "midnight" | "minuit" => return Some((0, 0, true)),
        _ => {}
    }
    let mut said = format!(" {} ", digits(&said.replace(':', " "), language));
    for (words, plain) in [
        (" o'clock ", " "),
        (" half past ", " 30 past "),
        (" a quarter ", " quarter "),
        (" quarter ", " 15 "),
        (" minutes past ", " past "),
        (" minutes to ", " to "),
        (" et demie ", " 30 "),
        (" et demi ", " 30 "),
        (" et quart ", " 15 "),
        (" moins le quart ", " moins 15 "),
        (" heures ", " "),
        (" heure ", " "),
        (" h ", " "),
    ] {
        said = said.replace(words, plain);
    }
    let words = said.split_whitespace().collect::<Vec<_>>();
    let number = |word: &str| word.parse::<u32>().ok();
    let (hour, minute) = match words[..] {
        [hour] => (number(hour)?, 0),
        [hour, minute] => (number(hour)?, number(minute)?),
        [minute, "past", hour] => (number(hour)?, number(minute)?),
        [minute, "to", hour] | [hour, "moins", minute] => {
            let hour = number(hour)?;
            let minute = 60u32.checked_sub(number(minute)?)?;
            (if hour == 1 { 12 } else { hour.checked_sub(1)? }, minute)
        }
        _ => return None,
    };
    let hour = if hour == 24 { 0 } else { hour };
    (hour < 24 && minute < 60).then_some((hour, minute, false))
}

/// "5pm" and "1h30" with spaces between the numbers and the letters.
fn apart(said: &str) -> String {
    let mut out = String::new();
    let mut last = ' ';
    for c in said.chars() {
        if (last.is_ascii_digit() && c.is_alphabetic())
            || (last.is_alphabetic() && c.is_ascii_digit())
        {
            out.push(' ');
        }
        out.push(c);
        last = c;
    }
    out
}

/// "an hour and a half", "2 heures 30". None unless every word belongs to it.
fn duration(said: &str, language: Language) -> Option<u64> {
    let mut said = format!(
        " {} ",
        said.replace("-minute", " minute")
            .replace("-second", " second")
            .replace("-hour", " hour")
    );
    for (words, plain) in [
        (" three quarters of an hour ", " 45 minutes "),
        (" a quarter of an hour ", " 15 minutes "),
        (" quarter of an hour ", " 15 minutes "),
        (" half an hour ", " 30 minutes "),
        (" a half hour ", " 30 minutes "),
        (" half hour ", " 30 minutes "),
        (" half a minute ", " 30 seconds "),
        (" and a half hours ", " hours 30 minutes "),
        (" and a half minutes ", " minutes 30 seconds "),
        (" hour and a half ", " hour 30 minutes "),
        (" hours and a half ", " hours 30 minutes "),
        (" minute and a half ", " minute 30 seconds "),
        (" minutes and a half ", " minutes 30 seconds "),
        (" trois quarts d'heure ", " 45 minutes "),
        (" un quart d'heure ", " 15 minutes "),
        (" quart d'heure ", " 15 minutes "),
        (" une demi-heure ", " 30 minutes "),
        (" une demi heure ", " 30 minutes "),
        (" demi-heure ", " 30 minutes "),
        (" heure et demie ", " heure 30 minutes "),
        (" heures et demie ", " heures 30 minutes "),
        (" minute et demie ", " minute 30 secondes "),
        (" minutes et demie ", " minutes 30 secondes "),
    ] {
        said = said.replace(words, plain);
    }
    let said = digits(&apart(said.trim()), language);
    let mut total = 0f64;
    let mut number: Option<f64> = None;
    let mut last = 0u64;
    for word in said.split_whitespace() {
        let unit = match word {
            "and" | "et" if last > 0 => continue,
            "a" | "an" if number.is_none() => {
                number = Some(1.0);
                continue;
            }
            "s" | "sec" | "secs" | "second" | "seconds" | "seconde" | "secondes" => 1000,
            "m" | "min" | "mins" | "minute" | "minutes" => MINUTE,
            "h" | "hr" | "hrs" | "hour" | "hours" | "heure" | "heures" => HOUR,
            word if word.starts_with(|c: char| c.is_ascii_digit()) => {
                if number.is_some() {
                    return None;
                }
                number = Some(word.replace(',', ".").parse().ok()?);
                continue;
            }
            _ => return None,
        };
        total += number.take()? * unit as f64;
        last = unit;
    }
    // "1 hour 30"
    if let Some(number) = number {
        total += number
            * if last > 1000 {
                (last / 60) as f64
            } else {
                return None;
            };
    }
    (total >= 1000.0 && total <= LONGEST as f64).then_some(total as u64)
}

/// The label with the capitals the person's words had.
fn as_said(text: &str, label: &str) -> String {
    let text = text.replace('’', "'");
    let lower = text.to_lowercase();
    lower
        .find(label)
        // Some letters get longer or shorter in small, and then places differ.
        .filter(|_| lower.len() == text.len())
        .and_then(|at| text.get(at..at + label.len()))
        .unwrap_or(label)
        .to_string()
}

/// True when Windows refused to ring it for us, which is the second line.
fn execute<B: DeliveryBackend>(
    daily: &mut Daily<B>,
    command: Command,
    now: ClockNow,
) -> Result<bool, String> {
    let response = daily.execute(command, "", now);
    let lines = response.map_err(|error| error.to_string())?.lines;
    Ok(lines.len() > 1)
}

/// Does what was asked and says how it went.
/// What is due in Clock's file, marked as rung there before it is said, so
/// that a crash cannot ring it twice.
pub(crate) fn take_due(clock_file: &Path, now_ms: i64) -> Result<Vec<TimerAlert>, String> {
    let mut clock = Clock::load(clock_file).map_err(|error| error.to_string())?;
    let now = ClockNow {
        unix_ms: now_ms.max(0) as u64,
        ..daily_core::time::system_now()
    };
    // The host shows and says it, so the pop-up goes nowhere.
    let mut nowhere = Notifier::new(
        notifications_core::settings::default_config(),
        FakeBackend::default(),
        Box::new(FixedActivity(PolicyState::Normal)),
        Box::new(FixedPresence(SystemPresence::Available)),
    );
    let fired = clock
        .tick(now, &mut nowhere)
        .map_err(|error| error.to_string())?
        .fired;
    if !fired.is_empty() {
        clock.save(clock_file).map_err(|error| error.to_string())?;
    }
    Ok(fired
        .into_iter()
        .map(|fired| {
            let what = match fired.kind {
                FiredKind::Timer => "Timer finished",
                FiredKind::Alarm => "Alarm",
            };
            TimerAlert {
                pill: format!("{what}: {}", fired.label),
                speech: format!("{what}: {}.", fired.label.trim_end_matches('.')),
            }
        })
        .collect())
}

pub(crate) fn run<B: DeliveryBackend>(
    daily: &mut Daily<B>,
    ask: Ask,
    language: Language,
    now: DateTime<Tz>,
) -> Result<String, String> {
    let fr = language == French;
    let at = |ms: u64| {
        Utc.timestamp_millis_opt(ms as i64)
            .single()
            .map(|at| at.with_timezone(&now.timezone()))
    };
    let clock_now = daily_core::time::system_now();
    let clock_now = ClockNow {
        unix_ms: now.timestamp_millis() as u64,
        ..clock_now
    };
    let say = |english: String, french: String| if fr { french } else { english };
    let refused = say(
        " Windows did not take it, so keep Clock open.".into(),
        " Windows ne l'a pas accepté, donc laissez l'horloge ouverte.".into(),
    );
    let done = |text: String, problem: bool| if problem { text + &refused } else { text };
    Ok(match ask {
        Ask::Timer { ms, label } => {
            let long = in_words(ms, language);
            let name = if label.is_empty() {
                say(format!("{long} timer"), format!("Minuteur de {long}"))
            } else {
                label.clone()
            };
            let problem = execute(daily, Command::TimerStart { label: name, duration_ms: ms }, clock_now)?;
            let text = match label.as_str() {
                "" => say(format!("Timer set for {long}."), format!("Minuteur réglé sur {long}.")),
                label => say(
                    format!("Timer set for {long}: {label}."),
                    format!("Minuteur réglé sur {long} : {label}."),
                ),
            };
            done(text, problem)
        }
        Ask::Alarm { at, label, remind } => {
            let name = if label.is_empty() { say("Alarm".into(), "Alarme".into()) } else { label.clone() };
            let when = format!("@{}", at.timestamp_millis());
            let problem = execute(daily, Command::AlarmAdd { label: name, when }, clock_now)?;
            let when = moment_in_words(at, now, language);
            let text = if remind {
                say(format!("I'll remind you {when}: {label}."), format!("Je vous le rappelle {when} : {label}."))
            } else {
                say(format!("Alarm set for {when}."), format!("Alarme réglée pour {when}."))
            };
            done(text, problem)
        }
        Ask::Unclear { timer: true } => say(
            "For how long? Say it in one go, such as: set a timer for 10 minutes.".into(),
            "Pour combien de temps ? Dites tout d'un coup, par exemple : mets un minuteur de 10 minutes.".into(),
        ),
        Ask::Unclear { timer: false } => say(
            "I need a time today or tomorrow, such as: remind me to call Sam at 5 PM.".into(),
            "Il me faut une heure aujourd'hui ou demain, par exemple : rappelle-moi d'appeler Sam à 17 heures.".into(),
        ),
        Ask::StartStopwatch => {
            execute(daily, Command::StopwatchStart, clock_now)?;
            say("Stopwatch started.".into(), "Chronomètre lancé.".into())
        }
        Ask::StopStopwatch => {
            let elapsed = daily.clock().stopwatch().elapsed(clock_now.unix_ms);
            execute(daily, Command::StopwatchPause, clock_now)?;
            let long = in_words(elapsed, language);
            say(format!("Stopped at {long}."), format!("Arrêté à {long}."))
        }
        Ask::CancelTimers { all } | Ask::CancelAlarms { all } => {
            let timers = matches!(ask, Ask::CancelTimers { .. });
            let ids: Vec<u64> = if timers {
                live_timers(daily).map(|timer| timer.id).collect()
            } else {
                daily.clock().alarms().iter().filter(|alarm| !alarm.fired).map(|alarm| alarm.id).collect()
            };
            match ids.len() {
                0 => say("There is nothing to cancel.".into(), "Il n'y a rien à annuler.".into()),
                1.. if ids.len() == 1 || all => {
                    for id in &ids {
                        let command = if timers { Command::TimerCancel(*id) } else { Command::AlarmCancel(*id) };
                        execute(daily, command, clock_now)?;
                    }
                    say("Cancelled.".into(), "Annulé.".into())
                }
                count => say(
                    format!("You have {count}. Say cancel all, or pick one in Clock."),
                    format!("Vous en avez {count}. Dites d'annuler tout, ou choisissez dans l'horloge."),
                ),
            }
        }
        Ask::PauseTimer | Ask::ResumeTimer => {
            let (from, pause) = match ask {
                Ask::PauseTimer => (TimerStatus::Running, true),
                _ => (TimerStatus::Paused, false),
            };
            // The newest one, when there are more.
            let id = live_timers(daily).filter(|timer| timer.status == from).map(|timer| timer.id).last();
            match id {
                None => say("There is no such timer.".into(), "Il n'y a pas de minuteur pour ça.".into()),
                Some(id) if pause => {
                    execute(daily, Command::TimerPause(id), clock_now)?;
                    say("Timer paused.".into(), "Minuteur en pause.".into())
                }
                Some(id) => {
                    let problem = execute(daily, Command::TimerResume(id), clock_now)?;
                    done(say("Timer running again.".into(), "Le minuteur repart.".into()), problem)
                }
            }
        }
        Ask::TimeLeft => {
            let left = live_timers(daily)
                .map(|timer| {
                    let long = in_words(timer.remaining(clock_now.unix_ms), language);
                    say(format!("{long} left on {}.", timer.label), format!("{} : encore {long}.", timer.label))
                })
                .collect::<Vec<_>>();
            if left.is_empty() {
                say("No timer is running.".into(), "Aucun minuteur en cours.".into())
            } else {
                left.join(" ")
            }
        }
        Ask::Alarms => {
            let mut alarms = daily.clock().alarms().iter().filter(|alarm| !alarm.fired).collect::<Vec<_>>();
            alarms.sort_by_key(|alarm| alarm.at_unix_ms);
            if alarms.is_empty() {
                return Ok(say("Nothing is set.".into(), "Rien n'est réglé.".into()));
            }
            // Five are enough to hear.
            let lines = alarms.iter().take(5).filter_map(|alarm| {
                let when = moment_in_words(at(alarm.at_unix_ms)?, now, language);
                Some(format!("{}, {when}.", alarm.label))
            });
            lines.collect::<Vec<_>>().join(" ")
        }
    })
}

fn live_timers<B: DeliveryBackend>(
    daily: &Daily<B>,
) -> impl Iterator<Item = &daily_core::clock::Timer> {
    let timers = daily.clock().timers().iter();
    timers.filter(|timer| timer.status != TimerStatus::Completed)
}

fn in_words(ms: u64, language: Language) -> String {
    let seconds = ms.div_ceil(1000);
    let names = match language {
        French => ["heure", "minute", "seconde"],
        _ => ["hour", "minute", "second"],
    };
    let parts = [seconds / 3600, seconds / 60 % 60, seconds % 60];
    let words = parts
        .iter()
        .zip(names)
        .filter(|(count, _)| **count > 0)
        .map(|(count, name)| format!("{count} {name}{}", if *count > 1 { "s" } else { "" }))
        .collect::<Vec<_>>();
    if words.is_empty() {
        return format!("0 {}", names[2]);
    }
    words.join(" ")
}

fn moment_in_words(at: DateTime<Tz>, now: DateTime<Tz>, language: Language) -> String {
    let days = (at.date_naive() - now.date_naive()).num_days();
    match (days, language) {
        (0, French) => format!("à {}", clock_fr(at)),
        (1, French) => format!("demain à {}", clock_fr(at)),
        (_, French) => format!("le {} à {}", at.format("%d/%m"), clock_fr(at)),
        (0, _) => format!("today at {}", clock_en(at)),
        (1, _) => format!("tomorrow at {}", clock_en(at)),
        _ => format!("on {} at {}", at.format("%B %-d"), clock_en(at)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use daily_core::app::Config;
    use notifications_core::settings::default_config;
    use notifications_core::{
        FakeBackend, FixedActivity, FixedPresence, Notifier, PolicyState, SystemPresence,
    };

    fn now() -> DateTime<Tz> {
        chrono_tz::Europe::Paris
            .with_ymd_and_hms(2026, 12, 23, 14, 5, 0)
            .unwrap()
    }

    fn heard(text: &str) -> Option<Ask> {
        parse(text, now()).map(|(ask, _)| ask)
    }

    #[test]
    fn timers_are_understood_in_both_languages() {
        for (text, seconds, label) in [
            ("Set a timer for 10 minutes.", 600, ""),
            ("Set a ten-minute timer", 600, ""),
            ("5 minute timer", 300, ""),
            ("Timer for an hour and a half", 5400, ""),
            ("set a timer for one and a half hours please", 5400, ""),
            ("set a timer for half an hour", 1800, ""),
            ("Set a timer for 1 hour 30 for the Pasta", 5400, "the Pasta"),
            ("start a tea timer for 3 minutes and 30 seconds", 210, "tea"),
            ("set a timer for twenty five minutes", 1500, ""),
            ("Mets un minuteur de dix minutes.", 600, ""),
            ("mets un timer de 5 minutes", 300, ""),
            ("Lance un minuteur d'une heure et demie", 5400, ""),
            ("minuteur de 1h30 pour le Gâteau", 5400, "le Gâteau"),
            ("mets un minuteur d'un quart d'heure", 900, ""),
        ] {
            let expected = Ask::Timer {
                ms: seconds * 1000,
                label: label.into(),
            };
            assert_eq!(heard(text), Some(expected), "{text}");
        }
    }

    #[test]
    fn times_are_understood_in_both_languages() {
        for (text, when, label) in [
            ("Remind me to call Mum at 5.", "23 17:00", "call Mum"),
            (
                "remind me to call Sam in 20 minutes",
                "23 14:25",
                "call Sam",
            ),
            (
                "Remind me in an hour to check the oven",
                "23 15:05",
                "check the oven",
            ),
            (
                "remind me to buy milk tomorrow at 9",
                "24 09:00",
                "buy milk",
            ),
            (
                "remind me tomorrow at 5 to go to the shop",
                "24 17:00",
                "go to the shop",
            ),
            ("remind me at 7 p.m. to eat", "23 19:00", "eat"),
            (
                "remind me to sleep tonight at eleven thirty",
                "23 23:30",
                "sleep",
            ),
            (
                "remind me to look at the cat at quarter to 4",
                "23 15:45",
                "look at the cat",
            ),
            ("Wake me up at 7", "24 07:00", ""),
            ("wake me up at half past six tomorrow", "24 06:30", ""),
            ("Set an alarm for 7:30 a.m.", "24 07:30", ""),
            ("set an alarm for 6 tomorrow morning", "24 06:00", ""),
            ("set an alarm for midnight", "24 00:00", ""),
            (
                "Rappelle-moi d'appeler Léa à 17h30.",
                "23 17:30",
                "appeler Léa",
            ),
            (
                "rappelle-moi de sortir dans une demi-heure",
                "23 14:35",
                "sortir",
            ),
            (
                "rappelle-moi demain à 9 heures de payer Marc",
                "24 09:00",
                "payer Marc",
            ),
            ("réveille-moi à sept heures et demie", "24 07:30", ""),
            ("mets un réveil à 8 heures moins le quart", "24 07:45", ""),
            ("mets une alarme pour demain à 6h du matin", "24 06:00", ""),
        ] {
            let Some(Ask::Alarm {
                at, label: found, ..
            }) = heard(text)
            else {
                panic!("{text}: {:?}", heard(text));
            };
            assert_eq!(at.format("%d %H:%M").to_string(), when, "{text}");
            assert_eq!(found, label, "{text}");
        }
    }

    #[test]
    fn what_is_not_understood_is_never_guessed() {
        for text in [
            "remind me to call Sam",
            "remind me to call Sam on Monday at 9",
            "remind me to stretch every day at 9",
            "remind me to eat today at 9 am",
            "set an alarm",
            "wake me up at 25",
            "rappelle-moi d'appeler Léa lundi à 9 heures",
        ] {
            assert_eq!(heard(text), Some(Ask::Unclear { timer: false }), "{text}");
        }
        assert_eq!(heard("Set a timer"), Some(Ask::Unclear { timer: true }));
        for text in [
            "What is a timer?",
            "remind me what a black hole is",
            "what time is it",
            "open clock",
            "pause the music",
        ] {
            assert_eq!(heard(text), None, "{text}");
        }
    }

    #[test]
    fn they_land_in_clocks_file_and_with_windows() {
        let folder = tempfile::tempdir().unwrap();
        let config = Config {
            data_dir: folder.path().join("data"),
            notes_root: folder.path().join("notes"),
        };
        let open = || {
            let notifier = Notifier::new(
                default_config(),
                FakeBackend::default(),
                Box::new(FixedActivity(PolicyState::Normal)),
                Box::new(FixedPresence(SystemPresence::Available)),
            );
            Daily::load(config.clone(), notifier).unwrap()
        };
        // Clock's window is open all the while.
        let mut window = open();
        let ask = |text: &str| {
            let (ask, language) = parse(text, now()).unwrap();
            let mut daily = open();
            let said = run(&mut daily, ask, language, now()).unwrap();
            (
                said,
                daily
                    .notifier()
                    .backend()
                    .scheduled
                    .values()
                    .map(Vec::len)
                    .sum::<usize>(),
            )
        };
        assert_eq!(
            ask("set a timer for 10 minutes"),
            ("Timer set for 10 minutes.".into(), 1)
        );
        assert_eq!(
            ask("remind me to call Mum at 5"),
            ("I'll remind you today at 5 PM: call Mum.".into(), 2)
        );
        let clock_now = ClockNow {
            unix_ms: now().timestamp_millis() as u64,
            local_minute: 845,
        };
        window.tick_clock(clock_now).unwrap();
        assert_eq!(window.clock().timers().len(), 1);
        assert_eq!(window.clock().alarms().len(), 1);
        assert_eq!(
            ask("how much time is left").0,
            "10 minutes left on 10 minutes timer."
        );
        assert_eq!(ask("what are my reminders").0, "call Mum, today at 5 PM.");
        assert_eq!(ask("pause the timer").0, "Timer paused.");
        assert_eq!(ask("resume the timer").0, "Timer running again.");
        ask("mets un minuteur de 5 minutes");
        assert_eq!(
            ask("cancel the timer").0,
            "You have 2. Say cancel all, or pick one in Clock."
        );
        assert_eq!(ask("cancel all timers"), ("Cancelled.".into(), 1));
        assert_eq!(ask("cancel the timer").0, "There is nothing to cancel.");
        assert_eq!(ask("annule le rappel").0, "Annulé.");
    }
}
