//! Which page and which card each setting is on.

use design_tokens::ui::IconKind;
use hotkeys::{Group, Shortcut};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Row {
    /// One setting, by its key.
    Set(&'static str),
    /// Every setting that starts like this.
    All(&'static str),
    /// Pages of Windows Settings, by what follows `ms-settings:`.
    Links(&'static [&'static str]),
    /// A part with its own look.
    Block(Block),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Block {
    Hello,
    Volume,
    Changed,
    Previews,
    Pictures,
    /// Light, dark, or dark at sunset.
    Tiles,
    /// Shows the startup picture that is chosen.
    Play,
    Startup,
    Pets,
    /// Turns every advert and all tracking in Windows off.
    NoTracking,
    /// What Windows sends that needs an administrator to stop.
    Senders,
    /// Apps that come with Windows, to remove or get back.
    Extras,
    /// Calendar from the taskbar clock, with Windhawk.
    Clock,
    /// Memory, screens and the graphics card below their speed. Only reads.
    Checkup,
    /// Every shortcut of a group, from the list all apps share.
    Shortcuts(Group),
    /// Puts all shortcuts back.
    ShortcutsBack,
    /// Blue screens and hardware errors in Windows' own log. Only reads.
    Crashes,
    /// How smoothly a game runs before and after one change.
    Measure,
    /// `whole_pc::ALL`, which need an administrator.
    WholePc,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Card {
    /// Empty for a block without a card around it.
    pub title: &'static str,
    pub rows: &'static [Row],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Place {
    pub name: &'static str,
    pub icon: IconKind,
    pub cards: &'static [Card],
}

const fn card(title: &'static str, rows: &'static [Row]) -> Card {
    Card { title, rows }
}

const fn place(name: &'static str, icon: IconKind, cards: &'static [Card]) -> Place {
    Place { name, icon, cards }
}

use Block as B;
use Row::{All, Block as Part, Links, Set};

/// Home shows some settings again. Every other page has only its own.
pub const PLACES: &[Place] = &[
    place(
        "Home",
        IconKind::LyfeOs,
        &[
            card("", &[Part(B::Hello)]),
            card(
                "Used most",
                &[
                    Part(B::Volume),
                    Set("appearance.dark_when"),
                    Set("notifications.gaming.silence"),
                    Set("windows.power.screen"),
                ],
            ),
            card("Changed lately", &[Part(B::Changed)]),
        ],
    ),
    place(
        "Wallpaper and look",
        IconKind::Backgrounds,
        &[
            card("", &[Part(B::Previews)]),
            card("Pictures", &[Part(B::Pictures)]),
            card(
                "Light or dark",
                &[
                    Part(B::Tiles),
                    Set("appearance.dark_from"),
                    Set("appearance.dark_until"),
                ],
            ),
            card(
                "Look",
                &[
                    Set("appearance.theme"),
                    Set("windows.look.transparency"),
                    Links(&["personalization-colors", "themes", "fonts", "lockscreen"]),
                ],
            ),
            card("Startup", &[Set("appearance.startup"), Part(B::Play)]),
        ],
    ),
    place(
        "Desktop and taskbar",
        IconKind::Window,
        &[
            card(
                "Taskbar",
                &[
                    Set("windows.taskbar.side"),
                    Set("windows.taskbar.search"),
                    Set("windows.taskbar.group"),
                    Set("windows.taskbar.hide"),
                    Set("windows.taskbar.seconds"),
                    Set("windows.taskbar.end_task"),
                    Set("windows.taskbar.task_view"),
                    Set("windows.taskbar.badges"),
                    Set("windows.taskbar.flash"),
                ],
            ),
            card("Taskbar clock", &[Part(B::Clock)]),
            card(
                "Files and desktop",
                &[
                    Set("windows.files.endings"),
                    Set("windows.files.hidden"),
                    Set("windows.files.start"),
                    Set("windows.desktop.icons"),
                ],
            ),
            card(
                "Windows side by side",
                &[
                    Set("windows.snap.on"),
                    Set("windows.snap.layouts"),
                    Set("windows.snap.shake"),
                    Links(&["taskbar", "personalization-start", "multitasking"]),
                ],
            ),
        ],
    ),
    place(
        "Screen and sound",
        IconKind::Controls,
        &[
            card(
                "Sound",
                &[
                    Part(B::Volume),
                    Links(&["sound", "apps-volume", "sound-devices"]),
                ],
            ),
            card(
                "Screen and power",
                &[
                    Set("performance.mode"),
                    Set("windows.power.screen"),
                    Set("windows.power.sleep"),
                    Links(&[
                        "display",
                        "display-advanced",
                        "display-advancedgraphics",
                        "nightlight",
                        "powersleep",
                    ]),
                ],
            ),
        ],
    ),
    place(
        "Mouse and keyboard",
        IconKind::Mouse,
        &[
            card(
                "Mouse",
                &[
                    Set("windows.mouse.speed"),
                    Set("windows.mouse.precision"),
                    Set("windows.mouse.lines"),
                    Set("windows.mouse.under"),
                    Set("windows.mouse.button"),
                    Set("windows.mouse.double_click"),
                    Set("windows.mouse.find"),
                ],
            ),
            card(
                "Keyboard",
                &[
                    Set("windows.keyboard.delay"),
                    Set("windows.keyboard.speed"),
                    Set("windows.keyboard.sticky"),
                    Links(&[
                        "bluetooth",
                        "typing",
                        "regionlanguage",
                        "personalization-lighting",
                        "printers",
                    ]),
                ],
            ),
        ],
    ),
    place(
        "Shortcuts",
        IconKind::Keyboard,
        &[
            card("The Windows key", &[Set(hotkeys::WINDOWS_KEY)]),
            card("Open", &[Part(B::Shortcuts(Group::Open))]),
            card("Screenshots", &[Part(B::Shortcuts(Group::Capture))]),
            card("Voice", &[Part(B::Shortcuts(Group::Voice))]),
            card(
                "While an app is open",
                &[Part(B::Shortcuts(Group::WhileOpen))],
            ),
            card("Start over", &[Part(B::ShortcutsBack)]),
        ],
    ),
    place(
        "Network",
        IconKind::Network,
        &[
            card(
                "Connection",
                &[Links(&[
                    "network-status",
                    "network-wifi",
                    "network-wifisettings",
                    "network-ethernet",
                    "network-mobilehotspot",
                ])],
            ),
            card(
                "More",
                &[Links(&[
                    "network-vpn",
                    "network-proxy",
                    "network-advancedsettings",
                ])],
            ),
        ],
    ),
    place(
        "Apps",
        IconKind::Packages,
        &[
            card(
                "Open when I sign in",
                &[Part(B::Startup), Set("windows.apps.background")],
            ),
            card("Extras that came with Windows", &[Part(B::Extras)]),
            card(
                "In Windows Settings",
                &[Links(&[
                    "appsfeatures",
                    "defaultapps",
                    "startupapps",
                    "optionalfeatures",
                ])],
            ),
        ],
    ),
    place(
        "Notifications",
        IconKind::Bell,
        &[
            card(
                "When to stay quiet",
                &[
                    Set("notifications.enabled"),
                    Set("notifications.gaming.silence"),
                    Set("notifications.critical_breaks_through"),
                    All("notifications.quiet_hours."),
                ],
            ),
            card("Which LyfeOS apps", &[All("notifications.source.")]),
            card(
                "Other apps",
                &[
                    Set("windows.notifications.on"),
                    Set("windows.notifications.time"),
                    Links(&["notifications", "quiethours"]),
                ],
            ),
            card(
                "How many",
                &[
                    All("notifications.rate_limit"),
                    All("notifications.dedup"),
                    All("notifications.history"),
                ],
            ),
        ],
    ),
    place(
        "JARVIS",
        IconKind::Jarvis,
        &[
            card(
                "Your companion",
                &[Part(B::Pets), Set("jarvis.pill.my_pets")],
            ),
            card(
                "JARVIS",
                &[
                    Set("jarvis.pill.enabled"),
                    Set("jarvis.pill.show_over_fullscreen"),
                    Set("jarvis.pill.reduced_motion"),
                ],
            ),
            card(
                "What it may do",
                &[
                    Set("echo.voice_drive"),
                    Set("echo.drive_enabled"),
                    Set("echo.agents"),
                    Set("echo.show_outline"),
                    Set("echo.show_pill"),
                    Set("echo.words"),
                ],
            ),
            card("Your notes", &[All("vault_mcp.")]),
            card(
                "AI models",
                &[
                    Set("echo.engine"),
                    Set("echo.model"),
                    Set("echo.engine_url"),
                    Set("jarvis.host.dflash2"),
                    Set("echo.big_engine"),
                    Set("echo.big_model"),
                    Set("echo.big_url"),
                    Set("echo.engines"),
                    Set("echo.clis"),
                    Set("echo.favorite_models"),
                    Set("echo.cloud_sees_screen"),
                    Set("jarvis.host.engine_updates"),
                ],
            ),
        ],
    ),
    place(
        "Copy and capture",
        IconKind::Clipboard,
        &[
            card(
                "Clipboard",
                &[
                    Set("clipboard.sensitive_filter"),
                    Set("clipboard.excluded_apps"),
                    All("clipboard.retention."),
                    Set("helper.record_clipboard"),
                    Set("windows.clipboard.history"),
                ],
            ),
            card(
                "Screenshots",
                &[
                    Set("windows.capture.print_screen"),
                    Set("screenshot.default_mode"),
                    Set("screenshot.annotate"),
                    Set("screenshot.auto_save"),
                    Set("screenshot.save_folder"),
                    Set("screenshot.notepad_vault"),
                    Set("screenshot.notification"),
                    Set("screenshot.sound"),
                ],
            ),
        ],
    ),
    place(
        "Games",
        IconKind::Games,
        &[card(
            "While I play",
            &[
                Set("gaming.mode"),
                All("windows.games."),
                Links(&[
                    "gaming-gamebar",
                    "gaming-gamedvr",
                    "display-advancedgraphics",
                ]),
            ],
        )],
    ),
    place(
        "Privacy",
        IconKind::Privacy,
        &[
            card("Tracking", &[Part(B::NoTracking)]),
            card(
                "What Windows sends or remembers",
                &[
                    Part(B::Senders),
                    All("windows.privacy."),
                    Links(&["privacy-feedback"]),
                ],
            ),
            card("Adverts in Windows", &[All("windows.ads.")]),
            card(
                "What apps may use",
                &[Links(&[
                    "privacy-webcam",
                    "privacy-microphone",
                    "privacy-location",
                    "windowsdefender",
                ])],
            ),
        ],
    ),
    place(
        "Ease of use",
        IconKind::Ease,
        &[
            card(
                "Movement and reading",
                &[Set("accessibility.reduced_motion"), All("windows.ease.")],
            ),
            card(
                "In Windows Settings",
                &[Links(&[
                    "easeofaccess-display",
                    "easeofaccess-mousepointer",
                    "easeofaccess-highcontrast",
                    "easeofaccess-colorfilter",
                    "easeofaccess-magnifier",
                    "easeofaccess-narrator",
                    "easeofaccess-closedcaptioning",
                    "easeofaccess-keyboard",
                ])],
            ),
        ],
    ),
    place(
        "Tweaks",
        IconKind::Automation,
        &[
            card("Did a change help my game?", &[Part(B::Measure)]),
            card(
                "Speed and power",
                &[
                    Set("windows.tweaks.power_mode"),
                    Set("windows.tweaks.windowed_games"),
                    Set("windows.tweaks.hybrid_sleep"),
                    Links(&["display-advancedgraphics", "powersleep"]),
                ],
            ),
            card(
                "If something misbehaves",
                &[
                    Set("windows.tweaks.usb_sleep"),
                    Set("windows.tweaks.link_sleep"),
                    Part(B::WholePc),
                ],
            ),
        ],
    ),
    place(
        "PC check-up",
        IconKind::Search,
        &[
            card(
                "Does it run at full speed?",
                &[
                    Part(B::Checkup),
                    Links(&[
                        "storagesense",
                        "startupapps",
                        "windowsupdate-optionalupdates",
                    ]),
                ],
            ),
            card("Has it crashed?", &[Part(B::Crashes)]),
        ],
    ),
    place(
        "Updates",
        IconKind::Updates,
        &[
            card("LyfeOS", &[All("updates.")]),
            card(
                "Windows",
                &[Links(&[
                    "windowsupdate",
                    "windowsupdate-history",
                    "windowsupdate-activehours",
                    "windowsupdate-optionalupdates",
                    "backup",
                    "recovery",
                    "about",
                ])],
            ),
        ],
    ),
];

impl Row {
    pub fn holds(&self, key: &str) -> bool {
        match self {
            Self::Set(own) => *own == key,
            Self::All(start) => key.starts_with(start),
            Self::Block(Block::Pets) => key == "jarvis.pill.companion",
            // The tiles choose both.
            Self::Block(Block::Tiles) => {
                ["appearance.dark_when", "windows.look.mode"].contains(&key)
            }
            Self::Block(Block::Shortcuts(group)) => {
                Shortcut::of(key).is_some_and(|it| it.about().group == *group)
            }
            _ => false,
        }
    }
}

/// The page a setting is on, by its number.
pub fn place_of(key: &str) -> Option<usize> {
    let has = |place: &Place| {
        place
            .cards
            .iter()
            .any(|c| c.rows.iter().any(|r| r.holds(key)))
    };
    // Home only repeats.
    (1..PLACES.len()).find(|index| has(&PLACES[*index]))
}

/// What the search box should find although it is no setting: a name, other
/// words, and the place it is on.
const SPOTS: &[(&str, &str, &str)] = &[
    (
        "Turn all tracking off",
        "telemetry tracking privacy usage data diagnostics bing web search télémétrie",
        "Privacy",
    ),
    (
        "Remove extras that came with Windows",
        "uninstall bloat edge copilot widgets news teams outlook office clipchamp solitaire",
        "Apps",
    ),
    (
        "Open my Calendar from the taskbar clock",
        "windhawk date time events agenda flyout mod horloge calendrier",
        "Desktop and taskbar",
    ),
    (
        "Change the keyboard shortcuts",
        "hotkey hotkeys keys keybind shortcut windows key start raccourci raccourcis clavier touche",
        "Shortcuts",
    ),
    (
        "Does this PC run at full speed?",
        "check-up checkup slow memory ram speed expo xmp refresh rate hz screen monitor lent \
         radeon amd driver hags hardware gpu scheduling",
        "PC check-up",
    ),
    (
        "Has this PC crashed?",
        "blue screen bsod hardware error whea log restart unstable plantage",
        "PC check-up",
    ),
    (
        "Tweaks",
        "optimisation optimization optimise tuning performance fps boost",
        "Tweaks",
    ),
    (
        "Did a change help my game?",
        "before after test benchmark fps frames stutter 1% low measure tweak",
        "Tweaks",
    ),
    (
        "Start faster after a shutdown",
        "fast startup boot hibernate démarrage rapide",
        "Tweaks",
    ),
    (
        "The network cable saves power",
        "energy efficient ethernet eee green lan nic ping spikes latency",
        "Tweaks",
    ),
];

/// Those that have every word of `query`, with the number of their place.
pub fn spots(query: &str) -> Vec<(&'static str, usize)> {
    let query = query.to_lowercase();
    let mut words = query.split_whitespace().peekable();
    if words.peek().is_none() {
        return Vec::new();
    }
    let words: Vec<&str> = words.collect();
    SPOTS
        .iter()
        .filter(|(name, more, _)| {
            let all = format!("{} {more}", name.to_lowercase());
            words.iter().all(|word| all.contains(word))
        })
        .filter_map(|(name, _, place)| {
            let index = PLACES.iter().position(|known| known.name == *place)?;
            Some((*name, index))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::PAGES;

    #[test]
    fn the_search_box_finds_tracking_and_copilot() {
        let found = |query: &str| {
            let spots = spots(query).into_iter();
            spots.map(|(_, at)| PLACES[at].name).collect::<Vec<_>>()
        };
        assert_eq!(found("Telemetry"), ["Privacy"]);
        assert_eq!(found("copilot"), ["Apps"]);
        assert_eq!(found("expo"), ["PC check-up"]);
        assert_eq!(found("calendar clock"), ["Desktop and taskbar"]);
        assert_eq!(found("hotkeys"), ["Shortcuts"]);
        assert_eq!(found(""), [""; 0]);
        assert_eq!(found("zzz"), [""; 0]);
    }

    #[test]
    fn every_setting_is_on_one_page_once() {
        let rows = || {
            PLACES[1..]
                .iter()
                .flat_map(|p| p.cards)
                .flat_map(|c| c.rows)
        };
        let schemas = crate::schemas();
        for schema in &schemas {
            let times = rows().filter(|row| row.holds(schema.key())).count();
            assert_eq!(times, 1, "{}", schema.key());
        }
        for row in PLACES.iter().flat_map(|p| p.cards).flat_map(|c| c.rows) {
            match row {
                Row::Set(_) | Row::All(_) => {
                    let known = schemas.iter().any(|schema| row.holds(schema.key()));
                    assert!(known, "{row:?}");
                }
                Row::Links(links) => {
                    for link in *links {
                        assert!(PAGES.iter().any(|page| page.address == *link), "{link}");
                    }
                }
                Row::Block(_) => {}
            }
        }
    }
}
