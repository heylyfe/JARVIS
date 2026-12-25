//! Where setups are kept on disk. Control Centre and the Workspaces window
//! share these files, so both use the functions here.

use crate::desktop::{Desktop, Monitor, WindowState};
use crate::layout::{Layout, ZoneFrac};
use crate::safety::DenyList;
use crate::snapshot::capture;
use crate::workspace::Workspace;
use crate::Rect;
use std::fs;
use std::path::{Path, PathBuf};

/// `%APPDATA%\LyfeOS\Workspaces`.
pub fn default_folder() -> Result<PathBuf, String> {
    std::env::var_os("APPDATA")
        .map(|roaming| PathBuf::from(roaming).join("LyfeOS").join("Workspaces"))
        .ok_or_else(|| "APPDATA is not set".into())
}

/// The file for a setup's name: the one that already holds it, or a free one
/// that is safe on Windows whatever the name is. So one name never ends up in
/// two files, and two names never share one.
pub fn setup_path(folder: &Path, name: &str) -> PathBuf {
    let entries = fs::read_dir(folder).into_iter().flatten().flatten();
    let holding = entries
        .map(|entry| entry.path())
        .filter(|path| {
            path.extension()
                .is_some_and(|extension| extension == "toml")
        })
        .find(|path| {
            fs::read_to_string(path)
                .ok()
                .and_then(|text| Workspace::from_toml(&text).ok())
                .is_some_and(|saved| saved.name.to_lowercase() == name.to_lowercase())
        });
    if let Some(path) = holding {
        return path;
    }
    let safe = safe_name(name);
    // The ending keeps reserved names such as CON and NUL usable.
    let mut path = folder.join(format!("{safe} layout.toml"));
    for number in 2.. {
        if !path.exists() {
            break;
        }
        path = folder.join(format!("{safe} layout {number}.toml"));
    }
    path
}

/// The names of the setups in `folder`, sorted. Unreadable files are left out.
pub fn setup_names(folder: &Path) -> Vec<String> {
    let mut names: Vec<String> = setups(folder).map(|setup| setup.name).collect();
    names.sort_by_key(|name| name.to_lowercase());
    names
}

/// The setups that have a hotkey, by name, with the hotkey as it was typed.
pub fn setup_hotkeys(folder: &Path) -> Vec<(String, String)> {
    let mut found: Vec<(String, String)> = setups(folder)
        .filter_map(|setup| Some((setup.name, setup.hotkey?)))
        .collect();
    found.sort_by_key(|(name, _)| name.to_lowercase());
    found
}

fn setups(folder: &Path) -> impl Iterator<Item = Workspace> {
    let entries = fs::read_dir(folder).into_iter().flatten().flatten();
    entries
        .map(|entry| entry.path())
        .filter(|path| {
            path.extension()
                .is_some_and(|extension| extension == "toml")
        })
        .filter_map(|path| Workspace::from_toml(&fs::read_to_string(path).ok()?).ok())
}

/// A setup's name without what Windows refuses in a file name.
pub fn safe_name(name: &str) -> String {
    let safe: String = name
        .trim()
        .chars()
        .take(60)
        .map(|c| match c {
            c if c.is_alphanumeric() || " -_".contains(c) => c,
            _ => '_',
        })
        .collect();
    safe.trim().into()
}

/// [`capture`] with a zone exactly where each window is now.
pub fn capture_places(
    desktop: &dyn Desktop,
    name: &str,
    deny: &DenyList,
) -> Result<Workspace, String> {
    let windows = desktop.windows().map_err(|error| error.to_string())?;
    let places = |monitor: &Monitor| {
        let area = monitor.work_area;
        let across = |x: i32| fraction(x - area.left, area.width());
        let down = |y: i32| fraction(y - area.top, area.height());
        let mut zones: Vec<_> = windows
            .iter()
            .filter(|window| window.state != WindowState::Minimized)
            .map(|window| ZoneFrac {
                left: across(window.frame.left),
                top: down(window.frame.top),
                right: across(window.frame.right),
                bottom: down(window.frame.bottom),
            })
            .filter(|zone| zone.left < zone.right && zone.top < zone.bottom)
            .collect();
        // `capture` gives a tie to the first zone, so a small window over a
        // large one must come first to keep its own place.
        zones.sort_by(|a, b| area_of(a).total_cmp(&area_of(b)));
        if zones.is_empty() {
            Layout::Grid {
                columns: 1,
                rows: 1,
                gap: 0,
            }
        } else {
            Layout::Custom { zones, gap: 0 }
        }
    };
    let saved = capture(desktop, name, &places, deny).map_err(|error| error.to_string())?;
    if saved.rules.is_empty() {
        return Err("no app windows are open".into());
    }
    saved.validate().map_err(|error| error.to_string())?;
    Ok(saved)
}

fn area_of(zone: &ZoneFrac) -> f64 {
    (zone.right - zone.left) * (zone.bottom - zone.top)
}

fn fraction(part: i32, whole: i32) -> f64 {
    (f64::from(part) / f64::from(whole.max(1))).clamp(0.0, 1.0)
}

/// A layout in desktop pixels, for drawing a small map of it.
pub struct LayoutMap {
    pub bounds: Rect,
    pub screens: Vec<Rect>,
    /// Largest first, so small windows stay visible on top.
    pub windows: Vec<Rect>,
    /// The saved app of each of `windows`, as its place in the layout's rules.
    pub rules: Vec<usize>,
}

pub fn layout_map(layout: &Workspace) -> LayoutMap {
    let (mut screens, mut windows) = (Vec::<Rect>::new(), Vec::<(Rect, usize)>::new());
    for monitor in &layout.monitors {
        // A hand-written layout may not say where its screen is.
        let area = monitor.last_work_area.unwrap_or_else(|| {
            let left = screens.iter().map(|screen| screen.right).max().unwrap_or(0);
            Rect::new(left, 0, left + 1920, 1080)
        });
        screens.push(area);
        let across = |part: f64| area.left + (part * f64::from(area.width())).round() as i32;
        let down = |part: f64| area.top + (part * f64::from(area.height())).round() as i32;
        for (index, zone) in monitor.layout.zones().iter().enumerate() {
            let used = |rule: &crate::Rule| rule.monitor == monitor.id && rule.zone == index;
            if let Some(rule) = layout.rules.iter().position(used) {
                let place = Rect::new(
                    across(zone.left),
                    down(zone.top),
                    across(zone.right),
                    down(zone.bottom),
                );
                windows.push((place, rule));
            }
        }
    }
    let size = |rect: &Rect| i64::from(rect.width()) * i64::from(rect.height());
    windows.sort_by_key(|(window, _)| std::cmp::Reverse(size(window)));
    let (windows, rules) = windows.into_iter().unzip();
    let bounds = screens
        .iter()
        .copied()
        .reduce(|a, b| {
            Rect::new(
                a.left.min(b.left),
                a.top.min(b.top),
                a.right.max(b.right),
                a.bottom.max(b.bottom),
            )
        })
        .unwrap_or(Rect::new(0, 0, 1920, 1080));
    LayoutMap {
        bounds,
        screens,
        windows,
        rules,
    }
}
