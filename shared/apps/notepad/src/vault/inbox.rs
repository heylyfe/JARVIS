use super::{Vault, VaultError};
use crate::clipboard::ClipboardImage;
use crate::fs::FsBackend;
use std::io;
use std::path::Path;

pub const INBOX_DIR: &str = "Inbox";
pub const ATTACHMENTS_DIR: &str = "Attachments";
const MAX_UNIQUE_ATTEMPTS: usize = 10_000;

pub fn is_inbox_path(rel_path: &str) -> bool {
    rel_path
        .strip_prefix(INBOX_DIR)
        .is_some_and(|rest| rest.starts_with('/'))
}

fn write_new_unique(
    fs: &dyn FsBackend,
    root: &Path,
    directory: &str,
    stem: &str,
    extension: &str,
    data: &[u8],
) -> Result<String, VaultError> {
    let absolute_dir = root.join(directory);
    fs.create_dir_all(&absolute_dir)?;
    for counter in 1..=MAX_UNIQUE_ATTEMPTS {
        let file_name = if counter == 1 {
            format!("{stem}.{extension}")
        } else {
            format!("{stem}-{counter}.{extension}")
        };
        let rel_path = format!("{directory}/{file_name}");
        match fs.write_new(&root.join(&rel_path), data) {
            Ok(()) => return Ok(rel_path),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(VaultError::Io(error)),
        }
    }
    Err(VaultError::AlreadyExists(format!(
        "could not allocate a unique file in {directory}"
    )))
}

pub fn create_inbox_markdown(
    fs: &dyn FsBackend,
    root: &Path,
    stem: &str,
    markdown: &str,
) -> Result<String, VaultError> {
    if !root.is_absolute() {
        return Err(VaultError::InvalidPath(
            "vault root must be absolute".to_owned(),
        ));
    }
    let reserved = stem
        .split('.')
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    if stem.is_empty()
        || stem.len() > 128
        || stem.starts_with([' ', '.'])
        || stem.ends_with([' ', '.'])
        || stem.chars().any(|character| {
            character.is_control()
                || !(character.is_alphanumeric() || matches!(character, '-' | '_' | ' ' | '.'))
        })
        || matches!(
            reserved.as_str(),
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
    {
        return Err(VaultError::InvalidPath(
            "Inbox name must be 1-128 letters, digits, spaces, dots, dashes, or underscores"
                .to_owned(),
        ));
    }
    write_new_unique(fs, root, INBOX_DIR, stem, "md", markdown.as_bytes())
}

pub fn attach_screenshot(
    fs: &dyn FsBackend,
    root: &Path,
    stem: &str,
    png: &[u8],
) -> Result<String, VaultError> {
    if !root.is_absolute() {
        return Err(VaultError::InvalidPath(
            "vault root must be absolute".to_owned(),
        ));
    }
    if stem.is_empty()
        || stem.len() > 128
        || !stem
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || matches!(character, '-' | '_'))
    {
        return Err(VaultError::InvalidPath(
            "screenshot name must be 1-128 ASCII letters, digits, dashes, or underscores"
                .to_owned(),
        ));
    }
    if png.len() < 24 || &png[..8] != b"\x89PNG\r\n\x1a\n" || &png[12..16] != b"IHDR" {
        return Err(VaultError::InvalidImage(
            "screenshot PNG header is invalid".to_owned(),
        ));
    }
    let width = u32::from_be_bytes(png[16..20].try_into().expect("four bytes"));
    let height = u32::from_be_bytes(png[20..24].try_into().expect("four bytes"));
    if width == 0 || height == 0 {
        return Err(VaultError::InvalidImage(
            "screenshot PNG dimensions are invalid".to_owned(),
        ));
    }
    write_new_unique(fs, root, ATTACHMENTS_DIR, stem, "png", png)
}

impl Vault {
    pub fn attach_image(&self, image: &ClipboardImage) -> Result<String, VaultError> {
        write_new_unique(
            self.fs.as_ref(),
            &self.root,
            ATTACHMENTS_DIR,
            "clipboard",
            image.extension(),
            image.as_bytes(),
        )
    }

    pub fn refresh_inbox(&mut self) -> Result<usize, VaultError> {
        let mut disk_files = Vec::new();
        if self.fs.exists(&self.root.join(INBOX_DIR)) {
            self.walk(INBOX_DIR, &mut disk_files)?;
        }
        disk_files.sort();
        let indexed = self
            .index
            .notes
            .keys()
            .filter(|path| is_inbox_path(path))
            .cloned()
            .collect::<Vec<_>>();
        let mut changed = 0;
        for rel_path in &disk_files {
            let meta = self.fs.meta(&self.root.join(rel_path))?;
            let stale = self.index.notes.get(rel_path).is_none_or(|note| {
                note.modified_ms != meta.modified_ms || note.len_bytes != meta.len_bytes
            });
            if stale {
                self.reindex_note(rel_path)?;
                changed += 1;
            }
        }
        for rel_path in indexed {
            if !disk_files.contains(&rel_path) {
                self.index.remove_note(&rel_path);
                changed += 1;
            }
        }
        if changed > 0 {
            self.save_cache()?;
        }
        Ok(changed)
    }
}
