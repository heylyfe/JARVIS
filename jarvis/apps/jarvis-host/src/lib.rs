mod apps;
mod config;
mod core_adapter;
mod desktop_agent;
mod early_speech;
mod engine_updates;
mod game_mode;
mod gemma;
mod gpu_answer;
mod host;
mod hotkey;
mod media_control;
mod model_keeper;
mod notes;
mod own_memory;
mod pc_control;
mod quick_answers;
mod resource;
mod settings_bridge;
mod sound_control;
mod supervision;
mod timers;
mod voice_timers;
mod watch;
mod weather;

pub use apps::{VoiceApp, VoiceAppDefinition, VoiceAppRoot, VoiceAppTable, VOICE_APP_DEFINITIONS};
pub use config::{load_host_settings, HostSettings};
pub use core_adapter::HostCoreAdapter;
pub use desktop_agent::{DesktopAgentPort, DesktopJobCard, DesktopTask};
pub use engine_updates::look_for_engine_updates;
pub use host::{
    run_host, run_host_watched, FakeAudioInput, HostControl, HostRenderer, SilentAudioInput,
    VoiceHost,
};
#[cfg(windows)]
pub use hotkey::WindowsHotkey;
pub use hotkey::{
    platform_hotkey, platform_panic_hotkey, HotkeyBackend, NoopHotkey, ECHO_PANIC_HOTKEY,
};
pub use notes::{NoteReading, NoteVault, MAX_NOTE_CHARS};
#[cfg(windows)]
pub use own_memory::engines_memory;
pub use own_memory::{OwnEngines, SeenMemory};
pub use resource::{ActivityPoll, FixedActivity, ResourceEngineActivity, WithSession};
pub use settings_bridge::{MonitorSource, SettingsMonitor};
pub use supervision::{ConsoleTts, QuietTts, RestartingTtsProvider};
pub use voice_timers::TimerAlert;
pub use watch::{HostWatch, WatchUpdate};
