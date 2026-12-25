use crate::storage::{atomic_create, atomic_write};
use design_tokens::ui::UiTheme;
use design_tokens::{Rgb, TokenSet};
use serde::{Deserialize, Serialize};
use std::fmt;
use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};

pub const MAX_NOTE_BYTES: usize = 1024 * 1024;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum NoteColor {
    #[default]
    Theme,
    Sakura,
    Mint,
    Butter,
    Sky,
    Lilac,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NoteColors {
    pub surface: Rgb,
    pub text: Rgb,
}

impl NoteColor {
    pub const ALL: [Self; 6] = [
        Self::Theme,
        Self::Sakura,
        Self::Mint,
        Self::Butter,
        Self::Sky,
        Self::Lilac,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Theme => "Theme",
            Self::Sakura => "Sakura",
            Self::Mint => "Mint",
            Self::Butter => "Butter",
            Self::Sky => "Sky",
            Self::Lilac => "Lilac",
        }
    }

    pub fn palette_name(self) -> Option<&'static str> {
        match self {
            Self::Theme => None,
            Self::Sakura => Some("sakura"),
            Self::Mint => Some("mint"),
            Self::Butter => Some("butter"),
            Self::Sky => Some("sky"),
            Self::Lilac => Some("lilac"),
        }
    }

    pub fn next(self) -> Self {
        let index = Self::ALL
            .iter()
            .position(|candidate| *candidate == self)
            .unwrap_or(0);
        Self::ALL[(index + 1) % Self::ALL.len()]
    }

    pub fn colors(self, theme: UiTheme) -> NoteColors {
        let fallback = NoteColors {
            surface: theme.surface_raised,
            text: theme.text,
        };
        if theme.name == "high-contrast" {
            return fallback;
        }
        let Some(palette) = self.palette_name() else {
            return fallback;
        };
        let tokens = TokenSet::embedded();
        let (Ok(surface), Ok(text)) = (tokens.palette_color(palette), tokens.palette_color("ink"))
        else {
            return fallback;
        };
        if text.contrast_ratio(&surface) < 4.5 {
            return fallback;
        }
        NoteColors { surface, text }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Note {
    pub path: String,
    pub title: String,
    pub markdown: String,
}

#[derive(Debug)]
pub enum NotesError {
    Io(io::Error),
    Invalid(String),
    NotFound(String),
    Format(String),
    #[cfg(feature = "notepad-inbox")]
    Inbox(notepad::vault::VaultError),
}

impl fmt::Display for NotesError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => write!(f, "notes I/O error: {error}"),
            Self::Invalid(error) => write!(f, "invalid note: {error}"),
            Self::NotFound(path) => write!(f, "note not found: {path}"),
            Self::Format(error) => write!(f, "note format error: {error}"),
            #[cfg(feature = "notepad-inbox")]
            Self::Inbox(error) => write!(f, "Notepad Inbox error: {error}"),
        }
    }
}

impl std::error::Error for NotesError {}

impl From<io::Error> for NotesError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

fn invalid(message: impl Into<String>) -> NotesError {
    NotesError::Invalid(message.into())
}

#[derive(Clone, Debug)]
pub struct Notes {
    root: PathBuf,
}

impl Notes {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn create(&self, title: &str, markdown: &str) -> Result<Note, NotesError> {
        let title = title.trim();
        if title.is_empty() || title.chars().count() > 80 || title.chars().any(char::is_control) {
            return Err(invalid("title must contain 1-80 non-control characters"));
        }
        let markdown = if markdown.trim().is_empty() {
            format!("# {title}\n")
        } else {
            markdown.to_owned()
        };
        validate_markdown(&markdown)?;
        fs::create_dir_all(&self.root)?;
        let stem = slug(title);
        let mut suffix = 1;
        let candidate = loop {
            let candidate = if suffix == 1 {
                format!("{stem}.md")
            } else {
                format!("{stem}-{suffix}.md")
            };
            match atomic_create(&self.root.join(&candidate), markdown.as_bytes()) {
                Ok(()) => break candidate,
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => suffix += 1,
                Err(error) => return Err(NotesError::Io(error)),
            }
        };
        Ok(Note {
            path: candidate,
            title: title.to_owned(),
            markdown,
        })
    }

    pub fn quick_capture(&self, unix_ms: u64) -> Result<Note, NotesError> {
        let milliseconds = i64::try_from(unix_ms)
            .map_err(|_| invalid("quick-capture timestamp is outside the supported range"))?;
        let timestamp = chrono::DateTime::from_timestamp_millis(milliseconds)
            .ok_or_else(|| invalid("quick-capture timestamp is invalid"))?;
        let title = format!(
            "Quick capture {}",
            timestamp.format("%Y-%m-%d %H:%M:%S UTC")
        );
        self.create(&title, "")
    }

    pub fn open(&self, relative: &str) -> Result<Note, NotesError> {
        validate_relative(relative)?;
        let path = self.root.join(relative);
        let metadata = fs::symlink_metadata(&path).map_err(|error| {
            if error.kind() == io::ErrorKind::NotFound {
                NotesError::NotFound(relative.to_owned())
            } else {
                NotesError::Io(error)
            }
        })?;
        if !metadata.file_type().is_file() || metadata.file_type().is_symlink() {
            return Err(invalid("note must be a regular file, not a symlink"));
        }
        if metadata.len() > MAX_NOTE_BYTES as u64 {
            return Err(invalid("note is larger than 1 MiB"));
        }
        let bytes = fs::read(&path)?;
        let markdown =
            String::from_utf8(bytes).map_err(|_| NotesError::Format("note is not UTF-8".into()))?;
        validate_markdown(&markdown)?;
        Ok(Note {
            path: relative.to_owned(),
            title: note_title(relative, &markdown),
            markdown,
        })
    }

    #[cfg(feature = "notepad-inbox")]
    pub fn send_to_inbox(&self, relative: &str) -> Result<String, NotesError> {
        self.send_to_inbox_with_fs(relative, &notepad::fs::RealFs::new())
    }

    #[cfg(feature = "notepad-inbox")]
    pub fn send_to_inbox_with_fs(
        &self,
        relative: &str,
        fs: &dyn notepad::fs::FsBackend,
    ) -> Result<String, NotesError> {
        let note = self.open(relative)?;
        let vault_root = self
            .root
            .parent()
            .ok_or_else(|| invalid("sticky-note folder has no Notepad vault parent"))?;
        let stem = Path::new(relative)
            .file_stem()
            .map(|stem| stem.to_string_lossy())
            .unwrap_or_default();
        notepad::vault::inbox::create_inbox_markdown(fs, vault_root, &stem, &note.markdown)
            .map_err(NotesError::Inbox)
    }

    pub fn save(&self, relative: &str, markdown: &str) -> Result<Note, NotesError> {
        self.open(relative)?;
        validate_markdown(markdown)?;
        atomic_write(&self.root.join(relative), markdown.as_bytes())?;
        Ok(Note {
            path: relative.to_owned(),
            title: note_title(relative, markdown),
            markdown: markdown.to_owned(),
        })
    }

    pub fn list(&self) -> Result<Vec<Note>, NotesError> {
        let entries = match fs::read_dir(&self.root) {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(NotesError::Io(error)),
        };
        let mut paths = Vec::new();
        for entry in entries {
            let entry = entry?;
            let file_type = entry.file_type()?;
            if !file_type.is_file() || file_type.is_symlink() {
                continue;
            }
            let name = entry.file_name().to_string_lossy().into_owned();
            if validate_relative(&name).is_err() {
                continue;
            }
            paths.push(name);
        }
        paths.sort();
        // A file that can't be read says so in the list; the others still show.
        Ok(paths
            .into_iter()
            .map(|path| {
                self.open(&path).unwrap_or_else(|error| Note {
                    title: path.clone(),
                    markdown: format!("This file could not be read. {error}"),
                    path,
                })
            })
            .collect())
    }

    pub fn delete(&self, relative: &str) -> Result<PathBuf, NotesError> {
        self.open(relative)?;
        let trash = self.root.join(".trash");
        fs::create_dir_all(&trash)?;
        let mut target = trash.join(relative);
        let mut suffix = 2;
        while target.exists() {
            target = trash.join(format!("{relative}.{suffix}"));
            suffix += 1;
        }
        fs::rename(self.root.join(relative), &target)?;
        Ok(target)
    }
}

fn validate_relative(relative: &str) -> Result<(), NotesError> {
    if relative.is_empty()
        || relative.len() > 255
        || relative.contains(['/', '\\'])
        || relative.chars().any(|character| {
            character.is_control() || matches!(character, '<' | '>' | ':' | '"' | '|' | '?' | '*')
        })
    {
        return Err(invalid("path must be one safe Markdown file name"));
    }
    let mut components = Path::new(relative).components();
    match (components.next(), components.next()) {
        (Some(Component::Normal(_)), None) => {}
        _ => {
            return Err(invalid(
                "path must not contain directories or parent components",
            ))
        }
    }
    let lower = relative.to_ascii_lowercase();
    if relative.starts_with('.') || !(lower.ends_with(".md") || lower.ends_with(".markdown")) {
        return Err(invalid("path must be a non-hidden .md or .markdown file"));
    }
    let stem = Path::new(relative)
        .file_stem()
        .map(|stem| stem.to_string_lossy())
        .unwrap_or_default();
    if stem.ends_with([' ', '.']) || reserved_name(&stem) {
        return Err(invalid("path uses a reserved Windows file name"));
    }
    Ok(())
}

fn validate_markdown(markdown: &str) -> Result<(), NotesError> {
    if markdown.len() > MAX_NOTE_BYTES {
        return Err(invalid("note is larger than 1 MiB"));
    }
    if markdown
        .chars()
        .any(|character| character.is_control() && !matches!(character, '\n' | '\r' | '\t'))
    {
        return Err(invalid("note contains unsupported control characters"));
    }
    Ok(())
}

fn note_title(relative: &str, markdown: &str) -> String {
    markdown
        .lines()
        .find_map(|line| line.strip_prefix("# ").map(str::trim))
        .filter(|title| !title.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| {
            Path::new(relative)
                .file_stem()
                .map(|stem| stem.to_string_lossy().into_owned())
                .unwrap_or_else(|| relative.to_owned())
        })
}

fn slug(title: &str) -> String {
    let filtered = title
        .chars()
        .map(|character| {
            if character.is_alphanumeric() || matches!(character, '-' | '_' | ' ') {
                character
            } else {
                '-'
            }
        })
        .collect::<String>();
    let truncated = filtered
        .trim_matches(|character| matches!(character, '-' | '.' | ' '))
        .chars()
        .take(48)
        .collect::<String>();
    let mut slug = truncated
        .trim_matches(|character| matches!(character, '-' | '.' | ' '))
        .to_owned();
    if slug.is_empty() {
        slug.push_str("note");
    }
    if reserved_name(&slug) {
        slug.insert_str(0, "note-");
    }
    slug
}

fn reserved_name(value: &str) -> bool {
    matches!(
        value.to_ascii_lowercase().as_str(),
        "con"
            | "prn"
            | "aux"
            | "nul"
            | "com1"
            | "com2"
            | "com3"
            | "com4"
            | "com5"
            | "com6"
            | "com7"
            | "com8"
            | "com9"
            | "lpt1"
            | "lpt2"
            | "lpt3"
            | "lpt4"
            | "lpt5"
            | "lpt6"
            | "lpt7"
            | "lpt8"
            | "lpt9"
    )
}
