use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

pub const MAX_NOTE_CHARS: usize = 7_000;
const MAX_NAME_CHARS: usize = 128;
const MAX_NOTE_BYTES: u64 = 64 * 1024;
const MAX_VAULT_ENTRIES: usize = 4_096;
const MAX_VAULT_DEPTH: usize = 32;

#[derive(Clone, Debug)]
pub struct NoteVault {
    root: PathBuf,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NoteReading {
    pub name: String,
    pub text: String,
}

impl NoteVault {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    pub fn from_user() -> Self {
        let home = std::env::var_os("USERPROFILE")
            .or_else(|| std::env::var_os("HOME"))
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."));
        Self::new(home.join("Documents").join("LyfeOS Notes"))
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn read_by_name(&self, requested: &str) -> Result<NoteReading, String> {
        let requested = normalize_name(requested)?;
        let expected = requested.to_lowercase();
        let root = fs::canonicalize(&self.root)
            .map_err(|error| format!("cannot open notes vault {}: {error}", self.root.display()))?;
        if !root.is_dir() {
            return Err(format!(
                "notes vault is not a directory: {}",
                root.display()
            ));
        }
        let mut matches = Vec::new();
        let mut entries = 0;
        collect_matches(&root, &root, &expected, 0, &mut entries, &mut matches)?;
        matches.sort();
        if matches.is_empty() {
            return Err(format!("no Markdown note named '{requested}' was found"));
        }
        if matches.len() > 1 {
            let paths = matches
                .iter()
                .map(|path| {
                    path.strip_prefix(&root)
                        .unwrap_or(path)
                        .display()
                        .to_string()
                })
                .collect::<Vec<_>>()
                .join(", ");
            return Err(format!(
                "more than one note named '{requested}' was found: {paths}"
            ));
        }
        let path = matches.remove(0);
        let name = markdown_stem(&path).ok_or_else(|| {
            format!(
                "matched note has no valid UTF-8 file name: {}",
                path.display()
            )
        })?;
        let metadata = fs::metadata(&path)
            .map_err(|error| format!("cannot inspect note '{name}': {error}"))?;
        if metadata.len() > MAX_NOTE_BYTES {
            return Err(format!(
                "note '{name}' exceeds the {MAX_NOTE_BYTES}-byte read limit"
            ));
        }
        let file =
            fs::File::open(&path).map_err(|error| format!("cannot open note '{name}': {error}"))?;
        let mut bytes = Vec::new();
        file.take(MAX_NOTE_BYTES + 1)
            .read_to_end(&mut bytes)
            .map_err(|error| format!("cannot read note '{name}': {error}"))?;
        if bytes.len() as u64 > MAX_NOTE_BYTES {
            return Err(format!(
                "note '{name}' exceeds the {MAX_NOTE_BYTES}-byte read limit"
            ));
        }
        let text = String::from_utf8(bytes)
            .map_err(|error| format!("note '{name}' is not UTF-8: {error}"))?;
        if text
            .chars()
            .any(|character| character.is_control() && !character.is_whitespace())
        {
            return Err(format!(
                "note '{name}' contains unsupported control characters"
            ));
        }
        let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
        if text.is_empty() {
            return Err(format!("note '{name}' is empty"));
        }
        if text.chars().count() > MAX_NOTE_CHARS {
            return Err(format!(
                "note '{name}' exceeds the {MAX_NOTE_CHARS}-character speech limit"
            ));
        }
        Ok(NoteReading { name, text })
    }
}

pub(crate) fn parse_note_command(text: &str) -> Option<Result<String, String>> {
    let words = text.split_whitespace().collect::<Vec<_>>();
    let lower = words
        .iter()
        .map(|word| word.to_lowercase())
        .collect::<Vec<_>>();
    if words_are(&lower, &["read", "my", "note", "aloud"]) {
        return Some(Err(
            "Say 'read my note NAME aloud' or 'read my note aloud NAME'.".to_string(),
        ));
    }
    if lower.len() > 4
        && words_are(&lower[..3], &["read", "my", "note"])
        && lower[lower.len() - 1] == "aloud"
    {
        return Some(Ok(words[3..lower.len() - 1].join(" ")));
    }
    if lower.len() > 4 && words_are(&lower[..4], &["read", "my", "note", "aloud"]) {
        return Some(Ok(words[4..].join(" ")));
    }
    None
}

fn words_are(actual: &[String], expected: &[&str]) -> bool {
    actual.len() == expected.len()
        && actual
            .iter()
            .zip(expected)
            .all(|(actual, expected)| actual == expected)
}

fn normalize_name(requested: &str) -> Result<String, String> {
    let normalized = requested.split_whitespace().collect::<Vec<_>>().join(" ");
    if normalized.is_empty() {
        return Err("note name is empty".to_string());
    }
    if normalized.chars().count() > MAX_NAME_CHARS {
        return Err(format!(
            "note name exceeds the {MAX_NAME_CHARS}-character limit"
        ));
    }
    if normalized.chars().any(char::is_control) {
        return Err("note name contains unsupported control characters".to_string());
    }
    if normalized == "."
        || normalized == ".."
        || normalized.contains('/')
        || normalized.contains('\\')
        || normalized.contains(':')
        || Path::new(&normalized).is_absolute()
    {
        return Err("note name must be a file name, not a path".to_string());
    }
    Ok(normalized)
}

fn collect_matches(
    root: &Path,
    directory: &Path,
    expected: &str,
    depth: usize,
    entries: &mut usize,
    matches: &mut Vec<PathBuf>,
) -> Result<(), String> {
    if depth > MAX_VAULT_DEPTH {
        return Err(format!(
            "notes vault exceeds the {MAX_VAULT_DEPTH}-directory depth limit"
        ));
    }
    let reader = fs::read_dir(directory)
        .map_err(|error| format!("cannot list notes folder {}: {error}", directory.display()))?;
    for entry in reader {
        *entries += 1;
        if *entries > MAX_VAULT_ENTRIES {
            return Err(format!(
                "notes vault exceeds the {MAX_VAULT_ENTRIES}-entry scan limit"
            ));
        }
        let entry = entry.map_err(|error| {
            format!(
                "cannot inspect notes folder {}: {error}",
                directory.display()
            )
        })?;
        if entry.file_name().to_string_lossy().starts_with('.') {
            continue;
        }
        let file_type = entry
            .file_type()
            .map_err(|error| format!("cannot inspect {}: {error}", entry.path().display()))?;
        if file_type.is_symlink() {
            continue;
        }
        if file_type.is_dir() {
            collect_matches(root, &entry.path(), expected, depth + 1, entries, matches)?;
            continue;
        }
        if !file_type.is_file() {
            continue;
        }
        let path = fs::canonicalize(entry.path())
            .map_err(|error| format!("cannot resolve {}: {error}", entry.path().display()))?;
        if !path.starts_with(root) {
            continue;
        }
        let Some(stem) = markdown_stem(&path) else {
            continue;
        };
        let candidate = stem.split_whitespace().collect::<Vec<_>>().join(" ");
        if candidate.to_lowercase() == expected {
            matches.push(path);
        }
    }
    Ok(())
}

fn markdown_stem(path: &Path) -> Option<String> {
    let extension = path.extension()?.to_str()?;
    if !extension.eq_ignore_ascii_case("md") && !extension.eq_ignore_ascii_case("markdown") {
        return None;
    }
    path.file_stem()?.to_str().map(str::to_string)
}
