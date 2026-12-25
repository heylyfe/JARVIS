//! Two switches of the whole PC for when something misbehaves. Like
//! `tracking`, each needs an administrator, so Windows asks each time, and the
//! list is fixed here.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Whole {
    /// Shutting down saves part of Windows, drivers too, and starts from that.
    FastStart,
    /// Energy Efficient Ethernet of the cable network cards.
    CableSleep,
}

pub const ALL: [Whole; 2] = [Whole::FastStart, Whole::CableSleep];

impl Whole {
    pub fn id(self) -> &'static str {
        match self {
            Self::FastStart => "fast-start",
            Self::CableSleep => "cable-sleep",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::FastStart => "Start faster after a shutdown",
            Self::CableSleep => "The network cable saves power",
        }
    }

    pub fn hint(self) -> &'static str {
        match self {
            Self::FastStart => "Off starts every driver fresh, but takes a little longer",
            Self::CableSleep => "Try off if your ping jumps. Works after a restart",
        }
    }
}

/// `+fast-start` or `-cable-sleep`. An administrator's copy of Settings reads
/// this, so it takes known names only.
pub fn parse(word: &str) -> Result<(Whole, bool), String> {
    let (id, on) = match (word.strip_prefix('+'), word.strip_prefix('-')) {
        (Some(id), _) => (id, true),
        (_, Some(id)) => (id, false),
        _ => return Err(format!("unknown word {word}")),
    };
    let known = ALL.into_iter().find(|whole| whole.id() == id);
    Ok((known.ok_or_else(|| format!("unknown name {id}"))?, on))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_administrator_copy_takes_known_words_only() {
        for whole in ALL {
            assert_eq!(parse(&format!("+{}", whole.id())), Ok((whole, true)));
            assert_eq!(parse(&format!("-{}", whole.id())), Ok((whole, false)));
        }
        for wrong in ["", "fast-start", "+", "-WinDefend", "+-fast-start"] {
            assert!(parse(wrong).is_err(), "{wrong:?}");
        }
    }
}
