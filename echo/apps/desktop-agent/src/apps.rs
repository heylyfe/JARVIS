//! The names of the installed apps, and finding the one a person meant.
//!
//! Only names are read here. Echo's Windows client opens the app itself when
//! it gets `open "Name"`. The Start menu listing follows Echo's
//! `clients/windows/src/win/open.rs` at `e0195b6` (MIT, see ECHO-LICENSE); the
//! 7b57c7d core adds `match_start_app` and shortcut-name matching, which
//! `freefall_client_core::open` now provides underneath this list.

use freefall_client_core::open::{
    bare_web_address, file_in_app, folder_in_app, folder_path, is_document, known_folder,
    known_subfolder, known_website, match_app,
};

/// The programs in the menu, and what people call the usual ones.
#[cfg(target_os = "linux")]
pub fn installed() -> Vec<String> {
    crate::linux::apps::spoken().into_iter().map(|(name, _)| name).collect()
}

/// Lists every app in the Start menu, Store apps included. Empty off Windows and Linux.
#[cfg(not(any(windows, target_os = "linux")))]
pub fn installed() -> Vec<String> {
    Vec::new()
}

#[cfg(windows)]
pub fn installed() -> Vec<String> {
    use windows::Win32::System::Com::{
        CoInitializeEx, CoTaskMemFree, CoUninitialize, COINIT_MULTITHREADED,
    };
    use windows::Win32::UI::Shell::{
        BHID_EnumItems, FOLDERID_AppsFolder, IEnumShellItems, IShellItem, SHGetKnownFolderItem,
        KF_FLAG_DEFAULT, SIGDN_NORMALDISPLAY,
    };

    fn list() -> windows::core::Result<Vec<String>> {
        let mut names = Vec::new();
        // SAFETY: COM is initialized by the caller, every result is checked and
        // the name each item returns is freed once it is copied.
        unsafe {
            let folder: IShellItem =
                SHGetKnownFolderItem(&FOLDERID_AppsFolder, KF_FLAG_DEFAULT, None)?;
            let items: IEnumShellItems = folder.BindToHandler(None, &BHID_EnumItems)?;
            // 5000 bounds a broken enumerator.
            while names.len() < 5000 {
                let mut batch: [Option<IShellItem>; 1] = [None];
                let mut fetched = 0u32;
                if items.Next(&mut batch, Some(&mut fetched)).is_err() || fetched == 0 {
                    break;
                }
                let Some(item) = batch[0].take() else { break };
                if let Ok(name) = item.GetDisplayName(SIGDN_NORMALDISPLAY) {
                    names.extend(name.to_string());
                    CoTaskMemFree(Some(name.0 as *const _));
                }
            }
        }
        Ok(names)
    }

    // SAFETY: paired with CoUninitialize below, after `list` dropped its items.
    let started = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok();
    let names = list().unwrap_or_else(|error| {
        eprintln!("could not list installed apps: {error}");
        Vec::new()
    });
    if started {
        // SAFETY: balances the successful CoInitializeEx above.
        unsafe { CoUninitialize() };
    }
    names
}

/// What `open <name>` should open: an installed app under its real name, else
/// a known folder, website, or a folder/document path Echo's Windows client
/// can open. None leaves the request to the model.
pub fn target(name: &str, apps: &[String]) -> Option<String> {
    match_app(name, apps)
        .map(|index| apps[index].clone())
        .or_else(|| closest(name, apps.iter().map(String::as_str)).map(str::to_string))
        .or_else(|| {
            (known_folder(name).is_some()
                || known_subfolder(name).is_some()
                || folder_path(name, "").is_some()
                || file_in_app(name).is_some()
                || folder_in_app(name).is_some()
                || (is_document(name)
                    && (known_subfolder(name).is_some() || folder_path(name, "").is_some()))
                || known_website(name).is_some()
                || bare_web_address(name).is_some())
            .then(|| name.to_string())
        })
}

/// The one candidate that sounds like a misheard `heard`: one letter off, or
/// two in a longer name. None when nothing or more than one name is as close.
pub fn closest<'a>(heard: &str, candidates: impl Iterator<Item = &'a str>) -> Option<&'a str> {
    let heard = letters(heard);
    let allowed = match heard.len() {
        0..=3 => 0,
        4..=6 => 1,
        _ => 2,
    };
    let mut best: Option<(usize, &str, Vec<char>)> = None;
    let mut tied = false;
    for candidate in candidates {
        let name = letters(candidate);
        if name.is_empty() || name.len().abs_diff(heard.len()) > allowed {
            continue;
        }
        let distance = distance(&heard, &name);
        if distance > allowed {
            continue;
        }
        match &best {
            Some((least, _, _)) if distance > *least => {}
            Some((least, _, same)) if distance == *least => tied |= *same != name,
            _ => {
                best = Some((distance, candidate, name));
                tied = false;
            }
        }
    }
    best.filter(|_| !tied).map(|(_, name, _)| name)
}

/// Lowercase letters and digits only, so "Note Pad" is "notepad".
fn letters(text: &str) -> Vec<char> {
    text.to_lowercase()
        .chars()
        .filter(|c| c.is_alphanumeric())
        .collect()
}

/// Letters to add, drop or change to turn one word into the other.
fn distance(a: &[char], b: &[char]) -> usize {
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, x) in a.iter().enumerate() {
        let mut corner = row[0];
        row[0] = i + 1;
        for (j, y) in b.iter().enumerate() {
            let changed = corner + usize::from(x != y);
            corner = row[j + 1];
            row[j + 1] = changed.min(row[j] + 1).min(corner + 1);
        }
    }
    row[b.len()]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(name: &str) -> Option<String> {
        let apps = [
            "Tern",
            "Google Chrome",
            "Notepad++",
            "Obsidian",
            "Uninstall Tern",
        ]
        .map(String::from);
        target(name, &apps)
    }

    #[test]
    fn finds_the_app_a_person_meant() {
        for (heard, app) in [
            ("tern", Some("Tern")),
            ("Turn", Some("Tern")),
            ("chrome", Some("Google Chrome")),
            ("note pad", Some("Notepad++")),
            ("obsidien", Some("Obsidian")),
            ("downloads", Some("downloads")),
            ("home", Some("home")),
            ("Documents\\Echo Tests", Some("Documents\\Echo Tests")),
            ("C:\\Users\\Nate\\Projects", Some("C:\\Users\\Nate\\Projects")),
            ("~/Projects", Some("~/Projects")),
            ("Documents\\notes.txt", Some("Documents\\notes.txt")),
            ("Documents\\photo.png in Photoshop", Some("Documents\\photo.png in Photoshop")),
            ("Documents\\project in Visual Studio Code", Some("Documents\\project in Visual Studio Code")),
            ("youtube", Some("youtube")),
            ("the first email", None),
            ("ten", None),
        ] {
            assert_eq!(found(heard).as_deref(), app, "{heard}");
        }
    }

    #[test]
    fn two_names_as_close_are_not_guessed() {
        assert_eq!(closest("sant", ["Sent", "Sand"].into_iter()), None);
        assert_eq!(closest("sant", ["Sent", "sent"].into_iter()), Some("Sent"));
    }
}
