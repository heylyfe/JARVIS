//! The before and after test: how smoothly a game ran for a minute, before
//! and after one change. It is the only honest way to know if a change helped.

use crate::checkup::Finding;
use serde_json::{json, Value};
use std::path::Path;

/// Seconds that are measured, and that the game must run before.
pub const LENGTH: u64 = 60;
pub const WARM_UP: u64 = 10;
/// Minutes to get to the game.
pub const PATIENCE: u64 = 5;

/// Pictures a second, in tenths: on average, and in the slowest hundredth.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Run {
    pub average: u16,
    pub slow: u16,
}

/// Why there is no [`Run`]. The numbers are what the administrator's copy of
/// Settings ends with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Miss {
    NoGame = 2,
    LeftGame = 3,
    NoPictures = 4,
    NoPermission = 5,
}

impl Miss {
    pub fn words(self) -> &'static str {
        match self {
            Self::NoGame => "No game was on the whole screen within 5 minutes.",
            Self::LeftGame => "The game was closed or hidden, so that minute does not count.",
            Self::NoPictures => "Windows did not tell when this game shows a picture.",
            Self::NoPermission => "Windows did not let LyfeOS listen.",
        }
    }
}

/// From the moments at which the game handed over a picture, in units of 100
/// nanoseconds.
pub fn run_of(mut moments: Vec<i64>) -> Result<Run, Miss> {
    moments.sort_unstable();
    let mut gaps: Vec<i64> = moments.windows(2).map(|two| two[1] - two[0]).collect();
    // Fewer say nothing about the slowest hundredth.
    if gaps.len() < 300 {
        return Err(Miss::NoPictures);
    }
    gaps.sort_unstable();
    let total: i64 = gaps.iter().sum();
    let tenths = |count: i64, time: i64| {
        let rate = count * 100_000_000 / time.max(1);
        u16::try_from(rate).unwrap_or(u16::MAX)
    };
    let slow = gaps[gaps.len() * 99 / 100];
    Ok(Run {
        average: tenths(gaps.len() as i64, total),
        slow: tenths(1, slow),
    })
}

/// The answer fits in the number a program ends with, so the administrator's
/// copy writes no file.
pub fn to_code(result: Result<Run, Miss>) -> u32 {
    match result {
        Ok(run) => u32::from(run.average) << 16 | u32::from(run.slow),
        Err(miss) => miss as u32,
    }
}

pub fn from_code(code: u32) -> Result<Run, String> {
    let run = Run {
        average: (code >> 16) as u16,
        slow: code as u16,
    };
    // A program that crashed ends with a number such as 0xC0000005.
    if (10..0xC000).contains(&run.average) && run.slow <= run.average {
        return Ok(run);
    }
    let misses = [
        Miss::NoGame,
        Miss::LeftGame,
        Miss::NoPictures,
        Miss::NoPermission,
    ];
    let miss = misses.into_iter().find(|miss| *miss as u32 == code);
    Err(miss
        .map_or("The test stopped by itself.", Miss::words)
        .into())
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Runs {
    pub before: Option<Run>,
    pub after: Option<Run>,
}

impl Runs {
    pub fn load(file: &Path) -> Self {
        let text = std::fs::read_to_string(file).unwrap_or_default();
        let all: Value = serde_json::from_str(&text).unwrap_or_default();
        let read = |name: &str| {
            let number = |part: &str| u16::try_from(all[name][part].as_u64()?).ok();
            Some(Run {
                average: number("average")?,
                slow: number("slow")?,
            })
        };
        Self {
            before: read("before"),
            after: read("after"),
        }
    }

    pub fn save(self, file: &Path) -> std::io::Result<()> {
        let run = |run: Run| json!({ "average": run.average, "slow": run.slow });
        let all = json!({ "before": self.before.map(run), "after": self.after.map(run) });
        std::fs::write(file, all.to_string())
    }

    /// What the change did. Two runs of the same thing already differ by a few
    /// in a hundred, so less than 5 counts as nothing.
    pub fn verdict(self) -> Option<Finding> {
        let (before, after) = (self.before?, self.after?);
        let percent = |old: u16, new: u16| {
            let (old, new) = (f64::from(old.max(1)), f64::from(new));
            ((new / old - 1.0) * 100.0).round() as i64
        };
        let average = percent(before.average, after.average);
        let slow = percent(before.slow, after.slow);
        let name = match (average, slow) {
            (5.., -4..) | (-4.., 5..) => "The change helped",
            (..=-5, ..=4) | (..=4, ..=-5) => "The change made it worse",
            (-4..=4, -4..=4) => "The change made no real difference",
            _ => "The change helped one and hurt the other",
        };
        Some(Finding {
            name: name.into(),
            hint: format!("{average:+}% on average, {slow:+}% in the slowest moments"),
            good: average.min(slow) > -5,
        })
    }
}

impl std::fmt::Display for Run {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        let whole = |tenths: u16| (u32::from(tenths) + 5) / 10;
        let (average, slow) = (whole(self.average), whole(self.slow));
        write!(f, "{average} FPS, {slow} in the slowest moments")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 100 a second, and two in a hundred take three times as long.
    fn moments() -> Vec<i64> {
        let mut now = 0;
        (0..1000)
            .map(|index| {
                now += if index % 50 == 0 { 300_000 } else { 100_000 };
                now
            })
            .collect()
    }

    #[test]
    fn slow_moments_show_although_the_average_is_fine() {
        let run = run_of(moments()).unwrap();
        assert!((950..975).contains(&run.average), "{run:?}");
        assert_eq!(run.slow, 333);
        assert_eq!(run_of(vec![1, 2, 3]), Err(Miss::NoPictures));
        assert_eq!(run_of(vec![7; 1000]).unwrap().average, u16::MAX);
    }

    #[test]
    fn the_answer_survives_as_a_number_and_a_crash_is_no_answer() {
        let run = Run {
            average: 1432,
            slow: 989,
        };
        assert_eq!(from_code(to_code(Ok(run))), Ok(run));
        let gone = from_code(to_code(Err(Miss::LeftGame)));
        assert_eq!(gone, Err(Miss::LeftGame.words().into()));
        for wrong in [0, 1, 0xC000_0005, u32::MAX] {
            assert!(from_code(wrong).is_err(), "{wrong:#x}");
        }
    }

    #[test]
    fn a_small_difference_is_no_difference() {
        let run = |average, slow| Some(Run { average, slow });
        let say = |before, after| Runs { before, after }.verdict().unwrap().name;
        assert_eq!(
            say(run(1000, 700), run(1040, 680)),
            "The change made no real difference"
        );
        assert_eq!(say(run(1000, 700), run(1100, 700)), "The change helped");
        assert_eq!(
            say(run(1000, 700), run(1000, 600)),
            "The change made it worse"
        );
        assert_eq!(
            say(run(1000, 700), run(1100, 500)),
            "The change helped one and hurt the other"
        );
        assert_eq!(Runs::default().verdict(), None);
    }

    #[test]
    fn runs_are_kept_in_a_file() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("measure.json");
        assert_eq!(Runs::load(&file), Runs::default());
        let runs = Runs {
            before: run_of(moments()).ok(),
            after: None,
        };
        runs.save(&file).unwrap();
        assert_eq!(Runs::load(&file), runs);
    }
}
