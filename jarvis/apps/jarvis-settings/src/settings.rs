//! Jarvis's own settings file and the one-time read of the old LyfeOS settings.

use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering as AtomicOrdering};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use settings::{PerUserConfigBackend, SettingValue, SettingsBackend};

pub const SETTINGS_VERSION: u32 = 1;

/// Keys that Jarvis and Echo read from the old LyfeOS settings file. They are
/// kept as plain JSON in the Jarvis file so no value is lost.
const LEGACY_KEYS: &[&str] = &[
    "echo.engine",
    "echo.model",
    "echo.engine_url",
    "echo.big_engine",
    "echo.big_model",
    "echo.big_url",
    "echo.words",
    "jarvis.host.dflash2",
    "jarvis.host.engine_updates",
    "jarvis.host.push_to_talk_hotkey",
    "appearance.theme",
    "appearance.dark_when",
    "appearance.dark_from",
    "appearance.dark_until",
    "gaming.mode",
    "clipboard.hotkey",
    "screenshot.hotkey",
    "performance.mode",
];

pub const DEFAULT_VRAM_WARN_PERCENT: u8 = 90;
pub const DEFAULT_CONTEXT_WARN_PERCENT: u8 = 85;
pub const DEFAULT_KV_CACHE_TYPE: &str = "f16";
pub const KV_CACHE_TYPES: &[&str] = &["f16", "q8_0", "q4_0"];
pub const DEFAULT_MAIN_QUANT: &str = "Q8_0";
pub const DEFAULT_ACTIVE_ENGINE: &str = "llama.cpp";
pub const PET_SIZE_MIN: u8 = 1;
pub const PET_SIZE_MAX: u8 = 3;
pub const PET_SIZE_DEFAULT: u8 = 2;

/// Validates a llama.cpp KV cache type. Strata and Magnitude do not take
/// their KV cache mode from Jarvis's engine options.
pub fn valid_kv_cache_type(value: &str) -> bool {
    KV_CACHE_TYPES.contains(&value)
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct HeadlessConfig {
    pub port: u16,
    pub context_tokens: u32,
    pub threads: Option<usize>,
    /// A name from `llama-server --list-devices`, such as `Vulkan0`. `None` lets
    /// llama.cpp choose the device itself.
    pub gpu_device: Option<String>,
    /// Explicit model override for the headless engine. `None` uses the main brain's file.
    pub model_path: Option<PathBuf>,
    /// KV cache type passed as `--cache-type-k` and `--cache-type-v`.
    pub kv_cache_type: String,
    /// `None` is Auto (offload all layers), `Some(0)` is CPU only, `Some(n)` offloads n layers.
    pub gpu_layers: Option<u32>,
}

impl Default for HeadlessConfig {
    fn default() -> Self {
        Self {
            port: 9931,
            context_tokens: 8192,
            threads: None,
            gpu_device: None,
            model_path: None,
            kv_cache_type: DEFAULT_KV_CACHE_TYPE.to_string(),
            gpu_layers: None,
        }
    }
}

/// The pixel pet that sits with the wake pill and, on Windows, in the tray.
/// `enabled = false` hides it without turning the pill off.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct PetConfig {
    pub enabled: bool,
    /// A built-in pet id such as `sunset`, or `none`.
    pub pet: String,
    /// Pet pixel size: 1 = small (16 DIP), 2 = medium (32 DIP), 3 = large (48 DIP).
    pub size: u8,
    /// Pet reactions: sleeps when idle, looks up on wake, hops once when a
    /// task or download finishes. On by default; the switch turns it off.
    pub reactions: bool,
}

impl Default for PetConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            pet: design_tokens::pets::DEFAULT.to_string(),
            size: PET_SIZE_DEFAULT,
            reactions: true,
        }
    }
}

impl PetConfig {
    pub fn validate(&self) -> Result<(), String> {
        if !(PET_SIZE_MIN..=PET_SIZE_MAX).contains(&self.size) {
            return Err(format!(
                "Pet size must be {PET_SIZE_MIN} (small), {PET_SIZE_DEFAULT} (medium) or {PET_SIZE_MAX} (large)."
            ));
        }
        if self.pet != design_tokens::pets::NONE && design_tokens::pets::find(&self.pet).is_none() {
            return Err(format!("Unknown pet: {}", self.pet));
        }
        Ok(())
    }

    /// The pet id that the pill reads: `none` when the pet is off.
    pub fn companion(&self) -> String {
        if !self.enabled {
            design_tokens::pets::NONE.to_string()
        } else {
            self.pet.clone()
        }
    }
}

/// High-water marks for the Monitor warning line, in percent of capacity.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct MonitorConfig {
    pub vram_warn_percent: u8,
    pub context_warn_percent: u8,
}

impl Default for MonitorConfig {
    fn default() -> Self {
        Self {
            vram_warn_percent: DEFAULT_VRAM_WARN_PERCENT,
            context_warn_percent: DEFAULT_CONTEXT_WARN_PERCENT,
        }
    }
}

impl MonitorConfig {
    pub fn validate(&self) -> Result<(), String> {
        for (name, value) in [
            ("VRAM warning", self.vram_warn_percent),
            ("Context warning", self.context_warn_percent),
        ] {
            if !(1..=100).contains(&value) {
                return Err(format!("{name} must be between 1 and 100 percent."));
            }
        }
        Ok(())
    }
}

/// Strata headless start: its terminal package runs `strata serve` with a run
/// config written by Strata. `None` profile finds the newest one in Strata's
/// own install folder.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct StrataConfig {
    pub port: u16,
    pub profile: Option<PathBuf>,
    /// `None` uses Strata's real engine. `Some("mock")` passes `--engine mock`
    /// for Strata's built-in scripted engine, for smoke tests without a GPU.
    #[serde(default)]
    pub engine: Option<String>,
}

impl Default for StrataConfig {
    fn default() -> Self {
        Self {
            port: 8080,
            profile: None,
            engine: None,
        }
    }
}

/// Magnitude headless start: `magnitude serve`, with its port in the environment.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct MagnitudeConfig {
    pub port: u16,
}

impl Default for MagnitudeConfig {
    fn default() -> Self {
        Self { port: 10100 }
    }
}

/// Restarts a managed engine once after it exits on its own, then stops
/// retrying. On by default; the switch in Settings turns it off.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct WatchdogConfig {
    pub enabled: bool,
}

impl Default for WatchdogConfig {
    fn default() -> Self {
        Self { enabled: true }
    }
}

pub const DEFAULT_QUIET_START: &str = "22:00";
pub const DEFAULT_QUIET_END: &str = "07:00";

/// Quiet hours: two local times. Inside the window Jarvis does not speak and
/// the pill dims. Off by default. The window includes `start` and excludes
/// `end`; it can run over midnight.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct QuietHoursConfig {
    pub enabled: bool,
    pub start: String,
    pub end: String,
}

impl Default for QuietHoursConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            start: DEFAULT_QUIET_START.to_string(),
            end: DEFAULT_QUIET_END.to_string(),
        }
    }
}

/// Parses a strict `HH:MM` clock time into minutes after midnight.
pub fn parse_hhmm(text: &str) -> Option<u16> {
    let bytes = text.as_bytes();
    if bytes.len() != 5 || bytes[2] != b':' || !bytes[..2].iter().all(u8::is_ascii_digit) || !bytes[3..].iter().all(u8::is_ascii_digit) {
        return None;
    }
    let hours = u16::from(bytes[0] - b'0') * 10 + u16::from(bytes[1] - b'0');
    let minutes = u16::from(bytes[3] - b'0') * 10 + u16::from(bytes[4] - b'0');
    if hours > 23 || minutes > 59 {
        return None;
    }
    Some(hours * 60 + minutes)
}

impl QuietHoursConfig {
    pub fn validate(&self) -> Result<(), String> {
        let Some(start) = parse_hhmm(&self.start) else {
            return Err("Quiet hours start must be a time like 22:00.".to_string());
        };
        let Some(end) = parse_hhmm(&self.end) else {
            return Err("Quiet hours end must be a time like 07:00.".to_string());
        };
        if start == end {
            return Err("Quiet hours start and end must be different times.".to_string());
        }
        Ok(())
    }

    /// True when the local minute of day is inside the quiet window.
    pub fn is_quiet_minute(&self, minute_of_day: u16) -> bool {
        if !self.enabled || minute_of_day >= 24 * 60 {
            return false;
        }
        let (Some(start), Some(end)) = (parse_hhmm(&self.start), parse_hhmm(&self.end)) else {
            return false;
        };
        if start == end {
            return false;
        }
        if start < end {
            minute_of_day >= start && minute_of_day < end
        } else {
            minute_of_day >= start || minute_of_day < end
        }
    }
}

/// Echo keeps its own on/off switch in Jarvis's settings file. Off by default:
/// Echo and its desktop agent do not use the Jarvis brain until the owner turns
/// it on in Settings.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct EchoConfig {
    pub enabled: bool,
}

impl Default for EchoConfig {
    fn default() -> Self {
        Self { enabled: false }
    }
}

/// First-run setup state. `completed` turns true when the owner skips setup,
/// picks a brain (which claims the wizard so a second window cannot open it),
/// finishes setup, or cancels it halfway. Later runs never show the wizard.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct SetupConfig {
    pub completed: bool,
}

impl Default for SetupConfig {
    fn default() -> Self {
        Self { completed: false }
    }
}

/// Start Jarvis with the desktop. Off by default. Turning it on writes this
/// value and applies the platform Start-up entry; turning it off removes the
/// entry.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct StartupConfig {
    pub enabled: bool,
}

impl Default for StartupConfig {
    fn default() -> Self {
        Self { enabled: false }
    }
}

/// A file from before the wizard has no `setup` block. Its owner is set up.
fn setup_before_the_wizard() -> SetupConfig {
    SetupConfig { completed: true }
}

fn default_version() -> u32 {
    SETTINGS_VERSION
}

fn default_main_brain() -> String {
    crate::catalog::DEFAULT_MAIN_BRAIN.to_string()
}

fn default_bigger_brain() -> String {
    crate::catalog::DEFAULT_BIGGER_BRAIN.to_string()
}

fn default_main_quant() -> String {
    DEFAULT_MAIN_QUANT.to_string()
}

fn default_active_engine() -> String {
    DEFAULT_ACTIVE_ENGINE.to_string()
}

fn default_speech_model() -> String {
    crate::catalog::DEFAULT_SPEECH_MODEL.to_string()
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct JarvisSettings {
    #[serde(default = "default_version")]
    pub version: u32,
    #[serde(default = "default_main_brain")]
    pub main_brain: String,
    #[serde(default = "default_bigger_brain")]
    pub bigger_brain: String,
    /// Quant of the main brain picked in setup or Brain, such as `Q8_0`.
    #[serde(default = "default_main_quant")]
    pub main_quant: String,
    /// Engine picked in setup: `llama.cpp`, `strata` or `magnitude`.
    #[serde(default = "default_active_engine")]
    pub active_engine: String,
    /// Speech-to-text engine picked in Settings -> Listening. Old settings
    /// files without this key load with the default Cohere Nano.
    #[serde(default = "default_speech_model")]
    pub speech_model: String,
    #[serde(default)]
    pub models_dir: PathBuf,
    #[serde(default)]
    pub engine: HeadlessConfig,
    #[serde(default)]
    pub strata: StrataConfig,
    #[serde(default)]
    pub magnitude: MagnitudeConfig,
    #[serde(default)]
    pub monitor: MonitorConfig,
    #[serde(default)]
    pub echo: EchoConfig,
    #[serde(default)]
    pub watchdog: WatchdogConfig,
    #[serde(default)]
    pub quiet_hours: QuietHoursConfig,
    #[serde(default = "setup_before_the_wizard")]
    pub setup: SetupConfig,
    #[serde(default)]
    pub startup: StartupConfig,
    #[serde(default)]
    pub pet: PetConfig,
    #[serde(default)]
    pub imported_models: Vec<crate::scanner::ImportedModel>,
    /// Explicit `llama-server` path. `None` finds the engine in the models folder or PATH.
    #[serde(default)]
    pub llama_server_path: Option<PathBuf>,
    /// Values read once from the LyfeOS settings file (read-only, never written back).
    #[serde(default)]
    pub legacy_lyfeos: BTreeMap<String, Value>,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct LoadStatus {
    pub created: bool,
    pub migrated_keys: usize,
    pub legacy_file: Option<String>,
    pub legacy_note: Option<String>,
    pub legacy_error: Option<String>,
}

#[derive(Clone, Debug)]
pub struct Paths {
    pub config_file: PathBuf,
    pub models_dir: PathBuf,
    pub api_key_file: PathBuf,
    pub engine_log: PathBuf,
    /// Short notices the settings server writes for the wake pill host.
    pub pill_events: PathBuf,
    /// Long Echo job cards, capped; kept in the same settings folder.
    pub echo_jobs: PathBuf,
    pub legacy_lyfeos: Option<PathBuf>,
}

impl Paths {
    /// Default paths for the current user.
    pub fn default_paths() -> Result<Self, String> {
        #[cfg(windows)]
        let (config_base, data_base) = (
            std::env::var_os("APPDATA").map(PathBuf::from),
            std::env::var_os("LOCALAPPDATA").map(PathBuf::from),
        );
        #[cfg(not(windows))]
        let (config_base, data_base) = (
            std::env::var_os("XDG_CONFIG_HOME")
                .map(PathBuf::from)
                .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config"))),
            std::env::var_os("XDG_DATA_HOME")
                .map(PathBuf::from)
                .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local").join("share"))),
        );
        let config_base = config_base
            .ok_or_else(|| "cannot determine the per-user configuration directory".to_string())?;
        let data_base = data_base
            .ok_or_else(|| "cannot determine the per-user data directory".to_string())?;
        let config_dir = config_base.join("Jarvis");
        let data_dir = data_base.join("Jarvis");
        Ok(Self {
            config_file: config_dir.join("settings.json"),
            models_dir: data_dir.join("models"),
            api_key_file: config_dir.join("llama-api-key.txt"),
            engine_log: config_dir.join("engine.log"),
            pill_events: config_dir.join("pill-events.jsonl"),
            echo_jobs: config_dir.join("echo-jobs.json"),
            legacy_lyfeos: PerUserConfigBackend::default_path().ok(),
        })
    }

    /// Explicit paths, for tests and command-line overrides.
    pub fn custom(config_file: PathBuf, models_dir: PathBuf, legacy_lyfeos: Option<PathBuf>) -> Self {
        let dir = config_file
            .parent()
            .map(Path::to_path_buf)
            .filter(|dir| !dir.as_os_str().is_empty())
            .unwrap_or_else(|| PathBuf::from("."));
        Self {
            config_file,
            models_dir,
            api_key_file: dir.join("llama-api-key.txt"),
            engine_log: dir.join("engine.log"),
            pill_events: dir.join("pill-events.jsonl"),
            echo_jobs: dir.join("echo-jobs.json"),
            legacy_lyfeos,
        }
    }

    /// Paths beside one named settings file, such as jarvis-host `--settings`.
    /// The default models folder is next to the file; an existing settings
    /// file's own `models_dir` still wins.
    pub fn for_config(config_file: PathBuf, legacy_lyfeos: Option<PathBuf>) -> Self {
        let dir = config_file
            .parent()
            .map(Path::to_path_buf)
            .filter(|dir| !dir.as_os_str().is_empty())
            .unwrap_or_else(|| PathBuf::from("."));
        Self::custom(config_file, dir.join("models"), legacy_lyfeos)
    }

    /// One log file per managed engine; llama.cpp keeps the original name.
    pub fn engine_log_for(&self, engine_id: &str) -> PathBuf {
        if engine_id == "llama.cpp" {
            self.engine_log.clone()
        } else {
            self.engine_log.with_file_name(format!("engine-{engine_id}.log"))
        }
    }
}

impl JarvisSettings {
    /// Where the bigger brain listens: right beside the main one.
    pub fn bigger_port(&self) -> u16 {
        self.engine.port.checked_add(1).unwrap_or(self.engine.port - 1)
    }

    /// The bigger brain's name and file, when llama.cpp is to run it and the
    /// file is here.
    pub fn bigger_on_llama(&self) -> Option<(String, PathBuf)> {
        let picked = |key: &str| {
            let value = self.legacy_lyfeos.get(key).and_then(Value::as_str);
            value.unwrap_or_default().trim().to_string()
        };
        if !matches!(picked("echo.big_engine").as_str(), "" | "llama.cpp")
            || !picked("echo.big_url").is_empty()
        {
            return None;
        }
        let choice = crate::catalog::model(&self.bigger_brain)?;
        let folder = &self.models_dir;
        let found = crate::scanner::scan_models_folder(folder, &self.imported_models, folder)
            .map(|report| report.findings)
            .unwrap_or_default();
        let (path, _, _) = crate::catalog::detect_model(self, choice, &found)?;
        Some((choice.name.to_string(), path))
    }

    pub fn defaults(models_dir: PathBuf) -> Self {
        Self {
            version: SETTINGS_VERSION,
            main_brain: crate::catalog::DEFAULT_MAIN_BRAIN.to_string(),
            bigger_brain: crate::catalog::DEFAULT_BIGGER_BRAIN.to_string(),
            main_quant: DEFAULT_MAIN_QUANT.to_string(),
            active_engine: DEFAULT_ACTIVE_ENGINE.to_string(),
            speech_model: crate::catalog::DEFAULT_SPEECH_MODEL.to_string(),
            models_dir,
            engine: HeadlessConfig::default(),
            strata: StrataConfig::default(),
            magnitude: MagnitudeConfig::default(),
            monitor: MonitorConfig::default(),
            echo: EchoConfig::default(),
            watchdog: WatchdogConfig::default(),
            quiet_hours: QuietHoursConfig::default(),
            setup: SetupConfig::default(),
            startup: StartupConfig::default(),
            pet: PetConfig::default(),
            imported_models: Vec::new(),
            llama_server_path: None,
            legacy_lyfeos: BTreeMap::new(),
        }
    }

    /// Loads the Jarvis settings file. On first run it creates the file and
    /// reads the old LyfeOS settings file once, read-only.
    pub fn load(paths: &Paths) -> Result<(Self, LoadStatus), String> {
        let _lock = acquire_lock(paths, false)?;
        Self::load_unlocked(paths)
    }

    fn load_unlocked(paths: &Paths) -> Result<(Self, LoadStatus), String> {
        let mut status = LoadStatus {
            legacy_file: paths
                .legacy_lyfeos
                .as_ref()
                .map(|p| p.display().to_string()),
            ..LoadStatus::default()
        };
        let settings = if paths.config_file.exists() {
            let text = fs::read_to_string(&paths.config_file)
                .map_err(|e| format!("cannot read {}: {e}", paths.config_file.display()))?;
            let mut parsed: Self = match serde_json::from_str(&text) {
                Ok(parsed) => parsed,
                Err(parse_error) => match recover_from_backup(paths, &text) {
                    Some(recovered) => {
                        eprintln!(
                            "jarvis-settings: {} could not be read ({parse_error}); restored the last saved copy.",
                            paths.config_file.display()
                        );
                        recovered
                    }
                    None => {
                        return Err(format!(
                            "cannot parse {}: {parse_error}. Fix the JSON, or rename or delete the file to create fresh defaults; the file was left unchanged.",
                            paths.config_file.display()
                        ));
                    }
                },
            };
            if parsed.version > SETTINGS_VERSION {
                return Err(format!(
                    "{} uses settings version {} but this Jarvis only reads up to {}",
                    paths.config_file.display(),
                    parsed.version,
                    SETTINGS_VERSION
                ));
            }
            // The file is the owner of the folder choice; paths.models_dir is only a default.
            if parsed.models_dir.as_os_str().is_empty() {
                parsed.models_dir = paths.models_dir.clone();
            }
            parsed
        } else {
            status.created = true;
            let mut fresh = Self::defaults(paths.models_dir.clone());
            if let Some(legacy) = &paths.legacy_lyfeos {
                match read_legacy_lyfeos(legacy) {
                    Ok((values, note)) => {
                        status.migrated_keys = values.len();
                        status.legacy_note = note;
                        import_legacy_values(&mut fresh, values);
                    }
                    Err(error) => status.legacy_error = Some(error),
                }
            }
            fresh.save_unlocked(paths)?;
            fresh
        };
        if status.legacy_file.is_some() && !paths.config_file.exists() {
            settings.save_unlocked(paths)?;
        }
        Ok((settings, status))
    }

    /// Applies one change under the settings file lock, reloading the latest
    /// file first so a write from another program (such as JARVIS host) keeps
    /// its values instead of being overwritten by a stale copy.
    pub fn update<F>(paths: &Paths, change: F) -> Result<Self, String>
    where
        F: FnOnce(&mut Self) -> Result<(), String>,
    {
        let _lock = acquire_lock(paths, true)?;
        let (mut settings, _status) = Self::load_unlocked(paths)?;
        change(&mut settings)?;
        settings.save_unlocked(paths)?;
        Ok(settings)
    }

    /// Saves atomically (temp file + rename). A read-only settings file is
    /// left untouched and the error says how to fix it.
    pub fn save(&self, paths: &Paths) -> Result<(), String> {
        let _lock = acquire_lock(paths, true)?;
        self.save_unlocked(paths)
    }

    fn save_unlocked(&self, paths: &Paths) -> Result<(), String> {
        if let Ok(meta) = fs::metadata(&paths.config_file) {
            if meta.permissions().readonly() {
                return Err(format!(
                    "cannot write {}: the settings file is read-only. Clear the read-only attribute or give write permission, then try again.",
                    paths.config_file.display()
                ));
            }
        }
        if let Some(parent) = paths.config_file.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
        }
        let text = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        atomic_write(&paths.config_file, text.as_bytes())
            .map_err(|e| format!("cannot write {}: {e}", paths.config_file.display()))?;
        // Keep the last good copy beside the file, so a half-written or
        // hand-edited file can be recovered without losing the user's choices.
        let _ = atomic_write(&backup_path(&paths.config_file), text.as_bytes());
        Ok(())
    }

    pub fn models_dir(&self) -> &Path {
        &self.models_dir
    }
}

fn lock_path(config_file: &Path) -> PathBuf {
    let mut name = config_file
        .file_name()
        .map(|name| name.to_os_string())
        .unwrap_or_else(|| std::ffi::OsString::from("settings.json"));
    name.push(".lock");
    config_file.with_file_name(name)
}

/// One lock file serialises writers from every process (Settings page and
/// JARVIS host) and readers that load the file. On a read-only folder there
/// cannot be another writer, so a plain read may proceed without the lock.
fn acquire_lock(paths: &Paths, for_write: bool) -> Result<Option<File>, String> {
    if let Some(parent) = paths.config_file.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
        }
    }
    let path = lock_path(&paths.config_file);
    let file = match OpenOptions::new().read(true).write(true).create(true).open(&path) {
        Ok(file) => file,
        Err(error)
            if !for_write
                && error.kind() == io::ErrorKind::PermissionDenied
                && paths.config_file.exists() =>
        {
            return Ok(None)
        }
        Err(error) => {
            return Err(format!(
                "cannot lock {}: {error}",
                paths.config_file.display()
            ))
        }
    };
    fs2::FileExt::lock_exclusive(&file)
        .map_err(|e| format!("cannot lock {}: {e}", paths.config_file.display()))?;
    Ok(Some(file))
}

fn sibling_with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path
        .file_name()
        .map(|name| name.to_os_string())
        .unwrap_or_default();
    name.push(suffix);
    path.with_file_name(name)
}

fn backup_path(path: &Path) -> PathBuf {
    sibling_with_suffix(path, ".bak")
}

fn corrupt_path(path: &Path) -> PathBuf {
    sibling_with_suffix(path, ".corrupt")
}

/// Restores the last saved copy when the settings file cannot be parsed.
/// Returns `None` when there is no usable backup or when the backup uses a
/// newer settings version; the broken file then stays untouched for a clear
/// error. A half-written file is kept as `settings.json.corrupt`.
fn recover_from_backup(paths: &Paths, broken_text: &str) -> Option<JarvisSettings> {
    let backup_file = backup_path(&paths.config_file);
    let backup_text = fs::read_to_string(&backup_file).ok()?;
    let recovered: JarvisSettings = serde_json::from_str(&backup_text).ok()?;
    if recovered.version > SETTINGS_VERSION {
        return None;
    }
    let _ = atomic_write(&corrupt_path(&paths.config_file), broken_text.as_bytes());
    atomic_write(&paths.config_file, backup_text.as_bytes()).ok()?;
    Some(recovered)
}

fn atomic_write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    static NEXT_TMP: AtomicU64 = AtomicU64::new(0);
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "settings.json".to_string());
    let tmp = path.with_file_name(format!(
        ".{name}.{}.{}.tmp",
        std::process::id(),
        NEXT_TMP.fetch_add(1, AtomicOrdering::Relaxed)
    ));
    if let Err(error) = fs::write(&tmp, bytes) {
        let _ = fs::remove_file(&tmp);
        return Err(error);
    }
    match fs::rename(&tmp, path) {
        Ok(()) => Ok(()),
        Err(first) => {
            // Windows cannot rename over an existing file.
            if path.exists() {
                if let Err(error) = fs::remove_file(path) {
                    let _ = fs::remove_file(&tmp);
                    return Err(error);
                }
                if let Err(error) = fs::rename(&tmp, path) {
                    let _ = fs::remove_file(&tmp);
                    return Err(error);
                }
                Ok(())
            } else {
                let _ = fs::remove_file(&tmp);
                Err(first)
            }
        }
    }
}

/// Reads supported keys from the LyfeOS v2 settings file, read-only, using the
/// LyfeOS `settings` crate validation. A v1 file is skipped so LyfeOS is never
/// migrated or written by Jarvis.
fn read_legacy_lyfeos(path: &Path) -> Result<(BTreeMap<String, Value>, Option<String>), String> {
    if !path.exists() {
        return Ok((BTreeMap::new(), Some("No LyfeOS settings file found; nothing to import.".to_string())));
    }
    let text = fs::read_to_string(path).map_err(|e| format!("cannot read LyfeOS settings: {e}"))?;
    if text.len() > 1024 * 1024 {
        return Err("LyfeOS settings file is larger than 1 MiB; skipped.".to_string());
    }
    let raw: Value = serde_json::from_str(&text)
        .map_err(|e| format!("LyfeOS settings is not valid JSON ({e}); skipped."))?;
    let version = raw.get("version").and_then(Value::as_u64).unwrap_or(0);
    if version != 2 {
        return Ok((
            BTreeMap::new(),
            Some(format!(
                "LyfeOS settings uses version {version}, not 2; left untouched and not imported."
            )),
        ));
    }
    let mut keys: Vec<String> = raw
        .get("values")
        .and_then(Value::as_object)
        .map(|values| {
            values
                .keys()
                .filter(|key| {
                    LEGACY_KEYS.contains(&key.as_str())
                        || key.starts_with("echo.")
                        || key.starts_with("jarvis.")
                        || key.starts_with("hotkeys.")
                })
                .cloned()
                .collect()
        })
        .unwrap_or_default();
    keys.sort();
    let mut backend = PerUserConfigBackend::new(path);
    let mut out = BTreeMap::new();
    for key in keys {
        if let Ok(Some(value)) = backend.read(&key) {
            out.insert(key, plain_value(&value));
        }
    }
    Ok((out, None))
}

fn plain_value(value: &SettingValue) -> Value {
    match value {
        SettingValue::Bool(v) => Value::Bool(*v),
        SettingValue::Integer(v) => Value::from(*v),
        SettingValue::String(v) => Value::String(v.clone()),
        SettingValue::StringList(v) => Value::Array(v.iter().cloned().map(Value::String).collect()),
    }
}

fn import_legacy_values(settings: &mut JarvisSettings, values: BTreeMap<String, Value>) {
    // Keep an old LyfeOS pet choice when it names a built-in pet or none.
    if let Some(companion) = values.get("jarvis.pill.companion").and_then(Value::as_str) {
        if companion == design_tokens::pets::NONE {
            settings.pet.enabled = false;
        } else if design_tokens::pets::find(companion).is_some() {
            settings.pet.pet = companion.to_string();
            settings.pet.enabled = true;
        }
    }
    // Use the old model names to keep the owner's brain choices when they match
    // a catalogue entry.
    for (key, slot) in [("echo.model", 0), ("echo.big_model", 1)] {
        if let Some(name) = values.get(key).and_then(Value::as_str) {
            if let Some(choice) = crate::catalog::model_for_text(name) {
                if slot == 0 {
                    settings.main_brain = choice.id.to_string();
                } else {
                    settings.bigger_brain = choice.id.to_string();
                }
            }
        }
    }
    settings.legacy_lyfeos = values;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn legacy_v2(values: Value) -> String {
        serde_json::json!({"version": 2, "values": values}).to_string()
    }

    #[test]
    fn first_run_creates_jarvis_file_and_imports_lyfeos_read_only() {
        let dir = tempfile::tempdir().unwrap();
        let legacy = dir.path().join("LyfeOS/Settings/config.json");
        fs::create_dir_all(legacy.parent().unwrap()).unwrap();
        let original = legacy_v2(serde_json::json!({
            "echo.model": {"type": "string", "value": "Qwen3 1.7B GGUF"},
            "echo.big_model": {"type": "string", "value": "huihui-gemma-4-12b-it"},
            "jarvis.host.engine_updates": {"type": "boolean", "value": false}
        }));
        fs::write(&legacy, &original).unwrap();
        let paths = Paths::custom(
            dir.path().join("Jarvis/settings.json"),
            dir.path().join("Jarvis/models"),
            Some(legacy.clone()),
        );
        let (settings, status) = JarvisSettings::load(&paths).unwrap();
        assert!(status.created);
        assert!(status.legacy_error.is_none());
        assert_eq!(status.migrated_keys, 3);
        assert_eq!(settings.main_brain, "qwen3-1.7b");
        assert_eq!(settings.bigger_brain, "gemma4-12b");
        assert_eq!(
            settings.legacy_lyfeos.get("jarvis.host.engine_updates"),
            Some(&Value::Bool(false))
        );
        assert!(paths.config_file.exists());
        // LyfeOS file is untouched.
        assert_eq!(fs::read_to_string(&legacy).unwrap(), original);
        // Second load reads the Jarvis file and does not migrate again.
        let (again, status2) = JarvisSettings::load(&paths).unwrap();
        assert!(!status2.created);
        assert_eq!(again, settings);
    }

    #[test]
    fn legacy_v1_is_not_migrated_or_written() {
        let dir = tempfile::tempdir().unwrap();
        let legacy = dir.path().join("LyfeOS/config.json");
        fs::create_dir_all(legacy.parent().unwrap()).unwrap();
        let original = serde_json::json!({"version": 1, "values": {"echo.model": "LFM 3"}}).to_string();
        fs::write(&legacy, &original).unwrap();
        let paths = Paths::custom(
            dir.path().join("Jarvis/settings.json"),
            dir.path().join("models"),
            Some(legacy.clone()),
        );
        let (settings, status) = JarvisSettings::load(&paths).unwrap();
        assert_eq!(settings.main_brain, "lfm3-1.7b");
        assert_eq!(status.migrated_keys, 0);
        assert!(status.legacy_note.unwrap().contains("version 1"));
        assert_eq!(fs::read_to_string(&legacy).unwrap(), original);
    }

    #[test]
    fn corrupt_or_half_written_settings_restore_the_last_saved_copy() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("settings.json");
        let paths = Paths::custom(file.clone(), dir.path().join("models"), None);
        let _ = JarvisSettings::load(&paths).unwrap();
        JarvisSettings::update(&paths, |settings| {
            settings.main_brain = "qwen3-0.6b".to_string();
            settings.bigger_brain = "qwen3-1.7b".to_string();
            settings.engine.model_path = Some(PathBuf::from("/models/brain.gguf"));
            Ok(())
        })
        .unwrap();
        assert!(backup_path(&file).is_file(), "saving must keep a backup");
        for broken in ["{ not json", "", "{\"version\":1,\"main_brain\":\"qwen"] {
            fs::write(&file, broken).unwrap();
            let (loaded, status) = JarvisSettings::load(&paths).expect("backup recovery");
            assert!(!status.created);
            assert_eq!(loaded.main_brain, "qwen3-0.6b");
            assert_eq!(loaded.bigger_brain, "qwen3-1.7b");
            assert_eq!(
                loaded.engine.model_path.as_deref(),
                Some(Path::new("/models/brain.gguf")),
                "the model choice must survive"
            );
            assert_eq!(
                fs::read_to_string(corrupt_path(&file)).unwrap(),
                broken,
                "the broken file is kept for inspection"
            );
            let raw: Value = serde_json::from_str(&fs::read_to_string(&file).unwrap()).unwrap();
            assert_eq!(raw["main_brain"], "qwen3-0.6b");
            assert!(backup_path(&file).is_file());
        }
    }

    #[test]
    fn an_unknown_newer_settings_version_is_not_recovered_over() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("settings.json");
        let paths = Paths::custom(file.clone(), dir.path().join("models"), None);
        let _ = JarvisSettings::load(&paths).unwrap();
        JarvisSettings::update(&paths, |settings| {
            settings.main_brain = "qwen3-0.6b".to_string();
            Ok(())
        })
        .unwrap();
        let newer = "{\"version\":99,\"main_brain\":\"future-model\"}";
        fs::write(&file, newer).unwrap();
        let error = JarvisSettings::load(&paths).unwrap_err();
        assert!(error.contains("uses settings version 99"), "{error}");
        assert_eq!(fs::read_to_string(&file).unwrap(), newer, "newer file stays untouched");
        assert!(!corrupt_path(&file).exists(), "a newer version is not corrupt");
    }

    #[test]
    fn invalid_jarvis_file_is_reported_not_overwritten() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("settings.json");
        fs::write(&file, "{ not json").unwrap();
        let paths = Paths::custom(file.clone(), dir.path().join("models"), None);
        let error = JarvisSettings::load(&paths).unwrap_err();
        assert!(error.contains("cannot parse"));
        assert_eq!(fs::read_to_string(&file).unwrap(), "{ not json");
    }

    #[test]
    fn old_partial_jarvis_file_loads_with_defaults_for_missing_fields() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("Jarvis/settings.json");
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        // An older or hand-edited file with only a few keys in nested blocks.
        fs::write(
            &file,
            r#"{
                "version": 1,
                "main_brain": "qwen3-0.6b",
                "engine": {"port": 9940},
                "strata": {},
                "magnitude": {},
                "monitor": {"vram_warn_percent": 80}
            }"#,
        )
        .unwrap();
        let paths = Paths::custom(file.clone(), dir.path().join("models"), None);
        let (settings, status) = JarvisSettings::load(&paths).unwrap();
        assert!(!status.created);
        assert_eq!(settings.main_brain, "qwen3-0.6b");
        assert_eq!(settings.engine.port, 9940);
        assert_eq!(settings.engine.context_tokens, 8192);
        assert_eq!(settings.engine.threads, None);
        assert_eq!(settings.strata.port, 8080);
        assert_eq!(settings.magnitude.port, 10100);
        assert_eq!(settings.monitor.vram_warn_percent, 80);
        assert_eq!(settings.monitor.context_warn_percent, DEFAULT_CONTEXT_WARN_PERCENT);
        assert_eq!(settings.startup.enabled, false);
        assert_eq!(settings.models_dir, dir.path().join("models"));
        // Saving the repaired shape keeps loading after a restart.
        settings.save(&paths).unwrap();
        let (again, _) = JarvisSettings::load(&paths).unwrap();
        assert_eq!(again, settings);
    }

    #[test]
    fn save_round_trip_keeps_values() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::custom(
            dir.path().join("Jarvis/settings.json"),
            dir.path().join("models"),
            None,
        );
        let (mut settings, _) = JarvisSettings::load(&paths).unwrap();
        settings.main_brain = "qwen3-1.7b".to_string();
        settings.engine.port = 9940;
        settings.engine.gpu_device = Some("Vulkan0".to_string());
        settings.monitor.vram_warn_percent = 80;
        settings.monitor.context_warn_percent = 75;
        settings.strata.port = 8081;
        settings.magnitude.port = 10101;
        settings.save(&paths).unwrap();
        let (loaded, status) = JarvisSettings::load(&paths).unwrap();
        assert!(!status.created);
        assert_eq!(loaded, settings);
    }

    #[test]
    fn minimal_jarvis_file_uses_sensible_defaults_and_threshold_bounds() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("settings.json");
        fs::write(
            &file,
            r#"{"version": 1, "legacy_lyfeos": {"jarvis.host.dflash2": true}}"#,
        )
        .unwrap();
        let paths = Paths::custom(file, dir.path().join("models"), None);
        let (settings, status) = JarvisSettings::load(&paths).unwrap();
        assert!(!status.created);
        assert_eq!(settings.main_brain, crate::catalog::DEFAULT_MAIN_BRAIN);
        assert_eq!(settings.bigger_brain, crate::catalog::DEFAULT_BIGGER_BRAIN);
        assert_eq!(settings.monitor.vram_warn_percent, 90);
        assert_eq!(settings.monitor.context_warn_percent, 85);
        assert_eq!(settings.strata.port, 8080);
        assert_eq!(settings.magnitude.port, 10100);
        assert_eq!(settings.legacy_lyfeos.get("jarvis.host.dflash2"), Some(&Value::Bool(true)));
        assert_eq!(PathBuf::from(&settings.models_dir), dir.path().join("models"));
        assert!(settings.monitor.validate().is_ok());
        let mut bad = MonitorConfig { vram_warn_percent: 0, context_warn_percent: 85 };
        assert!(bad.validate().is_err());
        bad.vram_warn_percent = 101;
        assert!(bad.validate().is_err());
        bad.vram_warn_percent = 100;
        assert!(bad.validate().is_ok());
    }

    #[cfg(any(unix, windows))]
    fn set_read_only(path: &Path, read_only: bool) {
        let mut permissions = fs::metadata(path).unwrap().permissions();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            permissions.set_mode(if read_only { 0o444 } else { 0o644 });
        }
        #[cfg(windows)]
        {
            permissions.set_readonly(read_only);
        }
        fs::set_permissions(path, permissions).unwrap();
    }

    #[cfg(any(unix, windows))]
    #[test]
    fn read_only_settings_file_loads_but_saves_are_refused_without_damage() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("Jarvis/settings.json");
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        let paths = Paths::custom(file.clone(), dir.path().join("models"), None);
        let (mut settings, _) = JarvisSettings::load(&paths).unwrap();
        settings.startup.enabled = true;
        settings.save(&paths).unwrap();
        let original = fs::read_to_string(&file).unwrap();
        set_read_only(&file, true);

        // The read-only file still loads and the screen can start.
        let (mut loaded, status) = JarvisSettings::load(&paths).unwrap();
        assert!(!status.created);
        assert_eq!(loaded.startup.enabled, true);

        // A save fails with a clear line and leaves the file and no temp file.
        loaded.startup.enabled = false;
        let error = loaded.save(&paths).unwrap_err();
        assert!(error.contains("read-only"), "{error}");
        assert!(error.contains(&file.display().to_string()), "{error}");
        assert_eq!(fs::read_to_string(&file).unwrap(), original);
        assert!(!paths.config_file.with_extension("json.tmp").exists());

        set_read_only(&file, false);
        loaded.startup.enabled = false;
        loaded.save(&paths).unwrap();
        let (again, _) = JarvisSettings::load(&paths).unwrap();
        assert_eq!(again.startup.enabled, false);
    }

    #[test]
    fn concurrent_updates_merge_without_losing_keys_or_corrupting_json() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::custom(
            dir.path().join("Jarvis/settings.json"),
            dir.path().join("Jarvis/models"),
            None,
        );
        JarvisSettings::load(&paths).unwrap();
        let mut handles = Vec::new();
        for worker in 0..4 {
            let paths = paths.clone();
            handles.push(std::thread::spawn(move || {
                for item in 0..10 {
                    let key = format!("test.worker{worker}.key{item}");
                    JarvisSettings::update(&paths, |settings| {
                        settings.legacy_lyfeos.insert(key.clone(), Value::from(item));
                        Ok(())
                    })
                    .unwrap();
                }
            }));
        }
        for handle in handles {
            handle.join().unwrap();
        }
        let (loaded, status) = JarvisSettings::load(&paths).unwrap();
        assert!(!status.created);
        for worker in 0..4 {
            for item in 0..10 {
                let key = format!("test.worker{worker}.key{item}");
                assert_eq!(loaded.legacy_lyfeos.get(&key), Some(&Value::from(item)), "{key}");
            }
        }
        let leftovers: Vec<String> = fs::read_dir(paths.config_file.parent().unwrap())
            .unwrap()
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter(|name| name.ends_with(".tmp"))
            .collect();
        assert!(leftovers.is_empty(), "temporary files left: {leftovers:?}");
    }

    #[test]
    fn startup_switch_is_off_by_default_and_saved_in_jarvis_settings() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::custom(
            dir.path().join("Jarvis/settings.json"),
            dir.path().join("models"),
            None,
        );
        let (mut settings, _) = JarvisSettings::load(&paths).unwrap();
        assert_eq!(settings.startup.enabled, false);
        let raw: Value = serde_json::from_str(&fs::read_to_string(&paths.config_file).unwrap()).unwrap();
        assert_eq!(raw["startup"]["enabled"], false);
        settings.startup.enabled = true;
        settings.save(&paths).unwrap();
        let (loaded, _) = JarvisSettings::load(&paths).unwrap();
        assert_eq!(loaded.startup.enabled, true);
        let raw: Value = serde_json::from_str(&fs::read_to_string(&paths.config_file).unwrap()).unwrap();
        assert_eq!(raw["startup"]["enabled"], true);
    }

    #[test]
    fn quiet_hours_are_off_by_default_wrap_midnight_and_reject_bad_times() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::custom(
            dir.path().join("Jarvis/settings.json"),
            dir.path().join("models"),
            None,
        );
        let (mut settings, _) = JarvisSettings::load(&paths).unwrap();
        assert!(!settings.quiet_hours.enabled, "off by default");
        assert_eq!(settings.quiet_hours.start, "22:00");
        assert_eq!(settings.quiet_hours.end, "07:00");
        assert_eq!(parse_hhmm("22:00"), Some(22 * 60));
        assert_eq!(parse_hhmm("07:00"), Some(7 * 60));
        assert_eq!(parse_hhmm("7:00"), None);
        assert_eq!(parse_hhmm("24:00"), None);
        assert_eq!(parse_hhmm("22:60"), None);
        assert_eq!(parse_hhmm("22:00:00"), None);

        let mut quiet = QuietHoursConfig::default();
        assert!(!quiet.is_quiet_minute(23 * 60), "off means never quiet");
        quiet.enabled = true;
        assert!(!quiet.is_quiet_minute(21 * 60 + 59));
        assert!(quiet.is_quiet_minute(22 * 60), "start is inside");
        assert!(quiet.is_quiet_minute(23 * 60 + 59));
        assert!(quiet.is_quiet_minute(0), "wraps over midnight");
        assert!(quiet.is_quiet_minute(6 * 60 + 59));
        assert!(!quiet.is_quiet_minute(7 * 60), "end is outside");
        assert!(!quiet.is_quiet_minute(12 * 60));

        let day = QuietHoursConfig {
            enabled: true,
            start: "09:30".to_string(),
            end: "17:00".to_string(),
        };
        assert!(!day.is_quiet_minute(9 * 60 + 29));
        assert!(day.is_quiet_minute(9 * 60 + 30));
        assert!(day.is_quiet_minute(16 * 60 + 59));
        assert!(!day.is_quiet_minute(17 * 60));

        let equal = QuietHoursConfig {
            enabled: true,
            start: "08:00".to_string(),
            end: "08:00".to_string(),
        };
        assert!(equal.validate().is_err());
        assert!(!equal.is_quiet_minute(8 * 60));
        assert!(QuietHoursConfig { start: "25:00".into(), ..quiet.clone() }.validate().is_err());
        assert!(QuietHoursConfig { end: "7:00".into(), ..quiet.clone() }.validate().is_err());

        settings.quiet_hours = QuietHoursConfig {
            enabled: true,
            start: "23:15".to_string(),
            end: "06:45".to_string(),
        };
        settings.save(&paths).unwrap();
        let (loaded, _) = JarvisSettings::load(&paths).unwrap();
        assert!(loaded.quiet_hours.enabled);
        assert_eq!(loaded.quiet_hours.start, "23:15");
        assert_eq!(loaded.quiet_hours.end, "06:45");
        let raw: Value = serde_json::from_str(&fs::read_to_string(&paths.config_file).unwrap()).unwrap();
        assert_eq!(raw["quiet_hours"]["enabled"], true);
        assert_eq!(raw["quiet_hours"]["start"], "23:15");
    }

    #[test]
    fn engine_logs_and_hotkeys_are_kept_per_engine_and_imported() {
        let paths = Paths::custom(
            PathBuf::from("/tmp/j/config/settings.json"),
            PathBuf::from("/tmp/j/models"),
            None,
        );
        assert_eq!(paths.engine_log_for("llama.cpp"), paths.engine_log);
        assert_eq!(
            paths.engine_log_for("strata"),
            PathBuf::from("/tmp/j/config/engine-strata.log")
        );
        assert_eq!(
            Paths::for_config(PathBuf::from("/tmp/j/config/settings.json"), None).api_key_file,
            PathBuf::from("/tmp/j/config/llama-api-key.txt")
        );
    }

    #[test]
    fn setup_is_offered_until_someone_finishes_it_but_not_for_files_from_before_it() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::custom(dir.path().join("settings.json"), dir.path().join("models"), None);
        JarvisSettings::load(&paths).unwrap();
        // The second start, such as after the host or a server in the background made the file.
        assert!(!JarvisSettings::load(&paths).unwrap().0.setup.completed);

        fs::write(&paths.config_file, r#"{"version": 1}"#).unwrap();
        assert!(JarvisSettings::load(&paths).unwrap().0.setup.completed);
    }

    #[test]
    fn speech_model_defaults_to_nano_and_survives_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::custom(
            dir.path().join("config/settings.json"),
            dir.path().join("models"),
            None,
        );
        let (fresh, _) = JarvisSettings::load(&paths).unwrap();
        assert_eq!(fresh.speech_model, "cohere-transcribe-2-nano");
        // An old file with no speech_model key still loads with the default.
        let old = serde_json::json!({
            "version": 1,
            "main_brain": "qwen3-0.6b",
            "models_dir": paths.models_dir,
        });
        std::fs::write(&paths.config_file, serde_json::to_vec(&old).unwrap()).unwrap();
        let (loaded, _) = JarvisSettings::load(&paths).unwrap();
        assert_eq!(loaded.speech_model, "cohere-transcribe-2-nano");
        assert_eq!(loaded.main_brain, "qwen3-0.6b");
        // Saving a choice and loading it again survives a restart.
        JarvisSettings::update(&paths, |settings| {
            settings.speech_model = "parakeet-ultra".to_string();
            Ok(())
        })
        .unwrap();
        let (restarted, _) = JarvisSettings::load(&paths).unwrap();
        assert_eq!(restarted.speech_model, "parakeet-ultra");
    }
}
