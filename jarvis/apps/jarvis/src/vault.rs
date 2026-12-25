use std::{
    collections::BTreeMap,
    fs::{self, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex,
    },
};

use serde_json::Value;

use crate::{
    adapters::{VaultNote, VaultNoteReceipt, VaultPort, VaultSearchHit},
    cancellation::CancelToken,
    error::{CoreError, Result},
    full_access::{now_unix_ms, utc_date},
    vault_guard::{
        content_hidden, exclude_problem, frontmatter_hidden, normalize_exclude, path_hidden,
    },
};

const MAX_QUERY_CHARS: usize = 512;
const MAX_RESULTS: usize = 20;
const MAX_TOPIC_RESULTS: usize = 3;
const MAX_DEPTH: usize = 32;
const MAX_FILES: usize = 4096;
const MAX_FILE_BYTES: u64 = 4 * 1024 * 1024;
const MAX_FACT_CHARS: usize = 512;
const MAX_FACT_BYTES: usize = 1024;
const MAX_EXCERPT_CHARS: usize = 280;
const MAX_SETTINGS_BYTES: u64 = 1024 * 1024;
const MAX_EXCLUDES: usize = 200;
const MAX_EXCLUDE_CHARS: usize = 512;
const MAX_WRITE_ATTEMPTS: usize = 128;
static NEXT_NOTE_ID: AtomicU64 = AtomicU64::new(1);

#[derive(Clone, Debug)]
pub struct LocalVault {
    root: PathBuf,
    exclude: Vec<String>,
    last_saved: Arc<Mutex<Option<String>>>,
}

impl LocalVault {
    pub fn new(root: impl AsRef<Path>) -> Result<Self> {
        Self::with_excludes(root, &[])
    }

    pub fn with_excludes(root: impl AsRef<Path>, exclude: &[String]) -> Result<Self> {
        let root = root.as_ref();
        if !root.is_absolute() || root.as_os_str().is_empty() {
            return Err(CoreError::InvalidInput(
                "The local vault root must be an absolute path".to_string(),
            ));
        }
        let root = fs::canonicalize(root).map_err(|error| {
            CoreError::InvalidInput(format!("Cannot open the local vault root: {error}"))
        })?;
        if !fs::metadata(&root)
            .map_err(|error| {
                CoreError::InvalidInput(format!("Cannot inspect the local vault root: {error}"))
            })?
            .is_dir()
        {
            return Err(CoreError::InvalidInput(
                "The local vault root must be an existing directory".to_string(),
            ));
        }
        Ok(Self {
            root,
            exclude: exclude
                .iter()
                .filter_map(|entry| normalize_exclude(entry))
                .collect(),
            last_saved: Arc::new(Mutex::new(None)),
        })
    }

    pub fn from_settings(root: impl AsRef<Path>, settings_path: Option<&Path>) -> Result<Self> {
        let default_path;
        let settings_path = match settings_path {
            Some(path) => Some(path),
            None => {
                default_path = default_settings_path();
                default_path.as_deref()
            }
        };
        let exclude = match settings_path {
            Some(path) if path.exists() => read_vault_excludes(path)?,
            _ => Vec::new(),
        };
        Self::with_excludes(root, &exclude)
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    fn search_notes(
        &self,
        query: &str,
        limit: usize,
        cancel: &CancelToken,
    ) -> Result<Vec<VaultNote>> {
        validate_query(query)?;
        if !(1..=MAX_RESULTS).contains(&limit) {
            return Err(CoreError::InvalidArguments(
                "Vault search limit must be between 1 and 20".to_string(),
            ));
        }
        cancel.check()?;
        let terms = query_terms(query)?;
        let mut files = Vec::new();
        collect_markdown_files(&self.root, &self.root, 0, &mut files, cancel)?;
        files.sort();
        search_paths(
            &self.root,
            &files,
            &self.exclude,
            &terms,
            limit,
            cancel,
            read_note,
        )
    }

    fn today_notes(&self, cancel: &CancelToken) -> Result<Vec<VaultNote>> {
        cancel.check()?;
        let mut files = Vec::new();
        collect_markdown_files(&self.root, &self.root, 0, &mut files, cancel)?;
        files.sort();
        let mut notes = Vec::new();
        for path in files {
            cancel.check()?;
            let rel_path = relative_name(&self.root, &path)?;
            if path_hidden(&rel_path, &self.exclude) {
                continue;
            }
            let (title, content) = read_note(&path)?;
            if !note_content_visible(&content) || !has_today_tag(&content) {
                continue;
            }
            notes.push(VaultNote {
                title,
                rel_path,
                excerpt: make_excerpt(&content, &["today".to_string()]),
            });
            if notes.len() == MAX_RESULTS {
                break;
            }
        }
        cancel.check()?;
        Ok(notes)
    }

    fn remember_fact(&self, fact: &str, cancel: &CancelToken) -> Result<VaultNoteReceipt> {
        cancel.check()?;
        let fact = validate_fact(fact)?;
        if path_hidden("Inbox/x.md", &self.exclude) {
            return Err(CoreError::PermissionDenied(
                "The Inbox folder is excluded in Settings; JARVIS did not save the fact"
                    .to_string(),
            ));
        }
        let inbox = ensure_vault_directory(&self.root, "Inbox")?;
        for _ in 0..MAX_WRITE_ATTEMPTS {
            cancel.check()?;
            let (stem, title) = note_identity();
            let path = inbox.join(format!("{stem}.md"));
            let rel_path = format!("Inbox/{stem}.md");
            let content = format!("# {title}\n\n{fact}\n");
            let mut options = OpenOptions::new();
            options.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.mode(0o600);
            }
            let mut file = match options.open(&path) {
                Ok(file) => file,
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(error) => {
                    return Err(CoreError::ToolFailed(format!(
                        "Cannot create the vault memory note: {error}"
                    )))
                }
            };
            if let Err(error) = file
                .write_all(content.as_bytes())
                .and_then(|()| file.sync_data())
            {
                drop(file);
                let cleanup = fs::remove_file(&path);
                return Err(CoreError::ToolFailed(match cleanup {
                    Ok(()) => format!("Cannot write the vault memory note: {error}"),
                    Err(cleanup) => format!(
                        "Cannot write the vault memory note: {error}; partial-note cleanup also failed: {cleanup}"
                    ),
                }));
            }
            drop(file);
            let verified = fs::read(&path)
                .map(|bytes| bytes == content.as_bytes())
                .unwrap_or(false);
            let mut last_saved = self.last_saved.lock().map_err(|_| {
                CoreError::Internal("Vault memory selection lock failed".to_string())
            })?;
            *last_saved = Some(rel_path.clone());
            drop(last_saved);
            cancel.check()?;
            return Ok(VaultNoteReceipt {
                title,
                rel_path,
                trash_path: None,
                content_bytes: content.len(),
                verified,
                synthetic: false,
            });
        }
        Err(CoreError::ResourceExceeded(
            "Could not allocate a unique vault memory filename after 128 attempts".to_string(),
        ))
    }

    fn forget_last(&self, cancel: &CancelToken) -> Result<VaultNoteReceipt> {
        cancel.check()?;
        let rel_path = self
            .last_saved
            .lock()
            .map_err(|_| CoreError::Internal("Vault memory selection lock failed".to_string()))?
            .clone()
            .ok_or_else(|| {
                CoreError::InvalidInput(
                    "No vault memory is selected; use 'remember this <fact>' before 'forget that'"
                        .to_string(),
                )
            })?;
        validate_memory_relative_path(&rel_path, false)?;
        let inbox = existing_vault_directory(&self.root, "Inbox")?;
        let source = inbox.join(
            Path::new(&rel_path)
                .file_name()
                .ok_or_else(|| CoreError::InvalidInput("Invalid vault memory path".to_string()))?,
        );
        let metadata = fs::symlink_metadata(&source).map_err(|error| {
            CoreError::ToolFailed(format!("The selected vault memory is unavailable: {error}"))
        })?;
        if !metadata.is_file() || metadata.file_type().is_symlink() {
            return Err(CoreError::PermissionDenied(
                "The selected vault memory is not a regular file; nothing was moved".to_string(),
            ));
        }
        let source = fs::canonicalize(&source).map_err(|error| {
            CoreError::ToolFailed(format!("Cannot resolve the selected vault memory: {error}"))
        })?;
        if source.parent() != Some(inbox.as_path()) {
            return Err(CoreError::PermissionDenied(
                "The selected vault memory resolved outside Inbox; nothing was moved".to_string(),
            ));
        }
        let (title, content) = read_note(&source)?;
        let original = content.into_bytes();
        let trash = ensure_vault_directory(&self.root, ".trash")?;
        let file_name = source
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or_else(|| CoreError::InvalidInput("Invalid vault memory filename".to_string()))?;
        for attempt in 0..MAX_WRITE_ATTEMPTS {
            cancel.check()?;
            let destination_name = if attempt == 0 {
                file_name.to_string()
            } else {
                let path = Path::new(file_name);
                format!(
                    "{}-{attempt}{}",
                    path.file_stem()
                        .and_then(|stem| stem.to_str())
                        .unwrap_or("memory"),
                    path.extension()
                        .and_then(|extension| extension.to_str())
                        .map(|extension| format!(".{extension}"))
                        .unwrap_or_default()
                )
            };
            let destination = trash.join(destination_name);
            match fs::hard_link(&source, &destination) {
                Ok(()) => {}
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(error) => {
                    return Err(CoreError::ToolFailed(format!(
                        "Cannot move the vault memory into .trash without overwriting: {error}"
                    )))
                }
            }
            if let Err(error) = fs::remove_file(&source) {
                let rollback = fs::remove_file(&destination);
                return Err(CoreError::ToolFailed(match rollback {
                    Ok(()) => format!(
                        "Cannot remove the Inbox link after the .trash move; the original was retained: {error}"
                    ),
                    Err(rollback) => format!(
                        "Cannot complete the .trash move: {error}; both links remain after rollback failed: {rollback}"
                    ),
                }));
            }
            let trash_path = relative_name(&self.root, &destination)?;
            let verified = !source.exists()
                && fs::read(&destination)
                    .map(|bytes| bytes == original)
                    .unwrap_or(false);
            let mut last_saved = self.last_saved.lock().map_err(|_| {
                CoreError::Internal("Vault memory selection lock failed".to_string())
            })?;
            *last_saved = None;
            drop(last_saved);
            cancel.check()?;
            return Ok(VaultNoteReceipt {
                title,
                rel_path,
                trash_path: Some(trash_path),
                content_bytes: original.len(),
                verified,
                synthetic: false,
            });
        }
        Err(CoreError::ResourceExceeded(
            "Could not allocate a unique .trash filename after 128 attempts".to_string(),
        ))
    }
}

impl VaultPort for LocalVault {
    fn search(
        &self,
        query: &str,
        limit: usize,
        cancel: &CancelToken,
    ) -> Result<Vec<VaultSearchHit>> {
        Ok(self
            .search_notes(query, limit, cancel)?
            .into_iter()
            .map(|note| VaultSearchHit {
                title: note.title,
                rel_path: note.rel_path,
            })
            .collect())
    }

    fn remember(&self, fact: &str, cancel: &CancelToken) -> Result<VaultNoteReceipt> {
        self.remember_fact(fact, cancel)
    }

    fn forget(&self, cancel: &CancelToken) -> Result<VaultNoteReceipt> {
        self.forget_last(cancel)
    }

    fn topic(&self, topic: &str, limit: usize, cancel: &CancelToken) -> Result<Vec<VaultNote>> {
        if !(1..=MAX_TOPIC_RESULTS).contains(&limit) {
            return Err(CoreError::InvalidArguments(
                "Vault topic limit must be between 1 and 3".to_string(),
            ));
        }
        self.search_notes(topic, limit, cancel)
    }

    fn today(&self, cancel: &CancelToken) -> Result<Vec<VaultNote>> {
        self.today_notes(cancel)
    }
}

fn default_settings_path() -> Option<PathBuf> {
    #[cfg(windows)]
    let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
    #[cfg(not(windows))]
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")));
    base.map(|base| base.join("LyfeOS").join("Settings").join("config.json"))
}

fn read_vault_excludes(path: &Path) -> Result<Vec<String>> {
    let metadata = fs::metadata(path).map_err(|error| {
        CoreError::InvalidInput(format!("Cannot inspect LyfeOS settings: {error}"))
    })?;
    if !metadata.is_file() || metadata.len() > MAX_SETTINGS_BYTES {
        return Err(CoreError::InvalidInput(
            "LyfeOS settings must be a file no larger than 1 MiB".to_string(),
        ));
    }
    let bytes = fs::read(path).map_err(|error| {
        CoreError::InvalidInput(format!("Cannot read LyfeOS settings: {error}"))
    })?;
    let config: Value = serde_json::from_slice(&bytes).map_err(|error| {
        CoreError::InvalidInput(format!("Invalid LyfeOS settings JSON: {error}"))
    })?;
    if config.get("version").and_then(Value::as_u64) != Some(2) {
        return Err(CoreError::InvalidInput(
            "LyfeOS settings must use supported version 2; JARVIS will not migrate them"
                .to_string(),
        ));
    }
    let values = config
        .get("values")
        .and_then(Value::as_object)
        .ok_or_else(|| CoreError::InvalidInput("LyfeOS settings values are missing".to_string()))?;
    let Some(value) = values.get("vault_mcp.exclude") else {
        return Ok(Vec::new());
    };
    if value.get("type").and_then(Value::as_str) != Some("string_list") {
        return Err(CoreError::InvalidInput(
            "vault_mcp.exclude must be a string list; refusing to ignore it".to_string(),
        ));
    }
    let entries = value
        .get("value")
        .and_then(Value::as_array)
        .ok_or_else(|| CoreError::InvalidInput("vault_mcp.exclude value is missing".to_string()))?;
    if entries.len() > MAX_EXCLUDES {
        return Err(CoreError::InvalidInput(
            "vault_mcp.exclude exceeds 200 entries".to_string(),
        ));
    }
    entries
        .iter()
        .map(|entry| {
            let entry = entry.as_str().ok_or_else(|| {
                CoreError::InvalidInput("vault_mcp.exclude entries must be strings".to_string())
            })?;
            if entry.trim().is_empty() || entry.chars().count() > MAX_EXCLUDE_CHARS {
                return Err(CoreError::InvalidInput(
                    "vault_mcp.exclude entries must contain 1 to 512 characters".to_string(),
                ));
            }
            if let Some(problem) = exclude_problem(entry) {
                return Err(CoreError::InvalidInput(problem));
            }
            normalize_exclude(entry).ok_or_else(|| {
                CoreError::InvalidInput("vault_mcp.exclude contains an empty prefix".to_string())
            })
        })
        .collect()
}

fn validate_fact(fact: &str) -> Result<&str> {
    let fact = fact.trim();
    if fact.is_empty()
        || fact.chars().count() > MAX_FACT_CHARS
        || fact.len() > MAX_FACT_BYTES
        || fact.chars().any(char::is_control)
    {
        return Err(CoreError::InvalidArguments(
            "Vault memory must be one line containing 1 to 512 characters and at most 1024 bytes"
                .to_string(),
        ));
    }
    if content_hidden(fact) {
        return Err(CoreError::PermissionDenied(
            "The fact looks secret; JARVIS did not save it".to_string(),
        ));
    }
    Ok(fact)
}

fn note_identity() -> (String, String) {
    let unix_ms = now_unix_ms();
    let seconds = unix_ms / 1000;
    let day_seconds = seconds % 86_400;
    let hour = day_seconds / 3600;
    let minute = (day_seconds % 3600) / 60;
    let second = day_seconds % 60;
    let sequence = NEXT_NOTE_ID.fetch_add(1, Ordering::Relaxed);
    let date = utc_date(unix_ms);
    let stem = format!(
        "{date}-{hour:02}-{minute:02}-{second:02}-{}-{sequence}",
        std::process::id()
    );
    let title = format!("Memory {date} {hour:02}:{minute:02} UTC");
    (stem, title)
}

fn ensure_vault_directory(root: &Path, name: &str) -> Result<PathBuf> {
    let path = root.join(name);
    match fs::symlink_metadata(&path) {
        Ok(metadata) => {
            if metadata.file_type().is_symlink() || !metadata.is_dir() {
                return Err(CoreError::PermissionDenied(format!(
                    "Vault {name} must be a real directory inside the configured root"
                )));
            }
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            fs::create_dir(&path).map_err(|create| {
                CoreError::ToolFailed(format!("Cannot create vault {name}: {create}"))
            })?;
        }
        Err(error) => {
            return Err(CoreError::ToolFailed(format!(
                "Cannot inspect vault {name}: {error}"
            )))
        }
    }
    existing_vault_directory(root, name)
}

fn existing_vault_directory(root: &Path, name: &str) -> Result<PathBuf> {
    let path = root.join(name);
    let metadata = fs::symlink_metadata(&path)
        .map_err(|error| CoreError::ToolFailed(format!("Cannot inspect vault {name}: {error}")))?;
    if metadata.file_type().is_symlink() || !metadata.is_dir() {
        return Err(CoreError::PermissionDenied(format!(
            "Vault {name} must be a real directory inside the configured root"
        )));
    }
    let canonical = fs::canonicalize(&path)
        .map_err(|error| CoreError::ToolFailed(format!("Cannot resolve vault {name}: {error}")))?;
    if canonical.parent() != Some(root) {
        return Err(CoreError::PermissionDenied(format!(
            "Vault {name} resolved outside the configured root"
        )));
    }
    Ok(canonical)
}

fn validate_memory_relative_path(rel_path: &str, trash: bool) -> Result<()> {
    let path = Path::new(rel_path);
    let expected = if trash { ".trash/" } else { "Inbox/" };
    if !rel_path.starts_with(expected)
        || path.is_absolute()
        || rel_path.chars().any(char::is_control)
        || path.components().count() != 2
        || path
            .components()
            .any(|component| !matches!(component, std::path::Component::Normal(_)))
    {
        return Err(CoreError::InvalidInput(
            "Invalid vault memory relative path".to_string(),
        ));
    }
    Ok(())
}

fn validate_query(query: &str) -> Result<()> {
    if query.trim().is_empty() || query.chars().count() > MAX_QUERY_CHARS {
        return Err(CoreError::InvalidArguments(
            "Vault search query must contain 1 to 512 characters".to_string(),
        ));
    }
    Ok(())
}

fn query_terms(query: &str) -> Result<Vec<String>> {
    let terms = query
        .to_lowercase()
        .split(|character: char| !character.is_alphanumeric())
        .filter(|term| !term.is_empty())
        .map(str::to_string)
        .collect::<Vec<_>>();
    if terms.is_empty() {
        return Err(CoreError::InvalidArguments(
            "Vault search query must contain letters or numbers".to_string(),
        ));
    }
    Ok(terms)
}

fn search_paths<F>(
    root: &Path,
    files: &[PathBuf],
    exclude: &[String],
    terms: &[String],
    limit: usize,
    cancel: &CancelToken,
    mut read: F,
) -> Result<Vec<VaultNote>>
where
    F: FnMut(&Path) -> Result<(String, String)>,
{
    let mut notes = Vec::new();
    for path in files {
        cancel.check()?;
        let rel_path = relative_name(root, path)?;
        if path_hidden(&rel_path, exclude) {
            continue;
        }
        let (title, content) = read(path)?;
        if !note_content_visible(&content) {
            continue;
        }
        let searchable = format!("{title}\n{content}").to_lowercase();
        if terms.iter().all(|term| searchable.contains(term.as_str())) {
            notes.push(VaultNote {
                title,
                rel_path,
                excerpt: make_excerpt(&content, terms),
            });
            if notes.len() == limit {
                break;
            }
        }
    }
    cancel.check()?;
    Ok(notes)
}

fn collect_markdown_files(
    root: &Path,
    directory: &Path,
    depth: usize,
    files: &mut Vec<PathBuf>,
    cancel: &CancelToken,
) -> Result<()> {
    if depth > MAX_DEPTH {
        return Err(CoreError::ResourceExceeded(
            "Local vault exceeds the maximum directory depth of 32".to_string(),
        ));
    }
    let entries = fs::read_dir(directory).map_err(|error| {
        CoreError::ToolFailed(format!("Cannot read the local vault directory: {error}"))
    })?;
    for entry in entries {
        cancel.check()?;
        let entry = entry.map_err(|error| {
            CoreError::ToolFailed(format!("Cannot inspect a local vault entry: {error}"))
        })?;
        if entry.file_name().to_string_lossy().starts_with('.') {
            continue;
        }
        let file_type = entry.file_type().map_err(|error| {
            CoreError::ToolFailed(format!("Cannot inspect a local vault entry: {error}"))
        })?;
        if file_type.is_symlink() {
            continue;
        }
        let path = entry.path();
        if file_type.is_dir() {
            collect_markdown_files(root, &path, depth + 1, files, cancel)?;
            continue;
        }
        if !file_type.is_file() || !is_markdown(&path) {
            continue;
        }
        let canonical = fs::canonicalize(&path).map_err(|error| {
            CoreError::ToolFailed(format!("Cannot resolve a local vault note: {error}"))
        })?;
        if !canonical.starts_with(root) {
            continue;
        }
        files.push(canonical);
        if files.len() > MAX_FILES {
            return Err(CoreError::ResourceExceeded(
                "Local vault exceeds the maximum of 4096 Markdown notes".to_string(),
            ));
        }
    }
    Ok(())
}

fn is_markdown(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            extension.eq_ignore_ascii_case("md") || extension.eq_ignore_ascii_case("markdown")
        })
}

fn read_note(path: &Path) -> Result<(String, String)> {
    let metadata = fs::metadata(path).map_err(|error| {
        CoreError::ToolFailed(format!("Cannot inspect a local vault note: {error}"))
    })?;
    if metadata.len() > MAX_FILE_BYTES {
        return Err(CoreError::ResourceExceeded(
            "A local vault note exceeds the maximum size of 4 MiB".to_string(),
        ));
    }
    let file = fs::File::open(path).map_err(|error| {
        CoreError::ToolFailed(format!("Cannot open a local vault note: {error}"))
    })?;
    let mut bytes = Vec::new();
    file.take(MAX_FILE_BYTES.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|error| {
            CoreError::ToolFailed(format!("Cannot read a local vault note: {error}"))
        })?;
    if bytes.len() as u64 > MAX_FILE_BYTES {
        return Err(CoreError::ResourceExceeded(
            "A local vault note exceeds the maximum size of 4 MiB".to_string(),
        ));
    }
    let content = String::from_utf8(bytes).map_err(|_| {
        CoreError::ToolFailed("Local vault notes must be valid UTF-8 Markdown".to_string())
    })?;
    let title = content
        .lines()
        .filter_map(|line| line.trim().strip_prefix("# "))
        .map(str::trim)
        .find(|title| !title.is_empty())
        .map(clean_display)
        .filter(|title| !title.is_empty())
        .or_else(|| {
            path.file_stem()
                .map(|stem| clean_display(&stem.to_string_lossy()))
                .filter(|title| !title.is_empty())
        })
        .unwrap_or_else(|| "Untitled note".to_string());
    Ok((title, content))
}

fn note_content_visible(content: &str) -> bool {
    let properties = parse_frontmatter(content)
        .map(|(frontmatter, _)| frontmatter.properties)
        .unwrap_or_default();
    !frontmatter_hidden(&properties) && !content_hidden(content)
}

fn make_excerpt(content: &str, terms: &[String]) -> String {
    let body_offset = parse_frontmatter(content)
        .map(|(_, offset)| offset)
        .unwrap_or(0);
    let body = &content[body_offset..];
    let selected = body
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .find(|line| {
            let lower = line.to_lowercase();
            terms.iter().any(|term| lower.contains(term.as_str()))
        })
        .or_else(|| body.lines().map(str::trim).find(|line| !line.is_empty()))
        .unwrap_or("");
    clean_excerpt(selected)
}

fn clean_excerpt(value: &str) -> String {
    value
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .map(|character| {
            if character.is_control() {
                ' '
            } else {
                character
            }
        })
        .take(MAX_EXCERPT_CHARS)
        .collect::<String>()
        .trim()
        .to_string()
}

#[derive(Default)]
struct FrontMatter {
    properties: BTreeMap<String, String>,
    tags: Vec<String>,
}

fn parse_frontmatter(text: &str) -> Option<(FrontMatter, usize)> {
    let mut offset = 0usize;
    let mut lines = text.split_inclusive('\n');
    let first = lines.next()?;
    offset += first.len();
    if first.trim_start_matches('\u{feff}').trim() != "---" {
        return None;
    }
    let mut properties = BTreeMap::new();
    let mut current_key: Option<String> = None;
    for line in lines.by_ref() {
        offset += line.len();
        let stripped = line.trim_end_matches(['\r', '\n']);
        if stripped.trim() == "---" {
            let mut frontmatter = FrontMatter {
                properties,
                tags: Vec::new(),
            };
            if let Some(value) = frontmatter.properties.remove("tags") {
                frontmatter.tags.extend(split_list(&value));
            }
            return Some((frontmatter, offset));
        }
        let trimmed = stripped.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if let Some(item) = trimmed.strip_prefix("- ") {
            if let Some(key) = &current_key {
                let item = unquote(item.trim()).to_string();
                properties
                    .entry(key.clone())
                    .and_modify(|existing: &mut String| {
                        if !existing.is_empty() {
                            existing.push_str(", ");
                        }
                        existing.push_str(&item);
                    })
                    .or_insert(item);
            }
            continue;
        }
        match stripped.split_once(':') {
            Some((key, value)) => {
                let key = key.trim().to_string();
                let value = value.trim();
                current_key = Some(key.clone());
                if value.is_empty() {
                    properties.insert(key, String::new());
                } else {
                    properties.insert(key, unquote(value).to_string());
                    current_key = None;
                }
            }
            None => current_key = None,
        }
    }
    None
}

fn split_list(value: &str) -> Vec<String> {
    let value = value.trim();
    let inner = value
        .strip_prefix('[')
        .and_then(|value| value.strip_suffix(']'))
        .unwrap_or(value);
    inner
        .split(',')
        .map(|value| unquote(value.trim()).to_string())
        .filter(|value| !value.is_empty())
        .collect()
}

fn unquote(value: &str) -> &str {
    let value = value.trim();
    if value.len() >= 2 {
        let bytes = value.as_bytes();
        if (bytes[0] == b'"' && bytes[value.len() - 1] == b'"')
            || (bytes[0] == b'\'' && bytes[value.len() - 1] == b'\'')
        {
            return &value[1..value.len() - 1];
        }
    }
    value
}

fn has_today_tag(content: &str) -> bool {
    let (frontmatter, body_offset) = parse_frontmatter(content).unwrap_or_default();
    if frontmatter
        .tags
        .iter()
        .any(|tag| tag.eq_ignore_ascii_case("today"))
    {
        return true;
    }
    has_inline_tag(&content[body_offset..], "today")
}

fn has_inline_tag(text: &str, expected: &str) -> bool {
    let mut in_fence = false;
    for line in text.split_inclusive('\n') {
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            in_fence = !in_fence;
            continue;
        }
        if in_fence {
            continue;
        }
        let bytes = line.as_bytes();
        let mut index = 0usize;
        while index < bytes.len() {
            if bytes[index] == b'`' {
                index = skip_code(bytes, index);
                continue;
            }
            if bytes[index] == b'#' && (index == 0 || !is_tag_char(bytes[index - 1])) {
                let start = index + 1;
                let mut end = start;
                while end < bytes.len() && is_tag_char(bytes[end]) {
                    end += 1;
                }
                if end > start && line[start..end].eq_ignore_ascii_case(expected) {
                    return true;
                }
                index = end;
                continue;
            }
            index += 1;
        }
    }
    false
}

fn is_tag_char(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_' || byte == b'/'
}

fn skip_code(bytes: &[u8], start: usize) -> usize {
    let mut count = 1usize;
    while start + count < bytes.len() && bytes[start + count] == b'`' {
        count += 1;
    }
    let mut index = start + count;
    while index < bytes.len() {
        if bytes[index] == b'`' {
            let mut closing = 1usize;
            while index + closing < bytes.len() && bytes[index + closing] == b'`' {
                closing += 1;
            }
            if closing >= count {
                return index + closing;
            }
            index += closing;
        } else {
            index += 1;
        }
    }
    bytes.len()
}

fn relative_name(root: &Path, path: &Path) -> Result<String> {
    let relative = path.strip_prefix(root).map_err(|_| {
        CoreError::PermissionDenied(
            "A local vault note resolved outside the configured root".to_string(),
        )
    })?;
    let name = relative
        .components()
        .map(|component| clean_display(&component.as_os_str().to_string_lossy()))
        .collect::<Vec<_>>()
        .join("/");
    if name.is_empty() {
        return Err(CoreError::ToolFailed(
            "A local vault note has an empty relative path".to_string(),
        ));
    }
    Ok(name)
}

fn clean_display(value: &str) -> String {
    value
        .chars()
        .map(|character| {
            if character.is_control() {
                ' '
            } else {
                character
            }
        })
        .take(256)
        .collect::<String>()
        .trim()
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn path_excluded_notes_are_not_read_and_content_excluded_notes_are_not_returned() {
        let root = std::env::temp_dir().join("jarvis-vault-guard-order");
        let exclude = vec![normalize_exclude("Custom").unwrap()];
        let files = [
            "Custom/note.md",
            "Private/diary.md",
            "keys-note.md",
            "opted.md",
            "passwords.md",
            "visible.md",
        ]
        .into_iter()
        .map(|name| root.join(name))
        .collect::<Vec<_>>();
        let mut reads = Vec::new();
        let notes = search_paths(
            &root,
            &files,
            &exclude,
            &["sharedtoken".to_string()],
            20,
            &CancelToken::new(),
            |path| {
                let rel = relative_name(&root, path)?;
                assert!(!path_hidden(&rel, &exclude), "read excluded path {rel}");
                reads.push(rel.clone());
                let content = match rel.as_str() {
                    "opted.md" => "---\nai: false\n---\n# Opted\nsharedtoken\n",
                    "keys-note.md" => "# Keys\ntoken: abcdefgh\nsharedtoken\n",
                    "visible.md" => "# Visible\nsharedtoken lantern\n",
                    other => panic!("unexpected read of {other}"),
                };
                Ok(("Fixture".to_string(), content.to_string()))
            },
        )
        .unwrap();
        assert_eq!(reads, ["keys-note.md", "opted.md", "visible.md"]);
        assert_eq!(notes.len(), 1);
        assert_eq!(notes[0].rel_path, "visible.md");
        assert_eq!(notes[0].excerpt, "sharedtoken lantern");
    }

    #[test]
    fn today_tags_include_frontmatter_and_inline_but_not_code() {
        assert!(has_today_tag("---\ntags: [today]\n---\n# Plan\n"));
        assert!(has_today_tag("# Plan\nRemember #today please\n"));
        assert!(!has_today_tag("# Plan\n`#today`\n"));
        assert!(!has_today_tag("# Plan\n```\n#today\n```\n"));
        assert!(!has_today_tag("# Plan\n#todayish\n"));
    }
}
