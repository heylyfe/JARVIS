//! Daily notes, templates and attachments.
//!
//! Defaults (all explicit user actions, all inside the vault):
//! - Daily notes: `Daily/YYYY-MM-DD.md`, created from `Templates/Daily.md`
//!   when that template exists, otherwise from a minimal `# <date>`
//!   skeleton. Existing daily notes are opened, never overwritten.
//! - Templates: `Templates/*.md` with `{{date}}`, `{{yesterday}}`,
//!   `{{tomorrow}}` and `{{time}}` (UTC) substitution.
//! - Attachments: copied into `Attachments/` on explicit attach; the
//!   source file is never modified or deleted, and name collisions get a
//!   `-2`, `-3`, ... suffix instead of overwriting.

use super::watcher::{civil_from_days, days_from_civil};
use super::{validate_rel_path, Vault, VaultError};
use std::path::Path;

/// A calendar date (UTC).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Date {
    pub year: i64,
    pub month: u32,
    pub day: u32,
}

impl Date {
    pub fn from_ymd(year: i64, month: u32, day: u32) -> Result<Self, VaultError> {
        if !(1..=12).contains(&month) || day == 0 || day > days_in_month(year, month) {
            return Err(VaultError::InvalidPath(format!(
                "invalid date {year:04}-{month:02}-{day:02}"
            )));
        }
        Ok(Self { year, month, day })
    }

    /// Today's date on the user's clock.
    #[cfg(windows)]
    pub fn today() -> Self {
        #[link(name = "kernel32")]
        extern "system" {
            fn GetLocalTime(time: *mut [u16; 8]);
        }
        let mut time = [0u16; 8];
        // SAFETY: SYSTEMTIME is eight 16-bit numbers: year, month, weekday, day, ...
        unsafe { GetLocalTime(&mut time) };
        Self {
            year: time[0].into(),
            month: time[1].into(),
            day: time[3].into(),
        }
    }

    #[cfg(not(windows))]
    pub fn today() -> Self {
        Self::today_utc()
    }

    /// Today's date in UTC.
    pub fn today_utc() -> Self {
        let secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let (year, month, day) = civil_from_days((secs / 86_400) as i64);
        Self { year, month, day }
    }

    pub fn iso(&self) -> String {
        format!("{:04}-{:02}-{:02}", self.year, self.month, self.day)
    }

    pub fn add_days(&self, days: i64) -> Self {
        let base = days_from_civil(self.year, self.month, self.day);
        let (year, month, day) = civil_from_days(base + days);
        Self { year, month, day }
    }

    /// Parse `YYYY-MM-DD`.
    pub fn parse_iso(s: &str) -> Result<Self, VaultError> {
        let parts: Vec<&str> = s.split('-').collect();
        if parts.len() != 3 {
            return Err(VaultError::InvalidPath(format!("invalid date: {s}")));
        }
        let year = parts[0]
            .parse::<i64>()
            .map_err(|_| VaultError::InvalidPath(format!("invalid date: {s}")))?;
        let month = parts[1]
            .parse::<u32>()
            .map_err(|_| VaultError::InvalidPath(format!("invalid date: {s}")))?;
        let day = parts[2]
            .parse::<u32>()
            .map_err(|_| VaultError::InvalidPath(format!("invalid date: {s}")))?;
        Self::from_ymd(year, month, day)
    }
}

fn days_in_month(year: i64, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if (year % 4 == 0 && year % 100 != 0) || year % 400 == 0 {
                29
            } else {
                28
            }
        }
        _ => 0,
    }
}

impl Vault {
    /// Open (creating when missing) the daily note for `date`. Returns its
    /// vault-relative path.
    pub fn daily_note(&mut self, date: &Date) -> Result<String, VaultError> {
        let rel = format!("Daily/{}.md", date.iso());
        validate_rel_path(&rel)?;
        if self.fs.exists(&self.abs(&rel)) {
            if !self.index.notes.contains_key(&rel) {
                self.reindex_note(&rel)?;
                self.save_cache()?;
            }
            return Ok(rel);
        }
        let content = match self.render_template("Daily", date) {
            Ok(text) => text,
            Err(VaultError::NotFound(_)) => format!("# {}\n\n", date.iso()),
            Err(e) => return Err(e),
        };
        self.create_note(&rel, &content)?;
        Ok(rel)
    }

    /// Template names (file stems) in `Templates/`.
    pub fn templates(&self) -> Result<Vec<String>, VaultError> {
        let dir = self.abs("Templates");
        if !self.fs.exists(&dir) {
            return Ok(Vec::new());
        }
        let mut out = Vec::new();
        for entry in self.fs.list_dir(&dir)? {
            if self.fs.is_file(&entry) {
                let name = entry
                    .file_name()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_default();
                if name.ends_with(".md") {
                    out.push(name.trim_end_matches(".md").to_string());
                }
            }
        }
        out.sort();
        Ok(out)
    }

    /// Render a template with date substitution. `name` is a template stem
    /// (without `.md`).
    pub fn render_template(&self, name: &str, date: &Date) -> Result<String, VaultError> {
        let rel = format!("Templates/{name}.md");
        validate_rel_path(&rel)?;
        let text = self.read_note(&rel)?;
        Ok(substitute(&text, date, self.now_ms()))
    }

    /// Copy a file into `Attachments/` (explicit action) and return the
    /// embed link `![[name]]` to paste into a note. Never overwrites.
    pub fn attach_file(&mut self, source: &Path) -> Result<String, VaultError> {
        let file_name = source
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .ok_or_else(|| VaultError::InvalidPath("attachment has no file name".into()))?;
        let (stem, ext) = match file_name.rsplit_once('.') {
            Some((s, e)) => (s.to_string(), format!(".{e}")),
            None => (file_name.clone(), String::new()),
        };
        let mut candidate = format!("Attachments/{file_name}");
        let mut counter = 2;
        while self.fs.exists(&self.abs(&candidate)) {
            candidate = format!("Attachments/{stem}-{counter}{ext}");
            counter += 1;
        }
        let target = self.abs(&candidate);
        if let Some(parent) = target.parent() {
            self.fs.create_dir_all(parent)?;
        }
        self.fs.copy(source, &target).map_err(VaultError::Io)?;
        let embedded_name = candidate.trim_start_matches("Attachments/").to_string();
        Ok(format!("![[{embedded_name}]]"))
    }
}

/// Substitute `{{date}}`, `{{yesterday}}`, `{{tomorrow}}` and `{{time}}`
/// (UTC HH:MM) in template text.
pub fn substitute(text: &str, date: &Date, now_ms: u64) -> String {
    let secs_of_day = (now_ms / 1000) % 86_400;
    let time = format!("{:02}:{:02}", secs_of_day / 3600, (secs_of_day % 3600) / 60);
    text.replace("{{date}}", &date.iso())
        .replace("{{yesterday}}", &date.add_days(-1).iso())
        .replace("{{tomorrow}}", &date.add_days(1).iso())
        .replace("{{time}}", &time)
}
