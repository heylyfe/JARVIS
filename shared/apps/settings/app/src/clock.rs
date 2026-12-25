//! Calendar from the taskbar clock. Windows has no supported way to do this, so
//! it needs Windhawk, which loads an add-on into the running taskbar. Marie
//! asked for this one exception to "no injection" on 2026-12-24. It is off
//! until the person accepts the risks, and nothing installs it by itself.

/// Only this user's. The add-on reads it at each click, so off is off at once.
pub const FOLDER: &str = r"Software\LyfeOS\Calendar";
pub const SWITCH: &str = "OpenFromClock";
/// Below `%LOCALAPPDATA%`, where Setup puts it.
pub const CALENDAR: &str = r"Programs\LyfeOS\calendar\launch.exe";

/// The add-on as text. Windhawk builds it on this PC.
pub const ADD_ON: &str = include_str!("../../../calendar/windhawk/taskbar-clock-calendar.wh.cpp");

pub const WINDHAWK: &str = "RamenSoftware.Windhawk";

/// A few bold words and a line about each.
pub type Points = [(&'static str, &'static str)];

/// Asked before the switch goes on, also when Windhawk is here already.
pub const RISKS: &Points = &[
    (
        "The taskbar can break",
        "A Windows update can do that, until you turn this off or Windhawk is updated.",
    ),
    (
        "A game can ban you for good",
        "Its anti-cheat may take Windhawk for a cheat. Close your games first.",
    ),
];

/// The words on the buttons are those of Windhawk 1.7.3.
pub const ONLY_EXPLORER: &Points = &[
    (
        "Open its advanced settings",
        "Settings, Advanced settings, More advanced settings.",
    ),
    ("Process exclusion list", "Type  *"),
    ("Process inclusion list", "Type  explorer.exe"),
    (
        "Save and restart Windhawk",
        "Then only the taskbar's program loads it.",
    ),
];

pub const PASTE: &Points = &[
    ("Create a New Mod", "Press it in Windhawk."),
    (
        "Paste over what is there",
        "Click in the text, then press Ctrl+A and Ctrl+V.",
    ),
    ("Compile Mod", "Press it and wait until it is done."),
    (
        "Exit Editing Mode",
        "Then click the clock. If Windows' own calendar still opens, sign out and in once.",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_add_on_reads_what_settings_writes_and_enters_explorer_only() {
        let twice = |text: &str| text.replace('\\', r"\\");
        for text in [&twice(FOLDER), SWITCH, &twice(CALENDAR)] {
            assert!(ADD_ON.contains(&format!("{text}\"")), "{text}");
        }
        let into: Vec<_> = ADD_ON
            .lines()
            .filter_map(|line| line.strip_prefix("// @include"))
            .map(str::trim)
            .collect();
        assert_eq!(into, ["explorer.exe"]);
    }

    #[test]
    fn the_question_names_both_risks() {
        let titles: Vec<_> = RISKS.iter().map(|risk| risk.0).collect();
        assert_eq!(
            titles,
            ["The taskbar can break", "A game can ban you for good"]
        );
    }
}
