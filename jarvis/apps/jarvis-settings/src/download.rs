//! Engine and model downloads: stream, verify, unpack (engines only), remove
//! broken files, retry.
//!
//! The HTTP transfer is behind [`DownloadClient`] so tests can use a local
//! server or a fake, and no test needs GitHub or Hugging Face.

use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::catalog::{self, EngineChoice, ModelChoice};
use crate::storage::{disk_space, human_bytes};

/// Extra space kept free so a full disk does not break other programs.
pub const RESERVE_BYTES: u64 = 256 * 1024 * 1024;

/// The file types Jarvis can unpack. Anything else (AppImage, `.exe`) is kept
/// as a single file.
pub fn is_archive(asset_name: &str) -> bool {
    let lower = asset_name.to_ascii_lowercase();
    lower.ends_with(".zip") || lower.ends_with(".tar.gz") || lower.ends_with(".tgz")
}

/// What a download installs: an engine package, or one model file.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum DownloadKind {
    #[default]
    Engine,
    Model,
    Speech,
}

impl DownloadKind {
    pub fn source(self) -> &'static str {
        match self {
            DownloadKind::Engine => "GitHub release",
            DownloadKind::Model | DownloadKind::Speech => "Hugging Face",
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct DownloadRequest {
    /// Job key part: the engine id, or the model id for model downloads.
    pub engine_id: String,
    #[serde(default)]
    pub kind: DownloadKind,
    pub tag: String,
    pub asset_name: String,
    pub url: String,
    pub size: u64,
    pub digest: Option<String>,
}

impl DownloadRequest {
    /// Builds a model download for the model's default quant.
    pub fn for_model(model_id: &str) -> Result<Self, String> {
        Self::for_model_quant(model_id, None)
    }

    /// Builds a speech model download from the pinned link in the speech list.
    pub fn for_speech_model(model_id: &str) -> Result<Self, String> {
        let choice = catalog::speech_model(model_id)
            .ok_or_else(|| format!("Unknown speech model: {model_id}"))?;
        if choice.included || choice.url.is_empty() {
            return Err(format!("{} comes with JARVIS and has no download.", choice.name));
        }
        Ok(Self {
            engine_id: choice.id.to_string(),
            kind: DownloadKind::Speech,
            tag: "Hugging Face".to_string(),
            asset_name: choice.file.to_string(),
            url: choice.url.to_string(),
            size: choice.size_bytes,
            digest: choice.sha256.map(|sha| format!("sha256:{sha}")),
        })
    }

    /// Builds a model download from the catalog's verified link. When `quant`
    /// is `None` or empty the model's default quant is used; an unknown quant
    /// is refused instead of silently downloading another file.
    pub fn for_model_quant(model_id: &str, quant: Option<&str>) -> Result<Self, String> {
        let choice = catalog::model(model_id)
            .ok_or_else(|| format!("Unknown model: {model_id}"))?;
        let quant = match quant.map(str::trim).filter(|name| !name.is_empty()) {
            Some(name) => choice
                .quant(name)
                .ok_or_else(|| format!("{} has no {} quant.", choice.name, name))?,
            None => choice.default_quant(),
        };
        Ok(Self {
            engine_id: choice.id.to_string(),
            kind: DownloadKind::Model,
            tag: "Hugging Face".to_string(),
            asset_name: quant.file.to_string(),
            url: quant.url.to_string(),
            size: quant.size_bytes,
            digest: quant.sha256.map(|sha| format!("sha256:{sha}")),
        })
    }
}

/// Why a transfer stopped so the manager can distinguish cancel, an HTTP
/// server that ignored a Range request, and an ordinary network failure.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FetchError {
    Cancelled,
    ResumeNotSupported,
    Failed(String),
}

fn is_disk_full_text(text: &str) -> bool {
    let text = text.to_ascii_lowercase();
    text.contains("no space left")
        || text.contains("not enough space")
        || text.contains("disk full")
        || text.contains("disk is full")
        || text.contains("error_disk_full")
        || text.contains("os error 28")
        || text.contains("os error 112")
}

fn is_disk_full_error(error: &io::Error) -> bool {
    // 28 is ENOSPC on Unix; 112 is ERROR_DISK_FULL on Windows.
    matches!(error.raw_os_error(), Some(28) | Some(112)) || is_disk_full_text(&error.to_string())
}

fn write_failed(error: io::Error) -> FetchError {
    if is_disk_full_error(&error) {
        FetchError::Failed("the disk is full.".to_string())
    } else {
        FetchError::Failed(format!("could not write the file: {error}"))
    }
}

/// Tar errors show only a path in Display and keep the real I/O error as their
/// source, so walk the full error chain for the disk-full cause.
fn is_disk_full_chain(error: &(dyn std::error::Error + 'static)) -> bool {
    let mut current: Option<&(dyn std::error::Error + 'static)> = Some(error);
    while let Some(error) = current {
        if let Some(io) = error.downcast_ref::<io::Error>() {
            if is_disk_full_error(io) {
                return true;
            }
        }
        if is_disk_full_text(&error.to_string()) {
            return true;
        }
        current = error.source();
    }
    false
}

/// Unpacking can also run out of space. Tar and zip errors wrap the real I/O
/// error, so keep the plain disk-full words instead of calling it a bad archive.
fn archive_unpack_error(action: &str, error: &(dyn std::error::Error + 'static)) -> String {
    if is_disk_full_chain(error) {
        "the disk is full.".to_string()
    } else {
        format!("{action}: {error}")
    }
}

fn part_path_for(downloads: &Path, request: &DownloadRequest) -> PathBuf {
    let safe_asset = catalog::safe_component(&request.asset_name);
    let id = catalog::safe_component(&request.engine_id);
    match request.kind {
        DownloadKind::Engine => downloads.join(format!("{id}-{safe_asset}.part")),
        DownloadKind::Model => downloads.join(format!("model-{id}-{safe_asset}.part")),
        DownloadKind::Speech => downloads.join(format!("speech-{id}-{safe_asset}.part")),
    }
}

/// Free bytes needed before a download starts. A kept partial file counts
/// toward the total, so Retry can resume on a disk that is still nearly full.
fn download_bytes_needed(size: u64, existing_partial: u64) -> u64 {
    size.saturating_sub(existing_partial)
        .saturating_add(RESERVE_BYTES)
}

pub trait DownloadClient: Send + Sync {
    /// Streams `url` into `sink`, calling `progress(bytes_so_far, total)`,
    /// and returns the number of bytes received.
    fn fetch(
        &self,
        url: &str,
        expected_size: Option<u64>,
        sink: &mut dyn Write,
        progress: &mut dyn FnMut(u64, Option<u64>),
    ) -> Result<u64, String>;

    /// Resumes from `offset` when possible and stops promptly when `cancel`
    /// is set. The default keeps simple test clients working; clients that
    /// cannot resume return `ResumeNotSupported`.
    fn fetch_resume(
        &self,
        url: &str,
        expected_size: Option<u64>,
        offset: u64,
        sink: &mut dyn Write,
        progress: &mut dyn FnMut(u64, Option<u64>),
        cancel: &AtomicBool,
    ) -> Result<u64, FetchError> {
        if cancel.load(Ordering::SeqCst) {
            return Err(FetchError::Cancelled);
        }
        if offset > 0 {
            return Err(FetchError::ResumeNotSupported);
        }
        self.fetch(url, expected_size, sink, progress)
            .map_err(FetchError::Failed)
    }
}

/// Real HTTP downloads with ureq. Redirects (GitHub release files redirect to
/// its object store) are followed by ureq.
pub struct UreqDownload {
    agent: ureq::Agent,
}

impl UreqDownload {
    pub fn new() -> Self {
        let agent = ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_secs(10))
            .timeout_read(Duration::from_secs(60))
            .timeout_write(Duration::from_secs(30))
            .build();
        Self { agent }
    }

    fn download(
        &self,
        url: &str,
        expected_size: Option<u64>,
        offset: u64,
        sink: &mut dyn Write,
        progress: &mut dyn FnMut(u64, Option<u64>),
        cancel: &AtomicBool,
    ) -> Result<u64, FetchError> {
        if cancel.load(Ordering::SeqCst) {
            return Err(FetchError::Cancelled);
        }
        let mut request = self.agent.get(url).set("User-Agent", concat!("jarvis-settings/", env!("CARGO_PKG_VERSION")));
        if offset > 0 {
            request = request.set("Range", &format!("bytes={offset}-"));
        }
        let response = request.call().map_err(|error| match error {
            ureq::Error::Status(code, _) if offset > 0 && (code == 416 || code == 200) => {
                FetchError::ResumeNotSupported
            }
            ureq::Error::Status(code, _) => {
                FetchError::Failed(format!("the server answered HTTP {code}"))
            }
            other => FetchError::Failed(format!("network error: {other}")),
        })?;
        if offset > 0 && response.status() != 206 {
            return Err(FetchError::ResumeNotSupported);
        }
        let content_length = response
            .header("Content-Length")
            .and_then(|value| value.trim().parse::<u64>().ok());
        let total = content_length
            .map(|length| length.saturating_add(offset))
            .or(expected_size);
        let expected_this_reply = content_length.or_else(|| {
            expected_size.map(|size| size.saturating_sub(offset))
        });
        let mut reader = response.into_reader();
        let mut buffer = vec![0u8; 64 * 1024];
        let mut done = 0u64;
        loop {
            if cancel.load(Ordering::SeqCst) {
                return Err(FetchError::Cancelled);
            }
            let read = reader.read(&mut buffer).map_err(|error| {
                FetchError::Failed(format!(
                    "connection lost after {}: {error}",
                    human_bytes(offset.saturating_add(done))
                ))
            })?;
            if read == 0 {
                break;
            }
            if cancel.load(Ordering::SeqCst) {
                return Err(FetchError::Cancelled);
            }
            sink.write_all(&buffer[..read]).map_err(|error| {
                if error.kind() == io::ErrorKind::Interrupted {
                    FetchError::Cancelled
                } else {
                    write_failed(error)
                }
            })?;
            done = done.saturating_add(read as u64);
            progress(offset.saturating_add(done), total);
        }
        if let Some(expected) = expected_this_reply {
            if done < expected {
                return Err(FetchError::Failed(format!(
                    "connection closed after {} of {}",
                    human_bytes(offset.saturating_add(done)),
                    human_bytes(offset.saturating_add(expected))
                )));
            }
        }
        Ok(done)
    }
}

impl Default for UreqDownload {
    fn default() -> Self {
        Self::new()
    }
}

impl DownloadClient for UreqDownload {
    fn fetch(
        &self,
        url: &str,
        expected_size: Option<u64>,
        sink: &mut dyn Write,
        progress: &mut dyn FnMut(u64, Option<u64>),
    ) -> Result<u64, String> {
        let never = AtomicBool::new(false);
        self.download(url, expected_size, 0, sink, progress, &never)
            .map_err(|error| match error {
                FetchError::Failed(message) => message,
                FetchError::Cancelled => "download cancelled".to_string(),
                FetchError::ResumeNotSupported => "the server did not accept resume".to_string(),
            })
    }

    fn fetch_resume(
        &self,
        url: &str,
        expected_size: Option<u64>,
        offset: u64,
        sink: &mut dyn Write,
        progress: &mut dyn FnMut(u64, Option<u64>),
        cancel: &AtomicBool,
    ) -> Result<u64, FetchError> {
        self.download(url, expected_size, offset, sink, progress, cancel)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DownloadJob {
    pub engine_id: String,
    #[serde(default)]
    pub kind: DownloadKind,
    pub engine_name: String,
    pub tag: String,
    pub asset_name: String,
    pub url: String,
    pub digest: Option<String>,
    pub size: u64,
    /// `downloading`, `verifying`, `extracting`, `cancelling`, `cancelled`,
    /// `done` or `error`.
    pub phase: String,
    pub bytes: u64,
    pub total: u64,
    pub percent: f64,
    pub message: String,
    /// True when Jarvis removed the partial or broken file after a failure.
    pub broken_file_removed: bool,
    pub can_retry: bool,
    pub install_path: Option<PathBuf>,
}

impl DownloadJob {
    pub fn active(&self) -> bool {
        matches!(
            self.phase.as_str(),
            "downloading" | "verifying" | "extracting" | "cancelling"
        )
    }
}

pub struct DownloadManager {
    models_dir: Mutex<PathBuf>,
    client: Arc<dyn DownloadClient>,
    jobs: Mutex<HashMap<String, DownloadJob>>,
    cancel_flags: Mutex<HashMap<String, Arc<AtomicBool>>>,
}

impl DownloadManager {
    pub fn new(models_dir: PathBuf) -> Self {
        Self::with_client(models_dir, Arc::new(UreqDownload::new()))
    }

    pub fn with_client(models_dir: PathBuf, client: Arc<dyn DownloadClient>) -> Self {
        Self {
            models_dir: Mutex::new(models_dir),
            client,
            jobs: Mutex::new(HashMap::new()),
            cancel_flags: Mutex::new(HashMap::new()),
        }
    }

    pub fn models_dir(&self) -> PathBuf {
        self.models_dir.lock().unwrap().clone()
    }

    /// Uses a new models folder for later downloads. Running downloads keep
    /// the folder they started in.
    pub fn set_models_dir(&self, dir: PathBuf) {
        *self.models_dir.lock().unwrap() = dir;
    }

    pub fn job(&self, engine_id: &str) -> Option<DownloadJob> {
        self.jobs.lock().unwrap().get(engine_id).cloned()
    }

    #[cfg(test)]
    pub(crate) fn mark_done_for_test(&self, job: DownloadJob) {
        let key = Self::job_key(job.kind, &job.engine_id);
        self.jobs.lock().unwrap().insert(key, job);
    }

    pub fn jobs(&self) -> Vec<DownloadJob> {
        let mut jobs: Vec<DownloadJob> = self.jobs.lock().unwrap().values().cloned().collect();
        jobs.sort_by(|a, b| a.engine_id.cmp(&b.engine_id));
        jobs
    }

    /// Job key for a request: `model:<id>` for model files, else the engine id.
    pub fn job_key(kind: DownloadKind, id: &str) -> String {
        match kind {
            DownloadKind::Engine => id.to_string(),
            DownloadKind::Model => format!("model:{id}"),
            DownloadKind::Speech => format!("speech:{id}"),
        }
    }

    pub fn model_job(&self, model_id: &str) -> Option<DownloadJob> {
        self.job(&Self::job_key(DownloadKind::Model, model_id))
    }

    pub fn speech_job(&self, model_id: &str) -> Option<DownloadJob> {
        self.job(&Self::job_key(DownloadKind::Speech, model_id))
    }

    pub fn model_jobs(&self) -> Vec<DownloadJob> {
        let mut jobs: Vec<DownloadJob> = self
            .jobs
            .lock()
            .unwrap()
            .values()
            .filter(|job| job.kind == DownloadKind::Model)
            .cloned()
            .collect();
        jobs.sort_by(|a, b| a.engine_id.cmp(&b.engine_id));
        jobs
    }

    pub fn has_active(&self) -> bool {
        self.jobs.lock().unwrap().values().any(DownloadJob::active)
    }

    fn update_phase(&self, engine_id: &str, phase: &str, message: &str) {
        let mut jobs = self.jobs.lock().unwrap();
        if let Some(job) = jobs.get_mut(engine_id) {
            job.phase = phase.to_string();
            job.message = message.to_string();
        }
    }

    fn update_progress(&self, engine_id: &str, done: u64, total: Option<u64>, expected: u64) {
        let mut jobs = self.jobs.lock().unwrap();
        if let Some(job) = jobs.get_mut(engine_id) {
            if job.phase == "downloading" {
                job.bytes = done;
                job.total = total.unwrap_or(expected).max(expected);
                job.percent = if expected > 0 {
                    ((done as f64 / expected as f64) * 100.0).clamp(0.0, 99.0)
                } else {
                    0.0
                };
            }
        }
    }

    /// Starts a download in the background. Fails fast when the same file is
    /// already downloading or when the disk does not have enough free space.
    pub fn start(self: &Arc<Self>, request: DownloadRequest) -> Result<DownloadJob, String> {
        let display_name = match request.kind {
            DownloadKind::Engine => catalog::engine(&request.engine_id)
                .ok_or_else(|| format!("Unknown engine: {}", request.engine_id))?
                .name
                .to_string(),
            DownloadKind::Model => catalog::model(&request.engine_id)
                .ok_or_else(|| format!("Unknown model: {}", request.engine_id))?
                .name
                .to_string(),
            DownloadKind::Speech => catalog::speech_model(&request.engine_id)
                .ok_or_else(|| format!("Unknown speech model: {}", request.engine_id))?
                .name
                .to_string(),
        };
        if request.size == 0 {
            return Err("The download has no listed size; refusing to download it.".to_string());
        }
        if !(request.url.starts_with("https://") || request.url.starts_with("http://127.0.0.1")) {
            return Err("Refusing to download from an address that is not HTTPS.".to_string());
        }
        let models_dir = self.models_dir();
        let free = disk_space(&models_dir).map(|(free, _)| free).unwrap_or(0);
        let part_path = part_path_for(&models_dir.join("downloads"), &request);
        let existing_partial = fs::metadata(&part_path)
            .ok()
            .filter(|meta| meta.is_file() && meta.len() < request.size)
            .map(|meta| meta.len())
            .unwrap_or(0);
        let needed = download_bytes_needed(request.size, existing_partial);
        if free < needed {
            let size_text = if existing_partial > 0 {
                format!(
                    "{} ({} still to download)",
                    human_bytes(request.size),
                    human_bytes(request.size - existing_partial)
                )
            } else {
                human_bytes(request.size)
            };
            return Err(format!(
                "Not enough free disk space: {} needs {} plus a {} reserve, but only {} is free.",
                display_name,
                size_text,
                human_bytes(RESERVE_BYTES),
                human_bytes(free)
            ));
        }
        let key = Self::job_key(request.kind, &request.engine_id);
        let mut jobs = self.jobs.lock().unwrap();
        if let Some(existing) = jobs.get(&key) {
            if existing.active() {
                return Err(format!("{} is already downloading.", existing.engine_name));
            }
        }
        let job = DownloadJob {
            engine_id: request.engine_id.clone(),
            kind: request.kind,
            engine_name: display_name,
            tag: request.tag.clone(),
            asset_name: request.asset_name.clone(),
            url: request.url.clone(),
            digest: request.digest.clone(),
            size: request.size,
            phase: "downloading".to_string(),
            bytes: 0,
            total: request.size,
            percent: 0.0,
            message: format!(
                "Starting download of {} ({}).",
                request.asset_name,
                human_bytes(request.size)
            ),
            broken_file_removed: false,
            can_retry: false,
            install_path: None,
        };
        let key = Self::job_key(request.kind, &request.engine_id);
        let cancel = Arc::new(AtomicBool::new(false));
        self.cancel_flags
            .lock()
            .unwrap()
            .insert(key.clone(), Arc::clone(&cancel));
        jobs.insert(key, job.clone());
        drop(jobs);
        let manager = Arc::clone(self);
        std::thread::spawn(move || manager.run(request, models_dir, cancel));
        Ok(job)
    }

    /// Asks every running download to stop. Returns the jobs it touched.
    /// Used when first-run setup is cancelled halfway.
    pub fn cancel_active(&self) -> Vec<DownloadJob> {
        let keys: Vec<String> = self
            .jobs
            .lock()
            .unwrap()
            .values()
            .filter(|job| job.active())
            .map(|job| Self::job_key(job.kind, &job.engine_id))
            .collect();
        let mut touched = Vec::new();
        for key in keys {
            if let Ok(job) = self.cancel(&key) {
                touched.push(job);
            }
        }
        touched
    }

    /// Asks a running download to stop. Safe to call when it already finished
    /// or was cancelled; it returns the current job.
    pub fn cancel(&self, key: &str) -> Result<DownloadJob, String> {
        let flag = self.cancel_flags.lock().unwrap().get(key).cloned();
        let mut jobs = self.jobs.lock().unwrap();
        let Some(job) = jobs.get_mut(key) else {
            return Err("No download is running for that item.".to_string());
        };
        if !job.active() {
            return Ok(job.clone());
        }
        let Some(flag) = flag else {
            return Err("No download is running for that item.".to_string());
        };
        flag.store(true, Ordering::SeqCst);
        if job.phase == "downloading" || job.phase == "verifying" || job.phase == "extracting" {
            job.phase = "cancelling".to_string();
            job.message = "Cancelling download…".to_string();
        }
        Ok(job.clone())
    }

    fn run(self: Arc<Self>, request: DownloadRequest, models_dir: PathBuf, cancel: Arc<AtomicBool>) {
        let key = Self::job_key(request.kind, &request.engine_id);
        let display_name = self
            .jobs
            .lock()
            .unwrap()
            .get(&key)
            .map(|job| job.engine_name.clone())
            .unwrap_or_else(|| request.engine_id.clone());
        let outcome = self.attempt(&request, &models_dir, &cancel);
        match outcome {
            Ok((install_path, note)) => {
                let mut jobs = self.jobs.lock().unwrap();
                if let Some(job) = jobs.get_mut(&key) {
                    job.phase = "done".to_string();
                    job.bytes = request.size;
                    job.total = request.size;
                    job.percent = 100.0;
                    job.message = match request.kind {
                        DownloadKind::Engine => format!(
                            "Installed {} {}. {note}",
                            display_name, request.tag
                        ),
                        DownloadKind::Model | DownloadKind::Speech => format!(
                            "Downloaded {} to {}. {note}",
                            display_name,
                            install_path.display()
                        ),
                    };
                    job.install_path = Some(install_path);
                    job.can_retry = false;
                    job.broken_file_removed = false;
                }
            }
            Err(error) => {
                let cancelled = error.cancelled || cancel.load(Ordering::SeqCst);
                let mut jobs = self.jobs.lock().unwrap();
                if let Some(job) = jobs.get_mut(&key) {
                    if cancelled {
                        job.phase = "cancelled".to_string();
                        job.message = if error.removed_partial {
                            "Download cancelled. The partial file was removed.".to_string()
                        } else {
                            "Download cancelled.".to_string()
                        };
                        job.bytes = 0;
                        job.percent = 0.0;
                        job.install_path = None;
                        job.can_retry = true;
                        job.broken_file_removed = error.removed_partial;
                    } else {
                        job.phase = "error".to_string();
                        job.message = error.message;
                        job.can_retry = true;
                        job.broken_file_removed = error.removed_partial;
                    }
                }
            }
        }
        self.cancel_flags.lock().unwrap().remove(&key);
    }

    fn attempt(
        &self,
        request: &DownloadRequest,
        models_dir: &Path,
        cancel: &AtomicBool,
    ) -> Result<(PathBuf, String), AttemptError> {
        let engine = match request.kind {
            DownloadKind::Engine => Some(
                catalog::engine(&request.engine_id).ok_or_else(|| {
                    AttemptError::new(format!("Unknown engine: {}", request.engine_id))
                })?,
            ),
            DownloadKind::Model | DownloadKind::Speech => None,
        };
        let downloads = models_dir.join("downloads");
        fs::create_dir_all(&downloads).map_err(|error| {
            AttemptError::new(format!(
                "Cannot create the downloads folder {}: {error}",
                downloads.display()
            ))
        })?;
        let safe_asset = catalog::safe_component(&request.asset_name);
        let safe_tag = catalog::safe_component(&request.tag);
        let id = catalog::safe_component(&request.engine_id);
        let part_path = part_path_for(&downloads, request);
        let staging = match request.kind {
            DownloadKind::Engine => downloads.join(format!("staging-{id}-{safe_tag}")),
            DownloadKind::Model => downloads.join(format!("staging-model-{id}-{safe_tag}")),
            DownloadKind::Speech => downloads.join(format!("staging-speech-{id}-{safe_tag}")),
        };
        let _ = fs::remove_dir_all(&staging);
        match self.attempt_inner(
            request,
            engine,
            models_dir,
            &part_path,
            &staging,
            &safe_asset,
            &safe_tag,
            cancel,
        ) {
            Ok(done) => Ok(done),
            Err(mut error) => {
                if error.cancelled || cancel.load(Ordering::SeqCst) {
                    let had_partial = part_path.exists() || staging.exists();
                    let _ = fs::remove_file(&part_path);
                    let _ = fs::remove_dir_all(&staging);
                    error.cancelled = true;
                    error.keep_partial = false;
                    error.removed_partial = had_partial;
                    error.message = if had_partial {
                        "Download cancelled. The partial file was removed.".to_string()
                    } else {
                        "Download cancelled.".to_string()
                    };
                    return Err(error);
                }
                if error.keep_partial {
                    let kept = fs::metadata(&part_path).map(|meta| meta.len()).unwrap_or(0);
                    if kept > 0 && kept <= request.size {
                        error.removed_partial = false;
                        if !error.message.contains("was kept") {
                            if kept == request.size {
                                error.message.push_str(
                                    " The downloaded file was kept. Press Retry to use it without downloading it again.",
                                );
                            } else {
                                error.message.push_str(&format!(
                                    " The partial file ({} of {}) was kept. Press Retry to resume.",
                                    human_bytes(kept),
                                    human_bytes(request.size)
                                ));
                            }
                        }
                        return Err(error);
                    }
                }
                let had_partial = part_path.exists() || staging.exists();
                let _ = fs::remove_file(&part_path);
                let _ = fs::remove_dir_all(&staging);
                if had_partial {
                    error.removed_partial = true;
                    error.message.push_str(" The partial or broken file was removed.");
                }
                Err(error)
            }
        }
    }

    fn attempt_inner(
        &self,
        request: &DownloadRequest,
        engine: Option<&'static EngineChoice>,
        models_dir: &Path,
        part_path: &Path,
        staging: &Path,
        safe_asset: &str,
        safe_tag: &str,
        cancel: &AtomicBool,
    ) -> Result<(PathBuf, String), AttemptError> {
        let source = request.kind.source();
        let key = Self::job_key(request.kind, &request.engine_id);
        let expected_digest = parse_digest(&request.digest, source).map_err(AttemptError::new)?;
        self.update_phase(
            &key,
            "downloading",
            &format!(
                "Downloading {} ({}).",
                request.asset_name,
                human_bytes(request.size)
            ),
        );
        let mut offset = match fs::metadata(part_path) {
            Ok(meta) if meta.is_file() && meta.len() > 0 && meta.len() <= request.size => meta.len(),
            Ok(meta) if meta.is_file() && meta.len() > request.size => {
                let _ = fs::remove_file(part_path);
                0
            }
            _ => 0,
        };
        // A complete partial can be left by a stop during unpack or while a
        // model is replaced, or by an app killed at the last byte. Check its
        // digest and use it again instead of downloading the whole file twice.
        let mut complete_digest = None;
        if offset == request.size && offset > 0 {
            let digest = hash_file(part_path).map_err(AttemptError::new)?;
            if expected_digest
                .as_deref()
                .is_some_and(|expected| expected != digest)
            {
                let _ = fs::remove_file(part_path);
                offset = 0;
            } else {
                complete_digest = Some(digest);
            }
        }
        if offset > 0 && complete_digest.is_none() {
            self.update_phase(
                &key,
                "downloading",
                &format!(
                    "Resuming {} from {} of {}.",
                    request.asset_name,
                    human_bytes(offset),
                    human_bytes(request.size)
                ),
            );
        }
        let digest_hex = if let Some(digest) = complete_digest {
            digest
        } else {
            let (_, digest_hex) = loop {
            if cancel.load(Ordering::SeqCst) {
                return Err(AttemptError::cancelled());
            }
            let (file, hasher) = if offset > 0 {
                let mut hasher = Sha256::new();
                let mut existing = File::open(part_path).map_err(|error| {
                    AttemptError::new(format!("Cannot open {}: {error}", part_path.display()))
                })?;
                let mut buffer = vec![0u8; 64 * 1024];
                let mut checked = 0u64;
                loop {
                    let read = existing.read(&mut buffer).map_err(|error| {
                        AttemptError::new(format!("Cannot read {}: {error}", part_path.display()))
                    })?;
                    if read == 0 {
                        break;
                    }
                    checked = checked.saturating_add(read as u64);
                    hasher.update(&buffer[..read]);
                }
                if checked != offset {
                    let _ = fs::remove_file(part_path);
                    offset = 0;
                    let file = File::create(part_path).map_err(|error| {
                        AttemptError::new(format!("Cannot create {}: {error}", part_path.display()))
                    })?;
                    (file, Sha256::new())
                } else {
                    let file = OpenOptions::new().append(true).open(part_path).map_err(|error| {
                        AttemptError::new(format!("Cannot open {} to resume: {error}", part_path.display()))
                    })?;
                    (file, hasher)
                }
            } else {
                let file = File::create(part_path).map_err(|error| {
                    AttemptError::new(format!("Cannot create {}: {error}", part_path.display()))
                })?;
                (file, Sha256::new())
            };
            let mut writer = HashWriter {
                file,
                hasher,
                written: offset,
            };
            let result = {
                let mut progress = |done: u64, total: Option<u64>| {
                    self.update_progress(&key, done, total, request.size);
                };
                self.client.fetch_resume(
                    &request.url,
                    Some(request.size),
                    offset,
                    &mut writer,
                    &mut progress,
                    cancel,
                )
            };
            let (written, digest_hex) = writer.finish();
            match result {
                Ok(fetched) => {
                    if cancel.load(Ordering::SeqCst) {
                        return Err(AttemptError::cancelled());
                    }
                    let received = offset.saturating_add(fetched);
                    if written != received || written != request.size {
                        if written > request.size {
                            let _ = fs::remove_file(part_path);
                        }
                        return Err(AttemptError::new(format!(
                            "Download incomplete: received {} bytes but {source} lists {} bytes.",
                            written.min(received),
                            request.size
                        )));
                    }
                    break (written, digest_hex);
                }
                Err(FetchError::ResumeNotSupported) if offset > 0 => {
                    let _ = fs::remove_file(part_path);
                    offset = 0;
                    self.update_phase(
                        &key,
                        "downloading",
                        &format!(
                            "The server did not accept resume; restarting {} from the start.",
                            request.asset_name
                        ),
                    );
                    continue;
                }
                Err(FetchError::ResumeNotSupported) => {
                    return Err(AttemptError::new(
                        "Download failed: this download client cannot resume downloads.",
                    ));
                }
                Err(FetchError::Cancelled) => return Err(AttemptError::cancelled()),
                Err(FetchError::Failed(message)) => {
                    if cancel.load(Ordering::SeqCst) {
                        return Err(AttemptError::cancelled());
                    }
                    let mut error = AttemptError::new(format!("Download failed: {message}"));
                    error.keep_partial = written > 0 && written < request.size;
                    return Err(error);
                }
            }
            };
            digest_hex
        };
        if cancel.load(Ordering::SeqCst) {
            return Err(AttemptError::cancelled());
        }
        self.update_phase(&key, "verifying", "Checking file size and SHA-256.");
        let origin = match request.kind {
            DownloadKind::Engine => "the GitHub release",
            DownloadKind::Model | DownloadKind::Speech => "Hugging Face",
        };
        let note = match &expected_digest {
            Some(expected) => {
                if expected != &digest_hex {
                    return Err(AttemptError::new(format!(
                        "SHA-256 check failed: the file does not match {origin} (expected {expected}, got {digest_hex})."
                    )));
                }
                format!("Size and SHA-256 verified against {origin}.")
            }
            None => format!("Size verified ({source} gave no SHA-256 for this file)."),
        };
        if cancel.load(Ordering::SeqCst) {
            return Err(AttemptError::cancelled());
        }
        if matches!(request.kind, DownloadKind::Model | DownloadKind::Speech) {
            let speech = request.kind == DownloadKind::Speech;
            if speech {
                let _choice = catalog::speech_model(&request.engine_id).ok_or_else(|| {
                    AttemptError::new(format!("Unknown speech model: {}", request.engine_id))
                })?;
            } else {
                let _model: &'static ModelChoice = catalog::model(&request.engine_id).ok_or_else(
                    || AttemptError::new(format!("Unknown model: {}", request.engine_id)),
                )?;
            }
            let folder = if speech {
                models_dir.join("speech")
            } else {
                models_dir.to_path_buf()
            };
            self.update_phase(&key, "extracting", &format!("Saving {}.", request.asset_name));
            fs::create_dir_all(&folder).map_err(|error| {
                AttemptError::new(format!(
                    "Cannot create the models folder {}: {error}",
                    folder.display()
                ))
            })?;
            let dest = folder.join(safe_asset);
            // Never delete a working model before the verified replacement is
            // placed. On Unix rename replaces it atomically; on Windows a
            // locked file fails here and both the old model and the verified
            // partial are kept.
            move_entry(part_path, &dest).map_err(|error| {
                let mut failure = AttemptError::new(format!(
                    "Cannot replace {}: {error}. If an engine is using this model, stop it and press Retry.",
                    dest.display()
                ));
                // The file is verified; keep it so Retry places it without
                // downloading it again.
                failure.keep_partial = fs::metadata(part_path)
                    .map(|meta| meta.len() == request.size)
                    .unwrap_or(false);
                failure
            })?;
            return Ok((dest, note));
        }
        let engine = engine.ok_or_else(|| AttemptError::new("Missing engine information."))?;
        let engine_root = catalog::engine_root(models_dir, engine.id);
        let final_dir = engine_root.join(safe_tag);
        if is_archive(&request.asset_name) {
            self.update_phase(
                &key,
                "extracting",
                &format!(
                    "Unpacking {} and checking for {}.",
                    request.asset_name, engine.binary_names[0]
                ),
            );
            extract_archive(part_path, &request.asset_name, staging).map_err(|error| {
                let mut failure = AttemptError::new(format!(
                    "The downloaded archive could not be unpacked: {error}"
                ));
                // A full disk stops the unpack, not the download: keep the
                // verified archive so Retry unpacks it after space is freed.
                failure.keep_partial = error.contains("the disk is full.")
                    && fs::metadata(part_path)
                        .map(|meta| meta.len() == request.size)
                        .unwrap_or(false);
                failure
            })?;
            if cancel.load(Ordering::SeqCst) {
                return Err(AttemptError::cancelled());
            }
            if catalog::find_in_dir(staging, engine, models_dir, 5).is_none() {
                return Err(AttemptError::new(format!(
                    "The archive does not contain {}. It is not a usable {} package.",
                    engine.binary_names[0], engine.name
                )));
            }
            prepare_engine_root(&engine_root).map_err(|error| {
                AttemptError::new(format!("Cannot prepare {}: {error}", engine_root.display()))
            })?;
            move_entry(staging, &final_dir).map_err(|error| {
                let mut failure = AttemptError::new(format!(
                    "Cannot move the engine into {}: {error}",
                    final_dir.display()
                ));
                failure.keep_partial = fs::metadata(part_path)
                    .map(|meta| meta.len() == request.size)
                    .unwrap_or(false);
                failure
            })?;
            let _ = fs::remove_file(part_path);
            let _ = fs::remove_dir_all(staging);
            Ok((final_dir, note))
        } else {
            self.update_phase(
                &key,
                "extracting",
                &format!("Installing {}.", request.asset_name),
            );
            prepare_engine_root(&engine_root).map_err(|error| {
                AttemptError::new(format!("Cannot prepare {}: {error}", engine_root.display()))
            })?;
            fs::create_dir_all(&final_dir).map_err(|error| {
                AttemptError::new(format!(
                    "Cannot create {}: {error}",
                    final_dir.display()
                ))
            })?;
            let dest = final_dir.join(safe_asset);
            move_entry(part_path, &dest).map_err(|error| {
                let mut failure =
                    AttemptError::new(format!("Cannot place {}: {error}", dest.display()));
                failure.keep_partial = fs::metadata(part_path)
                    .map(|meta| meta.len() == request.size)
                    .unwrap_or(false);
                failure
            })?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(&dest, fs::Permissions::from_mode(0o755)).map_err(|error| {
                    AttemptError::new(format!(
                        "Cannot mark {} as runnable: {error}",
                        dest.display()
                    ))
                })?;
            }
            Ok((final_dir, note))
        }
    }
}

struct AttemptError {
    message: String,
    removed_partial: bool,
    keep_partial: bool,
    cancelled: bool,
}

impl AttemptError {
    fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            removed_partial: false,
            keep_partial: false,
            cancelled: false,
        }
    }

    fn cancelled() -> Self {
        let mut error = Self::new("Download cancelled.");
        error.cancelled = true;
        error
    }
}

struct HashWriter {
    file: File,
    hasher: Sha256,
    written: u64,
}

impl Write for HashWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let written = self.file.write(buf)?;
        self.hasher.update(&buf[..written]);
        self.written = self.written.saturating_add(written as u64);
        Ok(written)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}

impl HashWriter {
    fn finish(self) -> (u64, String) {
        let HashWriter {
            file,
            hasher,
            written,
        } = self;
        drop(file);
        let digest = hasher.finalize();
        (written, hex(&digest))
    }
}

/// SHA-256 of a file already on disk, in 64 KiB chunks.
fn hash_file(path: &Path) -> Result<String, String> {
    let mut file = File::open(path)
        .map_err(|error| format!("Cannot open {}: {error}", path.display()))?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; 64 * 1024];
    loop {
        let read = file
            .read(&mut buffer)
            .map_err(|error| format!("Cannot read {}: {error}", path.display()))?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(hex(&hasher.finalize()))
}

fn hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

/// Returns the lower-case SHA-256 hex digest when the source supplied one.
fn parse_digest(digest: &Option<String>, source: &str) -> Result<Option<String>, String> {
    let Some(raw) = digest else { return Ok(None) };
    let lower = raw.trim().to_ascii_lowercase();
    if let Some(hex_part) = lower.strip_prefix("sha256:") {
        if hex_part.len() == 64 && hex_part.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Ok(Some(hex_part.to_string()));
        }
        return Err(format!("{source} gave a malformed SHA-256 digest: {raw}"));
    }
    Err(format!(
        "{source} gave an unsupported digest ({raw}); Jarvis only checks SHA-256."
    ))
}

fn prepare_engine_root(root: &Path) -> io::Result<()> {
    fs::create_dir_all(root)?;
    for entry in fs::read_dir(root)? {
        let entry = entry?;
        let path = entry.path();
        if entry.file_type()?.is_dir() {
            fs::remove_dir_all(&path)?;
        } else {
            fs::remove_file(&path)?;
        }
    }
    Ok(())
}

fn move_entry(src: &Path, dest: &Path) -> io::Result<()> {
    if fs::rename(src, dest).is_ok() {
        return Ok(());
    }
    if src.is_dir() {
        copy_dir(src, dest)?;
        fs::remove_dir_all(src)
    } else {
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent)?;
        }
        // Windows cannot rename over an existing file. Remove only now, after
        // the verified file is ready; if the old file is locked this fails
        // with an error and leaves it in place.
        if dest.is_file() {
            fs::remove_file(dest)?;
        }
        match fs::rename(src, dest) {
            Ok(()) => Ok(()),
            Err(_) => {
                fs::copy(src, dest)?;
                fs::remove_file(src)
            }
        }
    }
}

fn copy_dir(src: &Path, dest: &Path) -> io::Result<()> {
    fs::create_dir_all(dest)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let from = entry.path();
        let to = dest.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_dir(&from, &to)?;
        } else {
            fs::copy(&from, &to)?;
        }
    }
    Ok(())
}

/// Unpacks a `.zip` or `.tar.gz` into `dest`. Unsafe paths are refused.
fn extract_archive(archive_path: &Path, asset_name: &str, dest: &Path) -> Result<(), String> {
    fs::create_dir_all(dest).map_err(|error| archive_unpack_error("cannot create staging folder", &error))?;
    let lower = asset_name.to_ascii_lowercase();
    if lower.ends_with(".zip") {
        let file = File::open(archive_path).map_err(|error| archive_unpack_error("cannot open archive", &error))?;
        let mut archive = zip::ZipArchive::new(io::BufReader::new(file))
            .map_err(|error| format!("not a valid zip archive: {error}"))?;
        for index in 0..archive.len() {
            let mut entry = archive
                .by_index(index)
                .map_err(|error| format!("cannot read zip entry {index}: {error}"))?;
            let entry_name = entry.name().to_string();
            let Some(rel) = entry.enclosed_name() else {
                return Err(format!("the archive contains an unsafe path: {entry_name}"));
            };
            let out = dest.join(rel);
            if entry.is_dir() {
                fs::create_dir_all(&out)
                    .map_err(|error| archive_unpack_error(&format!("cannot create {entry_name}"), &error))?;
                continue;
            }
            if let Some(parent) = out.parent() {
                fs::create_dir_all(parent)
                    .map_err(|error| archive_unpack_error(&format!("cannot create folder for {entry_name}"), &error))?;
            }
            let mut out_file = File::create(&out)
                .map_err(|error| archive_unpack_error(&format!("cannot write {entry_name}"), &error))?;
            io::copy(&mut entry, &mut out_file)
                .map_err(|error| archive_unpack_error(&format!("cannot unpack {entry_name}"), &error))?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                if let Some(mode) = entry.unix_mode() {
                    if mode & 0o111 != 0 {
                        let _ = fs::set_permissions(&out, fs::Permissions::from_mode(mode | 0o644));
                    }
                }
            }
        }
        Ok(())
    } else if lower.ends_with(".tar.gz") || lower.ends_with(".tgz") {
        let file = File::open(archive_path).map_err(|error| archive_unpack_error("cannot open archive", &error))?;
        let decoder = flate2::read::GzDecoder::new(file);
        let mut archive = tar::Archive::new(decoder);
        archive
            .unpack(dest)
            .map_err(|error| archive_unpack_error("not a valid .tar.gz archive", &error))?;
        Ok(())
    } else {
        Err("Jarvis can only unpack .zip and .tar.gz files".to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;
    use std::thread;
    use std::time::{Duration, Instant};

    fn sha256_hex(bytes: &[u8]) -> String {
        let mut hasher = Sha256::new();
        hasher.update(bytes);
        hex(&hasher.finalize())
    }

    #[test]
    fn disk_full_write_error_is_plain_and_partial_files_count_toward_the_precheck() {
        for code in [28, 112] {
            let error = io::Error::from_raw_os_error(code);
            assert!(is_disk_full_error(&error), "os error {code}");
            match write_failed(error) {
                FetchError::Failed(message) => assert_eq!(message, "the disk is full."),
                _ => panic!("expected a plain disk-full failure"),
            }
        }
        assert!(!is_disk_full_error(&io::Error::new(
            io::ErrorKind::PermissionDenied,
            "denied"
        )));
        assert_eq!(
            archive_unpack_error(
                "not a valid .tar.gz archive",
                &io::Error::from_raw_os_error(28)
            ),
            "the disk is full."
        );
        // An archive error can keep the ENOSPC only in its source chain and
        // show just "failed to unpack `x`" in Display, as tar does.
        #[derive(Debug)]
        struct Wrapped(io::Error);
        impl std::fmt::Display for Wrapped {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                write!(f, "failed to unpack `x`")
            }
        }
        impl std::error::Error for Wrapped {
            fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
                Some(&self.0)
            }
        }
        let wrapped = Wrapped(io::Error::from_raw_os_error(28));
        assert_eq!(
            archive_unpack_error("not a valid .tar.gz archive", &wrapped),
            "the disk is full."
        );
        assert_eq!(
            archive_unpack_error(
                "cannot write x",
                &io::Error::new(io::ErrorKind::PermissionDenied, "permission denied")
            ),
            "cannot write x: permission denied"
        );
        match write_failed(io::Error::new(io::ErrorKind::Other, "broken pipe")) {
            FetchError::Failed(message) => {
                assert!(message.contains("could not write the file: broken pipe"), "{message}")
            }
            _ => panic!("expected a write failure"),
        }
        assert_eq!(
            download_bytes_needed(397_000_000, 0),
            397_000_000 + RESERVE_BYTES
        );
        assert_eq!(
            download_bytes_needed(397_000_000, 186_000_000),
            211_000_000 + RESERVE_BYTES
        );
        assert_eq!(download_bytes_needed(397_000_000, 397_000_000), RESERVE_BYTES);
    }

    fn tar_gz(entry: &str, data: &[u8]) -> Vec<u8> {
        let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        {
            let mut builder = tar::Builder::new(&mut encoder);
            let mut header = tar::Header::new_gnu();
            header.set_size(data.len() as u64);
            header.set_mode(0o755);
            header.set_cksum();
            builder.append_data(&mut header, entry, data).unwrap();
            builder.finish().unwrap();
        }
        encoder.finish().unwrap()
    }

    /// Tiny local HTTP server that sends the same body `count` times.
    fn serve(body: Vec<u8>, count: usize) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        thread::spawn(move || {
            for _ in 0..count {
                let Ok((mut stream, _)) = listener.accept() else { break };
                let mut buffer = [0u8; 2048];
                let _ = stream.read(&mut buffer);
                let header = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\nContent-Type: application/octet-stream\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(header.as_bytes());
                let _ = stream.write_all(&body);
                let _ = stream.flush();
            }
        });
        format!("http://{addr}/download")
    }

    fn wait_finished(manager: &DownloadManager, engine_id: &str) -> DownloadJob {
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            let job = manager.job(engine_id).expect("job exists");
            if !job.active() {
                return job;
            }
            if Instant::now() > deadline {
                panic!("download did not finish: {job:?}");
            }
            thread::sleep(Duration::from_millis(15));
        }
    }

    fn request(url: &str, bytes: &[u8], digest: Option<String>) -> DownloadRequest {
        DownloadRequest {
            engine_id: "llama.cpp".to_string(),
            kind: DownloadKind::Engine,
            tag: "b1".to_string(),
            asset_name: "llama-b1-bin-ubuntu-x64.tar.gz".to_string(),
            url: url.to_string(),
            size: bytes.len() as u64,
            digest,
        }
    }

    fn model_request(url: &str, bytes: &[u8], digest: Option<String>) -> DownloadRequest {
        DownloadRequest {
            engine_id: "qwen3-0.6b".to_string(),
            kind: DownloadKind::Model,
            tag: "Hugging Face".to_string(),
            asset_name: "Qwen3-0.6B-Q4_K_M.gguf".to_string(),
            url: url.to_string(),
            size: bytes.len() as u64,
            digest,
        }
    }

    #[test]
    fn downloads_verifies_unpacks_and_installs_with_sha256() {
        let dir = tempfile::tempdir().unwrap();
        let models = dir.path().join("models");
        let archive = tar_gz("llama-server", b"#!/bin/sh\necho fake llama-server\n");
        let url = serve(archive.clone(), 1);
        let manager = Arc::new(DownloadManager::new(models.clone()));
        let req = request(&url, &archive, Some(format!("sha256:{}", sha256_hex(&archive))));
        let started = manager.start(req).unwrap();
        assert_eq!(started.phase, "downloading");
        let job = wait_finished(&manager, "llama.cpp");
        assert_eq!(job.phase, "done", "{}", job.message);
        assert_eq!(job.percent, 100.0);
        assert!(job.message.contains("Size and SHA-256 verified"), "{}", job.message);
        assert!(!job.broken_file_removed);
        let binary = models.join("engines/llama.cpp/b1/llama-server");
        assert!(binary.is_file());
        assert_eq!(job.install_path.as_deref(), Some(models.join("engines/llama.cpp/b1").as_path()));
        // The partial file was removed after a good install.
        assert!(!models.join("downloads/llama.cpp-llama-b1-bin-ubuntu-x64.tar.gz.part").exists());
        let installed = catalog::find_installed(catalog::engine("llama.cpp").unwrap(), &models, None);
        assert_eq!(installed.unwrap().version.as_deref(), Some("b1"));
    }

    #[test]
    fn bad_sha256_removes_the_broken_file_and_retry_succeeds() {
        let dir = tempfile::tempdir().unwrap();
        let models = dir.path().join("models");
        let archive = tar_gz("llama-server", b"#!/bin/sh\nexit 0\n");
        let url = serve(archive.clone(), 2);
        let manager = Arc::new(DownloadManager::new(models.clone()));
        let wrong = "0".repeat(64);
        let req = request(&url, &archive, Some(format!("sha256:{wrong}")));
        manager.start(req).unwrap();
        let job = wait_finished(&manager, "llama.cpp");
        assert_eq!(job.phase, "error");
        assert!(job.can_retry);
        assert!(job.broken_file_removed);
        assert!(job.message.contains("SHA-256 check failed"), "{}", job.message);
        assert!(job.message.contains("was removed"), "{}", job.message);
        assert!(!models.join("downloads/llama.cpp-llama-b1-bin-ubuntu-x64.tar.gz.part").exists());
        assert!(!models.join("engines/llama.cpp").exists());
        // Retry with the right digest.
        let good = request(&url, &archive, Some(format!("sha256:{}", sha256_hex(&archive))));
        manager.start(good).unwrap();
        let job = wait_finished(&manager, "llama.cpp");
        assert_eq!(job.phase, "done", "{}", job.message);
        assert!(models.join("engines/llama.cpp/b1/llama-server").is_file());
    }

    #[test]
    fn incomplete_download_is_removed() {
        let dir = tempfile::tempdir().unwrap();
        let models = dir.path().join("models");
        let archive = tar_gz("llama-server", b"data");
        let url = serve(archive.clone(), 1);
        let manager = Arc::new(DownloadManager::new(models.clone()));
        let mut req = request(&url, &archive, None);
        req.size += 100; // GitHub lists more bytes than arrive
        manager.start(req).unwrap();
        let job = wait_finished(&manager, "llama.cpp");
        assert_eq!(job.phase, "error");
        assert!(job.broken_file_removed);
        assert!(job.message.contains("Download incomplete"), "{}", job.message);
        assert!(!models.join("engines/llama.cpp").exists());
        let downloads = models.join("downloads");
        let leftovers: Vec<_> = fs::read_dir(&downloads).unwrap().flatten().collect();
        assert!(leftovers.is_empty(), "leftovers: {leftovers:?}");
    }

    #[test]
    fn archive_without_the_engine_binary_is_rejected_and_removed() {
        let dir = tempfile::tempdir().unwrap();
        let models = dir.path().join("models");
        let archive = tar_gz("readme.txt", b"nothing useful");
        let url = serve(archive.clone(), 1);
        let manager = Arc::new(DownloadManager::new(models.clone()));
        let req = request(&url, &archive, Some(format!("sha256:{}", sha256_hex(&archive))));
        manager.start(req).unwrap();
        let job = wait_finished(&manager, "llama.cpp");
        assert_eq!(job.phase, "error");
        assert!(job.broken_file_removed);
        assert!(job.message.contains("does not contain llama-server"), "{}", job.message);
        assert!(!models.join("engines/llama.cpp").exists());
    }

    #[test]
    fn rejects_unknown_engine_huge_size_and_non_https_urls() {
        let dir = tempfile::tempdir().unwrap();
        let models = dir.path().join("models");
        let manager = Arc::new(DownloadManager::new(models));
        let mut req = request("https://github.com/example/file.tar.gz", &[1u8; 10], None);
        req.engine_id = "no-such-engine".to_string();
        assert!(manager.start(req).unwrap_err().contains("Unknown engine"));
        let mut req = request("https://github.com/example/file.tar.gz", &[1u8; 10], None);
        req.size = u64::MAX / 2;
        let error = manager.start(req).unwrap_err();
        assert!(error.contains("Not enough free disk space"), "{error}");
        let req = request("ftp://example.com/file.tar.gz", &[1u8; 10], None);
        assert!(manager.start(req).unwrap_err().contains("not HTTPS"));
    }

    #[test]
    fn digest_parser_accepts_sha256_and_rejects_other_formats() {
        assert_eq!(parse_digest(&None, "GitHub release").unwrap(), None);
        let hex64 = "a".repeat(64);
        assert_eq!(
            parse_digest(&Some(format!("sha256:{hex64}")), "GitHub release").unwrap(),
            Some(hex64.clone())
        );
        assert!(parse_digest(&Some("md5:abc".to_string()), "GitHub release").is_err());
        assert!(parse_digest(&Some("sha256:xyz".to_string()), "GitHub release").is_err());
    }

    #[test]
    fn model_download_verifies_sha256_and_lands_in_the_models_folder() {
        let dir = tempfile::tempdir().unwrap();
        let models = dir.path().join("models");
        let bytes = b"GGUF fake model bytes".to_vec();
        let url = serve(bytes.clone(), 1);
        let manager = Arc::new(DownloadManager::new(models.clone()));
        let req = model_request(&url, &bytes, Some(format!("sha256:{}", sha256_hex(&bytes))));
        let started = manager.start(req).unwrap();
        assert_eq!(started.kind, DownloadKind::Model);
        assert_eq!(started.engine_name, "Qwen3 0.6B");
        let job = wait_finished(&manager, "model:qwen3-0.6b");
        assert_eq!(job.phase, "done", "{}", job.message);
        assert!(job.message.contains("Size and SHA-256 verified"), "{}", job.message);
        assert!(job.message.contains("verified against Hugging Face."), "{}", job.message);
        assert!(!job.message.contains("the Hugging Face"), "{}", job.message);
        let dest = models.join("Qwen3-0.6B-Q4_K_M.gguf");
        assert_eq!(job.install_path.as_deref(), Some(dest.as_path()));
        assert_eq!(fs::read(&dest).unwrap(), bytes);
        assert!(!models.join("engines").exists());
        assert!(manager.model_job("qwen3-0.6b").is_some());
        assert_eq!(manager.model_jobs().len(), 1);
        // A model download is not listed as an engine job.
        assert!(manager.job("qwen3-0.6b").is_none());
        let leftovers: Vec<_> = fs::read_dir(models.join("downloads")).unwrap().flatten().collect();
        assert!(leftovers.is_empty(), "leftovers: {leftovers:?}");
    }

    #[test]
    fn bad_model_digest_removes_the_partial_file_and_does_not_install() {
        let dir = tempfile::tempdir().unwrap();
        let models = dir.path().join("models");
        let bytes = b"corrupt model bytes".to_vec();
        let url = serve(bytes.clone(), 1);
        let manager = Arc::new(DownloadManager::new(models.clone()));
        let wrong = "0".repeat(64);
        let req = model_request(&url, &bytes, Some(format!("sha256:{wrong}")));
        manager.start(req).unwrap();
        let job = wait_finished(&manager, "model:qwen3-0.6b");
        assert_eq!(job.phase, "error");
        assert!(job.broken_file_removed);
        assert!(job.message.contains("SHA-256 check failed"), "{}", job.message);
        assert!(job.message.contains("does not match Hugging Face"), "{}", job.message);
        assert!(!job.message.contains("the Hugging Face"), "{}", job.message);
        assert!(!models.join("Qwen3-0.6B-Q4_K_M.gguf").exists());
        let leftovers: Vec<_> = fs::read_dir(models.join("downloads")).unwrap().flatten().collect();
        assert!(leftovers.is_empty(), "leftovers: {leftovers:?}");
    }

    #[test]
    fn catalog_model_requests_have_stable_links_and_reject_unknown_models() {
        let req = DownloadRequest::for_model("qwen3-0.6b").unwrap();
        assert_eq!(req.kind, DownloadKind::Model);
        assert!(req.url.starts_with("https://huggingface.co/unsloth/Qwen3-0.6B-GGUF/resolve/main/"));
        assert_eq!(req.size, 396_705_472);
        assert_eq!(
            req.digest.as_deref(),
            Some("sha256:ac2d97712095a558e31573f62f466a3f9d93990898b0ec79d7c974c1780d524a")
        );
        assert!(DownloadRequest::for_model("no-such-model").is_err());
        for choice in catalog::MODELS {
            assert!(DownloadRequest::for_model(choice.id).is_ok(), "{}", choice.id);
        }
        let lfm = DownloadRequest::for_model("lfm3-1.7b").unwrap();
        assert_eq!(lfm.asset_name, "LFM3-1.7B-Q8_0.gguf");
        assert_eq!(lfm.size, 1_846_238_496);
        let lfm_q4 = DownloadRequest::for_model_quant("lfm3-1.7b", Some("Q4_K_M")).unwrap();
        assert_eq!(lfm_q4.asset_name, "LFM3-1.7B-Q4_K_M.gguf");
        assert_eq!(lfm_q4.size, 1_099_627_808);
        assert!(DownloadRequest::for_model_quant("lfm3-1.7b", Some("Q2_K")).is_err());
        assert!(DownloadRequest::for_model_quant("gemma4-12b", Some("F16")).is_err());
        let gemma = DownloadRequest::for_model("gemma4-12b").unwrap();
        assert_eq!(gemma.size, 7_381_382_240);
        assert!(gemma.asset_name.ends_with("-Q4_K.gguf"));
    }

    #[test]
    fn dropped_connection_keeps_partial_and_retry_resumes_with_range() {
        let dir = tempfile::tempdir().unwrap();
        let models = dir.path().join("models");
        let bytes: Vec<u8> = (0..96 * 1024).map(|i| (i % 251) as u8).collect();
        let split = 32 * 1024usize;
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let seen = Arc::new(Mutex::new(String::new()));
        let body = bytes.clone();
        let seen_server = Arc::clone(&seen);
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut buffer = [0u8; 4096];
            let _ = stream.read(&mut buffer);
            let header = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\nContent-Type: application/octet-stream\r\n\r\n",
                body.len()
            );
            stream.write_all(header.as_bytes()).unwrap();
            stream.write_all(&body[..split]).unwrap();
            stream.flush().unwrap();
            drop(stream);
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = Vec::new();
            let mut buffer = [0u8; 4096];
            loop {
                let read = stream.read(&mut buffer).unwrap();
                if read == 0 {
                    break;
                }
                request.extend_from_slice(&buffer[..read]);
                if request.windows(4).any(|window| window == b"\r\n\r\n") {
                    break;
                }
            }
            *seen_server.lock().unwrap() = String::from_utf8_lossy(&request).to_string();
            let remaining = &body[split..];
            let header = format!(
                "HTTP/1.1 206 Partial Content\r\nContent-Length: {}\r\nContent-Range: bytes {}-{}/{}\r\nConnection: close\r\nContent-Type: application/octet-stream\r\n\r\n",
                remaining.len(),
                split,
                body.len() - 1,
                body.len()
            );
            stream.write_all(header.as_bytes()).unwrap();
            stream.write_all(remaining).unwrap();
            stream.flush().unwrap();
        });
        let url = format!("http://{addr}/model.gguf");
        let manager = Arc::new(DownloadManager::new(models.clone()));
        let req = model_request(&url, &bytes, Some(format!("sha256:{}", sha256_hex(&bytes))));
        manager.start(req.clone()).unwrap();
        let job = wait_finished(&manager, "model:qwen3-0.6b");
        assert_eq!(job.phase, "error", "{}", job.message);
        assert!(!job.broken_file_removed);
        assert!(job.message.contains("was kept"), "{}", job.message);
        assert!(job.message.contains("Retry to resume"), "{}", job.message);
        let part = models.join("downloads/model-qwen3-0.6b-Qwen3-0.6B-Q4_K_M.gguf.part");
        assert_eq!(fs::metadata(&part).unwrap().len(), split as u64);
        manager.start(req).unwrap();
        let job = wait_finished(&manager, "model:qwen3-0.6b");
        assert_eq!(job.phase, "done", "{}", job.message);
        assert!(job.message.contains("Size and SHA-256 verified"), "{}", job.message);
        assert_eq!(fs::read(models.join("Qwen3-0.6B-Q4_K_M.gguf")).unwrap(), bytes);
        let request = seen.lock().unwrap().to_ascii_lowercase();
        assert!(request.contains(&format!("range: bytes={split}-")), "{request}");
        server.join().unwrap();
    }

    #[test]
    fn resume_not_supported_by_the_server_restarts_from_zero() {
        let dir = tempfile::tempdir().unwrap();
        let models = dir.path().join("models");
        let bytes = b"complete file for the restart path".to_vec();
        let url = serve(bytes.clone(), 2);
        let downloads = models.join("downloads");
        fs::create_dir_all(&downloads).unwrap();
        let part = downloads.join("model-qwen3-0.6b-Qwen3-0.6B-Q4_K_M.gguf.part");
        fs::write(&part, &bytes[..5]).unwrap();
        let manager = Arc::new(DownloadManager::new(models.clone()));
        let req = model_request(&url, &bytes, Some(format!("sha256:{}", sha256_hex(&bytes))));
        manager.start(req).unwrap();
        let job = wait_finished(&manager, "model:qwen3-0.6b");
        assert_eq!(job.phase, "done", "{}", job.message);
        assert_eq!(fs::read(models.join("Qwen3-0.6B-Q4_K_M.gguf")).unwrap(), bytes);
        assert!(!part.exists());
    }

    #[test]
    fn cancel_stops_download_and_removes_partial() {
        let dir = tempfile::tempdir().unwrap();
        let models = dir.path().join("models");
        let body = vec![7u8; 256 * 1024];
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let body_server = body.clone();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut buffer = [0u8; 4096];
            let _ = stream.read(&mut buffer);
            let header = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\nContent-Type: application/octet-stream\r\n\r\n",
                body_server.len()
            );
            if stream.write_all(header.as_bytes()).is_err() {
                return;
            }
            for chunk in body_server.chunks(4096) {
                if stream.write_all(chunk).is_err() || stream.flush().is_err() {
                    break;
                }
                thread::sleep(Duration::from_millis(10));
            }
        });
        let url = format!("http://{addr}/model.gguf");
        let manager = Arc::new(DownloadManager::new(models.clone()));
        let req = model_request(&url, &body, Some(format!("sha256:{}", sha256_hex(&body))));
        manager.start(req).unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let job = manager.model_job("qwen3-0.6b").unwrap();
            if job.bytes > 0 {
                break;
            }
            assert!(Instant::now() < deadline, "download never started: {job:?}");
            thread::sleep(Duration::from_millis(5));
        }
        let cancelling = manager.cancel("model:qwen3-0.6b").unwrap();
        assert!(
            cancelling.phase == "cancelling" || cancelling.phase == "cancelled",
            "{}",
            cancelling.phase
        );
        let job = wait_finished(&manager, "model:qwen3-0.6b");
        assert_eq!(job.phase, "cancelled", "{}", job.message);
        assert!(job.can_retry);
        assert!(job.broken_file_removed);
        assert!(job.message.contains("cancelled"), "{}", job.message);
        assert!(!models.join("downloads/model-qwen3-0.6b-Qwen3-0.6B-Q4_K_M.gguf.part").exists());
        assert!(!models.join("Qwen3-0.6B-Q4_K_M.gguf").exists());
        // Cancelling again is safe and returns the finished job.
        assert_eq!(manager.cancel("model:qwen3-0.6b").unwrap().phase, "cancelled");
        server.join().unwrap();
    }

    #[test]
    fn existing_model_file_is_preserved_on_failed_download_and_replaced_on_success() {
        let dir = tempfile::tempdir().unwrap();
        let models = dir.path().join("models");
        fs::create_dir_all(&models).unwrap();
        let dest = models.join("Qwen3-0.6B-Q4_K_M.gguf");
        let old = b"old working model bytes".to_vec();
        fs::write(&dest, &old).unwrap();
        let new_bytes = b"new verified model bytes that replace it".to_vec();
        let manager = Arc::new(DownloadManager::new(models.clone()));
        let bad_url = serve(new_bytes.clone(), 1);
        let bad = model_request(
            &bad_url,
            &new_bytes,
            Some(format!("sha256:{}", "0".repeat(64))),
        );
        manager.start(bad).unwrap();
        let job = wait_finished(&manager, "model:qwen3-0.6b");
        assert_eq!(job.phase, "error", "{}", job.message);
        assert!(job.broken_file_removed);
        assert_eq!(fs::read(&dest).unwrap(), old, "the existing model must survive a failed download");
        let good_url = serve(new_bytes.clone(), 1);
        let good = model_request(
            &good_url,
            &new_bytes,
            Some(format!("sha256:{}", sha256_hex(&new_bytes))),
        );
        manager.start(good).unwrap();
        let job = wait_finished(&manager, "model:qwen3-0.6b");
        assert_eq!(job.phase, "done", "{}", job.message);
        assert_eq!(fs::read(&dest).unwrap(), new_bytes);
    }

    #[test]
    fn truncated_zip_is_rejected_and_leaves_no_partial_or_engine_dir() {
        let dir = tempfile::tempdir().unwrap();
        let models = dir.path().join("models");
        let mut cursor = io::Cursor::new(Vec::new());
        {
            let mut writer = zip::ZipWriter::new(&mut cursor);
            let options = zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Stored);
            writer.start_file("llama-server", options).unwrap();
            writer.write_all(b"#!/bin/sh\necho fake\n").unwrap();
            writer.finish().unwrap();
        }
        let full = cursor.into_inner();
        let partial = full[..full.len() / 2].to_vec();
        let url = serve(partial.clone(), 1);
        let manager = Arc::new(DownloadManager::new(models.clone()));
        let mut req = request(
            &url,
            &partial,
            Some(format!("sha256:{}", sha256_hex(&partial))),
        );
        req.asset_name = "llama-b1-bin-ubuntu-x64.zip".to_string();
        manager.start(req).unwrap();
        let job = wait_finished(&manager, "llama.cpp");
        assert_eq!(job.phase, "error", "{}", job.message);
        assert!(job.broken_file_removed);
        assert!(job.message.contains("could not be unpacked"), "{}", job.message);
        assert!(!models.join("engines/llama.cpp").exists());
        let leftovers: Vec<_> = fs::read_dir(models.join("downloads")).unwrap().flatten().collect();
        assert!(leftovers.is_empty(), "leftovers: {leftovers:?}");
    }

    /// A fresh manager after the app was killed mid-file finds the partial on
    /// disk and resumes it with a Range request.
    #[test]
    fn partial_left_by_a_killed_app_resumes_with_range_after_restart() {
        let dir = tempfile::tempdir().unwrap();
        let models = dir.path().join("models");
        let downloads = models.join("downloads");
        fs::create_dir_all(&downloads).unwrap();
        let bytes: Vec<u8> = (0..80 * 1024).map(|i| (i % 239) as u8).collect();
        let split = 30 * 1024usize;
        let part = downloads.join("model-qwen3-0.6b-Qwen3-0.6B-Q4_K_M.gguf.part");
        fs::write(&part, &bytes[..split]).unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let body = bytes.clone();
        let seen = Arc::new(Mutex::new(String::new()));
        let seen_server = Arc::clone(&seen);
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut buffer = [0u8; 4096];
            let mut request = Vec::new();
            loop {
                let read = stream.read(&mut buffer).unwrap();
                if read == 0 {
                    break;
                }
                request.extend_from_slice(&buffer[..read]);
                if request.windows(4).any(|window| window == b"\r\n\r\n") {
                    break;
                }
            }
            *seen_server.lock().unwrap() = String::from_utf8_lossy(&request).to_string();
            let remaining = &body[split..];
            let header = format!(
                "HTTP/1.1 206 Partial Content\r\nContent-Length: {}\r\nContent-Range: bytes {}-{}/{}\r\nConnection: close\r\nContent-Type: application/octet-stream\r\n\r\n",
                remaining.len(),
                split,
                body.len() - 1,
                body.len()
            );
            stream.write_all(header.as_bytes()).unwrap();
            stream.write_all(remaining).unwrap();
            stream.flush().unwrap();
        });
        let url = format!("http://{addr}/model.gguf");
        let manager = Arc::new(DownloadManager::new(models.clone()));
        let req = model_request(&url, &bytes, Some(format!("sha256:{}", sha256_hex(&bytes))));
        manager.start(req).unwrap();
        let job = wait_finished(&manager, "model:qwen3-0.6b");
        assert_eq!(job.phase, "done", "{}", job.message);
        assert_eq!(fs::read(models.join("Qwen3-0.6B-Q4_K_M.gguf")).unwrap(), bytes);
        assert!(!part.exists());
        let request = seen.lock().unwrap().to_ascii_lowercase();
        assert!(request.contains(&format!("range: bytes={split}-")), "{request}");
        server.join().unwrap();
    }

    /// Writes a little, then fails like a full disk; later calls really download.
    struct FullDiskOnce {
        inner: UreqDownload,
        first: std::sync::atomic::AtomicBool,
    }

    impl DownloadClient for FullDiskOnce {
        fn fetch(
            &self,
            url: &str,
            expected_size: Option<u64>,
            sink: &mut dyn io::Write,
            progress: &mut dyn FnMut(u64, Option<u64>),
        ) -> Result<u64, String> {
            self.inner.fetch(url, expected_size, sink, progress)
        }

        fn fetch_resume(
            &self,
            url: &str,
            expected_size: Option<u64>,
            offset: u64,
            sink: &mut dyn io::Write,
            progress: &mut dyn FnMut(u64, Option<u64>),
            cancel: &AtomicBool,
        ) -> Result<u64, FetchError> {
            if self.first.swap(false, Ordering::SeqCst) {
                let partial = b"model-bytes-written-before-the-disk-filled";
                sink.write_all(partial)
                    .map_err(|error| FetchError::Failed(error.to_string()))?;
                progress(partial.len() as u64, expected_size);
                return Err(FetchError::Failed("the disk is full.".to_string()));
            }
            self.inner
                .fetch_resume(url, expected_size, offset, sink, progress, cancel)
        }
    }

    #[test]
    fn disk_full_download_keeps_the_partial_and_retry_resumes_from_where_it_stopped() {
        let dir = tempfile::tempdir().unwrap();
        let models = dir.path().join("models");
        let partial = b"model-bytes-written-before-the-disk-filled".to_vec();
        let split = partial.len();
        let bytes: Vec<u8> = partial
            .iter()
            .copied()
            .chain((0..64 * 1024).map(|i| (i % 233) as u8))
            .collect();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let body = bytes.clone();
        let seen = Arc::new(Mutex::new(String::new()));
        let seen_server = Arc::clone(&seen);
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut buffer = [0u8; 4096];
            let mut request = Vec::new();
            loop {
                let read = stream.read(&mut buffer).unwrap();
                if read == 0 {
                    break;
                }
                request.extend_from_slice(&buffer[..read]);
                if request.windows(4).any(|window| window == b"\r\n\r\n") {
                    break;
                }
            }
            *seen_server.lock().unwrap() = String::from_utf8_lossy(&request).to_string();
            let remaining = &body[split..];
            let header = format!(
                "HTTP/1.1 206 Partial Content\r\nContent-Length: {}\r\nContent-Range: bytes {}-{}/{}\r\nConnection: close\r\nContent-Type: application/octet-stream\r\n\r\n",
                remaining.len(),
                split,
                body.len() - 1,
                body.len()
            );
            stream.write_all(header.as_bytes()).unwrap();
            stream.write_all(remaining).unwrap();
            stream.flush().unwrap();
        });
        let url = format!("http://{addr}/model.gguf");
        let client = Arc::new(FullDiskOnce {
            inner: UreqDownload::new(),
            first: std::sync::atomic::AtomicBool::new(true),
        });
        let manager = Arc::new(DownloadManager::with_client(models.clone(), client));
        let req = model_request(&url, &bytes, Some(format!("sha256:{}", sha256_hex(&bytes))));
        manager.start(req.clone()).unwrap();
        let job = wait_finished(&manager, "model:qwen3-0.6b");
        assert_eq!(job.phase, "error", "{job:?}");
        assert!(!job.broken_file_removed);
        assert!(job.message.contains("the disk is full"), "{}", job.message);
        assert!(job.message.contains("was kept"), "{}", job.message);
        let part = models.join("downloads/model-qwen3-0.6b-Qwen3-0.6B-Q4_K_M.gguf.part");
        assert_eq!(fs::read(&part).unwrap(), partial);

        manager.start(req).unwrap();
        let job = wait_finished(&manager, "model:qwen3-0.6b");
        assert_eq!(job.phase, "done", "{}", job.message);
        assert_eq!(fs::read(models.join("Qwen3-0.6B-Q4_K_M.gguf")).unwrap(), bytes);
        assert!(!part.exists());
        let request = seen.lock().unwrap().to_ascii_lowercase();
        assert!(request.contains(&format!("range: bytes={split}-")), "{request}");
        server.join().unwrap();
    }

    /// The verified model could not replace the old one on disk (for example
    /// the engine holds it). Retry must place it without downloading again.
    #[test]
    fn verified_partial_survives_a_failed_replace_and_retry_reuses_it_without_downloading() {
        let dir = tempfile::tempdir().unwrap();
        let models = dir.path().join("models");
        let bytes = b"complete verified model bytes".to_vec();
        let url = serve(bytes.clone(), 1);
        let manager = Arc::new(DownloadManager::new(models.clone()));
        let req = model_request(&url, &bytes, Some(format!("sha256:{}", sha256_hex(&bytes))));
        // A folder in the destination's place makes the move fail.
        let dest = models.join("Qwen3-0.6B-Q4_K_M.gguf");
        fs::create_dir_all(dest.join("busy")).unwrap();
        manager.start(req.clone()).unwrap();
        let job = wait_finished(&manager, "model:qwen3-0.6b");
        assert_eq!(job.phase, "error", "{job:?}");
        assert!(!job.broken_file_removed, "the verified file is not broken: {}", job.message);
        assert!(job.message.contains("Cannot replace"), "{}", job.message);
        assert!(
            job.message.contains("The downloaded file was kept"),
            "{}",
            job.message
        );
        let part = models.join("downloads/model-qwen3-0.6b-Qwen3-0.6B-Q4_K_M.gguf.part");
        assert_eq!(fs::read(&part).unwrap(), bytes);

        fs::remove_dir_all(&dest).unwrap();
        manager.start(req).unwrap();
        let job = wait_finished(&manager, "model:qwen3-0.6b");
        assert_eq!(job.phase, "done", "{}", job.message);
        assert_eq!(fs::read(&dest).unwrap(), bytes);
        assert!(!part.exists());
    }

    #[test]
    fn speech_model_download_request_uses_the_pinned_catalog_link() {
        let request = DownloadRequest::for_speech_model("cohere-transcribe-2-nano").unwrap();
        assert_eq!(request.kind, DownloadKind::Speech);
        assert_eq!(request.engine_id, "cohere-transcribe-2-nano");
        assert_eq!(request.asset_name, "cohere-transcribe-2.0-nano-Q8_0.gguf");
        assert_eq!(request.size, 527_797_280);
        assert_eq!(
            request.url,
            "https://huggingface.co/handy-computer/cohere-transcribe-2.0-nano-gguf/resolve/e964315c3683c5c767418452ccce0819f455ac11/cohere-transcribe-2.0-nano-Q8_0.gguf"
        );
        assert_eq!(
            request.digest.as_deref(),
            Some("sha256:2afb16bce03e75f2c25aefc3dbc0eaba8734a98a6ddb3bba50147d6b6fcbcd89")
        );
        assert_eq!(
            DownloadManager::job_key(DownloadKind::Speech, "cohere-transcribe-2-nano"),
            "speech:cohere-transcribe-2-nano"
        );
        let tiny = DownloadRequest::for_speech_model("tinyasr").unwrap_err();
        assert!(tiny.contains("comes with JARVIS"));
        assert!(DownloadRequest::for_speech_model("nope").is_err());
    }
}
