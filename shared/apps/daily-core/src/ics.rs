use crate::calendar::{
    CalendarError, Event, EventTime, Frequency, Recurrence, RecurrenceRule, MAX_EVENTS,
    MAX_EVENT_FILE_BYTES, MAX_REMINDER_MINUTES,
};
use chrono::{DateTime, Datelike, Days, NaiveDate, NaiveDateTime, Utc, Weekday};
use chrono_tz::Tz;
use std::collections::{BTreeMap, BTreeSet};

const MAX_LINE_BYTES: usize = 8192;

pub fn import_events(text: &str) -> Result<Vec<Event>, CalendarError> {
    if text.len() > MAX_EVENT_FILE_BYTES {
        return Err(CalendarError::Invalid(
            "ICS input is larger than 1 MiB".into(),
        ));
    }
    let lines = unfold(text)?;
    let mut events = Vec::new();
    let mut uids = BTreeSet::new();
    let mut builder: Option<Builder> = None;
    let mut in_alarm = false;
    let mut ignored_component: Option<String> = None;
    for line in lines {
        if let Some(component) = &ignored_component {
            if property(&line)?.0 == "END" && property(&line)?.1.eq_ignore_ascii_case(component) {
                ignored_component = None;
            }
            continue;
        }
        let (name, value) = property(&line)?;
        match name.as_str() {
            "BEGIN" => match value.to_ascii_uppercase().as_str() {
                "VCALENDAR" => {
                    if builder.is_some() {
                        return Err(format_error("nested VCALENDAR"));
                    }
                }
                "VEVENT" => {
                    if builder.is_some() {
                        return Err(format_error("nested VEVENT"));
                    }
                    builder = Some(Builder::default());
                    in_alarm = false;
                }
                "VALARM" => {
                    if builder.is_none() {
                        return Err(format_error("VALARM outside VEVENT"));
                    }
                    if in_alarm {
                        return Err(format_error("nested VALARM components"));
                    }
                    in_alarm = true;
                }
                other => ignored_component = Some(other.to_owned()),
            },
            "END" => match value.to_ascii_uppercase().as_str() {
                "VALARM" => {
                    if !in_alarm {
                        return Err(format_error("unexpected END:VALARM"));
                    }
                    in_alarm = false;
                }
                "VEVENT" => {
                    if in_alarm {
                        return Err(format_error("VEVENT ends inside VALARM"));
                    }
                    let current = builder
                        .take()
                        .ok_or_else(|| format_error("unexpected END:VEVENT"))?;
                    let event = current.build()?;
                    if !uids.insert(event.uid.clone()) {
                        return Err(format_error(format!("duplicate UID {}", event.uid)));
                    }
                    events.push(event);
                    if events.len() > MAX_EVENTS {
                        return Err(CalendarError::Invalid(format!(
                            "ICS input is limited to {MAX_EVENTS} events"
                        )));
                    }
                }
                "VCALENDAR" => {}
                other => return Err(format_error(format!("unexpected END:{other}"))),
            },
            _ => {
                let Some(current) = builder.as_mut() else {
                    continue;
                };
                if in_alarm {
                    // Calendar keeps one reminder: the first it can represent.
                    if name == "TRIGGER" && current.reminder_minutes.is_none() {
                        current.reminder_minutes = parse_trigger(&value);
                    }
                } else {
                    match name.as_str() {
                        "UID" => current.uid = Some(value.to_owned()),
                        "SUMMARY" => current.summary = Some(unescape(&value)?),
                        "DESCRIPTION" => current.description = Some(unescape(&value)?),
                        "LOCATION" => current.location = Some(unescape(&value)?),
                        "DTSTART" => current.start = Some(parse_event_time(&line, &value)?),
                        "DTEND" => current.end = Some(parse_event_time(&line, &value)?),
                        "RRULE" => current.rrule = Some(value.to_owned()),
                        // These change which days an event is on, so they can't be skipped.
                        "DURATION" | "EXDATE" | "EXRULE" | "RDATE" | "RECURRENCE-ID" => {
                            return Err(format_error(format!("unsupported property {name}")))
                        }
                        _ => {}
                    }
                }
            }
        }
    }
    if builder.is_some() || in_alarm || ignored_component.is_some() {
        return Err(format_error("unterminated ICS component"));
    }
    if events.is_empty() {
        return Err(format_error("ICS input contains no VEVENT"));
    }
    for event in &events {
        event.validate()?;
    }
    Ok(events)
}

/// Every event that can be read, and why each of the others can't. Fails when
/// none can.
pub fn import_each(text: &str) -> Result<(Vec<Event>, Vec<String>), CalendarError> {
    let whole = import_events(text);
    let Err(problem) = whole else {
        return Ok((whole?, Vec::new()));
    };
    let mut events = Vec::<Event>::new();
    let mut skipped = Vec::new();
    for part in text.split("BEGIN:VEVENT").skip(1) {
        // Only the last part has more after its end.
        let body = part.split("END:VEVENT").next().unwrap_or_default();
        match import_events(&format!("BEGIN:VEVENT{body}END:VEVENT\r\n")) {
            Ok(mut one) if !events.iter().any(|event| event.uid == one[0].uid) => {
                events.append(&mut one);
            }
            Ok(one) => skipped.push(format!("{} is there twice", one[0].summary)),
            Err(error) => skipped.push(error.to_string()),
        }
    }
    if events.is_empty() {
        return Err(problem);
    }
    Ok((events, skipped))
}

pub fn export_events(events: &[Event], now: DateTime<Utc>) -> Result<String, CalendarError> {
    if events.is_empty() || events.len() > MAX_EVENTS {
        return Err(CalendarError::Invalid(format!(
            "export requires 1-{MAX_EVENTS} events"
        )));
    }
    let mut output = String::from(
        "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//LyfeOS//Daily 1//EN\r\nCALSCALE:GREGORIAN\r\n",
    );
    let mut uids = BTreeSet::new();
    for event in events {
        event.validate()?;
        if !uids.insert(&event.uid) {
            return Err(CalendarError::Invalid(format!(
                "duplicate event UID {}",
                event.uid
            )));
        }
        output.push_str("BEGIN:VEVENT\r\n");
        push_property(&mut output, "UID", &event.uid);
        push_property(&mut output, "DTSTAMP", &format_utc(now));
        match &event.start {
            EventTime::Local(naive, zone) => push_property(
                &mut output,
                &format!("DTSTART;TZID={zone}"),
                &format_local(*naive),
            ),
            EventTime::Utc(value) => push_property(&mut output, "DTSTART", &format_utc(*value)),
            EventTime::AllDay(date) => {
                push_property(&mut output, "DTSTART;VALUE=DATE", &format_date(*date))
            }
        }
        match &event.end {
            EventTime::Local(naive, zone) => push_property(
                &mut output,
                &format!("DTEND;TZID={zone}"),
                &format_local(*naive),
            ),
            EventTime::Utc(value) => push_property(&mut output, "DTEND", &format_utc(*value)),
            EventTime::AllDay(date) => {
                push_property(&mut output, "DTEND;VALUE=DATE", &format_date(*date))
            }
        }
        push_property(&mut output, "SUMMARY", &escape(&event.summary));
        if let Some(description) = &event.description {
            push_property(&mut output, "DESCRIPTION", &escape(description));
        }
        if let Some(location) = &event.location {
            push_property(&mut output, "LOCATION", &escape(location));
        }
        if let Recurrence::Repeating { frequency, rule } = &event.recurrence {
            push_property(
                &mut output,
                "RRULE",
                &export_rrule(*frequency, rule, &event.start),
            );
        }
        if let Some(minutes) = event.reminder_minutes {
            output.push_str("BEGIN:VALARM\r\nACTION:DISPLAY\r\n");
            push_property(&mut output, "DESCRIPTION", &escape(&event.summary));
            push_property(&mut output, "TRIGGER", &format!("-PT{minutes}M"));
            output.push_str("END:VALARM\r\n");
        }
        output.push_str("END:VEVENT\r\n");
    }
    output.push_str("END:VCALENDAR\r\n");
    if output.len() > MAX_EVENT_FILE_BYTES {
        return Err(CalendarError::Invalid(
            "ICS export is larger than 1 MiB".into(),
        ));
    }
    Ok(output)
}

#[derive(Default)]
struct Builder {
    uid: Option<String>,
    summary: Option<String>,
    description: Option<String>,
    location: Option<String>,
    start: Option<EventTime>,
    end: Option<EventTime>,
    rrule: Option<String>,
    reminder_minutes: Option<u32>,
}

impl Builder {
    fn build(self) -> Result<Event, CalendarError> {
        let start = self
            .start
            .ok_or_else(|| format_error("VEVENT has no DTSTART"))?;
        let end = match (self.end, &start) {
            (Some(end), _) if end != start => end,
            (_, EventTime::AllDay(date)) => EventTime::AllDay(
                date.checked_add_days(Days::new(1))
                    .ok_or_else(|| format_error("DTSTART is outside the date range"))?,
            ),
            (Some(end), _) => end,
            (None, _) => return Err(format_error("VEVENT has no DTEND")),
        };
        let recurrence = match self.rrule {
            Some(rule) => parse_rrule(&rule, &start)?,
            None => Recurrence::Once,
        };
        let event = Event {
            uid: self.uid.ok_or_else(|| format_error("VEVENT has no UID"))?,
            summary: self
                .summary
                .ok_or_else(|| format_error("VEVENT has no SUMMARY"))?,
            description: self.description,
            location: self.location,
            start,
            end,
            recurrence,
            reminder_minutes: self.reminder_minutes,
        };
        event.validate()?;
        Ok(event)
    }
}

fn unfold(text: &str) -> Result<Vec<String>, CalendarError> {
    let mut lines: Vec<String> = Vec::new();
    for line in text.lines() {
        if line.len() > MAX_LINE_BYTES {
            return Err(format_error("ICS line is longer than 8192 bytes"));
        }
        if let Some(continuation) = line.strip_prefix([' ', '\t']) {
            let previous = lines
                .last_mut()
                .ok_or_else(|| format_error("ICS continuation has no previous line"))?;
            previous.push_str(continuation);
            if previous.len() > MAX_EVENT_FILE_BYTES {
                return Err(format_error("unfolded ICS line is too long"));
            }
        } else if !line.trim().is_empty() {
            lines.push(line.trim_end_matches('\r').to_owned());
        }
    }
    Ok(lines)
}

fn property(line: &str) -> Result<(String, String), CalendarError> {
    let (left, value) = line
        .split_once(':')
        .ok_or_else(|| format_error(format!("ICS property has no colon: {line}")))?;
    let name = left
        .split(';')
        .next()
        .unwrap_or_default()
        .to_ascii_uppercase();
    if name.is_empty() || name.contains('.') {
        return Err(format_error(format!("invalid ICS property name: {name}")));
    }
    Ok((name, value.to_owned()))
}

fn parse_event_time(line: &str, value: &str) -> Result<EventTime, CalendarError> {
    if let Some(date) = parse_date(value) {
        return Ok(EventTime::AllDay(date));
    }
    if value.ends_with('Z') {
        let naive = NaiveDateTime::parse_from_str(value, "%Y%m%dT%H%M%SZ")
            .map_err(|_| format_error(format!("invalid UTC date-time: {value}")))?;
        return Ok(EventTime::Utc(DateTime::from_naive_utc_and_offset(
            naive, Utc,
        )));
    }
    let naive = NaiveDateTime::parse_from_str(value, "%Y%m%dT%H%M%S")
        .map_err(|_| format_error(format!("invalid local date-time: {value}")))?;
    let left = line.split_once(':').map(|(left, _)| left).unwrap_or(line);
    let parameters = parameters(left)?;
    if parameters
        .get("VALUE")
        .is_some_and(|value| value != "DATE-TIME")
    {
        return Err(format_error(format!("invalid all-day date: {value}")));
    }
    let zone = parameters
        .get("TZID")
        .ok_or_else(|| format_error("local DTSTART/DTEND requires an IANA TZID"))?
        .parse::<Tz>()
        .map_err(|_| format_error("unknown IANA TZID"))?;
    Ok(EventTime::Local(naive, zone))
}

fn parse_date(value: &str) -> Option<NaiveDate> {
    (value.len() == 8)
        .then(|| NaiveDate::parse_from_str(value, "%Y%m%d").ok())
        .flatten()
}

fn parameters(left: &str) -> Result<BTreeMap<String, String>, CalendarError> {
    let mut output = BTreeMap::new();
    for part in left.split(';').skip(1) {
        let (name, value) = part
            .split_once('=')
            .ok_or_else(|| format_error("invalid ICS property parameter"))?;
        output.insert(
            name.to_ascii_uppercase(),
            value.trim_matches('"').to_owned(),
        );
    }
    Ok(output)
}

fn parse_rrule(value: &str, start: &EventTime) -> Result<Recurrence, CalendarError> {
    let mut frequency = None;
    let mut rule = RecurrenceRule::default();
    let mut week_start = String::from("MO");
    let (mut by_month, mut by_day) = (false, false);
    for part in value.split(';') {
        let (name, value) = part
            .split_once('=')
            .ok_or_else(|| format_error("invalid RRULE part"))?;
        match name.to_ascii_uppercase().as_str() {
            "FREQ" => {
                frequency =
                    Some(Frequency::parse(value).ok_or_else(|| format_error("unsupported FREQ"))?)
            }
            "INTERVAL" => {
                rule.interval = value
                    .parse()
                    .map_err(|_| format_error("invalid RRULE INTERVAL"))?
            }
            "COUNT" => {
                rule.count = Some(
                    value
                        .parse()
                        .map_err(|_| format_error("invalid RRULE COUNT"))?,
                )
            }
            "UNTIL" => rule.until = Some(parse_until(value, start)?),
            "BYDAY" => {
                for day in value.split(',') {
                    rule.weekdays.insert(parse_weekday(day)?);
                }
            }
            // Other calendars repeat the start's own month and day here.
            "BYMONTH" if value.parse() == Ok(start.naive().month()) => by_month = true,
            "BYMONTHDAY" if value.parse() == Ok(start.naive().day()) => by_day = true,
            "WKST" => week_start = value.to_ascii_uppercase(),
            _ => {
                return Err(format_error(format!(
                    "unsupported RRULE part {name}={value}"
                )))
            }
        }
    }
    let frequency = frequency.ok_or_else(|| format_error("RRULE has no FREQ"))?;
    if (by_month && frequency != Frequency::Yearly)
        || (by_day && !matches!(frequency, Frequency::Monthly | Frequency::Yearly))
        || (week_start != "MO" && rule.interval != 1)
    {
        return Err(format_error("unsupported RRULE combination"));
    }
    Ok(Recurrence::Repeating { frequency, rule })
}

fn parse_until(value: &str, start: &EventTime) -> Result<NaiveDateTime, CalendarError> {
    if value.ends_with('Z') {
        let naive = NaiveDateTime::parse_from_str(value, "%Y%m%dT%H%M%SZ")
            .map_err(|_| format_error("invalid RRULE UNTIL"))?;
        let utc: DateTime<Utc> = DateTime::from_naive_utc_and_offset(naive, Utc);
        return Ok(match start {
            EventTime::Local(_, zone) => utc.with_timezone(zone).naive_local(),
            EventTime::Utc(_) | EventTime::AllDay(_) => naive,
        });
    }
    if let Some(date) = parse_date(value) {
        return Ok(date.and_hms_opt(23, 59, 59).expect("valid time"));
    }
    NaiveDateTime::parse_from_str(value, "%Y%m%dT%H%M%S")
        .map_err(|_| format_error("invalid RRULE UNTIL"))
}

fn parse_weekday(value: &str) -> Result<u32, CalendarError> {
    match value.to_ascii_uppercase().as_str() {
        "MO" => Ok(Weekday::Mon.num_days_from_monday()),
        "TU" => Ok(Weekday::Tue.num_days_from_monday()),
        "WE" => Ok(Weekday::Wed.num_days_from_monday()),
        "TH" => Ok(Weekday::Thu.num_days_from_monday()),
        "FR" => Ok(Weekday::Fri.num_days_from_monday()),
        "SA" => Ok(Weekday::Sat.num_days_from_monday()),
        "SU" => Ok(Weekday::Sun.num_days_from_monday()),
        _ => Err(format_error(format!("unsupported BYDAY value {value}"))),
    }
}

/// Whole minutes before the start; `None` for an alarm Calendar can't keep.
fn parse_trigger(value: &str) -> Option<u32> {
    let mut seconds = 0u64;
    let mut number = String::new();
    for character in value.strip_prefix("-P")?.chars() {
        if character.is_ascii_digit() {
            number.push(character);
            continue;
        }
        if character == 'T' && number.is_empty() {
            continue;
        }
        let unit = match character {
            'W' => 604_800,
            'D' => 86_400,
            'H' => 3_600,
            'M' => 60,
            'S' => 1,
            _ => return None,
        };
        seconds = seconds.checked_add(number.parse::<u64>().ok()?.checked_mul(unit)?)?;
        number.clear();
    }
    if !number.is_empty() || seconds % 60 != 0 {
        return None;
    }
    u32::try_from(seconds / 60)
        .ok()
        .filter(|minutes| (1..=MAX_REMINDER_MINUTES).contains(minutes))
}

fn export_rrule(frequency: Frequency, rule: &RecurrenceRule, start: &EventTime) -> String {
    let mut parts = vec![format!("FREQ={}", frequency.as_str())];
    if rule.interval != 1 {
        parts.push(format!("INTERVAL={}", rule.interval));
    }
    if let Some(count) = rule.count {
        parts.push(format!("COUNT={count}"));
    }
    if let Some(until) = rule.until {
        parts.push(format!(
            "UNTIL={}",
            match start {
                EventTime::Local(_, _) => format_local(until),
                EventTime::Utc(_) => format!("{}Z", format_local(until)),
                EventTime::AllDay(_) => format_date(until.date()),
            }
        ));
    }
    if !rule.weekdays.is_empty() {
        let days = [
            (Weekday::Mon, "MO"),
            (Weekday::Tue, "TU"),
            (Weekday::Wed, "WE"),
            (Weekday::Thu, "TH"),
            (Weekday::Fri, "FR"),
            (Weekday::Sat, "SA"),
            (Weekday::Sun, "SU"),
        ];
        let value = days
            .into_iter()
            .filter(|(day, _)| rule.weekdays.contains(&day.num_days_from_monday()))
            .map(|(_, name)| name)
            .collect::<Vec<_>>()
            .join(",");
        parts.push(format!("BYDAY={value}"));
    }
    parts.join(";")
}

fn format_date(value: NaiveDate) -> String {
    value.format("%Y%m%d").to_string()
}

fn format_local(value: NaiveDateTime) -> String {
    value.format("%Y%m%dT%H%M%S").to_string()
}

fn format_utc(value: DateTime<Utc>) -> String {
    value.format("%Y%m%dT%H%M%SZ").to_string()
}

fn push_property(output: &mut String, name: &str, value: &str) {
    output.push_str(&fold(&format!("{name}:{value}")));
    output.push_str("\r\n");
}

fn fold(line: &str) -> String {
    if line.len() <= 75 {
        return line.to_owned();
    }
    let mut output = String::new();
    let mut current = String::new();
    let mut limit = 75;
    for character in line.chars() {
        if current.len() + character.len_utf8() > limit {
            output.push_str(&current);
            output.push_str("\r\n ");
            current = String::new();
            limit = 74;
        }
        current.push(character);
    }
    output.push_str(&current);
    output
}

fn escape(value: &str) -> String {
    let mut output = String::new();
    for character in value.chars() {
        match character {
            '\\' => output.push_str("\\\\"),
            ';' => output.push_str("\\;"),
            ',' => output.push_str("\\,"),
            '\n' => output.push_str("\\n"),
            '\r' => {}
            character => output.push(character),
        }
    }
    output
}

fn unescape(value: &str) -> Result<String, CalendarError> {
    let mut output = String::new();
    let mut chars = value.chars();
    while let Some(character) = chars.next() {
        if character != '\\' {
            output.push(character);
            continue;
        }
        match chars.next() {
            Some('\\') => output.push('\\'),
            Some(';') => output.push(';'),
            Some(',') => output.push(','),
            Some('n' | 'N') => output.push('\n'),
            Some(other) => return Err(format_error(format!("unknown ICS escape \\{other}"))),
            None => return Err(format_error("trailing ICS escape")),
        }
    }
    Ok(output)
}

fn format_error(message: impl Into<String>) -> CalendarError {
    CalendarError::Format(message.into())
}
