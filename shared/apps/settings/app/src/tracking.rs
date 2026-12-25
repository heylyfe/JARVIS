//! What Windows sends to Microsoft and that this user's own settings cannot
//! stop: official policies and one service, for the whole PC. The list is
//! fixed and reviewed here. Changing it needs administrator rights, so Windows
//! asks each time. Defender, Windows Update, crash reports, Secure Boot and the
//! like are never in it.

use crate::Store;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Root {
    Pc,
    /// Windows has this one per person, but only an administrator may write it.
    Person,
}

#[derive(Debug)]
pub struct Sender {
    pub id: &'static str,
    pub name: &'static str,
    pub hint: &'static str,
    /// Folder, name and number while it is off. Without them, Windows does
    /// what it came with.
    pub values: &'static [(Root, &'static str, &'static str, u32)],
    /// Runs by itself in Windows as it comes, and never while it is off.
    pub service: Option<&'static str>,
}

const AI: &str = r"SOFTWARE\Policies\Microsoft\Windows\WindowsAI";
const PAINT: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Policies\Paint";
const DATA: &str = r"SOFTWARE\Policies\Microsoft\Windows\DataCollection";

/// Names from Microsoft's policy pages (System, Privacy, Search and
/// DeliveryOptimization, WindowsAI, Settings, RemoteAssistance), read 2026-12-23
/// and 2026-12-24. The service is "OK to disable" in
/// its guidance for Windows IoT Enterprise.
pub const SENDERS: &[Sender] = &[
    Sender {
        id: "usage",
        name: "Usage data",
        hint: "Which apps run, what fails, and how the PC is set up",
        values: &[
            // Home and Pro read 0 as 1, the least they allow. The service is
            // what stops the rest.
            (Root::Pc, DATA, "AllowTelemetry", 0),
            (Root::Pc, DATA, "LimitDiagnosticLogCollection", 1),
            (Root::Pc, DATA, "LimitDumpCollection", 1),
            (Root::Pc, DATA, "DoNotShowFeedbackNotifications", 1),
        ],
        service: Some("DiagTrack"),
    },
    Sender {
        id: "search",
        name: "Web results in the Start menu",
        hint: "Sends what you type there to Bing",
        values: &[
            (
                Root::Person,
                r"SOFTWARE\Policies\Microsoft\Windows\Explorer",
                "DisableSearchBoxSuggestions",
                1,
            ),
            (
                Root::Pc,
                r"SOFTWARE\Policies\Microsoft\Windows\Windows Search",
                "EnableDynamicContentInWSB",
                0,
            ),
        ],
        service: None,
    },
    Sender {
        id: "activity",
        name: "History of what I open",
        hint: "Apps, files and websites",
        values: &[(
            Root::Pc,
            r"SOFTWARE\Policies\Microsoft\Windows\System",
            "EnableActivityFeed",
            0,
        )],
        service: None,
    },
    Sender {
        id: "sharing",
        name: "Pieces of updates to other PCs",
        hint: "Your own updates keep coming, straight from Microsoft",
        values: &[(
            Root::Pc,
            r"SOFTWARE\Policies\Microsoft\Windows\DeliveryOptimization",
            "DODownloadMode",
            0,
        )],
        service: None,
    },
    Sender {
        id: "recall",
        name: "AI that looks at my screen",
        hint: "Recall and Click to Do. Off also deletes what Recall saved",
        values: &[
            (Root::Pc, AI, "DisableAIDataAnalysis", 1),
            (Root::Pc, AI, "DisableClickToDo", 1),
        ],
        service: None,
    },
    Sender {
        id: "paint",
        name: "AI in Paint",
        hint: "Cocreator, Image Creator and generative fill",
        values: &[
            (Root::Pc, PAINT, "DisableCocreator", 1),
            (Root::Pc, PAINT, "DisableImageCreator", 1),
            (Root::Pc, PAINT, "DisableGenerativeFill", 1),
        ],
        service: None,
    },
    Sender {
        id: "tips",
        name: "Tips from the internet in Windows Settings",
        hint: "Its pages ask Microsoft for them",
        values: &[(
            Root::Pc,
            r"SOFTWARE\Microsoft\Windows\CurrentVersion\Policies\Explorer",
            "AllowOnlineTips",
            0,
        )],
        service: None,
    },
    Sender {
        id: "remote",
        name: "Invitations to control this PC",
        hint: "Windows' old Remote Assistance. Quick Assist keeps working",
        values: &[(
            Root::Pc,
            r"SOFTWARE\Policies\Microsoft\Windows NT\Terminal Services",
            "fAllowToGetHelp",
            0,
        )],
        service: None,
    },
];

impl Sender {
    /// `read` gives the number Windows has now, if any. `can_run` says whether
    /// Windows may start a service; one it does not have cannot.
    pub fn is_off(
        &self,
        read: impl Fn(Root, &str, &str) -> Option<u32>,
        can_run: impl Fn(&str) -> bool,
    ) -> bool {
        self.values
            .iter()
            .all(|(root, folder, name, off)| read(*root, folder, name) == Some(*off))
            && !self.service.is_some_and(can_run)
    }
}

/// `+usage` lets it send again and `-usage` stops it. An administrator's copy
/// of Settings reads this, so it takes known names only.
pub fn parse(words: &[&str]) -> Result<Vec<(&'static Sender, bool)>, String> {
    if words.is_empty() {
        return Err("nothing to change".into());
    }
    words
        .iter()
        .map(|word| {
            let (id, on) = match (word.strip_prefix('+'), word.strip_prefix('-')) {
                (Some(id), _) => (id, true),
                (_, Some(id)) => (id, false),
                _ => return Err(format!("unknown word {word}")),
            };
            let sender = SENDERS.iter().find(|sender| sender.id == id);
            Ok((sender.ok_or_else(|| format!("unknown name {id}"))?, on))
        })
        .collect()
}

/// This user's own switches that show adverts, follow, or send something.
pub fn is_tracking(key: &str) -> bool {
    key.starts_with("windows.ads.") || key.starts_with("windows.privacy.")
}

/// Turns all of those off. Each is a change with an Undo.
pub fn all_off(store: &mut Store) -> Result<(), String> {
    for pref in crate::prefs::PREFS {
        if !is_tracking(pref.key) || store.get(pref.key).ok() == Some(false.into()) {
            continue;
        }
        let done = store.set(pref.key, false.into(), Default::default());
        if !done.map_err(|error| error.to_string())?.is_success() {
            return Err(format!("Windows kept “{}” as it was.", pref.name));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::prefs::Pretend;

    #[test]
    fn only_policies_and_nothing_that_protects_the_pc() {
        for sender in SENDERS {
            for (_, folder, _, _) in sender.values {
                assert!(folder.starts_with(r"SOFTWARE\") && folder.contains(r"\Policies\"));
                for word in [
                    "defender",
                    "windowsupdate",
                    "deviceguard",
                    "error reporting",
                ] {
                    assert!(!folder.to_lowercase().contains(word), "{}", sender.id);
                }
            }
        }
        let services: Vec<_> = SENDERS.iter().filter_map(|sender| sender.service).collect();
        assert_eq!(services, ["DiagTrack"]);
    }

    #[test]
    fn off_needs_every_part() {
        let usage = &SENDERS[0];
        let all = |_, _: &str, name: &str| {
            let known = usage.values.iter().find(|value| value.2 == name);
            known.map(|value| value.3)
        };
        assert!(usage.is_off(all, |_| false));
        assert!(!usage.is_off(|_, _, _| None, |_| false));
        // The service came back, such as after a Windows update.
        assert!(!usage.is_off(all, |service| service == "DiagTrack"));
    }

    #[test]
    fn the_administrator_copy_takes_known_words_only() {
        let read = |words: &[&str]| {
            parse(words).map(|list| list.iter().map(|(s, on)| (s.id, *on)).collect::<Vec<_>>())
        };
        assert_eq!(
            read(&["-usage", "+search"]),
            Ok(vec![("usage", false), ("search", true)])
        );
        for wrong in [&[][..], &["usage"], &["-WinDefend"], &["-usage", ""]] {
            assert!(read(wrong).is_err(), "{wrong:?}");
        }
    }

    #[test]
    fn one_press_turns_the_users_own_off_with_an_undo_each() {
        let folder = tempfile::tempdir().unwrap();
        let config = folder.path().join("config.json");
        let mut store = crate::open_store(&config, Box::new(Pretend::default())).unwrap();
        all_off(&mut store).unwrap();
        let keys = crate::prefs::PREFS.iter().map(|pref| pref.key);
        for key in keys.clone().filter(|key| is_tracking(key)) {
            assert_eq!(store.get(key).unwrap(), false.into(), "{key}");
        }
        let changes = store.open_changes().count();
        assert_eq!(changes, keys.filter(|key| is_tracking(key)).count());
        all_off(&mut store).unwrap();
        assert_eq!(store.open_changes().count(), changes, "nothing left to do");
    }
}
