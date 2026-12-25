//! "Game mode on" and "game mode off": spoken phrases only.

use crate::quick_answers;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Intent {
    On,
    Off,
}

pub fn parse(text: &str) -> Option<Intent> {
    let mut said = quick_answers::asked(text);
    if let Some(rest) = said
        .strip_prefix("echo, ")
        .or_else(|| said.strip_prefix("echo "))
    {
        said = rest.trim().to_string();
    }
    match said.as_str() {
        "game mode on" | "turn game mode on" | "turn on game mode" | "enable game mode"
        | "start game mode" => Some(Intent::On),
        "game mode off" | "turn game mode off" | "turn off game mode" | "disable game mode"
        | "stop game mode" => Some(Intent::Off),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn game_mode_phrases_are_strict() {
        assert_eq!(parse("game mode on"), Some(Intent::On));
        assert_eq!(parse("Jarvis, turn game mode on please"), Some(Intent::On));
        assert_eq!(parse("Echo, game mode on"), Some(Intent::On));
        assert_eq!(parse("game mode off"), Some(Intent::Off));
        assert_eq!(parse("turn game mode off"), Some(Intent::Off));
        assert_eq!(parse("game mode"), None);
        assert_eq!(parse("start a game"), None);
        assert_eq!(parse("turn the game volume off"), None);
        assert_eq!(parse("open game mode settings"), None);
    }
}
