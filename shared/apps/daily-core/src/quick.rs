//! Turns a typed sentence into an event: `dentist Tuesday 3pm`, `Mum's
//! birthday 3 May every year`, `réunion demain 14h-15h30`.

use crate::calendar::{datetime_from_ms, Event, EventTime, Frequency, Recurrence, RecurrenceRule};
use chrono::{Datelike, Days, Duration, NaiveDate, NaiveDateTime, NaiveTime, Weekday};
use chrono_tz::Tz;

#[derive(Clone, Debug, PartialEq)]
pub struct QuickEvent {
    pub summary: String,
    pub start: EventTime,
    pub end: EventTime,
    pub repeat: Option<Frequency>,
    /// Both a day and a time were typed, so this is hardly a search.
    pub certain: bool,
}

impl QuickEvent {
    pub fn when(&self) -> String {
        let start = self.start.naive();
        let day = start.format("%a %-d %b %Y");
        let mut text = match self.start {
            EventTime::AllDay(_) => format!("{day}, all day"),
            _ => format!(
                "{day}, {} to {}",
                start.format("%H:%M"),
                self.end.naive().format("%H:%M")
            ),
        };
        if let Some(frequency) = self.repeat {
            text.push_str(match frequency {
                Frequency::Daily => ", every day",
                Frequency::Weekly => ", every week",
                Frequency::Monthly => ", every month",
                Frequency::Yearly => ", every year",
            });
        }
        text
    }

    pub fn into_event(self) -> Event {
        let mut event = Event::new(Event::generate_uid(), self.summary, self.start, self.end);
        if let Some(frequency) = self.repeat {
            event.recurrence = Recurrence::Repeating {
                frequency,
                rule: RecurrenceRule::default(),
            };
        }
        event
    }
}

/// [`parse`] for this moment on this PC.
pub fn parse_now(text: &str) -> Option<QuickEvent> {
    let zone = crate::time::system_zone().unwrap_or(Tz::UTC);
    let now = datetime_from_ms(crate::time::system_now().unix_ms).ok()?;
    parse(text, now.with_timezone(&zone).naive_local(), zone)
}

/// `None` when the text names neither a day nor a time, or nothing else.
/// A day without a time is all day; a time without an end lasts an hour.
pub fn parse(text: &str, now: NaiveDateTime, timezone: Tz) -> Option<QuickEvent> {
    let mut words = text.split_whitespace().collect::<Vec<_>>();
    let mut repeat = take(&mut words, |words| {
        if !matches!(words[0].as_str(), "every" | "chaque") {
            return None;
        }
        match words.get(1)?.as_str() {
            "day" | "jour" => Some((Frequency::Daily, 2)),
            "week" | "semaine" => Some((Frequency::Weekly, 2)),
            "month" | "mois" => Some((Frequency::Monthly, 2)),
            "year" | "an" | "année" => Some((Frequency::Yearly, 2)),
            _ => None,
        }
    });
    let time = take(&mut words, time_range);
    let day = take(&mut words, |words| day(words, now.date()));
    if day.as_ref().is_some_and(|day| day.every) && repeat.is_none() {
        repeat = Some(Frequency::Weekly);
    }
    let summary = words.join(" ");
    let summary = summary.trim_matches([' ', ',', '-', ':']).to_owned();
    if summary.is_empty() || (day.is_none() && time.is_none() && repeat.is_none()) {
        return None;
    }
    let certain = day.is_some() && time.is_some();
    let Some((start, end)) = time else {
        let date = day.map_or(now.date(), |day| day.date);
        return Some(QuickEvent {
            summary,
            start: EventTime::AllDay(date),
            end: EventTime::AllDay(date.checked_add_days(Days::new(1))?),
            repeat,
            certain,
        });
    };
    let mut date = day.as_ref().map_or(now.date(), |day| day.date);
    if date.and_time(start) <= now {
        // "3pm" at 4pm means tomorrow; "Tuesday 3pm" on a Tuesday, next week.
        let later = match &day {
            None => 1,
            Some(day) if day.weekday => 7,
            Some(_) => 0,
        };
        date = date.checked_add_days(Days::new(later))?;
    }
    let start = date.and_time(start);
    let mut end = end.map_or(start + Duration::hours(1), |end| date.and_time(end));
    if end <= start {
        end += Duration::days(1);
    }
    Some(QuickEvent {
        summary,
        start: EventTime::Local(start, timezone),
        end: EventTime::Local(end, timezone),
        repeat,
        certain,
    })
}

/// Removes the last match and a joining word before it. The last, because
/// "sun lotion Friday" is on Friday and "mon rdv mardi" on Tuesday.
fn take<T>(words: &mut Vec<&str>, find: impl Fn(&[String]) -> Option<(T, usize)>) -> Option<T> {
    let lower = words
        .iter()
        .map(|word| word.trim_matches([',', '.', ';']).to_lowercase())
        .collect::<Vec<_>>();
    // Of overlapping matches ("3 pm to 5 pm") keep the one that starts first.
    let mut found: Option<(usize, T, usize)> = None;
    for index in 0..words.len() {
        if found
            .as_ref()
            .is_some_and(|(start, _, length)| index < start + length)
        {
            continue;
        }
        if let Some((value, length)) = find(&lower[index..]) {
            found = Some((index, value, length));
        }
    }
    let (mut start, value, length) = found?;
    let end = start + length;
    if start > 0
        && matches!(
            lower[start - 1].as_str(),
            "on" | "at" | "from" | "le" | "à" | "de"
        )
    {
        start -= 1;
    }
    words.drain(start..end);
    Some(value)
}

struct Day {
    date: NaiveDate,
    weekday: bool,
    every: bool,
}

fn day(words: &[String], today: NaiveDate) -> Option<(Day, usize)> {
    let on = |date, length| {
        Some((
            Day {
                date,
                weekday: false,
                every: false,
            },
            length,
        ))
    };
    let first = words[0].as_str();
    match first {
        // Short forms / common misspellings are a small fixed list so real
        // title words (e.g. a person called Tdy) are never eaten.
        "today" | "aujourd'hui" | "aujourd’hui" | "tdy" => return on(today, 1),
        "tomorrow" | "demain"
        | "tommorow" | "tomorow" | "tommorrow" | "tomoro"
        | "tmrw" | "tmr" | "2moro"
        | "demin" => return on(today.succ_opt()?, 1),
        _ => {}
    }
    let (skip, next, every) = match first {
        "next" => (1, true, false),
        "every" | "chaque" => (1, false, true),
        _ => (0, false, false),
    };
    if let Some(weekday) = words.get(skip).and_then(|word| weekday(word)) {
        let today_index = today.weekday().num_days_from_monday();
        let index = weekday.num_days_from_monday();
        let after = words.get(skip + 1).map(String::as_str);
        let (ahead, length) = if next || after == Some("prochain") {
            (7 - today_index + index, skip + 1 + usize::from(!next))
        } else {
            ((7 + index - today_index) % 7, skip + 1)
        };
        return Some((
            Day {
                date: today.checked_add_days(Days::new(ahead.into()))?,
                weekday: true,
                every,
            },
            length,
        ));
    }
    if let Ok(date) = NaiveDate::parse_from_str(first, "%Y-%m-%d") {
        return on(date, 1);
    }
    let mut slashes = first.split('/');
    if let (Some(day), Some(month)) = (slashes.next(), slashes.next()) {
        let year = slashes.next().map(|year| year.parse().ok());
        if slashes.next().is_none() {
            // Day first, as in most of the world.
            return on(
                date(day.parse().ok()?, month.parse().ok()?, year, today)?,
                1,
            );
        }
    }
    let second = words.get(1)?;
    let (day, month) = match (day_number(first), month(second)) {
        (Some(day), Some(month)) => (day, month),
        _ => (day_number(second)?, month(first)?),
    };
    let year = words
        .get(2)
        .filter(|word| word.len() == 4)
        .and_then(|word| word.parse::<i32>().ok());
    on(
        date(day, month, year.map(Some), today)?,
        2 + usize::from(year.is_some()),
    )
}

/// Without a year, the next time that date comes round.
fn date(day: u32, month: u32, year: Option<Option<i32>>, today: NaiveDate) -> Option<NaiveDate> {
    match year {
        Some(year) => NaiveDate::from_ymd_opt(year.filter(|year| *year >= 1900)?, month, day),
        None => (today.year()..today.year() + 9)
            .filter_map(|year| NaiveDate::from_ymd_opt(year, month, day))
            .find(|date| *date >= today),
    }
}

fn day_number(word: &str) -> Option<u32> {
    let digits = ["st", "nd", "rd", "th", "er"]
        .iter()
        .find_map(|suffix| word.strip_suffix(suffix))
        .unwrap_or(word);
    digits.parse().ok().filter(|day| (1..=31).contains(day))
}

fn weekday(word: &str) -> Option<Weekday> {
    Some(match word {
        "mon" | "monday" | "mondays" | "lundi" => Weekday::Mon,
        "tue" | "tues" | "tuesday" | "tuesdays" | "mardi" => Weekday::Tue,
        "wed" | "wednesday" | "wednesdays" | "mercredi" => Weekday::Wed,
        "thu" | "thur" | "thurs" | "thursday" | "thursdays" | "jeudi" => Weekday::Thu,
        "fri" | "friday" | "fridays" | "vendredi" => Weekday::Fri,
        "sat" | "saturday" | "saturdays" | "samedi" => Weekday::Sat,
        "sun" | "sunday" | "sundays" | "dimanche" => Weekday::Sun,
        _ => return None,
    })
}

fn month(word: &str) -> Option<u32> {
    const MONTHS: [&[&str]; 12] = [
        &["january", "jan", "janvier"],
        &["february", "feb", "février", "fevrier"],
        &["march", "mar", "mars"],
        &["april", "apr", "avril"],
        &["may", "mai"],
        &["june", "jun", "juin"],
        &["july", "jul", "juillet"],
        &["august", "aug", "août", "aout"],
        &["september", "sep", "sept", "septembre"],
        &["october", "oct", "octobre"],
        &["november", "nov", "novembre"],
        &["december", "dec", "décembre", "decembre"],
    ];
    MONTHS
        .iter()
        .position(|names| names.contains(&word))
        .map(|index| index as u32 + 1)
}

/// `3pm`, `3-5pm`, `15:00 to 16:30`, `14h30`, `3pm for 2 hours`.
fn time_range(words: &[String]) -> Option<((NaiveTime, Option<NaiveTime>), usize)> {
    if let Some((from, to)) = words[0].split_once(['-', '–']) {
        // "3-5 pm" and "3-5pm" give both ends the same half of the day.
        let (to, used) = match clock(to) {
            Some(_) => (to.to_owned(), 1),
            None => (format!("{to}{}", words.get(1)?), 2),
        };
        let end = clock(&to)?;
        let start = clock(from).or_else(|| {
            let start = clock(&format!("{from}{}", &to[to.len().checked_sub(2)?..]))?;
            // "11-1pm" starts in the morning.
            Some(if start > end {
                start - Duration::hours(12)
            } else {
                start
            })
        })?;
        return Some(((start, Some(end)), used));
    }
    let single = |words: &[String]| {
        let first = words.first()?;
        clock(first).map(|time| (time, 1)).or_else(|| {
            let half = words.get(1).filter(|word| *word == "am" || *word == "pm")?;
            clock(&format!("{first}{half}")).map(|time| (time, 2))
        })
    };
    let (start, used) = single(words)?;
    let rest = &words[used..];
    match rest.first().map(String::as_str) {
        Some("to" | "until" | "till" | "à" | "-" | "–") => {
            if let Some((end, more)) = single(&rest[1..]) {
                return Some(((start, Some(end)), used + 1 + more));
            }
        }
        Some("for" | "pendant") => {
            if let Some((length, more)) = length(&rest[1..]) {
                return Some(((start, Some(start + length)), used + 1 + more));
            }
        }
        _ => {}
    }
    Some(((start, None), used))
}

fn clock(word: &str) -> Option<NaiveTime> {
    if matches!(word, "noon" | "midi") {
        return NaiveTime::from_hms_opt(12, 0, 0);
    }
    let number = |text: &str| -> Option<u32> {
        (!text.is_empty() && text.len() <= 2 && text.bytes().all(|byte| byte.is_ascii_digit()))
            .then(|| text.parse().ok())
            .flatten()
    };
    for (suffix, add) in [("am", 0), ("pm", 12)] {
        if let Some(time) = word.strip_suffix(suffix) {
            let (hour, minute) = time.split_once([':', '.']).unwrap_or((time, "0"));
            let hour = number(hour).filter(|hour| (1..=12).contains(hour))?;
            return NaiveTime::from_hms_opt(hour % 12 + add, number(minute)?, 0);
        }
    }
    let (hour, minute) = word.split_once([':', 'h'])?;
    let minute = if word.ends_with('h') { "0" } else { minute };
    NaiveTime::from_hms_opt(number(hour)?, number(minute)?, 0)
}

fn length(words: &[String]) -> Option<(Duration, usize)> {
    let first = words.first()?;
    let digits = first
        .find(|character: char| !character.is_ascii_digit())
        .unwrap_or(first.len());
    let (number, unit) = first.split_at(digits);
    let (unit, used) = if unit.is_empty() {
        (words.get(1)?.as_str(), 2)
    } else {
        (unit, 1)
    };
    let number = number
        .parse::<i64>()
        .ok()
        .filter(|n| (1..=1440).contains(n))?;
    let minutes = match unit {
        "h" | "hr" | "hrs" | "hour" | "hours" | "heure" | "heures" => number * 60,
        "m" | "min" | "mins" | "minute" | "minutes" => number,
        _ => return None,
    };
    // A day or more would not fit a clock time.
    (minutes < 1440).then(|| (Duration::minutes(minutes), used))
}
