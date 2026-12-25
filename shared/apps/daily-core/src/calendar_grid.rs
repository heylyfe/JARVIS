use crate::calendar::{Calendar, CalendarError, Occurrence};
use chrono::{Datelike, Duration, NaiveDate};
use chrono_tz::Tz;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CalendarGridKind {
    Month,
    Week,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CalendarGridCell {
    pub date: NaiveDate,
    pub in_month: bool,
    pub is_today: bool,
    pub events: Vec<Occurrence>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CalendarGrid {
    pub kind: CalendarGridKind,
    pub timezone: Tz,
    pub anchor: NaiveDate,
    pub cells: Vec<CalendarGridCell>,
}

impl CalendarGrid {
    pub fn month(
        calendar: &Calendar,
        year: i32,
        month: u32,
        timezone: Tz,
        today: NaiveDate,
    ) -> Result<Self, CalendarError> {
        let anchor = NaiveDate::from_ymd_opt(year, month, 1)
            .ok_or_else(|| CalendarError::Invalid("invalid month".into()))?;
        let offset = i64::from(anchor.weekday().num_days_from_monday());
        let start = anchor
            .checked_sub_signed(Duration::days(offset))
            .ok_or_else(|| CalendarError::Invalid("month grid is outside the date range".into()))?;
        let end = start
            .checked_add_signed(Duration::days(41))
            .ok_or_else(|| CalendarError::Invalid("month grid is outside the date range".into()))?;
        Self::build(
            calendar,
            CalendarGridKind::Month,
            anchor,
            (start, end),
            timezone,
            today,
            Some(month),
        )
    }

    pub fn week(
        calendar: &Calendar,
        date: NaiveDate,
        timezone: Tz,
        today: NaiveDate,
    ) -> Result<Self, CalendarError> {
        let offset = i64::from(date.weekday().num_days_from_monday());
        let anchor = date
            .checked_sub_signed(Duration::days(offset))
            .ok_or_else(|| CalendarError::Invalid("week is outside the date range".into()))?;
        let end = anchor
            .checked_add_signed(Duration::days(6))
            .ok_or_else(|| CalendarError::Invalid("week is outside the date range".into()))?;
        Self::build(
            calendar,
            CalendarGridKind::Week,
            anchor,
            (anchor, end),
            timezone,
            today,
            None,
        )
    }

    pub fn cell(&self, date: NaiveDate) -> Option<&CalendarGridCell> {
        self.cells.iter().find(|cell| cell.date == date)
    }

    fn build(
        calendar: &Calendar,
        kind: CalendarGridKind,
        anchor: NaiveDate,
        range: (NaiveDate, NaiveDate),
        timezone: Tz,
        today: NaiveDate,
        month: Option<u32>,
    ) -> Result<Self, CalendarError> {
        let (start, end) = range;
        let view = calendar.date_range(start, end, timezone)?;
        let cells = view
            .days
            .into_iter()
            .map(|day| CalendarGridCell {
                date: day.date,
                in_month: month.is_none_or(|month| day.date.month() == month),
                is_today: day.date == today,
                events: day.events,
            })
            .collect();
        Ok(Self {
            kind,
            timezone,
            anchor,
            cells,
        })
    }
}
