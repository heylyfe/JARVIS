//! What the Workspaces window keeps and says, without the window.

pub mod chats;
pub mod connect;
pub mod parked;
#[cfg(windows)]
pub mod programs;

use std::collections::BTreeSet;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime};
use workspaces_core::{
    capture_places, safe_name, setup_path, DenyList, Desktop, History, Opening, Outcome, Project,
    StepState, Workspace,
};

const MAX_BYTES: u64 = 1024 * 1024;
static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// A setup, what opens with it, and the first line of its note.
#[derive(Clone, Debug)]
pub struct SavedSetup {
    pub path: PathBuf,
    pub workspace: Workspace,
    pub project: Project,
    pub left_off: Option<LeftOff>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LeftOff {
    pub line: String,
    pub written: Option<SystemTime>,
}

#[derive(Debug, Default)]
pub struct Loaded {
    pub setups: Vec<SavedSetup>,
    pub problems: Vec<String>,
}

/// The folder with layouts, which Control Centre uses too, and the notes.
#[derive(Clone, Debug)]
pub struct SetupStore {
    root: PathBuf,
    notes: PathBuf,
}

impl SetupStore {
    pub fn new(root: PathBuf, notes: PathBuf) -> Self {
        Self { root, notes }
    }

    pub fn load(&self) -> Result<Loaded, String> {
        let entries = match fs::read_dir(&self.root) {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Loaded::default()),
            Err(error) => return Err(format!("Could not read {}: {error}", self.root.display())),
        };
        let mut loaded = Loaded::default();
        let mut found = Vec::new();
        for entry in entries {
            let path = match entry {
                Ok(entry) => entry.path(),
                Err(error) => {
                    let problem = format!("Could not read a setup: {error}");
                    loaded.problems.push(problem);
                    continue;
                }
            };
            if path.extension().is_none_or(|extension| extension != "toml") {
                continue;
            }
            match read(&path)
                .and_then(|text| Workspace::from_toml(&text).map_err(|error| error.to_string()))
            {
                Ok(workspace) => found.push((path, workspace)),
                Err(error) => loaded
                    .problems
                    .push(format!("{} was skipped: {error}", file_name(&path))),
            }
        }
        found.sort_by_key(|(path, workspace)| (workspace.name.to_lowercase(), path.clone()));
        for (path, workspace) in found {
            if let Err(error) = check(&loaded.setups, None, &workspace) {
                loaded
                    .problems
                    .push(format!("{} was skipped: {error}", file_name(&path)));
                continue;
            }
            let project = match self.project(&path, &workspace.name) {
                Ok(project) => project,
                Err(error) => {
                    // The windows still work, so only say what is lost.
                    loaded.problems.push(format!(
                        "What opens with {} could not be read: {error}",
                        workspace.name
                    ));
                    Project::for_setup(&workspace.name)
                }
            };
            let left_off = self.left_off(&project);
            loaded.setups.push(SavedSetup {
                path,
                workspace,
                project,
                left_off,
            });
        }
        Ok(loaded)
    }

    /// Writes a new setup, or fails when the name is taken.
    pub fn create(&self, workspace: &Workspace) -> Result<SavedSetup, String> {
        check(&self.load()?.setups, None, workspace)
            .map_err(|error| format!("Nothing changed: {error}"))?;
        let path = setup_path(&self.root, &workspace.name);
        atomic_create(&path, workspace.to_toml().as_bytes())
            .map_err(|error| format!("Could not create {}: {error}", workspace.name))?;
        Ok(SavedSetup {
            path,
            workspace: workspace.clone(),
            project: Project::for_setup(&workspace.name),
            left_off: None,
        })
    }

    /// Writes the windows and what opens with them. The file stays the same
    /// one when the name changes.
    pub fn save(&self, saved: &mut SavedSetup) -> Result<(), String> {
        let name = saved.workspace.name.trim().to_owned();
        self.check_path(&saved.path)?;
        if !saved.path.is_file() {
            return Err(format!("{name} was deleted outside this window."));
        }
        saved.workspace.name = name.clone();
        check(&self.load()?.setups, Some(&saved.path), &saved.workspace)
            .map_err(|error| format!("Nothing changed: {error}"))?;
        saved.project.name = name.clone();
        saved.project.workspace = name.clone();
        let failed = |error: io::Error| format!("Could not save {name}: {error}");
        atomic_write(&saved.path, saved.workspace.to_toml().as_bytes()).map_err(failed)?;
        let extras = self.project_path(&saved.path);
        if saved.project == Project::for_setup(&name) {
            // Nothing to keep, so no second file.
            return match fs::remove_file(&extras) {
                Err(error) if error.kind() != io::ErrorKind::NotFound => Err(failed(error)),
                _ => Ok(()),
            };
        }
        atomic_write(&extras, saved.project.to_toml().as_bytes()).map_err(failed)
    }

    /// Deletes the setup. Its note stays.
    pub fn delete(&self, saved: &SavedSetup) -> Result<(), String> {
        self.check_path(&saved.path)?;
        fs::remove_file(&saved.path)
            .map_err(|error| format!("Could not delete {}: {error}", saved.workspace.name))?;
        let _ = fs::remove_file(self.project_path(&saved.path));
        Ok(())
    }

    fn check_path(&self, path: &Path) -> Result<(), String> {
        let inside = path.parent() == Some(self.root.as_path());
        let toml = path.extension().is_some_and(|ending| ending == "toml");
        (inside && toml).then_some(()).ok_or_else(|| {
            format!(
                "Refusing to change {} outside {}",
                path.display(),
                self.root.display()
            )
        })
    }

    fn project_path(&self, setup: &Path) -> PathBuf {
        let name = setup.file_name().unwrap_or_default();
        self.root.join("Projects").join(name)
    }

    fn project(&self, setup: &Path, name: &str) -> Result<Project, String> {
        let path = self.project_path(setup);
        if !path.exists() {
            return Ok(Project::for_setup(name));
        }
        let mut project = Project::from_toml(&read(&path)?)?;
        // Control Centre can rename a setup without knowing of this file.
        project.name = name.into();
        project.workspace = name.into();
        Ok(project)
    }

    /// Where a project's note is. `None` for a path that leaves the notes.
    pub fn note_path(&self, project: &Project) -> Option<PathBuf> {
        let note = Path::new(project.note.as_deref()?);
        let plain = note
            .components()
            .all(|part| matches!(part, Component::Normal(_)));
        let markdown = note.extension().is_some_and(|ending| ending == "md");
        (plain && markdown).then(|| self.notes.join(note))
    }

    fn left_off(&self, project: &Project) -> Option<LeftOff> {
        let path = self.note_path(project)?;
        let line = first_line(&read(&path).ok()?).to_owned();
        let written = fs::metadata(&path).and_then(|data| data.modified()).ok();
        (!line.is_empty()).then_some(LeftOff { line, written })
    }

    /// Makes `line` the first line of the project's note, and starts the note
    /// if there is none. The rest of the note stays as it is.
    pub fn leave_off(&self, saved: &mut SavedSetup, line: &str) -> Result<PathBuf, String> {
        if self.note_path(&saved.project).is_none() {
            let name = safe_name(&saved.workspace.name);
            let free = (1..)
                .map(|number| match number {
                    1 => format!("Projects/{name}.md"),
                    _ => format!("Projects/{name} {number}.md"),
                })
                .find(|note| !self.notes.join(note).exists());
            saved.project.note = free;
        }
        let path = self
            .note_path(&saved.project)
            .ok_or("The note has no usable name.")?;
        let failed = |error: String| format!("Could not write {}: {error}", path.display());
        let old = if path.exists() {
            read(&path).map_err(failed)?
        } else {
            String::new()
        };
        if first_line(&old) != line.trim() || !path.exists() {
            let text = with_first_line(&old, line);
            atomic_write(&path, text.as_bytes()).map_err(|error| failed(error.to_string()))?;
        }
        saved.left_off = self.left_off(&saved.project);
        Ok(path)
    }
}

fn file_name(path: &Path) -> String {
    let name = path.file_name().unwrap_or_default();
    name.to_string_lossy().into_owned()
}

fn read(path: &Path) -> Result<String, String> {
    let size = fs::metadata(path).map_err(|error| error.to_string())?.len();
    if size > MAX_BYTES {
        return Err("the file is larger than 1 MiB".to_owned());
    }
    fs::read_to_string(path).map_err(|error| error.to_string())
}

/// Whether `candidate` can stand beside the other setups.
fn check(
    setups: &[SavedSetup],
    replacing: Option<&Path>,
    candidate: &Workspace,
) -> Result<(), String> {
    let mut all: Vec<Workspace> = setups
        .iter()
        .filter(|saved| replacing != Some(saved.path.as_path()))
        .map(|saved| saved.workspace.clone())
        .collect();
    all.push(candidate.clone());
    Workspace::validate_set(&all).map_err(|error| error.to_string())
}

/// The first line with words, without the marks of a heading.
fn first_line(note: &str) -> &str {
    note.trim_start_matches('\u{feff}')
        .lines()
        .map(|line| line.trim_start_matches('#').trim())
        .find(|line| !line.is_empty())
        .unwrap_or("")
}

fn with_first_line(note: &str, line: &str) -> String {
    let line = line.replace(['\r', '\n'], " ");
    let old = first_line(note);
    if old.is_empty() {
        return format!("{}\r\n", line.trim());
    }
    let start = note.find(old).unwrap_or(0);
    format!(
        "{}{}{}",
        &note[..start],
        line.trim(),
        &note[start + old.len()..]
    )
}

/// "today", "3 days ago".
pub fn how_long_ago(since: Duration) -> String {
    match since.as_secs() / 86_400 {
        0 => "today".into(),
        1 => "yesterday".into(),
        days @ 2..=59 => format!("{days} days ago"),
        days => format!("{} months ago", days / 30),
    }
}

/// Sorts what was typed, one thing on each line, into web pages and paths.
/// Explorer's "Copy as path" puts quotes around a path.
pub fn sort_extras(text: &str) -> Result<(Vec<String>, Vec<String>), String> {
    let (mut pages, mut paths) = (Vec::new(), Vec::new());
    for line in text.lines() {
        let line = line.trim().trim_matches('"').trim();
        if line.is_empty() {
            continue;
        }
        let drive = line.as_bytes().get(1) == Some(&b':');
        if drive || line.starts_with(r"\\") {
            paths.push(line.to_owned());
        } else if workspaces_core::web_page(line) {
            pages.push(line.to_owned());
        } else if !line.contains(' ') && !line.contains("://") && line.contains('.') {
            // example.com, as people type it.
            pages.push(format!("https://{line}"));
        } else {
            return Err(format!(
                "\"{line}\" is not a web page, or a whole path such as D:\\Projects."
            ));
        }
    }
    Ok((pages, paths))
}

pub fn free_name(taken: impl Iterator<Item = String>) -> String {
    let taken: BTreeSet<String> = taken.map(|name| name.to_lowercase()).collect();
    (1..)
        .map(|number| format!("New setup {number}"))
        .find(|name| !taken.contains(&name.to_lowercase()))
        .unwrap_or_else(|| "New setup".to_owned())
}

/// What is never moved: games and their launchers, and this app's own window.
pub fn left_alone() -> DenyList {
    let mut deny = DenyList::default();
    if let Ok(own) = std::env::current_exe() {
        let own = own.to_string_lossy().replace('/', "\\");
        deny.path_parts.push(own.to_lowercase());
    }
    deny
}

/// The windows that are open now.
pub fn capture_current(
    desktop: &dyn Desktop,
    name: &str,
    deny: &DenyList,
) -> Result<Workspace, String> {
    capture_places(desktop, name, deny)
        .map_err(|error| format!("Could not save your windows: {error}."))
}

/// One line about how opening went.
pub fn opening_text(name: &str, opening: &Opening) -> String {
    if let Some(reason) = &opening.paused {
        return format!("{name} stopped: {reason}.");
    }
    let failed = opening
        .steps
        .iter()
        .filter(|step| matches!(step.state, StepState::Failed(_)))
        .count();
    let mut text = match failed {
        0 => format!("{name} is open."),
        1 => format!("{name} is open, except for one thing."),
        _ => format!("{name} is open, except for {failed} things."),
    };
    if opening.remapped > 0 {
        text.push_str(" A screen is not connected, so its windows are on another one.");
    }
    match opening.minimised {
        0 => {}
        1 => text.push_str(" One other window was minimised."),
        many => text.push_str(&format!(" {many} other windows were minimised.")),
    }
    text
}

pub fn undo_setup(desktop: &mut dyn Desktop, history: &mut History, deny: &DenyList) -> String {
    let results = match history.undo(desktop, deny) {
        Err(paused) => return format!("Nothing moved: {}.", paused.label()),
        Ok(None) => return "There is nothing to undo.".to_owned(),
        Ok(Some(results)) => results,
    };
    let back = |outcome: &Outcome| matches!(outcome, Outcome::Placed { .. });
    let stuck: Vec<&str> = results
        .iter()
        .filter(|result| !back(&result.outcome) && result.outcome != Outcome::WindowClosed)
        .map(|result| match result.title.as_str() {
            "" => result.exe.rsplit(['\\', '/']).next().unwrap_or("a window"),
            title => title,
        })
        .collect();
    if stuck.is_empty() {
        "Your windows are back where they were.".into()
    } else {
        format!("These windows did not move back: {}.", stuck.join(", "))
    }
}

fn write_temp(path: &Path, bytes: &[u8]) -> io::Result<PathBuf> {
    fs::create_dir_all(path.parent().unwrap_or_else(|| Path::new(".")))?;
    let count = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let name = format!(".{}.{}.{count}.tmp", file_name(path), std::process::id());
    let temporary = path.with_file_name(name);
    let result = (|| {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)?;
        file.write_all(bytes)?;
        file.sync_all()
    })();
    if let Err(error) = result {
        let _ = fs::remove_file(&temporary);
        return Err(error);
    }
    Ok(temporary)
}

fn atomic_write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let temporary = write_temp(path, bytes)?;
    // Replaces the old file on Windows as well.
    let result = fs::rename(&temporary, path);
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result
}

fn atomic_create(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let temporary = write_temp(path, bytes)?;
    let result = fs::hard_link(&temporary, path);
    let _ = fs::remove_file(&temporary);
    result
}
