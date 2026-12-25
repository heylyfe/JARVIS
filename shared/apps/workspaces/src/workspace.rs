use crate::desktop::Window;
use crate::geometry::Rect;
use crate::layout::{Layout, LayoutError};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fmt;

/// A named arrangement, saved as TOML. See docs/workspaces/DESIGN.md.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Workspace {
    pub name: String,
    /// e.g. "Ctrl+Alt+1". Registered with RegisterHotKey by the app.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hotkey: Option<String>,
    /// Apply automatically when the connected monitors change to the ones
    /// this workspace lists. Off by default.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub auto_apply: bool,
    pub monitors: Vec<MonitorSlot>,
    #[serde(default)]
    pub rules: Vec<Rule>,
}

/// A monitor this workspace expects, by stable device path.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MonitorSlot {
    /// Short label that rules refer to, e.g. "left".
    pub id: String,
    /// `monitorDevicePath` from QueryDisplayConfig.
    pub device_path: String,
    /// Where it was when saved; used to pick the closest stand-in when it
    /// is missing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_work_area: Option<Rect>,
    pub layout: Layout,
}

/// App identity -> monitor slot + zone. The first matching rule wins.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rule {
    /// Full executable path, or just the file name ("Code.exe").
    pub exe: String,
    /// Window class, exact, case-insensitive.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub class: Option<String>,
    /// Title pattern with `*` and `?`, case-insensitive.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// The window's title when it was saved. Only a hint for telling several
    /// windows of one app apart; a different title still matches.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_title: Option<String>,
    /// Application id of a Store app. Its folder changes with every update,
    /// so the id is compared instead of `exe`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app_id: Option<String>,
    pub monitor: String,
    pub zone: usize,
}

#[derive(Debug)]
pub enum WorkspaceError {
    Toml(String),
    EmptyName,
    NoMonitors,
    DuplicateMonitor(String),
    EmptyDevicePath(String),
    DuplicateName(String),
    DuplicateHotkey {
        hotkey: String,
        first: String,
        second: String,
    },
    Layout {
        monitor: String,
        error: LayoutError,
    },
    UnknownMonitor {
        rule: usize,
        monitor: String,
    },
    ZoneOutOfRange {
        rule: usize,
        zone: usize,
        zones: usize,
    },
    EmptyExe {
        rule: usize,
    },
    Hotkey(String),
}

impl fmt::Display for WorkspaceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Toml(e) => write!(f, "workspace file is not valid TOML: {e}"),
            Self::EmptyName => write!(f, "workspace name is empty"),
            Self::NoMonitors => write!(f, "workspace lists no monitors"),
            Self::DuplicateMonitor(id) => {
                write!(f, "monitor id or device path {id:?} is used twice")
            }
            Self::EmptyDevicePath(id) => write!(f, "monitor {id:?} has an empty device_path"),
            Self::DuplicateName(n) => write!(f, "two workspaces are called {n:?}"),
            Self::DuplicateHotkey {
                hotkey,
                first,
                second,
            } => {
                write!(
                    f,
                    "workspaces {first:?} and {second:?} both use hotkey {hotkey}"
                )
            }
            Self::Layout { monitor, error } => write!(f, "monitor {monitor:?}: {error}"),
            Self::UnknownMonitor { rule, monitor } => {
                write!(
                    f,
                    "rule {rule} names monitor {monitor:?}, which is not in this workspace"
                )
            }
            Self::ZoneOutOfRange { rule, zone, zones } => {
                write!(
                    f,
                    "rule {rule} asks for zone {zone}, but that layout has zones 0..{zones}"
                )
            }
            Self::EmptyExe { rule } => write!(f, "rule {rule} has an empty exe"),
            Self::Hotkey(e) => write!(f, "hotkey: {e}"),
        }
    }
}
impl std::error::Error for WorkspaceError {}

impl Workspace {
    /// Parse and validate. Errors name the rule or monitor at fault.
    pub fn from_toml(text: &str) -> Result<Self, WorkspaceError> {
        let ws: Self = toml::from_str(text).map_err(|e| WorkspaceError::Toml(e.to_string()))?;
        ws.validate()?;
        Ok(ws)
    }

    pub fn to_toml(&self) -> String {
        toml::to_string(self).expect("workspace always serialises")
    }

    pub fn validate(&self) -> Result<(), WorkspaceError> {
        if self.name.trim().is_empty() {
            return Err(WorkspaceError::EmptyName);
        }
        if self.monitors.is_empty() {
            return Err(WorkspaceError::NoMonitors);
        }
        let mut ids = HashSet::new();
        let mut paths = HashSet::new();
        for m in &self.monitors {
            if m.device_path.trim().is_empty() {
                return Err(WorkspaceError::EmptyDevicePath(m.id.clone()));
            }
            if !ids.insert(m.id.as_str()) {
                return Err(WorkspaceError::DuplicateMonitor(m.id.clone()));
            }
            if !paths.insert(m.device_path.to_lowercase()) {
                return Err(WorkspaceError::DuplicateMonitor(m.device_path.clone()));
            }
            m.layout
                .validate()
                .map_err(|error| WorkspaceError::Layout {
                    monitor: m.id.clone(),
                    error,
                })?;
        }
        for (i, r) in self.rules.iter().enumerate() {
            if r.exe.trim().is_empty() {
                return Err(WorkspaceError::EmptyExe { rule: i });
            }
            let slot = self
                .slot(&r.monitor)
                .ok_or_else(|| WorkspaceError::UnknownMonitor {
                    rule: i,
                    monitor: r.monitor.clone(),
                })?;
            let zones = slot.layout.zone_count();
            if r.zone >= zones {
                return Err(WorkspaceError::ZoneOutOfRange {
                    rule: i,
                    zone: r.zone,
                    zones,
                });
            }
        }
        if let Some(h) = &self.hotkey {
            Hotkey::parse(h).map_err(WorkspaceError::Hotkey)?;
        }
        Ok(())
    }

    /// Check a whole set: each valid, unique names, no shared hotkey.
    pub fn validate_set(all: &[Workspace]) -> Result<(), WorkspaceError> {
        let mut names = HashSet::new();
        let mut keys: Vec<(Hotkey, &str, &str)> = Vec::new();
        for ws in all {
            ws.validate()?;
            if !names.insert(ws.name.to_lowercase()) {
                return Err(WorkspaceError::DuplicateName(ws.name.clone()));
            }
            if let Some(h) = &ws.hotkey {
                let k = Hotkey::parse(h).map_err(WorkspaceError::Hotkey)?;
                if let Some((_, first, _)) = keys.iter().find(|(o, ..)| *o == k) {
                    return Err(WorkspaceError::DuplicateHotkey {
                        hotkey: h.clone(),
                        first: first.to_string(),
                        second: ws.name.clone(),
                    });
                }
                keys.push((k, &ws.name, h));
            }
        }
        Ok(())
    }

    pub fn slot(&self, id: &str) -> Option<&MonitorSlot> {
        self.monitors.iter().find(|m| m.id == id)
    }

    /// Which rule each window follows. When an app has one saved place, all
    /// its windows go there. When it has several, windows with a saved title
    /// go first, the others are paired in order, and extra ones stay put.
    pub fn assign(&self, windows: &[Window]) -> Vec<Option<usize>> {
        let mut found: Vec<Option<usize>> = windows
            .iter()
            .map(|w| self.rules.iter().position(|r| r.matches(w)))
            .collect();
        let mut firsts: Vec<usize> = found.iter().flatten().copied().collect();
        firsts.sort_unstable();
        firsts.dedup();
        for first in firsts {
            let mut places: Vec<usize> = (first..self.rules.len())
                .filter(|&i| self.rules[i].same_app(&self.rules[first]))
                .collect();
            if places.len() < 2 {
                continue;
            }
            let mut left: Vec<usize> = (0..windows.len())
                .filter(|&w| found[w] == Some(first))
                .collect();
            left.retain(|&w| {
                let titled = places
                    .iter()
                    .position(|&i| self.rules[i].last_title.as_ref() == Some(&windows[w].title));
                match titled {
                    Some(at) => {
                        found[w] = Some(places.remove(at));
                        false
                    }
                    None => true,
                }
            });
            let mut places = places.into_iter();
            for w in left {
                found[w] = places.next();
            }
        }
        found
    }
}

impl Rule {
    pub(crate) fn same_app(&self, other: &Self) -> bool {
        let same = |a: &Option<String>, b: &Option<String>| {
            a.as_deref().map(str::to_lowercase) == b.as_deref().map(str::to_lowercase)
        };
        self.exe.eq_ignore_ascii_case(&other.exe)
            && same(&self.class, &other.class)
            && same(&self.title, &other.title)
            && same(&self.app_id, &other.app_id)
    }

    pub fn matches(&self, w: &Window) -> bool {
        if let (Some(want), Some(have)) = (&self.app_id, &w.app_id) {
            return want.eq_ignore_ascii_case(have);
        }
        let norm = |s: &str| s.replace('/', "\\").to_lowercase();
        let (want, have) = (norm(&self.exe), norm(&w.exe));
        let exe_ok = if want.contains('\\') {
            want == have
        } else {
            have.rsplit('\\').next() == Some(want.as_str())
        };
        exe_ok
            && self
                .class
                .as_ref()
                .is_none_or(|c| c.eq_ignore_ascii_case(&w.class))
            && self
                .title
                .as_ref()
                .is_none_or(|t| wildcard(&t.to_lowercase(), &w.title.to_lowercase()))
    }
}

/// `*` = any run, `?` = one char.
fn wildcard(pattern: &str, text: &str) -> bool {
    let (p, t): (Vec<char>, Vec<char>) = (pattern.chars().collect(), text.chars().collect());
    let (mut pi, mut ti, mut star, mut mark) = (0, 0, None, 0);
    while ti < t.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = Some(pi);
            pi += 1;
            mark = ti;
        } else if let Some(s) = star {
            pi = s + 1;
            mark += 1;
            ti = mark;
        } else {
            return false;
        }
    }
    p[pi..].iter().all(|&c| c == '*')
}

/// A parsed hotkey. `modifiers` uses the Win32 MOD_* bits so the Windows
/// backend passes it straight to RegisterHotKey.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Hotkey {
    pub modifiers: u32,
    pub vk: u32,
}

impl Hotkey {
    pub const MOD_ALT: u32 = 0x1;
    pub const MOD_CONTROL: u32 = 0x2;
    pub const MOD_SHIFT: u32 = 0x4;
    pub const MOD_WIN: u32 = 0x8;
    pub const MOD_NOREPEAT: u32 = 0x4000;

    /// "Ctrl+Alt+1", "Win+Shift+F5". Needs at least one modifier; keys are
    /// A-Z, 0-9 and F1-F24.
    pub fn parse(s: &str) -> Result<Self, String> {
        let mut modifiers = 0;
        let mut vk = None;
        for part in s.split('+').map(str::trim) {
            let up = part.to_ascii_uppercase();
            let m = match up.as_str() {
                "CTRL" | "CONTROL" => Self::MOD_CONTROL,
                "ALT" => Self::MOD_ALT,
                "SHIFT" => Self::MOD_SHIFT,
                "WIN" => Self::MOD_WIN,
                _ => 0,
            };
            if m != 0 {
                modifiers |= m;
                continue;
            }
            if vk.is_some() {
                return Err(format!("{s:?} has more than one key"));
            }
            let b = up.as_bytes();
            vk = Some(match b {
                [c] if c.is_ascii_uppercase() || c.is_ascii_digit() => u32::from(*c),
                [b'F', ..] => match up[1..].parse::<u32>() {
                    Ok(n @ 1..=24) => 0x70 + n - 1,
                    _ => return Err(format!("unknown key {part:?}")),
                },
                _ => return Err(format!("unknown key {part:?}")),
            });
        }
        match (modifiers, vk) {
            (0, _) => Err(format!("{s:?} needs Ctrl, Alt, Shift or Win")),
            (_, None) => Err(format!("{s:?} has no key")),
            (m, Some(vk)) => Ok(Self {
                modifiers: m | Self::MOD_NOREPEAT,
                vk,
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wildcard_basics() {
        assert!(wildcard("*lyfeos*", "notes - lyfeos - code"));
        assert!(wildcard("a?c", "abc"));
        assert!(!wildcard("a?c", "ac"));
        assert!(wildcard("*", ""));
        assert!(!wildcard("abc", "abcd"));
    }

    #[test]
    fn hotkeys() {
        assert_eq!(
            Hotkey::parse("Ctrl+Alt+1").unwrap(),
            Hotkey {
                modifiers: 0x2 | 0x1 | 0x4000,
                vk: b'1' as u32
            }
        );
        assert_eq!(Hotkey::parse("win + f12").unwrap().vk, 0x7B);
        assert!(Hotkey::parse("A").is_err());
        assert!(Hotkey::parse("Ctrl+F25").is_err());
        assert!(Hotkey::parse("Ctrl+A+B").is_err());
        assert!(Hotkey::parse("Ctrl+").is_err());
    }
}
