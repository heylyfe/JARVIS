//! Apps that come with Windows and that a person may not want. The list is
//! fixed and reviewed here. Left out because games, other apps or the person's
//! files can depend on them: the Store, App Installer, Xbox and Gaming
//! Services, Edge and WebView2, OneDrive, Sticky Notes.

#[derive(Debug)]
pub struct Extra {
    pub name: &'static str,
    pub hint: &'static str,
    /// Its package family, which names it to Windows and to the Store.
    pub family: &'static str,
    /// Setup and "Remove these" leave it alone.
    pub optional: bool,
}

const fn extra(name: &'static str, hint: &'static str, family: &'static str) -> Extra {
    Extra {
        name,
        hint,
        family,
        optional: false,
    }
}

/// Useful by itself, though LyfeOS has its own.
const fn optional(name: &'static str, hint: &'static str, family: &'static str) -> Extra {
    Extra {
        optional: true,
        ..extra(name, hint, family)
    }
}

pub const EXTRAS: &[Extra] = &[
    extra(
        "Copilot",
        "Microsoft's AI chat",
        "Microsoft.Copilot_8wekyb3d8bbwe",
    ),
    extra(
        "Widgets",
        "The board with news and weather beside the taskbar",
        "MicrosoftWindows.Client.WebExperience_cw5n1h2txyewy",
    ),
    extra("News", "", "Microsoft.BingNews_8wekyb3d8bbwe"),
    extra(
        "Microsoft 365",
        "Opens Office, and offers it. Not Word or Excel themselves",
        "Microsoft.MicrosoftOfficeHub_8wekyb3d8bbwe",
    ),
    optional(
        "Outlook",
        "LyfeOS has Mail. Your letters stay with your provider",
        "Microsoft.OutlookForWindows_8wekyb3d8bbwe",
    ),
    optional(
        "Weather",
        "LyfeOS has its own",
        "Microsoft.BingWeather_8wekyb3d8bbwe",
    ),
    extra("Teams", "Calls and chats", "MSTeams_8wekyb3d8bbwe"),
    extra(
        "Clipchamp",
        "Edits videos. Unfinished ones on this PC go with it",
        "Clipchamp.Clipchamp_yxz26nhyzhsrt",
    ),
    extra("To Do", "Task lists", "Microsoft.Todos_8wekyb3d8bbwe"),
    extra(
        "Solitaire",
        "Card games with adverts",
        "Microsoft.MicrosoftSolitaireCollection_8wekyb3d8bbwe",
    ),
    extra(
        "Feedback Hub",
        "",
        "Microsoft.WindowsFeedbackHub_8wekyb3d8bbwe",
    ),
    extra(
        "Power Automate",
        "",
        "Microsoft.PowerAutomateDesktop_8wekyb3d8bbwe",
    ),
    extra("Dev Home", "", "Microsoft.Windows.DevHome_8wekyb3d8bbwe"),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_that_games_or_other_apps_need() {
        let mut seen = std::collections::HashSet::new();
        let left: Vec<_> = EXTRAS.iter().filter(|e| e.optional).collect();
        let left: Vec<_> = left.iter().map(|extra| extra.name).collect();
        assert_eq!(left, ["Outlook", "Weather"], "Marie chose the rest to go");
        for extra in EXTRAS {
            assert!(seen.insert(extra.family), "{}", extra.name);
            let family = extra.family.to_lowercase();
            let needed = [
                "xbox",
                "gaming",
                "store",
                "edge",
                "webview",
                "appinstaller",
                "onedrive",
            ];
            for word in needed {
                assert!(!family.contains(word), "{}", extra.name);
            }
        }
    }
}
