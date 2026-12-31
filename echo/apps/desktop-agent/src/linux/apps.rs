//! The installed programs, read from their .desktop files, and starting them.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct App {
    pub file: PathBuf,
    /// `org.kde.kate` for `org.kde.kate.desktop`.
    pub id: String,
    /// What its windows call themselves, when the file says so.
    pub class: String,
    names: Vec<String>,
    kinds: Vec<String>,
    categories: String,
}

impl App {
    pub fn name(&self) -> &str {
        &self.names[0]
    }

    /// Whether a window that says `app` of itself is one of this program.
    pub fn owns(&self, app: &str) -> bool {
        let last = self.id.rsplit('.').next().unwrap_or(&self.id);
        !app.is_empty()
            && [self.id.as_str(), self.class.as_str(), last]
                .iter()
                .any(|own| own.eq_ignore_ascii_case(app))
    }
}

/// `languages` is like `["fr_FR", "fr"]`.
fn parse(text: &str, file: &Path, desktop: &str, languages: &[String]) -> Option<App> {
    let entry = text.split_once("[Desktop Entry]")?.1;
    let entry = entry.split("\n[").next().unwrap_or(entry);
    let get = |key: &str| {
        entry.lines().find_map(|line| {
            let (name, value) = line.split_once('=')?;
            (name.trim() == key).then(|| value.trim().to_string())
        })
    };
    let on = |key: &str| get(key).is_some_and(|value| value.eq_ignore_ascii_case("true"));
    let has = |key: &str| {
        get(key).map(|list| {
            desktop.split(':').any(|one| !one.is_empty() && list.split(';').any(|other| other == one))
        })
    };
    if get("Type").as_deref() != Some("Application")
        || on("NoDisplay")
        || on("Hidden")
        || has("OnlyShowIn") == Some(false)
        || has("NotShowIn") == Some(true)
    {
        return None;
    }
    let words = |key: &str| -> Vec<String> {
        let mut found: Vec<String> = languages
            .iter()
            .filter_map(|language| get(&format!("{key}[{language}]")))
            .chain(get(key))
            .filter(|name| !name.is_empty())
            .collect();
        found.dedup();
        found
    };
    let names = words("Name");
    (!names.is_empty()).then(|| App {
        file: file.to_path_buf(),
        id: file.file_stem().unwrap_or_default().to_string_lossy().into_owned(),
        class: get("StartupWMClass").unwrap_or_default(),
        names,
        kinds: words("GenericName"),
        categories: get("Categories").unwrap_or_default(),
    })
}

fn folders() -> Vec<PathBuf> {
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    let own = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".local/share"));
    let system = std::env::var("XDG_DATA_DIRS")
        .ok()
        .filter(|dirs| !dirs.is_empty())
        .unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    let mut all = vec![own];
    all.extend(system.split(':').map(PathBuf::from));
    all.into_iter().map(|dir| dir.join("applications")).collect()
}

/// The person's own file hides the system's one with the same id.
fn read(folders: &[PathBuf], desktop: &str, languages: &[String]) -> Vec<App> {
    let mut seen = HashSet::new();
    let mut apps = Vec::new();
    for folder in folders {
        let mut files: Vec<PathBuf> = walk(folder, 0);
        files.sort();
        for file in files {
            if !seen.insert(file.file_name().unwrap_or_default().to_os_string()) {
                continue;
            }
            if let Ok(text) = std::fs::read_to_string(&file) {
                apps.extend(parse(&text, &file, desktop, languages));
            }
        }
    }
    apps
}

fn walk(folder: &Path, depth: usize) -> Vec<PathBuf> {
    let mut files = Vec::new();
    for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.extension().is_some_and(|ending| ending == "desktop") {
            files.push(path);
        } else if depth < 2 && path.is_dir() {
            files.extend(walk(&path, depth + 1));
        }
    }
    files
}

/// What a person can say, and the program that is meant: the names of the
/// programs, then what everybody calls the usual ones, then what they are.
pub fn spoken() -> Vec<(String, App)> {
    let language = ["LC_ALL", "LC_MESSAGES", "LANG"]
        .iter()
        .find_map(|key| std::env::var(key).ok().filter(|value| !value.is_empty()))
        .unwrap_or_default();
    let language = language.split(['.', '@']).next().unwrap_or("").to_string();
    let short = language.split('_').next().unwrap_or("").to_string();
    let desktop = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default();
    let apps = read(&folders(), &desktop, &[language, short]);
    let chosen = |kind: &str| {
        let asked = Command::new("xdg-mime").args(["query", "default", kind]).output().ok()?;
        Some(String::from_utf8_lossy(&asked.stdout).trim().to_string())
    };
    name(apps, &chosen)
}

fn name(apps: Vec<App>, chosen: &dyn Fn(&str) -> Option<String>) -> Vec<(String, App)> {
    let mut all: Vec<(String, App)> = Vec::new();
    for app in &apps {
        all.extend(app.names.iter().map(|name| (name.clone(), app.clone())));
    }
    let of_type = |kind: &str| {
        let id = chosen(kind)?;
        let id = id.strip_suffix(".desktop")?;
        apps.iter().find(|app| app.id == id).cloned()
    };
    let of_category = |category: &str| {
        let is = |app: &&App| app.categories.split(';').any(|one| one == category);
        // A desktop's own program is there before one that only works in it.
        apps.iter().find(is).cloned()
    };
    let settings = ["systemsettings", "org.kde.systemsettings", "xfce-settings-manager"]
        .iter()
        .find_map(|id| apps.iter().find(|app| app.id == *id).cloned());
    for (app, words) in [
        (of_type("x-scheme-handler/https"), &["Browser", "Web Browser", "Internet"][..]),
        (of_type("inode/directory"), &["Files", "File Manager", "File Explorer", "Explorer"]),
        (of_type("text/plain"), &["Text Editor", "Notepad", "Editor"]),
        (of_category("TerminalEmulator"), &["Terminal", "Console", "Command Prompt"]),
        (of_category("Calculator"), &["Calculator"]),
        (settings, &["Settings", "System Settings"]),
    ] {
        let Some(app) = app else { continue };
        all.extend(words.iter().map(|word| (word.to_string(), app.clone())));
    }
    for app in &apps {
        all.extend(app.kinds.iter().map(|kind| (kind.clone(), app.clone())));
    }
    all
}

/// Starts something on its own: it stays when JARVIS ends.
pub fn start(program: &str, args: &[&str]) -> Result<(), String> {
    let run = |mut command: Command| {
        let mut child = command
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
        // `gio` and `xdg-open` end at once, or stay as long as the program.
        std::thread::spawn(move || child.wait());
        std::io::Result::Ok(())
    };
    let mut scope = Command::new("systemd-run");
    scope.args(["--user", "--scope", "--collect", "--quiet", program]).args(args);
    let mut plain = Command::new(program);
    plain.args(args);
    let systemd = Path::new("/run/systemd/system").exists();
    if systemd { run(scope).or_else(|_| run(plain)) } else { run(plain) }
        .map_err(|error| format!("could not start {program}: {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(file: &str, text: &str) -> Option<App> {
        parse(text, Path::new(file), "KDE", &["fr_FR".into(), "fr".into()])
    }

    #[test]
    fn reads_what_a_menu_would_show() {
        let kate = app(
            "/usr/share/applications/org.kde.kate.desktop",
            "[Desktop Entry]\nType=Application\nName=Kate\nName[fr]=Kate FR\nGenericName=Text Editor\n\n[Desktop Action new]\nName=New Window\n",
        )
        .unwrap();
        assert_eq!(kate.names, ["Kate FR", "Kate"]);
        assert_eq!(kate.kinds, ["Text Editor"]);
        assert!(kate.owns("org.kde.kate") && kate.owns("Kate") && !kate.owns("kwrite") && !kate.owns(""));
        let hidden = |line: &str| app("a.desktop", &format!("[Desktop Entry]\nType=Application\nName=A\n{line}\n")).is_none();
        for line in ["NoDisplay=true", "Hidden=true", "OnlyShowIn=XFCE;", "NotShowIn=GNOME;KDE;"] {
            assert!(hidden(line), "{line}");
        }
        assert!(!hidden("OnlyShowIn=GNOME;KDE;") && !hidden("NotShowIn=XFCE;"));
        assert_eq!(app("a.desktop", "[Desktop Entry]\nType=Link\nName=A\n"), None);
    }

    #[test]
    fn the_usual_words_open_the_program_the_person_chose() {
        let make = |id: &str, name: &str, more: &str| {
            app(&format!("{id}.desktop"), &format!("[Desktop Entry]\nType=Application\nName={name}\n{more}\n")).unwrap()
        };
        let apps = vec![
            make("kwrite", "KWrite", "GenericName=Text Editor"),
            make("kate", "Kate", "GenericName=Text Editor"),
            make("konsole", "Konsole", "Categories=Qt;System;TerminalEmulator;"),
        ];
        let said = name(apps, &|kind| (kind == "text/plain").then(|| "kate.desktop".into()));
        let opens = |word: &str| said.iter().find(|(name, _)| name == word).map(|(_, app)| app.id.as_str());
        assert_eq!(opens("Notepad"), Some("kate"));
        assert_eq!(opens("Text Editor"), Some("kate"));
        assert_eq!(opens("Terminal"), Some("konsole"));
        assert_eq!(opens("KWrite"), Some("kwrite"));
        assert_eq!(opens("Browser"), None);
    }
}
