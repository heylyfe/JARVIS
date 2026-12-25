//! Local capped log of long Echo jobs: short cards with what changed and
//! whether the last action can be undone. Kept beside the Jarvis settings file.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// At most this many long jobs are kept.
pub const MAX_JOBS: usize = 10;
/// The log file never grows past this many bytes.
pub const MAX_BYTES: usize = 24 * 1024;
const MAX_TITLE_CHARS: usize = 120;
const MAX_ACTION_CHARS: usize = 120;
const MAX_NOTE_CHARS: usize = 200;
const MAX_ACTIONS: usize = 4;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EchoJob {
    /// Local id, increasing with time.
    pub id: u64,
    /// Echo's task id in the desktop agent session.
    pub task_id: u64,
    pub title: String,
    pub at_ms: u64,
    pub actions: Vec<String>,
    /// "available" or "cannot".
    pub undo: String,
    pub undo_note: String,
    #[serde(default)]
    pub undone: bool,
}

/// `echo-jobs.json` beside the Jarvis settings file.
pub fn jobs_path(config_file: &Path) -> PathBuf {
    let dir = config_file
        .parent()
        .filter(|dir| !dir.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    dir.join("echo-jobs.json")
}

/// Reads the log. A missing or damaged file is an empty log, never an error.
pub fn load(path: &Path) -> Vec<EchoJob> {
    let Ok(text) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    let mut jobs: Vec<EchoJob> = serde_json::from_str(&text).unwrap_or_default();
    jobs.truncate(MAX_JOBS);
    jobs
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX))
        .unwrap_or(0)
}

fn short(text: &str, max: usize) -> String {
    let clean: String = text
        .chars()
        .map(|ch| if ch.is_control() { ' ' } else { ch })
        .collect();
    let clean = clean.split_whitespace().collect::<Vec<_>>().join(" ");
    if clean.chars().count() <= max {
        return clean;
    }
    let mut cut: String = clean.chars().take(max.saturating_sub(1)).collect();
    cut.push('…');
    cut
}

fn clean(mut job: EchoJob) -> EchoJob {
    job.title = short(&job.title, MAX_TITLE_CHARS);
    job.actions.truncate(MAX_ACTIONS);
    job.actions = job
        .actions
        .into_iter()
        .map(|line| short(&line, MAX_ACTION_CHARS))
        .collect();
    job.undo = if job.undo == "available" {
        "available".to_string()
    } else {
        "cannot".to_string()
    };
    job.undo_note = short(&job.undo_note, MAX_NOTE_CHARS);
    job
}

fn save(path: &Path, jobs: &[EchoJob]) -> Result<(), String> {
    if let Some(dir) = path.parent().filter(|dir| !dir.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir).map_err(|error| format!("could not make the settings folder: {error}"))?;
    }
    let mut kept: Vec<EchoJob> = jobs.to_vec();
    loop {
        let text = serde_json::to_string_pretty(&kept).map_err(|error| error.to_string())?;
        if text.len() <= MAX_BYTES || kept.len() <= 1 {
            let temp = path.with_extension("json.tmp");
            std::fs::write(&temp, text).map_err(|error| format!("could not write the Echo job log: {error}"))?;
            std::fs::rename(&temp, path)
                .map_err(|error| format!("could not save the Echo job log: {error}"))?;
            return Ok(());
        }
        kept.remove(0);
    }
}

/// Adds a long job, dropping the oldest ones and keeping the file capped.
pub fn record(path: &Path, mut job: EchoJob) -> Result<EchoJob, String> {
    job = clean(job);
    let mut jobs = load(path);
    let last_id = jobs.iter().map(|job| job.id).max().unwrap_or(0);
    let at_ms = if job.at_ms == 0 { now_ms() } else { job.at_ms };
    job.id = at_ms.max(last_id.saturating_add(1)).max(1);
    job.at_ms = at_ms;
    job.undone = false;
    jobs.push(job.clone());
    while jobs.len() > MAX_JOBS {
        jobs.remove(0);
    }
    // Keep the newest entries even if old ones were large.
    while jobs.len() > 1 {
        let bytes = serde_json::to_string_pretty(&jobs).map(|text| text.len()).unwrap_or(0);
        if bytes <= MAX_BYTES {
            break;
        }
        jobs.remove(0);
    }
    save(path, &jobs)?;
    Ok(job)
}

/// Marks a job's last action as undone.
pub fn mark_undone(path: &Path, id: u64) -> Result<EchoJob, String> {
    let mut jobs = load(path);
    let job = jobs
        .iter_mut()
        .find(|job| job.id == id)
        .ok_or_else(|| "No Echo job with that id.".to_string())?;
    job.undone = true;
    let updated = job.clone();
    save(path, &jobs)?;
    Ok(updated)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn job(at_ms: u64, title: &str) -> EchoJob {
        EchoJob {
            id: 0,
            task_id: 7,
            title: title.to_string(),
            at_ms,
            actions: vec!["Clicked \"Save\"".into(), "Typed \"hello\"".into()],
            undo: "available".into(),
            undo_note: "This clears the typed text.".into(),
            undone: false,
        }
    }

    #[test]
    fn recording_into_a_full_log_keeps_the_newest_job_and_its_undo() {
        let dir = tempfile::tempdir().unwrap();
        let path = jobs_path(&dir.path().join("settings.json"));
        let old: Vec<EchoJob> = (1..=10)
            .map(|n| job(1_000 + n, &format!("Old job {n} {}", "x".repeat(4_000))))
            .collect();
        std::fs::write(&path, serde_json::to_vec_pretty(&old).unwrap()).unwrap();
        assert!(std::fs::metadata(&path).unwrap().len() as usize > MAX_BYTES);
        let newest = record(&path, job(2_000, "Newest job")).unwrap();
        let jobs = load(&path);
        assert!(!jobs.is_empty() && jobs.len() <= MAX_JOBS, "{}", jobs.len());
        assert!(!jobs.iter().any(|job| job.title == format!("Old job 1 {}", "x".repeat(4_000))));
        let last = jobs.last().unwrap();
        assert_eq!(last.title, "Newest job", "{last:?}");
        assert_eq!(last.id, newest.id);
        assert!(std::fs::metadata(&path).unwrap().len() as usize <= MAX_BYTES);
        let marked = mark_undone(&path, newest.id).unwrap();
        assert!(marked.undone);
    }

    #[test]
    fn recorded_jobs_stay_capped_in_count_and_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let path = jobs_path(&dir.path().join("settings.json"));
        assert_eq!(path, dir.path().join("echo-jobs.json"));
        assert!(load(&path).is_empty());
        for n in 1..=15u64 {
            let huge = format!("Job {n} {}", "very long title ".repeat(40));
            let mut new = job(1_000 + n, &huge);
            new.actions = vec!["Typed \"long text\"".repeat(30); 10];
            new.undo_note = "note ".repeat(100);
            record(&path, new).unwrap();
            let bytes = std::fs::metadata(&path).unwrap().len() as usize;
            assert!(bytes <= MAX_BYTES, "log is {bytes} bytes");
        }
        let jobs = load(&path);
        assert_eq!(jobs.len(), MAX_JOBS);
        assert_eq!(jobs.last().unwrap().task_id, 7);
        assert!(jobs.last().unwrap().title.starts_with("Job 15"), "{:?}", jobs.last());
        assert!(jobs.windows(2).all(|pair| pair[0].id < pair[1].id));
        for job in &jobs {
            assert!(job.actions.len() <= MAX_ACTIONS);
            assert!(job.title.chars().count() <= MAX_TITLE_CHARS);
        }
    }

    #[test]
    fn damaged_log_is_empty_and_undo_marks_the_job() {
        let dir = tempfile::tempdir().unwrap();
        let path = jobs_path(&dir.path().join("settings.json"));
        std::fs::write(&path, "{not json").unwrap();
        assert!(load(&path).is_empty());
        let first = record(&path, job(10, "First")).unwrap();
        let second = record(&path, job(20, "Second")).unwrap();
        assert!(second.id > first.id);
        let marked = mark_undone(&path, first.id).unwrap();
        assert!(marked.undone);
        let jobs = load(&path);
        assert!(jobs[0].undone);
        assert!(!jobs[1].undone);
        assert!(mark_undone(&path, 999).is_err());
    }
}
