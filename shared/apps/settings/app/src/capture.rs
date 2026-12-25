//! What the person presses while a shortcut waits for its new keys.

use hotkeys::{Keys, MOD_ALT, MOD_CONTROL, MOD_SHIFT, MOD_WIN};

#[derive(Debug, Default)]
pub struct Capture {
    /// Down before this began, such as the Enter that began it.
    before: Vec<u32>,
    held: Vec<u32>,
    chosen: Option<Keys>,
    windows_alone: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Heard {
    /// Not done yet. These modifiers are held.
    Holding(u32),
    Keys(Keys),
    /// The Windows key alone, which has a setting of its own.
    WindowsKey,
    /// Esc.
    Stop,
}

impl Capture {
    pub fn new(before: Vec<u32>) -> Self {
        Self {
            before,
            ..Self::default()
        }
    }

    /// One key as Windows tells it. It is done once every key is up again, so
    /// that no app gets half of a press. `None` is a key to leave alone.
    pub fn hear(&mut self, key: u32, down: bool) -> Option<Heard> {
        if let Some(at) = self.before.iter().position(|old| *old == key) {
            if !down {
                self.before.swap_remove(at);
            }
            return None;
        }
        if down {
            if !self.held.contains(&key) {
                self.held.push(key);
                self.windows_alone = self.held.len() == 1 && modifier(key) == MOD_WIN;
                if modifier(key) == 0 {
                    let modifiers = self.modifiers();
                    self.chosen = Some(Keys { modifiers, key });
                }
            }
        } else {
            let at = self.held.iter().position(|held| *held == key)?;
            self.held.swap_remove(at);
            if self.held.is_empty() {
                const ESC: u32 = 0x1B;
                match self.chosen.take() {
                    Some(Keys {
                        modifiers: 0,
                        key: ESC,
                    }) => return Some(Heard::Stop),
                    Some(keys) => return Some(Heard::Keys(keys)),
                    None if self.windows_alone => return Some(Heard::WindowsKey),
                    None => {}
                }
            }
        }
        Some(Heard::Holding(self.modifiers()))
    }

    fn modifiers(&self) -> u32 {
        self.held.iter().fold(0, |all, key| all | modifier(*key))
    }
}

fn modifier(key: u32) -> u32 {
    match key {
        0x10 | 0xA0 | 0xA1 => MOD_SHIFT,
        0x11 | 0xA2 | 0xA3 => MOD_CONTROL,
        0x12 | 0xA4 | 0xA5 => MOD_ALT,
        0x5B | 0x5C => MOD_WIN,
        _ => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CTRL: u32 = 0xA2;
    const ALT: u32 = 0xA4;
    const WIN: u32 = 0x5B;
    const ENTER: u32 = 0x0D;

    fn press(capture: &mut Capture, keys: &[(u32, bool)]) -> Option<Heard> {
        let mut heard = None;
        for (key, down) in keys {
            heard = capture.hear(*key, *down);
        }
        heard
    }

    #[test]
    fn keys_count_once_all_are_up() {
        let mut capture = Capture::default();
        let k = u32::from(b'K');
        let half = [
            (CTRL, true),
            (ALT, true),
            (k, true),
            (k, true),
            (ALT, false),
        ];
        assert_eq!(
            press(&mut capture, &half),
            Some(Heard::Holding(MOD_CONTROL))
        );
        let keys = Keys::parse("Ctrl+Alt+K").unwrap();
        let rest = [(k, false), (CTRL, false)];
        assert_eq!(press(&mut capture, &rest), Some(Heard::Keys(keys)));
    }

    #[test]
    fn modifiers_alone_wait_for_more() {
        let mut capture = Capture::default();
        let only = [(CTRL, true), (CTRL, false)];
        assert_eq!(press(&mut capture, &only), Some(Heard::Holding(0)));
        let both = [(CTRL, true), (WIN, true), (CTRL, false), (WIN, false)];
        assert_eq!(press(&mut capture, &both), Some(Heard::Holding(0)));
        let windows = [(WIN, true), (WIN, false)];
        assert_eq!(press(&mut capture, &windows), Some(Heard::WindowsKey));
        let esc = [(0x1B, true), (0x1B, false)];
        assert_eq!(press(&mut capture, &esc), Some(Heard::Stop));
    }

    #[test]
    fn the_enter_that_began_it_is_left_alone() {
        let mut capture = Capture::new(vec![ENTER]);
        assert_eq!(capture.hear(ENTER, true), None);
        assert_eq!(capture.hear(ENTER, false), None);
        assert_eq!(capture.hear(ENTER, true), Some(Heard::Holding(0)));
        // An up without its down belongs to somebody else.
        assert_eq!(capture.hear(CTRL, false), None);
    }
}
