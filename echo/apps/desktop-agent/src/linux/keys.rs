//! The keys behind the ready-made phrases ("minimize this") are those of
//! Windows. KDE and XFCE have others for the same thing, or none.

/// From, KDE, XFCE. An empty one: there is no such thing in that desktop.
const KEYS: &[(&str, &str, &str)] = &[
    ("press win+down", "press win+pagedown", "press alt+f9"),
    ("press win+up", "press win+pageup", "press alt+f10"),
    ("press win+tab", "press win+w", "press alt+tab"),
    ("press win+d", "press win+d", "press ctrl+alt+d"),
    ("press win+i", "open \"Settings\"", "open \"Settings\""),
    ("press win+n", "", ""),
    ("press win+shift+s", "press win+shift+s", "open \"Screenshot\""),
    ("press win+v", "press win+v", ""),
    ("press win+.", "press win+.", ""),
    ("press win+e", "open \"Files\"", "open \"Files\""),
    ("press win+x", "", ""),
    ("press win+a", "", ""),
    ("press win+s", "press alt+space", "press win"),
    ("press win+h", "", ""),
    ("press win+k", "", ""),
    ("press win+m", "press win+d", "press ctrl+alt+d"),
    ("press win+shift+m", "press win+d", "press ctrl+alt+d"),
    ("press win+home", "", ""),
    ("press win+z", "press win+t", ""),
    ("press win+left", "press win+left", ""),
    ("press win+right", "press win+right", ""),
    ("press win+shift+left", "press win+shift+left", ""),
    ("press win+shift+right", "press win+shift+right", ""),
    ("press win+ctrl+d", "", ""),
    ("press win+ctrl+right", "press win+ctrl+right", "press ctrl+alt+right"),
    ("press win+ctrl+left", "press win+ctrl+left", "press ctrl+alt+left"),
    ("press win+t", "", ""),
    ("press win+b", "", ""),
    ("press win+g", "", ""),
    ("press win+=", "press win+=", ""),
    ("press win+escape", "press win+0", ""),
    ("press ctrl+shift+escape", "press win+escape", "press ctrl+shift+escape"),
    ("press win+alt+k", "", ""),
];

pub fn here(line: &str) -> String {
    let xfce = std::env::var("XDG_CURRENT_DESKTOP").is_ok_and(|name| name.to_uppercase().contains("XFCE"));
    of(line, xfce)
}

fn of(line: &str, xfce: bool) -> String {
    let Some((_, kde_line, xfce_line)) = KEYS.iter().find(|(from, _, _)| *from == line) else {
        return line.into();
    };
    match if xfce { xfce_line } else { kde_line } {
        &"" => "say \"This desktop has no key for that.\"\ndone \"\"".into(),
        line => line.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_line_is_one_echo_can_do() {
        for (from, _, _) in KEYS {
            for xfce in [false, true] {
                for line in of(from, xfce).lines() {
                    assert!(matches!(freefall_lines::parse_line(line, None, None, 0, None, true), Some(freefall_lines::Parsed::Command(_))), "{line}");
                }
            }
        }
        assert_eq!(of("press win+up", true), "press alt+f10");
        assert_eq!(of("press ctrl+c", false), "press ctrl+c");
    }
}
