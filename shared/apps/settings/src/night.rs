//! When the evening is, for "dark at sunset". No clock and no network in here.

/// `appearance.dark_when`: "off", "sunset" or "hours".
pub const DARK_WHEN: &str = "appearance.dark_when";
/// Minutes after midnight. Also used at sunset when no city is known.
pub const DARK_FROM: &str = "appearance.dark_from";
pub const DARK_UNTIL: &str = "appearance.dark_until";

/// This moment on the wall clock.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Now {
    /// 1 for the first of January.
    pub day_of_year: u16,
    /// Minutes after midnight.
    pub minute: i64,
    /// Local time minus UTC, in minutes.
    pub ahead_of_utc: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Evening {
    pub when: String,
    pub from: i64,
    pub until: i64,
}

impl Evening {
    /// When it turns dark and light again, or `None` when switched off.
    pub fn hours(&self, now: Now, city: Option<(f64, f64)>) -> Option<(i64, i64)> {
        let sun = || city.and_then(|(latitude, longitude)| sun(latitude, longitude, now));
        match self.when.as_str() {
            // Near the poles the sun may not set today; then the hours count.
            "sunset" => Some(sun().map_or((self.from, self.until), |(rise, set)| (set, rise))),
            "hours" => Some((self.from, self.until)),
            _ => None,
        }
    }

    pub fn is_dark(&self, now: Now, city: Option<(f64, f64)>) -> Option<bool> {
        let (from, until) = self.hours(now, city)?;
        Some(if from <= until {
            (from..until).contains(&now.minute)
        } else {
            now.minute >= from || now.minute < until
        })
    }
}

/// Sunrise and sunset in local minutes, good to a few minutes. The formula is
/// the one of NOAA's "General Solar Position Calculations".
fn sun(latitude: f64, longitude: f64, now: Now) -> Option<(i64, i64)> {
    let year = std::f64::consts::TAU / 365.0 * (f64::from(now.day_of_year) - 1.0);
    let wave = |times: f64| (year * times).sin_cos();
    let ((s1, c1), (s2, c2), (s3, c3)) = (wave(1.0), wave(2.0), wave(3.0));
    let drift = 229.18 * (0.000075 + 0.001868 * c1 - 0.032077 * s1 - 0.014615 * c2 - 0.040849 * s2);
    let tilt = 0.006918 - 0.399912 * c1 + 0.070257 * s1 - 0.006758 * c2 + 0.000907 * s2
        - 0.002697 * c3
        + 0.00148 * s3;
    let latitude = latitude.to_radians();
    let turn =
        90.833_f64.to_radians().cos() / (latitude.cos() * tilt.cos()) - latitude.tan() * tilt.tan();
    if !(-1.0..=1.0).contains(&turn) {
        return None;
    }
    let half_day = turn.acos().to_degrees();
    let local = |angle: f64| {
        let utc = 720.0 - 4.0 * (longitude + angle) - drift;
        (utc.round() as i64 + now.ahead_of_utc).rem_euclid(24 * 60)
    };
    Some((local(half_day), local(-half_day)))
}

/// The city chosen in Weather, if there is one.
pub fn saved_city() -> Option<(f64, f64)> {
    let folder = std::path::PathBuf::from(std::env::var_os("APPDATA")?);
    city(&std::fs::read_to_string(folder.join("LyfeOS/Weather/place.json")).ok()?)
}

fn city(place_json: &str) -> Option<(f64, f64)> {
    let place: serde_json::Value = serde_json::from_str(place_json).ok()?;
    let read = |name: &str, most: f64| place[name].as_f64().filter(|value| value.abs() <= most);
    Some((read("latitude", 90.0)?, read("longitude", 180.0)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    const PARIS: (f64, f64) = (48.8566, 2.3522);

    fn at(day_of_year: u16, minute: i64) -> Now {
        let summer = (87..300).contains(&day_of_year);
        Now {
            day_of_year,
            minute,
            ahead_of_utc: if summer { 120 } else { 60 },
        }
    }

    fn evening(when: &str) -> Evening {
        Evening {
            when: when.into(),
            from: 20 * 60,
            until: 7 * 60,
        }
    }

    #[test]
    fn paris_turns_dark_when_the_sun_sets() {
        // 22 December: 08:41 to 16:56. 21 June: 05:47 to 21:58.
        for (day, rise, set) in [(356, 8 * 60 + 41, 16 * 60 + 56), (172, 347, 1318)] {
            let (from, until) = evening("sunset").hours(at(day, 0), Some(PARIS)).unwrap();
            assert!((from - set).abs() <= 3, "{day}: sunset {from}");
            assert!((until - rise).abs() <= 3, "{day}: sunrise {until}");
        }
        let dark = |minute| evening("sunset").is_dark(at(356, minute), Some(PARIS));
        assert_eq!(dark(12 * 60), Some(false));
        assert_eq!(dark(18 * 60), Some(true));
        assert_eq!(dark(5 * 60), Some(true));
    }

    #[test]
    fn hours_count_without_a_city_or_a_sunset() {
        let far_north = Some((78.2, 15.6));
        for city in [None, far_north] {
            let hours = evening("sunset").hours(at(172, 0), city);
            assert_eq!(hours, Some((20 * 60, 7 * 60)));
        }
        assert_eq!(evening("off").is_dark(at(1, 0), None), None);
        let nap = Evening {
            when: "hours".into(),
            from: 60,
            until: 120,
        };
        assert_eq!(nap.is_dark(at(1, 90), None), Some(true));
        assert_eq!(nap.is_dark(at(1, 120), None), Some(false));
    }

    #[test]
    fn only_a_real_place_counts() {
        let paris = r#"{"name":"Paris","latitude":48.8566,"longitude":2.3522}"#;
        assert_eq!(city(paris), Some(PARIS));
        assert_eq!(city(r#"{"latitude":480,"longitude":2}"#), None);
        assert_eq!(city("{}"), None);
    }
}
