use chrono::{NaiveDate, NaiveDateTime};
use daily_core::quick::parse;

// Tuesday 22 December 2026, 16:00.
fn now() -> NaiveDateTime {
    NaiveDate::from_ymd_opt(2026, 12, 22)
        .unwrap()
        .and_hms_opt(16, 0, 0)
        .unwrap()
}

#[test]
fn typed_sentences_become_events() {
    for (text, summary, when) in [
        (
            "dentist Tuesday 3pm",
            "dentist",
            "Tue 29 Dec 2026, 15:00 to 16:00",
        ),
        (
            "dentist Tuesday 5pm",
            "dentist",
            "Tue 22 Dec 2026, 17:00 to 18:00",
        ),
        (
            "Lunch with Sam on Friday at 12:30",
            "Lunch with Sam",
            "Fri 25 Dec 2026, 12:30 to 13:30",
        ),
        (
            "next Friday 9am call",
            "call",
            "Fri 1 Jan 2027, 09:00 to 10:00",
        ),
        (
            "call 3 pm to 5 pm tomorrow",
            "call",
            "Wed 23 Dec 2026, 15:00 to 17:00",
        ),
        (
            "call tomorrow 3-5pm",
            "call",
            "Wed 23 Dec 2026, 15:00 to 17:00",
        ),
        (
            "call tomorrow 11-1pm",
            "call",
            "Wed 23 Dec 2026, 11:00 to 13:00",
        ),
        (
            "film tomorrow 23:00 for 2 hours",
            "film",
            "Wed 23 Dec 2026, 23:00 to 01:00",
        ),
        ("standup 9am", "standup", "Wed 23 Dec 2026, 09:00 to 10:00"),
        (
            "standup every Monday 9am",
            "standup",
            "Mon 28 Dec 2026, 09:00 to 10:00, every week",
        ),
        (
            "Mum's birthday 3 May every year",
            "Mum's birthday",
            "Mon 3 May 2027, all day, every year",
        ),
        (
            "holiday July 14th 2027",
            "holiday",
            "Wed 14 Jul 2027, all day",
        ),
        ("rent 01/02", "rent", "Mon 1 Feb 2027, all day"),
        (
            "sun lotion friday",
            "sun lotion",
            "Fri 25 Dec 2026, all day",
        ),
        (
            "mon rdv mardi à 14h30",
            "mon rdv",
            "Tue 29 Dec 2026, 14:30 to 15:30",
        ),
        (
            "réunion demain 14h-15h30",
            "réunion",
            "Wed 23 Dec 2026, 14:00 to 15:30",
        ),
    ] {
        let event = parse(text, now(), chrono_tz::Europe::Paris)
            .unwrap_or_else(|| panic!("not understood: {text}"));
        assert_eq!(
            (event.summary.as_str(), event.when().as_str()),
            (summary, when),
            "{text}"
        );
        event.into_event().validate().unwrap();
    }
}

#[test]
fn ordinary_searches_are_not_events() {
    for text in [
        "firefox",
        "report 2026",
        "3pm",
        "tuesday",
        "25:00 foo",
        "31/02 x",
        "",
        "a-b",
        "é-é pm",
        "1-é",
    ] {
        assert_eq!(parse(text, now(), chrono_tz::UTC), None, "{text}");
    }
}
