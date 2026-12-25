//! Everything that opens by itself at sign-in, from the six places where
//! Windows keeps it. Switching one off leaves the app installed and in the
//! list, as in Task Manager.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum From {
    Mine,
    MyFolder,
    /// Set up for everyone who uses this PC: only an administrator changes it.
    Everyone,
    /// The same, for 32-bit programs.
    Everyone32,
    EveryonesFolder,
    Store,
}

pub const EVERYWHERE: [From; 6] = [
    From::Mine,
    From::MyFolder,
    From::Everyone,
    From::Everyone32,
    From::EveryonesFolder,
    From::Store,
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Startup {
    pub from: From,
    /// What Windows calls it there.
    pub key: String,
    /// What the person sees.
    pub name: String,
    pub on: bool,
}

impl From {
    /// The word for it when Settings starts itself as an administrator.
    fn word(self) -> Option<&'static str> {
        match self {
            Self::Everyone => Some("pc"),
            Self::Everyone32 => Some("pc32"),
            Self::EveryonesFolder => Some("folder"),
            _ => None,
        }
    }

    pub fn needs_administrator(self) -> bool {
        self.word().is_some()
    }

    /// Where Windows notes what is switched off there. Store apps have their
    /// own way.
    pub fn approved(self) -> &'static str {
        match self {
            Self::MyFolder | Self::EveryonesFolder => "StartupFolder",
            Self::Everyone32 => "Run32",
            _ => "Run",
        }
    }
}

/// `+pc 41006200`: the name goes as numbers, so nothing in it can become
/// another word of the command line.
pub fn words(app: &Startup, on: bool) -> Option<String> {
    let units = app.key.encode_utf16();
    let name: String = units.map(|unit| format!("{unit:04x}")).collect();
    let sign = if on { '+' } else { '-' };
    Some(format!("{sign}{} {name}", app.from.word()?))
}

/// What [`words`] wrote. The caller still checks that Windows has such an app.
pub fn parse(place: &str, name: &str) -> Result<(From, String, bool), String> {
    let wrong = || "not something that opens at sign-in".to_string();
    let (word, on) = match (place.strip_prefix('+'), place.strip_prefix('-')) {
        (Some(word), _) => (word, true),
        (_, Some(word)) => (word, false),
        _ => return Err(wrong()),
    };
    let from = EVERYWHERE.into_iter().find(|f| f.word() == Some(word));
    let units: Option<Vec<u16>> = name
        .as_bytes()
        .chunks(4)
        .map(|four| u16::from_str_radix(std::str::from_utf8(four).ok()?, 16).ok())
        .collect();
    let name = String::from_utf16(&units.ok_or_else(wrong)?).map_err(|_| wrong())?;
    if name.is_empty() {
        return Err(wrong());
    }
    Ok((from.ok_or_else(wrong)?, name, on))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_reaches_the_administrator_copy_unchanged() {
        for from in EVERYWHERE {
            let app = Startup {
                from,
                key: "Mon \"app\" --tracking é 猫.lnk".into(),
                name: "Mon app".into(),
                on: true,
            };
            let Some(words) = words(&app, false) else {
                assert!(!from.needs_administrator());
                continue;
            };
            let (place, name) = words.split_once(' ').unwrap();
            assert!(name.bytes().all(|b| b.is_ascii_hexdigit()));
            assert_eq!(parse(place, name), Ok((from, app.key, false)));
        }
        for (place, name) in [("pc", "0041"), ("+mine", "0041"), ("+pc", ""), ("+pc", "é")] {
            assert!(parse(place, name).is_err(), "{place} {name}");
        }
    }
}
