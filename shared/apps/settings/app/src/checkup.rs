//! Two things that make a PC slower than what was paid for, and that nothing
//! else tells: memory below its speed, and a screen below its refresh rate.
//! This only reads. The person changes it, in the BIOS or in Windows Settings.

/// One memory stick, as the BIOS describes it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Stick {
    /// In MT/s, as shops print it. 0 when the BIOS does not say.
    pub now: u32,
    /// The most the BIOS says it can do.
    pub most: u32,
    /// What is printed on it, such as `F5-6000J3038F16G`.
    pub part: String,
    ddr: u8,
}

/// Reads the sticks from the tables of the BIOS (SMBIOS, structure 17). The
/// bytes come from outside, so every step may find less than it expects.
pub fn sticks(tables: &[u8]) -> Vec<Stick> {
    let mut found = Vec::new();
    let mut rest = tables;
    while let [kind, length, ..] = *rest {
        let Some(own) = rest.get(..usize::from(length)).filter(|own| own.len() >= 4) else {
            break;
        };
        // Its words follow, each ended by a zero, and one more zero at the end.
        let words = &rest[own.len()..];
        let Some(end) = words.windows(2).position(|two| two == [0, 0]) else {
            break;
        };
        let number = |at: usize| match own.get(at..at + 2) {
            Some(two) => u32::from(u16::from_le_bytes([two[0], two[1]])),
            None => 0,
        };
        // An empty slot has size 0.
        if kind == 17 && number(0x0C) != 0 {
            // 65535: the real number is in a longer field.
            let speed = |at: usize, long: usize| match number(at) {
                0xFFFF => number(long) | (number(long + 2) & 0x7FFF) << 16,
                speed => speed,
            };
            let part = own.get(0x1A).and_then(|index| {
                let words = words[..end].split(|byte| *byte == 0);
                words.into_iter().nth(usize::from(*index).checked_sub(1)?)
            });
            found.push(Stick {
                now: speed(0x20, 0x58),
                most: speed(0x15, 0x54),
                part: String::from_utf8_lossy(part.unwrap_or_default())
                    .trim()
                    .into(),
                ddr: own.get(0x12).copied().unwrap_or(0),
            });
        }
        if kind == 127 {
            break;
        }
        rest = &words[end + 2..];
    }
    found
}

impl Stick {
    /// The speed it is sold for. With EXPO off, the BIOS often names only the
    /// slow standard speed, so the number printed on the stick counts too.
    fn sold_for(&self) -> u32 {
        let range = match self.ddr {
            0x1A => 2133..=5400,  // DDR4
            0x22 => 4800..=10000, // DDR5
            _ => return self.most,
        };
        let part = self.part.to_uppercase();
        // Kingston leaves two zeros out: KF560C30 is 6000.
        let short = part
            .strip_prefix("KF")
            .and_then(|rest| rest.get(1..3)?.parse().ok());
        let short = short.map(|hundreds: u32| hundreds * 100);
        let runs = part.split(|c: char| !c.is_ascii_digit());
        let printed = runs
            .filter(|run| run.len() == 4)
            .filter_map(|run| run.parse().ok());
        let round = |speed: &u32| range.contains(speed) && [0, 33, 66].contains(&(speed % 100));
        let printed = short.into_iter().chain(printed).find(round);
        self.most.max(printed.unwrap_or(0))
    }
}

/// A line for the page: what is so, what to do, and whether all is well.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Finding {
    pub name: String,
    pub hint: String,
    pub good: bool,
}

pub fn memory(sticks: &[Stick]) -> Finding {
    // All sticks run at the speed of the slowest.
    let now = sticks.iter().map(|stick| stick.now).min().unwrap_or(0);
    let can = sticks.iter().map(Stick::sold_for).min().unwrap_or(0);
    if now == 0 {
        return Finding {
            name: "Memory: this PC does not say its speed".into(),
            hint: "Task Manager, Performance, Memory may show it".into(),
            good: true,
        };
    }
    // 5986 is 6000 to a shop.
    if now + now / 50 >= can {
        return Finding {
            name: format!("Memory runs at {now} MT/s"),
            hint: "That is the speed it is sold for".into(),
            good: true,
        };
    }
    Finding {
        name: format!("Memory runs at {now} MT/s, but is sold for {can}"),
        hint: "Restart, open the BIOS and turn on EXPO or XMP. Turn it off again if the PC crashes"
            .into(),
        good: false,
    }
}

/// `best` is the highest rate at the size the screen has now.
pub fn screen(name: &str, now: u32, best: u32) -> Finding {
    // 59 is Windows' name for 59.94, which is 60 to everyone else.
    let good = now + 1 >= best;
    Finding {
        name: if good {
            format!("{name} runs at {now} Hz")
        } else {
            format!("{name} runs at {now} Hz, but can do {best}")
        },
        hint: if good {
            "That is the most it can do at this size".into()
        } else {
            "In Windows' page, set the refresh rate to the highest number".into()
        },
        good,
    }
}

/// What Windows wrote in its own log about one kind of trouble, lately.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Trouble {
    pub times: usize,
    /// The newest one, as the log writes it (XML).
    pub newest: String,
}

/// The kinds that [`crashes`] knows, each as a question to the System log.
pub const TROUBLES: [&str; 3] = [
    "Provider[@Name='Microsoft-Windows-WER-SystemErrorReporting'] and EventID=1001",
    // The information it also writes at each start is no error.
    "Provider[@Name='Microsoft-Windows-WHEA-Logger'] and (Level=1 or Level=2 or Level=3)",
    "Provider[@Name='Microsoft-Windows-Kernel-Power'] and EventID=41",
];

pub const CRASH_DAYS: i64 = 30;

/// One line for each of [`TROUBLES`] that happened, or one that all is well.
/// `None` when Windows did not let us read its log.
pub fn crashes(found: Option<&[Trouble; 3]>, today: i64) -> Vec<Finding> {
    let one = |name: &str, hint: &str, good| Finding {
        name: name.into(),
        hint: hint.into(),
        good,
    };
    let Some(found) = found else {
        let hint = "Windows did not let LyfeOS read its log";
        return vec![one("Crashes are not known", hint, true)];
    };
    let words = [
        ("blue screen", "blue screens"),
        ("hardware error", "hardware errors"),
        ("sudden stop", "sudden stops"),
    ];
    let mut lines = Vec::new();
    for (index, (trouble, (single, many))) in found.iter().zip(words).enumerate() {
        if trouble.times == 0 {
            continue;
        }
        let what = if trouble.times == 1 { single } else { many };
        let when = day_in_log(&trouble.newest).map_or(String::new(), |day| {
            format!("Last one {}. ", ago(today - day))
        });
        let advice = match index {
            0 => stop_code(&trouble.newest).map_or("Look for a new driver first".into(), |code| {
                format!("Its code is {code}")
            }),
            1 => "Memory that runs too fast is a common cause".into(),
            _ => "A crash, a power cut, or the power button held down".into(),
        };
        let name = format!("{} {what} in {CRASH_DAYS} days", trouble.times);
        lines.push(one(&name, &format!("{when}{advice}"), false));
    }
    if lines.is_empty() {
        let name = format!("No crashes in {CRASH_DAYS} days");
        let hint = "No blue screens, hardware errors or sudden stops";
        lines.push(one(&name, hint, true));
    }
    lines
}

/// The day of `SystemTime='2026-12-24T…'`, counted from 1970.
fn day_in_log(xml: &str) -> Option<i64> {
    let from = xml.find("SystemTime=")? + "SystemTime=".len() + 1;
    let mut parts = xml.get(from..from + 10)?.split('-');
    let mut next = || parts.next()?.parse().ok();
    day(next()?, next()?, next()?)
}

/// `0x0000009f` out of `<Data Name='param1'>0x0000009f (0x03, …)</Data>`.
fn stop_code(xml: &str) -> Option<&str> {
    let code = xml.get(xml.find("0x")?..)?;
    let end = code.find(|c: char| !c.is_ascii_alphanumeric())?;
    Some(&code[..end])
}

/// Days since 1970, for a date that exists.
fn day(year: i64, month: i64, day: i64) -> Option<i64> {
    if !(1970..=9999).contains(&year) || !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    // Years that begin in March end with the leap day.
    let (year, month) = if month > 2 {
        (year, month - 3)
    } else {
        (year - 1, month + 9)
    };
    let leaps = year / 4 - year / 100 + year / 400;
    Some(year * 365 + leaps + (month * 153 + 2) / 5 + day - 1 - 719_468)
}

fn ago(days: i64) -> String {
    match days {
        ..=0 => "today".into(),
        1 => "yesterday".into(),
        days => format!("{days} days ago"),
    }
}

/// `date` is as Windows keeps it, `8-14-2026`. LyfeOS does not know AMD's
/// newest one, only that this one has been here for a while.
pub fn radeon(version: &str, date: &str, today: i64) -> Finding {
    let mut parts = date.split('-').map(|part| part.parse().ok());
    let mut next = || parts.next().flatten();
    let made = match (next(), next(), next()) {
        (Some(month), Some(date), Some(year)) => day(year, month, date),
        _ => None,
    };
    let age = made.map(|made| today - made);
    let good = age.is_none_or(|age| age <= 90);
    let made = age.map_or(String::new(), |age| format!("Made {}", ago(age)));
    Finding {
        name: if version.is_empty() {
            "Radeon driver".into()
        } else {
            format!("Radeon driver {version}")
        },
        hint: match (good, made.is_empty()) {
            (_, true) => "Its age is not known".into(),
            (true, _) => made,
            (false, _) => format!("{made}. AMD may have a newer one"),
        },
        good,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stick(ddr: u8, now: u16, most: u16, part: &str) -> Vec<u8> {
        let mut own = vec![0; 0x5C];
        own[0] = 17;
        own[1] = 0x5C;
        own[0x0C] = 1;
        own[0x12] = ddr;
        own[0x15..0x17].copy_from_slice(&most.to_le_bytes());
        own[0x1A] = 2;
        own[0x20..0x22].copy_from_slice(&now.to_le_bytes());
        own.extend(format!("DIMM A2\0{part}  \0\0").bytes());
        own
    }

    fn found(ddr: u8, now: u16, most: u16, part: &str) -> (bool, u32) {
        let mut tables = vec![0, 4, 0, 0, b'x', 0, 0];
        tables.extend(stick(ddr, now, most, part));
        tables.extend([127, 4, 0, 0, 0, 0]);
        let sticks = sticks(&tables);
        assert_eq!(sticks[0].part, part);
        (memory(&sticks).good, sticks[0].sold_for())
    }

    #[test]
    fn memory_below_its_speed_is_told() {
        assert_eq!(found(0x22, 4800, 4800, "F5-6000J3038F16G"), (false, 6000));
        assert_eq!(found(0x22, 6000, 4800, "F5-6000J3038F16G"), (true, 6000));
        assert_eq!(found(0x22, 4800, 4800, "CMK32GX5M2B6000C30"), (false, 6000));
        assert_eq!(found(0x22, 4800, 4800, "KF560C30-16"), (false, 6000));
        assert_eq!(found(0x1A, 2133, 2133, "KF3200C16D4/8GX"), (false, 3200));
        // Nothing to go by is no reason to alarm anyone.
        assert_eq!(found(0x22, 5600, 5600, "CT16G56C46U5"), (true, 5600));
        assert_eq!(found(0x22, 5600, 5600, "2026-1234"), (true, 5600));
        assert!(memory(&[]).good);
    }

    #[test]
    fn damaged_tables_never_panic() {
        let whole = [stick(0x22, 4800, 6000, "A"), stick(0x22, 4800, 6000, "B")].concat();
        assert_eq!(sticks(&whole).len(), 2);
        for end in 0..whole.len() {
            sticks(&whole[..end]);
            let mut odd = whole.clone();
            odd[end] ^= 0xFF;
            sticks(&odd);
        }
    }

    #[test]
    fn a_slow_screen_is_told() {
        assert!(!screen("Screen", 60, 144).good);
        assert!(screen("Screen", 59, 60).good);
        assert!(screen("Screen", 144, 144).good);
    }

    #[test]
    fn trouble_in_the_log_is_told_once_for_each_kind() {
        let day_now = day(2026, 12, 24).unwrap();
        assert_eq!(day(1970, 1, 1), Some(0));
        assert_eq!(day(2000, 3, 1), Some(11_017));
        assert_eq!(day_now, 20_811);
        let blue = Trouble {
            times: 2,
            newest: "<TimeCreated SystemTime='2026-12-20T09:00:00.1Z'/><EventID>1001</EventID>\
                <Data Name='param1'>0x0000009f (0x03, 0xff)</Data>"
                .into(),
        };
        let found = [blue, Trouble::default(), Trouble::default()];
        let lines = crashes(Some(&found), day_now);
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].name, "2 blue screens in 30 days");
        assert_eq!(lines[0].hint, "Last one 4 days ago. Its code is 0x0000009f");
        assert!(!lines[0].good);

        let mut found = <[Trouble; 3]>::default();
        assert!(crashes(Some(&found), day_now)[0].good);
        // A log that reads in an unknown way still counts.
        found[1].times = 1;
        assert_eq!(
            crashes(Some(&found), day_now)[0].name,
            "1 hardware error in 30 days"
        );
        assert_eq!(crashes(None, day_now)[0].name, "Crashes are not known");
    }

    #[test]
    fn an_old_radeon_driver_is_told_and_an_unknown_one_is_no_alarm() {
        let today = day(2026, 12, 24).unwrap();
        assert!(radeon("26.12.1", "12-10-2026", today).good);
        let old = radeon("26.6.1", "6-1-2026", today);
        assert_eq!(old.hint, "Made 206 days ago. AMD may have a newer one");
        assert!(!old.good && radeon("", "", today).good);
    }
}
