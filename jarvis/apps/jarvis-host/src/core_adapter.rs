use crate::apps::VoiceAppTable;
use crate::desktop_agent::{
    DesktopAgentPort, DesktopAgentTool, DesktopContext, DesktopState, DesktopTask,
};
use crate::early_speech::EarlySpeech;
use crate::gemma::{self, Gemma};
use crate::media_control;
use crate::model_keeper::ModelKeeper;
use crate::notes::{parse_note_command, NoteVault};
use crate::pc_control::{self, sorry};
use crate::game_mode;
use crate::gpu_answer;
use crate::quick_answers;
use crate::settings_bridge::{MonitorSource, SettingsMonitor};
use crate::voice_timers::{self, TimerAlert, TimerIntent, VoiceTimers};
use crate::{sound_control, timers, weather};
use chrono::{DateTime, Local};
use daily_core::time::{system_now, system_zone};
use jarvis_core::adapters::LauncherPort;
use jarvis_core::llama_server::ENGINE_STARTING_MESSAGE;
use jarvis_core::macros::LocalMacros;
use jarvis_core::model::{Guest, ModelProvider, ModelSpec};
use jarvis_core::setups::LocalSetups;
use jarvis_core::tools::ToolAdapters;
use jarvis_core::voice::TranscriptionResult;
use jarvis_core::{
    CancelToken, CoreError, JarvisCore, Language as CoreLanguage, PermissionPolicy, TurnResult,
};
use lyfe_voice::contract::{
    Language, Transcription, TtsRequest, VoiceInputEvent, VOICE_CONTRACT_VERSION,
};
use lyfe_voice::core::{CoreAdapter, CoreDirective};
use lyfe_voice::error::{VoiceError, VoiceResult};
use lyfe_voice::CancellationToken;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// The keeper spaces its own tries, and a game may end right after it began.
const MODEL_RELOAD_COOLDOWN: Duration = Duration::ZERO;

type ScreenWatcher = Box<dyn Fn(bool) + Send + Sync>;

pub struct HostCoreAdapter {
    core: Arc<Mutex<JarvisCore>>,
    keeper: Option<ModelKeeper>,
    /// Gemma, while the person talks with it, and when they last spoke.
    gemma: Mutex<Option<(Arc<Gemma>, Instant)>>,
    gemma_pick: Option<gemma::GemmaPick>,
    /// Stops the answer that is being worked out.
    turn: Mutex<CancelToken>,
    answering: AtomicBool,
    apps: VoiceAppTable,
    notes: NoteVault,
    desktop: Option<DesktopContext>,
    /// Voice timers saved beside Jarvis's settings file, when configured.
    timers: Mutex<Option<VoiceTimers>>,
    /// Clock's own file and when it was last looked at, when this program has
    /// to ring what is in it. Held while a voice command changes that file.
    clock: Mutex<Option<(PathBuf, i64)>>,
    /// Long Echo job cards saved beside Jarvis's settings file, when configured.
    echo_jobs_path: Mutex<Option<PathBuf>>,
    /// Reads the Monitor snapshot and controls the managed engine through the
    /// local settings server.
    monitor: Arc<dyn MonitorSource>,
    /// True from "game mode on" until "game mode off".
    game_mode: AtomicBool,
    /// Short words for the pill, shown by the host loop after the answer.
    pill_notice: Mutex<Option<String>>,
    /// False while a game, a full-screen app or the lock screen is in front.
    screen_free: AtomicBool,
    /// Echo works, so a spoken "stop" ends it, also without the talk key.
    stoppable: AtomicBool,
    screen_watcher: Option<ScreenWatcher>,
    rest_watcher: Option<ScreenWatcher>,
    at_rest: AtomicBool,
    /// False for big speech models, so reading at pauses never delays the final text.
    drafts: AtomicBool,
    cancel: CancelToken,
    next_request_id: AtomicU64,
}

impl HostCoreAdapter {
    pub fn new() -> VoiceResult<Self> {
        let core = JarvisCore::builder()
            .with_model_reload_cooldown(MODEL_RELOAD_COOLDOWN)
            .build()
            .map_err(|error| VoiceError::Core(error.to_string()))?;
        Ok(Self::with_core(core))
    }

    pub fn with_desktop_agent(port: Arc<dyn DesktopAgentPort>) -> VoiceResult<Self> {
        let mut adapter = Self::new()?;
        adapter.attach_desktop_agent(port)?;
        Ok(adapter)
    }

    pub fn with_app_launcher(
        apps: VoiceAppTable,
        launcher: Arc<dyn LauncherPort>,
    ) -> VoiceResult<Self> {
        Self::with_app_launcher_and_notes(apps, launcher, NoteVault::from_user())
    }

    pub fn with_app_launcher_and_notes(
        apps: VoiceAppTable,
        launcher: Arc<dyn LauncherPort>,
        notes: NoteVault,
    ) -> VoiceResult<Self> {
        let mut policy = PermissionPolicy::default();
        policy.set_launch_enabled(true);
        for app in apps.iter() {
            policy.allow_root(app.path().to_path_buf());
        }
        let mut adapters = ToolAdapters {
            launcher,
            ..ToolAdapters::default()
        };
        if let Some(macros) = LocalMacros::for_user() {
            adapters.macros = Arc::new(macros);
        }
        if let Some(setups) = LocalSetups::for_user() {
            adapters.setups = Arc::new(setups);
        }
        let core = JarvisCore::builder()
            .with_policy(policy)
            .with_adapters(adapters)
            .with_model_reload_cooldown(MODEL_RELOAD_COOLDOWN)
            .build()
            .map_err(|error| VoiceError::Core(error.to_string()))?;
        Ok(Self::with_core_and_apps(core, apps, notes))
    }

    #[cfg(windows)]
    pub fn with_native_apps(apps: VoiceAppTable) -> VoiceResult<Self> {
        Self::with_native_apps_and_notes(apps, NoteVault::from_user())
    }

    #[cfg(windows)]
    pub fn with_native_apps_and_notes(apps: VoiceAppTable, notes: NoteVault) -> VoiceResult<Self> {
        Self::with_app_launcher_and_notes(
            apps,
            Arc::new(jarvis_core::adapters::NativeLauncher),
            notes,
        )
    }

    #[cfg(not(windows))]
    pub fn with_native_apps(apps: VoiceAppTable) -> VoiceResult<Self> {
        Self::with_native_apps_and_notes(apps, NoteVault::from_user())
    }

    /// On Linux the Windows app shortcut table is empty. Live voice still
    /// starts, with Core commands, notes, Echo tasks and answers working.
    #[cfg(not(windows))]
    pub fn with_native_apps_and_notes(
        apps: VoiceAppTable,
        notes: NoteVault,
    ) -> VoiceResult<Self> {
        let core = JarvisCore::builder()
            .with_model_reload_cooldown(MODEL_RELOAD_COOLDOWN)
            .build()
            .map_err(|error| VoiceError::Core(error.to_string()))?;
        Ok(Self::with_core_and_apps(core, apps, notes))
    }

    pub fn with_core(core: JarvisCore) -> Self {
        Self::with_core_and_apps(core, VoiceAppTable::default(), NoteVault::from_user())
    }

    fn with_core_and_apps(core: JarvisCore, apps: VoiceAppTable, notes: NoteVault) -> Self {
        Self {
            core: Arc::new(Mutex::new(core)),
            keeper: None,
            gemma: Mutex::new(None),
            gemma_pick: None,
            turn: Mutex::new(CancelToken::new()),
            answering: AtomicBool::new(false),
            apps,
            notes,
            desktop: None,
            timers: Mutex::new(None),
            clock: Mutex::new(None),
            echo_jobs_path: Mutex::new(None),
            monitor: Arc::new(SettingsMonitor),
            game_mode: AtomicBool::new(false),
            pill_notice: Mutex::new(None),
            screen_free: AtomicBool::new(false),
            stoppable: AtomicBool::new(false),
            screen_watcher: None,
            rest_watcher: None,
            at_rest: AtomicBool::new(true),
            drafts: AtomicBool::new(true),
            cancel: CancelToken::new(),
            next_request_id: AtomicU64::new(1),
        }
    }

    pub fn attach_desktop_agent(&mut self, port: Arc<dyn DesktopAgentPort>) -> VoiceResult<()> {
        self.attach(port, false)
    }

    /// Spoken tasks start at once and Echo does them itself. Only for
    /// push-to-talk, where holding the key proves a person is speaking.
    pub fn attach_hands_on_agent(&mut self, port: Arc<dyn DesktopAgentPort>) -> VoiceResult<()> {
        self.attach(port, true)
    }

    /// Answers questions with this model, and keeps it loaded from the first
    /// `rest_model(false)` on.
    pub fn attach_model(
        &mut self,
        spec: ModelSpec,
        provider: Box<dyn ModelProvider>,
        language: Language,
    ) -> VoiceResult<()> {
        self.lock_core()?
            .set_primary_model(spec, provider)
            .map_err(map_core_error)?;
        self.keeper = Some(
            ModelKeeper::start(Arc::clone(&self.core), to_core_language(language))
                .map_err(VoiceError::Core)?,
        );
        Ok(())
    }

    /// Tell the adapter if the PC needs its memory for something else, such as
    /// a game. The model then leaves memory; short commands keep working.
    pub fn rest_model(&self, rest: bool) {
        let was_resting = self.at_rest.swap(rest, Ordering::AcqRel);
        if let Some(watcher) = self.rest_watcher.as_ref().filter(|_| rest || was_resting) {
            watcher(rest);
        }
        let changed = self.keeper.as_ref().is_some_and(|keeper| keeper.rest(rest));
        if rest && (changed || !was_resting) {
            self.interrupt_answer();
            self.dismiss_gemma();
        }
    }

    /// Replaces the Monitor reader, for tests.
    pub fn use_monitor_source(&mut self, monitor: Arc<dyn MonitorSource>) {
        self.monitor = monitor;
    }

    /// True while game mode keeps the model unloaded.
    pub fn game_mode(&self) -> bool {
        self.game_mode.load(Ordering::Acquire)
    }

    /// The pill notice left by the last answer, if any.
    pub fn take_pill_notice(&self) -> Option<String> {
        self.pill_notice.lock().ok().and_then(|mut notice| notice.take())
    }

    fn set_pill_notice(&self, text: &str) {
        if let Ok(mut notice) = self.pill_notice.lock() {
            *notice = Some(text.to_string());
        }
    }

    fn set_game_mode(&self, on: bool) {
        self.game_mode.store(on, Ordering::Release);
        self.rest_model(on);
    }

    fn echo_job_running(&self) -> Result<bool, String> {
        let local_open = match self.look_at_desktop_task() {
            Ok(Some(task)) => task.is_open(),
            Ok(None) => false,
            Err(error) if error.to_string().contains("not running") => false,
            Err(error) => return Err(error.to_string()),
        };
        if local_open {
            return Ok(true);
        }
        let Some(context) = self.desktop.as_ref() else {
            return Ok(false);
        };
        match context.port.active_task() {
            Ok(running) => Ok(running),
            Err(error) if error.to_string().contains("not running") => Ok(false),
            Err(error) => Err(error.to_string()),
        }
    }

    fn game_mode_answer(&self, intent: game_mode::Intent) -> String {
        match intent {
            game_mode::Intent::On => {
                let running = match self.echo_job_running() {
                    Ok(running) => running,
                    Err(error) => {
                        self.set_pill_notice("Game mode not on: Echo could not be checked");
                        return format!(
                            "I could not check whether Echo is working: {error} Game mode is not on."
                        );
                    }
                };
                if running {
                    self.set_pill_notice("Game mode waits: Echo is still working");
                    return "Echo is still working on a job. I will not unload the model while it runs. Wait for it to finish or stop it first.".to_string();
                }
                if let Err(error) = self.monitor.engine_stop() {
                    self.set_pill_notice("Game mode not on: engine did not stop");
                    return format!("I could not stop the engine: {error} Game mode is not on.");
                }
                let echo_paused = match self.freeze_echo() {
                    Ok(paused) => paused,
                    Err(error) => {
                        let reason = error.to_string();
                        self.set_game_mode(true);
                        if reason.to_ascii_lowercase().contains("not running") {
                            self.set_pill_notice("Game mode on: model unloaded, engine stopped, Echo not running");
                            return "Game mode on. The model is unloaded and the engine is stopped. Echo was not running, so it is not paused.".to_string();
                        }
                        self.set_pill_notice("Game mode on: engine stopped, Echo could not be paused");
                        return format!("Game mode on. The model is unloaded and the engine is stopped, but Echo could not be paused: {reason}");
                    }
                };
                self.set_game_mode(true);
                if echo_paused {
                    self.set_pill_notice("Game mode on: model unloaded, engine stopped, Echo paused");
                    "Game mode on. The model is unloaded, the engine is stopped, and Echo is paused.".to_string()
                } else {
                    self.set_pill_notice("Game mode on: model unloaded, engine stopped, Echo not running");
                    "Game mode on. The model is unloaded and the engine is stopped. Echo was not running, so it is not paused.".to_string()
                }
            }
            game_mode::Intent::Off => {
                let was_on = self.game_mode();
                if let Err(error) = self.monitor.engine_start() {
                    if was_on {
                        self.set_pill_notice("Game mode stays on: engine did not start");
                        return format!(
                            "I could not start the engine: {error} Game mode is still on."
                        );
                    }
                    return format!(
                        "I could not start the engine: {error} Game mode is off."
                    );
                }
                self.set_game_mode(false);
                let echo_resumed = match self.resume_echo() {
                    Ok(resumed) => resumed,
                    Err(error) => {
                        let reason = error.to_string();
                        if !reason.to_ascii_lowercase().contains("not running") {
                            self.set_pill_notice("Game mode off: engine starting, Echo could not be resumed");
                            return format!("Game mode off. The engine is starting with your saved settings, but Echo could not be resumed: {reason}");
                        }
                        false
                    }
                };
                if echo_resumed {
                    self.set_pill_notice("Game mode off: engine starting, Echo resumed");
                    "Game mode off. The engine is starting with your saved settings, and Echo can go on.".to_string()
                } else {
                    self.set_pill_notice("Game mode off: engine starting");
                    "Game mode off. The engine is starting with your saved settings.".to_string()
                }
            }
        }
    }

    /// Files beside the Jarvis settings file: voice timers live in the same
    /// settings folder.
    pub fn use_jarvis_paths(&mut self, paths: &jarvis_settings::settings::Paths) {
        let path = voice_timers::timers_path(&paths.config_file);
        let store = match VoiceTimers::load(path.clone()) {
            Ok(store) => store,
            Err(error) => {
                eprintln!("jarvis-host: could not load voice timers: {error}");
                VoiceTimers::empty(path)
            }
        };
        if let Ok(mut timers) = self.timers.lock() {
            *timers = Some(store);
        }
        if let Ok(mut echo_jobs) = self.echo_jobs_path.lock() {
            *echo_jobs = Some(paths.echo_jobs.clone());
        }
    }

    /// Saves a long Echo job's card in the capped local log in the settings
    /// folder, when a path was configured.
    pub fn record_echo_job(&self, task: &DesktopTask, at_ms: u64) {
        let Some(card) = task.job_card.as_ref() else {
            return;
        };
        let Ok(path) = self.echo_jobs_path.lock().map(|path| path.clone()) else {
            return;
        };
        let Some(path) = path else {
            return;
        };
        let job = jarvis_settings::echo_jobs::EchoJob {
            id: 0,
            task_id: task.id,
            title: task.title.clone(),
            at_ms,
            actions: card.actions.clone(),
            undo: card.undo.clone(),
            undo_note: card.undo_note.clone(),
            undone: false,
        };
        if let Err(error) = jarvis_settings::echo_jobs::record(&path, job) {
            eprintln!("jarvis-host: could not save Echo job card: {error}");
        }
    }

    /// Answers a timer command. None when the words are not one.
    pub fn timer_answer(&self, text: &str, now: DateTime<Local>) -> Option<String> {
        let intent = voice_timers::parse(text, now)?;
        // Clock's parser knows more phrases, such as "for 30 seconds" or "to
        // call Sam at 5", and has timers of its own that can be cancelled.
        // "Remind me at" stays strict: a bad time such as 24:00 is asked again.
        let for_clock = !crate::quick_answers::asked(text).starts_with("remind me at ")
            && timers::parse(text, now.with_timezone(&chrono_tz::UTC))
                .is_some_and(|(ask, _)| !matches!(ask, timers::Ask::Unclear { .. }));
        let mut guard = self.timers.lock().ok()?;
        let store = guard.as_mut()?;
        let now_ms = now.timestamp_millis();
        let answer = match intent {
            TimerIntent::Add {
                kind,
                label,
                due_ms,
            } => match store.add(kind, label, due_ms, now_ms) {
                Ok(entry) => match entry.kind {
                    voice_timers::TimerKind::Timer => format!(
                        "Timer set for {}.",
                        voice_timers::human_duration(entry.due_ms.saturating_sub(now_ms))
                    ),
                    voice_timers::TimerKind::Reminder => format!(
                        "Reminder set for {}: {}.",
                        voice_timers::format_clock(entry.due_ms),
                        entry.label
                    ),
                },
                Err(error) => format!("I could not save that timer: {error}."),
            },
            TimerIntent::CancelOne { kind } => match store.cancel_one(kind) {
                Ok(Some(entry)) => match entry.kind {
                    voice_timers::TimerKind::Timer => "Timer cancelled.".to_string(),
                    voice_timers::TimerKind::Reminder => "Reminder cancelled.".to_string(),
                },
                Ok(None) if for_clock => return None,
                Ok(None) => "There is no timer running.".to_string(),
                Err(error) => format!("I could not cancel that timer: {error}."),
            },
            TimerIntent::CancelAll => match store.cancel_all() {
                Ok(0) if for_clock => return None,
                Ok(0) => "There are no timers running.".to_string(),
                Ok(_) => "All timers cancelled.".to_string(),
                Err(error) => format!("I could not cancel the timers: {error}."),
            },
            TimerIntent::Invalid { .. } if for_clock => return None,
            TimerIntent::Invalid { message } => message,
        };
        Some(answer)
    }

    /// Removes and returns timers that are due. Saved before speaking so a
    /// crash cannot fire the same timer twice.
    pub fn poll_voice_timers(&self, now_ms: i64) -> Vec<TimerAlert> {
        let mut alerts = self.clock_alerts(now_ms);
        let Ok(mut guard) = self.timers.lock() else {
            return alerts;
        };
        let Some(store) = guard.as_mut() else {
            return alerts;
        };
        match store.take_due(now_ms) {
            Ok(due) => alerts.extend(due.iter().map(voice_timers::alert_for)),
            Err(error) => eprintln!("jarvis-host: could not fire voice timers: {error}"),
        }
        alerts
    }

    /// Rings the timers and alarms in Clock's file from here. Windows does
    /// that itself; on Linux nothing else would.
    pub fn ring_clock(&self, clock_file: PathBuf) {
        if let Ok(mut clock) = self.clock.lock() {
            *clock = Some((clock_file, 0));
        }
    }

    fn clock_alerts(&self, now_ms: i64) -> Vec<TimerAlert> {
        let Ok(mut guard) = self.clock.lock() else {
            return Vec::new();
        };
        let Some((path, looked)) = guard.as_mut() else {
            return Vec::new();
        };
        if now_ms.saturating_sub(*looked).abs() < 1_000 {
            return Vec::new();
        }
        *looked = now_ms;
        timers::take_due(path, now_ms).unwrap_or_else(|error| {
            eprintln!("jarvis-host: could not ring Clock's timers: {error}");
            Vec::new()
        })
    }

    /// Text for the soonest running timer, for the pill.
    pub fn timer_countdown(&self, now_ms: i64) -> Option<String> {
        let store = self.timers.lock().ok()?;
        store.as_ref()?.countdown(now_ms)
    }

    /// Where the bigger model is picked: the Jarvis settings file. None is
    /// the per-user Jarvis settings file.
    pub fn use_settings(&mut self, path: Option<PathBuf>) {
        self.gemma_pick = match gemma::pick(path.as_deref()) {
            Ok(pick) => pick,
            Err(error) => {
                eprintln!("jarvis-host: cannot read bigger-model settings: {error}");
                None
            }
        };
    }

    /// Who the person talks with, if not JARVIS's own model. Gemma leaves by
    /// itself after a while without a word.
    pub fn guest(&self, now: Instant) -> Option<&'static str> {
        let last = self.gemma.lock().ok()?.as_ref()?.1;
        if now.saturating_duration_since(last) >= gemma::STAYS && !self.answering() {
            self.dismiss_gemma();
            return None;
        }
        Some(gemma::NAME)
    }

    /// The person talks, so Gemma stays.
    pub fn keep_guest(&self) {
        if let Ok(mut gemma) = self.gemma.lock() {
            if let Some((_, last)) = gemma.as_mut() {
                *last = Instant::now();
            }
        }
    }

    /// Gives Gemma's memory back. False when Gemma was not here.
    fn dismiss_gemma(&self) -> bool {
        let gemma = self.gemma.lock().ok().and_then(|mut gemma| gemma.take());
        gemma.map(|(gemma, _)| gemma.unload()).is_some()
    }

    /// "Summon Gemma" and "back to LFM". None when it was cancelled.
    fn change_guest(
        &self,
        ask: gemma::Ask,
        language: Language,
        say: &mut dyn FnMut(&str),
    ) -> Option<&'static str> {
        use gemma::Line;
        let line = match ask {
            gemma::Ask::Leave if self.dismiss_gemma() => Line::Left,
            gemma::Ask::Leave => Line::NotHere,
            gemma::Ask::Come if self.guest(Instant::now()).is_some() => {
                self.keep_guest();
                Line::AlreadyHere
            }
            gemma::Ask::Come => {
                let turn = CancelToken::new();
                if let Ok(mut current) = self.turn.lock() {
                    *current = turn.clone();
                }
                // Set after the token: a game that starts now is seen here, or
                // cancels the token.
                if self.at_rest.load(Ordering::Acquire) {
                    return Some(Line::NoMemory.text(language));
                }
                say(Line::Coming.text(language));
                self.answering.store(true, Ordering::Release);
                let came = Gemma::summon(self.gemma_pick.as_ref(), language, &turn);
                self.answering.store(false, Ordering::Release);
                match came {
                    Ok(came) => {
                        if let Ok(mut gemma) = self.gemma.lock() {
                            *gemma = Some((Arc::new(came), Instant::now()));
                        }
                        // It may have finished loading just as a game began.
                        if self.at_rest.load(Ordering::Acquire) {
                            self.dismiss_gemma();
                            Line::NoMemory
                        } else {
                            Line::Here
                        }
                    }
                    Err(_) if self.at_rest.load(Ordering::Acquire) => Line::NoMemory,
                    Err(_) if turn.is_cancelled() => return None,
                    Err(line) => line,
                }
            }
        };
        Some(line.text(language))
    }

    /// Drops the answer that is being worked out, if there is one.
    pub fn interrupt_answer(&self) {
        if let Ok(turn) = self.turn.lock() {
            turn.cancel();
        }
    }

    /// True while an answer is being worked out, also when its first
    /// sentences can already be heard.
    pub fn answering(&self) -> bool {
        self.answering.load(Ordering::Acquire)
    }

    fn resting(&self) -> bool {
        self.keeper.as_ref().is_some_and(ModelKeeper::resting)
    }

    /// Lets the speech pipeline read drafts at pauses. Big speech models turn
    /// this off: a slow draft would hold the worker and delay the final text.
    pub fn allow_drafts(&self, allow: bool) {
        self.drafts.store(allow, Ordering::Release);
    }

    fn lock_core(&self) -> VoiceResult<MutexGuard<'_, JarvisCore>> {
        self.core
            .lock()
            .map_err(|_| VoiceError::Core("JARVIS Core lock is poisoned".to_string()))
    }

    /// Called with false when JARVIS may use memory again, and with true again
    /// and again while the PC needs it.
    pub fn on_rest(&mut self, watcher: impl Fn(bool) + Send + Sync + 'static) {
        self.rest_watcher = Some(Box::new(watcher));
    }

    /// Called with true when the screen becomes free, and with false again and
    /// again while a game is in front, to give memory back to it.
    pub fn on_screen_free(&mut self, watcher: impl Fn(bool) + Send + Sync + 'static) {
        self.screen_watcher = Some(Box::new(watcher));
    }

    /// Tell the adapter if something Echo must not act on is in front.
    /// A hands-on task that is running then stops.
    pub fn set_screen_free(&self, free: bool) -> VoiceResult<()> {
        let was_free = self.screen_free.swap(free, Ordering::AcqRel);
        if let Some(watcher) = self.screen_watcher.as_ref().filter(|_| !free || !was_free) {
            watcher(free);
        }
        if !free && self.hands_on() {
            self.cancel_desktop_task()?;
        }
        Ok(())
    }

    fn hands_on(&self) -> bool {
        self.desktop
            .as_ref()
            .is_some_and(|desktop| desktop.hands_on)
    }

    /// Puts right a misheard "Echo", and with hands-on control adds it to a
    /// known command, so "scroll down" is enough.
    fn echo_request(&self, text: &str) -> String {
        if self.desktop.is_none() {
            return text.to_string();
        }
        if let Some(request) = after_echo(text) {
            return format!("Echo, {request}");
        }
        if self.hands_on()
            && self.apps.resolve(text).is_none()
            && desktop_agent::instant::is_command(text)
        {
            return format!("Echo, {}", text.trim());
        }
        text.to_string()
    }

    /// What JARVIS can say or do itself, without the language model.
    fn quick_answer(&self, text: &str, heard: CoreLanguage) -> Option<(String, Language)> {
        if let Some(intent) = game_mode::parse(text) {
            return Some((self.game_mode_answer(intent), Language::English));
        }
        if gpu_answer::is_question(text) {
            return Some((
                gpu_answer::answer(self.monitor.monitor().as_ref()),
                Language::English,
            ));
        }
        if let Some(answer) = media_control::answer(text) {
            return Some(answer);
        }
        let now = system_now();
        let here = system_zone().unwrap_or(chrono_tz::UTC);
        if let Some(now) = DateTime::from_timestamp_millis(now.unix_ms as i64) {
            let answer = quick_answers::answer(
                text,
                now.with_timezone(&here),
                now.timestamp_subsec_millis().into(),
            );
            if answer.is_some() {
                return answer;
            }
            if let Some(answer) = self.timer_answer(text, Local::now()) {
                return Some((answer, Language::English));
            }
            if let Some((ask, language)) = timers::parse(text, now.with_timezone(&here)) {
                let _clock = self.clock.lock();
                let said = daily_core::runtime::system_app()
                    .map_err(|error| error.to_string())
                    .and_then(|mut daily| {
                        timers::run(&mut daily, ask, language, now.with_timezone(&here))
                    });
                return Some((
                    said.unwrap_or_else(|error| sorry(&error, language)),
                    language,
                ));
            }
        }
        if let Some(answer) = weather::answer(text) {
            return Some(answer);
        }
        if let Some(answer) = pc_control::answer(text).or_else(|| sound_control::answer(text)) {
            return Some(answer);
        }
        // Echo does these, but only takes them without its name hands-on.
        // Clear screen requests go to Core, which asks before Echo acts.
        (self.desktop.is_some()
            && !self.hands_on()
            && self.apps.resolve(text).is_none()
            && desktop_agent::instant::is_command(text)
            && !jarvis_core::router::is_screen_request(text)
            && !text.trim_start().to_lowercase().starts_with("open "))
        .then(|| {
            let (hint, language) = match heard {
                CoreLanguage::French => (
                    "Dites Echo d'abord, ou activez « Echo: do what I say » dans les réglages.",
                    Language::French,
                ),
                _ => (
                    "Say Echo first, or turn on Echo: do what I say, in Settings.",
                    Language::English,
                ),
            };
            (hint.to_string(), language)
        })
    }

    fn attach(&mut self, port: Arc<dyn DesktopAgentPort>, hands_on: bool) -> VoiceResult<()> {
        let context = DesktopContext {
            port,
            state: Arc::new(Mutex::new(DesktopState::default())),
            hands_on,
        };
        let mut core = self.lock_core()?;
        let tools = core.tools_mut();
        tools.policy_mut().set_launch_enabled(true);
        tools.policy_mut().allow_tool("desktop_agent");
        tools.policy_mut().allow_tool("screen_task");
        tools
            .register(Box::new(DesktopAgentTool::new("desktop_agent", context.clone())))
            // What the language model asks for on the screen goes the same way.
            .and_then(|()| {
                tools.replace(Box::new(DesktopAgentTool::new("screen_task", context.clone())))
            })
            .map_err(map_core_error)?;
        drop(core);
        self.desktop = Some(context);
        Ok(())
    }

    pub fn cancel(&self) {
        if let Err(error) = self.cancel_desktop_task() {
            eprintln!("jarvis-host: could not stop Desktop Agent during shutdown: {error}");
        }
        self.cancel.cancel();
        self.interrupt_answer();
        if let Some(keeper) = &self.keeper {
            keeper.stop();
        }
        let gemma = self.gemma.lock().ok().and_then(|mut gemma| gemma.take());
        // This program is about to end, and would take the request with it.
        if let Some(unloading) = gemma.and_then(|(gemma, _)| gemma.unload()) {
            let _ = unloading.join();
        }
    }

    pub fn pending_confirmation_id(&self) -> VoiceResult<Option<String>> {
        let core = self.lock_core()?;
        Ok(core
            .status()
            .pending_confirmation
            .map(|pending| pending.id().to_string()))
    }

    pub fn poll_desktop_task(&self) -> VoiceResult<Option<DesktopTask>> {
        let task = self.look_at_desktop_task();
        // Not while it only watches the screen, which can take an hour.
        let works = matches!(&task, Ok(Some(task)) if task.is_running() || task.waits_for_person());
        self.stoppable.store(works, Ordering::Release);
        task
    }

    fn look_at_desktop_task(&self) -> VoiceResult<Option<DesktopTask>> {
        let Some(context) = self.desktop.clone() else {
            return Ok(None);
        };
        let current = context
            .state
            .lock()
            .map_err(|_| VoiceError::Core("Desktop Agent state lock is poisoned".into()))?
            .current
            .clone();
        let Some(current) = current else {
            return Ok(None);
        };
        if !current.is_open() {
            return Ok(Some(current));
        }
        let updated = match context.port.task_status(current.id, &CancelToken::new()) {
            Ok(task) => task,
            Err(error) if lost_desktop_task(&error) => {
                let mut state = context
                    .state
                    .lock()
                    .map_err(|_| VoiceError::Core("Desktop Agent state lock is poisoned".into()))?;
                if state.current.as_ref().map(|task| task.id) == Some(current.id) {
                    let lost = DesktopTask {
                        state: "stopped".into(),
                        outcome: Some("stopped".into()),
                        notes: vec!["Echo session ended before the outcome was known".into()],
                        ..current.clone()
                    };
                    state.current = Some(lost.clone());
                    return Ok(Some(lost));
                }
                return Ok(state.current.clone());
            }
            Err(error) => return Err(map_core_error(error)),
        };
        let mut state = context
            .state
            .lock()
            .map_err(|_| VoiceError::Core("Desktop Agent state lock is poisoned".into()))?;
        if state.current.as_ref().map(|task| task.id) == Some(current.id) {
            state.current = Some(updated.clone());
            return Ok(Some(updated));
        }
        Ok(state.current.clone())
    }

    /// Stops every mouse and keyboard action Echo is doing. True when Echo
    /// was there to freeze.
    pub fn freeze_echo(&self) -> VoiceResult<bool> {
        let Some(context) = self.desktop.as_ref() else {
            return Ok(false);
        };
        context.port.freeze().map_err(map_core_error)
    }

    /// Lets Echo go on after a freeze.
    pub fn resume_echo(&self) -> VoiceResult<bool> {
        let Some(context) = self.desktop.as_ref() else {
            return Ok(false);
        };
        context.port.resume().map_err(map_core_error)
    }

    /// The talk key went down while Echo works: it waits, because the person
    /// may only want to change something. Without voice control it stops.
    pub fn hold_desktop_task(&self) -> VoiceResult<Option<DesktopTask>> {
        let Some(context) = self.desktop.as_ref().filter(|desktop| desktop.hands_on) else {
            return self.cancel_desktop_task();
        };
        if context.port.hold().map_err(map_core_error)? {
            return self.poll_desktop_task();
        }
        self.cancel_desktop_task()
    }

    /// "No wait, make that four" and "continue". None when these words are not
    /// about a task.
    fn change_desktop_task(&self, said: &str) -> VoiceResult<Option<String>> {
        let Some(context) = self.desktop.as_ref().filter(|desktop| desktop.hands_on) else {
            return Ok(None);
        };
        let said = after_echo(said).unwrap_or(said).trim();
        let go_on = desktop_agent::instant::is_go_on(said);
        if !go_on && desktop_agent::instant::correction(said).is_none() {
            return Ok(None);
        }
        if !self.screen_free.load(Ordering::Acquire) {
            return Ok(None);
        }
        let changed = match context.port.change(if go_on { "" } else { said }) {
            Ok(changed) => changed,
            Err(error) => return Ok(Some(error.to_string())),
        };
        let Some(task) = changed else {
            return Ok(None);
        };
        let mut state = context
            .state
            .lock()
            .map_err(|_| VoiceError::Core("Desktop Agent state lock is poisoned".into()))?;
        state.current = Some(task);
        Ok(Some(if go_on { "Going on." } else { "Got it." }.into()))
    }

    pub fn cancel_desktop_task(&self) -> VoiceResult<Option<DesktopTask>> {
        let Some(context) = self.desktop.clone() else {
            return Ok(None);
        };
        let current = context
            .state
            .lock()
            .map_err(|_| VoiceError::Core("Desktop Agent state lock is poisoned".into()))?
            .current
            .clone();
        let Some(current) = current.filter(DesktopTask::is_open) else {
            return Ok(None);
        };
        match context.port.stop(&CancelToken::new()) {
            Ok(()) => {}
            Err(error) if lost_desktop_task(&error) => {}
            Err(error) => return Err(map_core_error(error)),
        }
        let stopped = DesktopTask {
            state: "stopped".into(),
            outcome: Some("stopped".into()),
            ..current
        };
        let mut state = context
            .state
            .lock()
            .map_err(|_| VoiceError::Core("Desktop Agent state lock is poisoned".into()))?;
        if state.current.as_ref().map(|task| task.id) == Some(stopped.id) {
            state.current = Some(stopped.clone());
        }
        Ok(Some(stopped))
    }
}

impl HostCoreAdapter {
    fn ask_core(
        &self,
        core: &mut JarvisCore,
        said: &TranscriptionResult,
        on_words: &mut dyn FnMut(&str),
    ) -> jarvis_core::Result<TurnResult> {
        let turn = CancelToken::new();
        if let Ok(mut current) = self.turn.lock() {
            *current = turn.clone();
        }
        // Set after the token: whoever cancels too early is seen here.
        self.cancel.check()?;
        // The keeper does this too, but may not have had its turn yet.
        if let Some(keeper) = &self.keeper {
            core.rest_models(keeper.resting(), &CancelToken::new())?;
        }
        let gemma = self.gemma.lock().ok().and_then(|gemma| {
            let (gemma, _) = gemma.as_ref()?;
            Some(Arc::clone(gemma) as Arc<dyn Guest>)
        });
        core.set_guest(gemma);
        self.answering.store(true, Ordering::Release);
        let result = core.handle_transcription_streaming(said, &turn, Some(on_words));
        self.answering.store(false, Ordering::Release);
        result
    }

    /// The person turned hands-on voice control on in Settings and holds the
    /// talk key, so the task itself needs no second yes. Echo's own gate still
    /// asks before every risky step.
    fn start_hands_on(&self, core: &mut JarvisCore, id: &str, task: &str) -> VoiceResult<String> {
        if !self.screen_free.load(Ordering::Acquire) {
            core.deny(id).map_err(map_core_error)?;
            return Ok("Not now, a game or full-screen app is open.".into());
        }
        match core.confirm(id, &self.cancel) {
            Ok(_) => Ok(format!("On it: {task}")),
            Err(CoreError::Cancelled) => Err(VoiceError::Cancelled),
            Err(error) => Ok(error.to_string()),
        }
    }
}

fn resting_reply(language: CoreLanguage) -> &'static str {
    match language {
        CoreLanguage::French => {
            "Je me repose pour laisser la mémoire au PC. Les commandes courtes marchent toujours."
        }
        _ => "I'm resting so your PC has its memory. Short commands still work.",
    }
}

/// True when the person asked Echo for exactly this. A task that the language
/// model came up with must ask first.
fn is_echo_task(said: &str, task: &str) -> bool {
    after_echo(said).is_some_and(|request| request.trim() == task)
}

/// The Echo task this turn just asked about, with its confirmation id.
fn hands_on_task(turn: &TurnResult) -> Option<(String, String)> {
    let pending = turn.pending.as_ref()?;
    let call = pending.call().filter(|call| call.tool == "desktop_agent")?;
    let task = call.arguments.get("task")?.as_str()?.trim();
    Some((pending.id().to_string(), task.to_string()))
}

impl CoreAdapter for HostCoreAdapter {
    fn name(&self) -> &str {
        "jarvis-core"
    }

    fn wants_drafts(&self) -> bool {
        self.drafts.load(Ordering::Acquire) && !self.resting()
    }

    /// A pause in the person's words: Echo may already plan what they ask so
    /// far, and open what it begins with. `handle_event_early` decides later
    /// if it is really a task.
    fn draft(&self, said: &Transcription) -> bool {
        if !self.hands_on() || !self.screen_free.load(Ordering::Acquire) {
            return false;
        }
        let text = self.echo_request(&said.text);
        let (Some(desktop), Some(task)) = (&self.desktop, after_echo(&text)) else {
            // "Echo, open" may still be coming.
            return said.text.split_whitespace().count() < 3;
        };
        // Without it the task only starts a little later.
        let started = desktop.port.prepare(task.trim()).unwrap_or(false);
        !started && desktop_agent::instant::may_open_first(task)
    }

    fn listens_for_stop(&self) -> bool {
        self.stoppable.load(Ordering::Acquire)
    }

    fn heard_without_key(&self, said: &Transcription) {
        if !is_stop(&said.text) {
            return;
        }
        if let Err(error) = self.cancel_desktop_task() {
            eprintln!("jarvis-host: could not stop Desktop Agent: {error}");
        }
    }

    fn handle_event(
        &self,
        event: &VoiceInputEvent,
        cancel: &CancellationToken,
    ) -> VoiceResult<CoreDirective> {
        self.handle_event_early(event, cancel, &mut |_| Ok(false))
    }

    fn handle_event_early(
        &self,
        event: &VoiceInputEvent,
        cancel: &CancellationToken,
        say: &mut dyn FnMut(TtsRequest) -> VoiceResult<bool>,
    ) -> VoiceResult<CoreDirective> {
        cancel.check()?;
        self.cancel.check().map_err(map_core_error)?;
        if let VoiceInputEvent::Cancelled {
            contract_version, ..
        } = event
        {
            if contract_version != VOICE_CONTRACT_VERSION {
                return Err(VoiceError::Core(format!(
                    "unsupported voice contract {contract_version}; expected {VOICE_CONTRACT_VERSION}"
                )));
            }
            self.cancel_desktop_task()?;
            return Ok(CoreDirective::None);
        }
        let VoiceInputEvent::TranscriptionFinal {
            contract_version,
            transcription,
        } = event
        else {
            return Ok(CoreDirective::None);
        };
        if contract_version != VOICE_CONTRACT_VERSION {
            return Err(VoiceError::Core(format!(
                "unsupported voice contract {contract_version}; expected {VOICE_CONTRACT_VERSION}"
            )));
        }
        if transcription.text.trim().is_empty() {
            return Ok(CoreDirective::None);
        }
        let language = to_core_language(
            transcription
                .detected_language
                .unwrap_or(transcription.language),
        );
        let fallback_language = if language.is_supported() {
            language
        } else {
            CoreLanguage::English
        };
        if is_desktop_cancel(&transcription.text) {
            let stopped = self.cancel_desktop_task()?;
            // A later "confirm" must not run what was just cancelled.
            let denied = match self.pending_confirmation_id()? {
                Some(id) => Some(
                    self.lock_core()?
                        .deny(&id)
                        .map_err(map_core_error)?
                        .response,
                ),
                None => None,
            };
            if let Some(response) = stopped.map(|task| task.summary()).or(denied) {
                return Ok(speech_response_directive(
                    response,
                    language,
                    fallback_language,
                    transcription.segment_id,
                    &self.next_request_id,
                ));
            }
        }
        self.keep_guest();
        if let Some((ask, language)) = gemma::parse(&transcription.text) {
            let language_code = to_core_language(language);
            let said = self.change_guest(ask, language, &mut |line| {
                let _ = say(speech_request(
                    line.to_string(),
                    language_code,
                    language_code,
                    transcription.segment_id,
                    &self.next_request_id,
                ));
            });
            cancel.check()?;
            return Ok(match said {
                Some(line) => speech_response_directive(
                    line.to_string(),
                    language_code,
                    language_code,
                    transcription.segment_id,
                    &self.next_request_id,
                ),
                None => CoreDirective::None,
            });
        }
        if let Some(command) = parse_note_command(&transcription.text) {
            let response = note_response(command, &self.notes);
            cancel.check()?;
            return Ok(speech_response_directive(
                response,
                language,
                fallback_language,
                transcription.segment_id,
                &self.next_request_id,
            ));
        }
        let confirmation = confirmation_command(&transcription.text);
        if self.pending_confirmation_id()?.is_none()
            && matches!(confirmation, None | Some((_, None)))
            && is_bare_confirmation(&transcription.text)
        {
            let response = match fallback_language {
                CoreLanguage::French => "Aucune confirmation n'est en attente.",
                _ => "There is nothing waiting for confirmation.",
            };
            return Ok(speech_response_directive(
                response.to_string(),
                language,
                fallback_language,
                transcription.segment_id,
                &self.next_request_id,
            ));
        }
        if confirmation.is_none() && self.pending_confirmation_id()?.is_none() {
            if let Some(response) = self.change_desktop_task(&transcription.text)? {
                return Ok(speech_response_directive(
                    response,
                    language,
                    fallback_language,
                    transcription.segment_id,
                    &self.next_request_id,
                ));
            }
        }
        if confirmation.is_none() && self.pending_confirmation_id()?.is_some() {
            let mut core = self.lock_core()?;
            core.clear_pending_for_plain_question(&transcription.text)
                .map_err(map_core_error)?;
        }
        if confirmation.is_none() {
            if let Some((answer, language)) = self.quick_answer(&transcription.text, language) {
                let language = to_core_language(language);
                return Ok(speech_response_directive(
                    answer,
                    language,
                    language,
                    transcription.segment_id,
                    &self.next_request_id,
                ));
            }
        }
        let text = if confirmation.is_none() {
            self.apps
                .resolve(&transcription.text)
                .map(|app| app.core_command())
                .unwrap_or_else(|| self.echo_request(&transcription.text))
        } else {
            transcription.text.clone()
        };
        let result = TranscriptionResult {
            session_id: 1,
            segment_id: transcription.segment_id,
            text,
            language,
            language_confidence: transcription.language_confidence,
            is_final: transcription.is_final,
            start_ms: transcription.start_ms,
            end_ms: transcription.end_ms,
        };
        let mut early = EarlySpeech::default();
        let mut turn = {
            let mut core = self.lock_core()?;
            match confirmation {
                Some((action, requested_id)) => {
                    let result = match (action, requested_id) {
                        (ConfirmationAction::Confirm, Some(id)) => core.confirm(&id, &self.cancel),
                        (ConfirmationAction::Deny, Some(id)) => core.deny(&id),
                        (action, None) => {
                            let id = core
                                .status()
                                .pending_confirmation
                                .map(|pending| pending.id().to_string())
                                .ok_or(CoreError::ConfirmationNotFound)
                                .map_err(map_core_error)?;
                            match action {
                                ConfirmationAction::Confirm => core.confirm(&id, &self.cancel),
                                ConfirmationAction::Deny => core.deny(&id),
                            }
                        }
                    };
                    result.map_err(map_core_error)?
                }
                None => match self.ask_core(&mut core, &result, &mut |words| {
                    early.push(words, |part| {
                        let part = speech_request(
                            part.to_string(),
                            language,
                            fallback_language,
                            transcription.segment_id,
                            &self.next_request_id,
                        );
                        say(part).unwrap_or(false)
                    });
                }) {
                    // The talk key was pressed again, or a game started.
                    Err(CoreError::Cancelled) if !self.cancel.is_cancelled() && !self.resting() => {
                        return Ok(CoreDirective::None);
                    }
                    Err(
                        CoreError::Cancelled
                        | CoreError::ModelUnavailable(_)
                        | CoreError::ResourceExceeded(_),
                    ) if self.resting() && !self.cancel.is_cancelled() => {
                        return Ok(speech_response_directive(
                            resting_reply(fallback_language).to_string(),
                            language,
                            fallback_language,
                            transcription.segment_id,
                            &self.next_request_id,
                        ));
                    }
                    // Gemma's engine was closed or gave up.
                    Err(CoreError::ModelUnavailable(reason)) if self.dismiss_gemma() => {
                        eprintln!("jarvis-host: Gemma stopped answering: {reason}");
                        return Ok(speech_response_directive(
                            gemma::Line::Lost
                                .text(to_voice_language(fallback_language))
                                .to_string(),
                            language,
                            fallback_language,
                            transcription.segment_id,
                            &self.next_request_id,
                        ));
                    }
                    // A command that arrives while the engine is still starting or
                    // shutting down gets plain words, never raw 503 JSON.
                    Err(CoreError::ModelUnavailable(reason)) => {
                        let starting = reason.contains(ENGINE_STARTING_MESSAGE);
                        let (said, notice, log) = if starting {
                            match fallback_language {
                                CoreLanguage::French => (
                                    "Un instant, le moteur démarre. Réessayez dans un moment."
                                        .to_string(),
                                    "Le moteur démarre, réessayez dans un instant".to_string(),
                                    "the engine is starting; try again in a moment.".to_string(),
                                ),
                                _ => (
                                    "One moment, the engine is starting. Please try again shortly."
                                        .to_string(),
                                    "Engine is starting, try again in a moment".to_string(),
                                    "the engine is starting; try again in a moment.".to_string(),
                                ),
                            }
                        } else {
                            match fallback_language {
                                CoreLanguage::French => (
                                    "JARVIS n'est pas encore prêt. Vérifiez que le moteur est démarré dans les réglages."
                                        .to_string(),
                                    "JARVIS n'est pas prêt".to_string(),
                                    "the language model is not ready; check the engine in Jarvis Settings."
                                        .to_string(),
                                ),
                                _ => (
                                    "JARVIS isn't ready yet. Check that the engine is running in Jarvis Settings."
                                        .to_string(),
                                    "JARVIS isn't ready".to_string(),
                                    "the language model is not ready; check the engine in Jarvis Settings."
                                        .to_string(),
                                ),
                            }
                        };
                        self.set_pill_notice(&notice);
                        eprintln!("jarvis-host: {log}");
                        return Ok(speech_response_directive(
                            said,
                            language,
                            fallback_language,
                            transcription.segment_id,
                            &self.next_request_id,
                        ));
                    }
                    // Such as a macro name that was misheard: say it, keep listening.
                    Err(CoreError::ToolFailed(reason) | CoreError::ToolUnavailable(reason)) => {
                        return Ok(speech_response_directive(
                            reason,
                            language,
                            fallback_language,
                            transcription.segment_id,
                            &self.next_request_id,
                        ));
                    }
                    Err(error) => {
                        if let Some((said, notice, log)) =
                            plain_turn_error(&error, fallback_language)
                        {
                            self.set_pill_notice(notice);
                            eprintln!("jarvis-host: {log}");
                            return Ok(speech_response_directive(
                                said.to_string(),
                                language,
                                fallback_language,
                                transcription.segment_id,
                                &self.next_request_id,
                            ));
                        }
                        return Err(map_core_error(error));
                    }
                    turn => {
                        let turn = turn.map_err(map_core_error)?;
                        match hands_on_task(&turn)
                            .filter(|(_, task)| self.hands_on() && is_echo_task(&result.text, task))
                        {
                            Some((id, task)) => {
                                let response = self.start_hands_on(&mut core, &id, &task)?;
                                return Ok(speech_response_directive(
                                    response,
                                    language,
                                    fallback_language,
                                    transcription.segment_id,
                                    &self.next_request_id,
                                ));
                            }
                            None => turn,
                        }
                    }
                },
            }
        };
        cancel.check()?;
        turn.response = early.rest(&turn.response).to_string();
        Ok(speech_directive(
            turn,
            fallback_language,
            transcription.segment_id,
            &self.next_request_id,
        ))
    }
}

fn note_response(command: Result<String, String>, notes: &NoteVault) -> String {
    match command {
        Ok(name) => match notes.read_by_name(&name) {
            Ok(note) => format!("Reading note {}. {}", note.name, note.text),
            Err(error) => format!("I could not read that note. {error}"),
        },
        Err(error) => format!("I could not read that note. {error}"),
    }
}

/// "Stop", in any way a person says it.
fn is_stop(text: &str) -> bool {
    let said = quick_answers::asked(text);
    let said = after_echo(&said).unwrap_or(&said);
    let said = said.strip_suffix(" echo").unwrap_or(said);
    matches!(
        said.trim_matches([' ', ',', '.', '!']),
        "stop"
            | ":stop"
            | "stop stop"
            | "stop, stop"
            | "stop it"
            | "stop that"
            | "stop this"
            | "stop now"
            | "stop there"
            | "stop everything"
            | "stop the task"
            | "stop the walkthrough"
            | "stop the guide"
            | "arrête"
            | "arrete"
            | "arrête ça"
            | "arrête-toi"
            | "arrête tout"
            | "arrête la tâche"
            | "arrête le guide"
            | "stoppe"
            | "stoppe tout"
    )
}

fn is_desktop_cancel(text: &str) -> bool {
    is_stop(text)
        || matches!(
            quick_answers::asked(text).as_str(),
            "cancel"
                | "cancel that"
                | "cancel it"
                | "cancel the task"
                | "annule"
                | "annule ça"
                | "annule la tâche"
                | "no"
                | "non"
                | "never mind"
                | "nevermind"
                | "forget it"
                | "laisse tomber"
        )
}

/// What follows "Echo", also when speech recognition wrote it another way.
fn after_echo(text: &str) -> Option<&str> {
    let (name, request) = text.trim().split_once([' ', ','])?;
    let name = name.trim_end_matches(['.', '!']).to_lowercase();
    let request = request.trim_start_matches([' ', ',']);
    (!request.is_empty()
        && matches!(
            name.as_str(),
            "echo" | "écho" | "eko" | "ekko" | "ecko" | "ecco" | "eco" | "éco" | "echos" | "hecho"
        ))
    .then_some(request)
}

#[derive(Clone, Copy)]
enum ConfirmationAction {
    Confirm,
    Deny,
}

fn confirmation_command(text: &str) -> Option<(ConfirmationAction, Option<String>)> {
    let mut parts = text.split_whitespace();
    let action = match parts.next()?.to_ascii_lowercase().as_str() {
        "confirm" | ":confirm" => ConfirmationAction::Confirm,
        "deny" | ":deny" => ConfirmationAction::Deny,
        _ => return None,
    };
    let id = parts.next().map(str::to_string);
    if parts.next().is_some() {
        return None;
    }
    Some((action, id))
}

/// A bare yes or no word, with no action attached.
fn is_bare_confirmation(text: &str) -> bool {
    let said = text
        .trim()
        .trim_matches(['.', '!', '?', ','])
        .trim()
        .to_lowercase();
    matches!(
        said.as_str(),
        "yes" | "oui" | "confirm" | "no" | "non" | "deny"
    )
}

fn speech_directive(
    turn: TurnResult,
    fallback_language: CoreLanguage,
    segment_id: u64,
    next_request_id: &AtomicU64,
) -> CoreDirective {
    speech_response_directive(
        turn.response.trim().to_string(),
        turn.language,
        fallback_language,
        segment_id,
        next_request_id,
    )
}

fn speech_response_directive(
    response: String,
    language: CoreLanguage,
    fallback_language: CoreLanguage,
    segment_id: u64,
    next_request_id: &AtomicU64,
) -> CoreDirective {
    if response.is_empty() {
        return CoreDirective::None;
    }
    CoreDirective::Speak(speech_request(
        response,
        language,
        fallback_language,
        segment_id,
        next_request_id,
    ))
}

fn speech_request(
    text: String,
    language: CoreLanguage,
    fallback_language: CoreLanguage,
    segment_id: u64,
    next_request_id: &AtomicU64,
) -> TtsRequest {
    let response_language = if language.is_supported() {
        to_voice_language(language)
    } else {
        to_voice_language(fallback_language)
    };
    let request_id = next_request_id.fetch_add(1, Ordering::Relaxed);
    let text = jarvis_core::answer_text::clean_answer_text(&text);
    let mut request = TtsRequest::new(request_id, text, response_language);
    request.segment_id = Some(segment_id);
    request
}

fn to_core_language(language: Language) -> CoreLanguage {
    match language {
        Language::Auto => CoreLanguage::Unknown,
        Language::English => CoreLanguage::English,
        Language::French => CoreLanguage::French,
    }
}

fn to_voice_language(language: CoreLanguage) -> Language {
    match language {
        CoreLanguage::Unknown => Language::Auto,
        CoreLanguage::English => Language::English,
        CoreLanguage::French => Language::French,
    }
}

/// Echo restarted, stopped, or its session ended: the task is no longer there.
fn lost_desktop_task(error: &CoreError) -> bool {
    let text = error.to_string().to_lowercase();
    text.contains("unknown task")
        || text.contains("not started in this app session")
        || text.contains("not running")
}

fn map_core_error(error: jarvis_core::CoreError) -> VoiceError {
    match error {
        jarvis_core::CoreError::Cancelled => VoiceError::Cancelled,
        other => VoiceError::Core(other.to_string()),
    }
}

/// Plain words for a turn that Core could not answer because of the input or
/// the context window. Never raw JSON, and never a claim that the engine is
/// down when it is running.
fn plain_turn_error(
    error: &CoreError,
    language: CoreLanguage,
) -> Option<(&'static str, &'static str, &'static str)> {
    match error {
        CoreError::ContextExceeded(_) => Some(match language {
            CoreLanguage::French => (
                "Cette conversation est trop longue pour la mémoire du modèle. J'ai effacé les anciens messages. Veuillez redemander.",
                "Conversation trop longue ; anciens messages effacés",
                "the conversation reached the model's context limit; old messages were cleared.",
            ),
            _ => (
                "This conversation is too long for the model's memory. I cleared the old messages. Please ask again.",
                "Conversation too long; old messages cleared",
                "the conversation reached the model's context limit; old messages were cleared.",
            ),
        }),
        CoreError::InvalidInput(reason) if reason.contains("character limit") => Some(match language {
            CoreLanguage::French => (
                "Ce message est trop long. Veuillez le raccourcir.",
                "Message trop long",
                "the input exceeds the character limit.",
            ),
            _ => (
                "That message is too long. Please shorten it.",
                "Message too long",
                "the input exceeds the character limit.",
            ),
        }),
        CoreError::InvalidInput(_) => Some(match language {
            CoreLanguage::French => (
                "Je n'ai pas pu utiliser cette entrée. Veuillez réessayer.",
                "Entrée refusée",
                "the input was rejected by Core.",
            ),
            _ => (
                "I could not use that input. Please try again.",
                "Input not accepted",
                "the input was rejected by Core.",
            ),
        }),
        CoreError::InvalidArguments(_) => Some(match language {
            CoreLanguage::French => (
                "Je n'ai pas pu faire cela avec ces informations. Veuillez reformuler votre demande.",
                "Demande incomplète",
                "the action could not run because its arguments were not valid.",
            ),
            _ => (
                "I could not do that with the details I had. Please say it another way.",
                "Action needs more detail",
                "the action could not run because its arguments were not valid.",
            ),
        }),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_input_and_full_context_get_plain_replies() {
        let too_long = CoreError::InvalidInput("Input exceeds the 4096 character limit".into());
        let (said, notice, _) = plain_turn_error(&too_long, CoreLanguage::English).unwrap();
        assert!(said.contains("too long") && said.contains("shorten"), "{said}");
        assert_eq!(notice, "Message too long");
        let (said_fr, _, _) = plain_turn_error(&too_long, CoreLanguage::French).unwrap();
        assert!(said_fr.contains("trop long"), "{said_fr}");

        let full = CoreError::ContextExceeded("too many tokens".into());
        let (said, notice, _) = plain_turn_error(&full, CoreLanguage::English).unwrap();
        assert!(said.contains("too long") && said.contains("cleared"), "{said}");
        assert!(notice.contains("cleared"), "{notice}");
        let (said_fr, _, _) = plain_turn_error(&full, CoreLanguage::French).unwrap();
        assert!(said_fr.contains("trop longue") && said_fr.contains("effacé"), "{said_fr}");

        let rejected = CoreError::InvalidInput("control characters".into());
        let (said, _, _) = plain_turn_error(&rejected, CoreLanguage::English).unwrap();
        assert!(said.contains("could not use"), "{said}");
        assert!(plain_turn_error(&CoreError::ModelUnavailable("x".into()), CoreLanguage::English).is_none());
    }

    #[test]
    fn stop_is_heard_in_many_ways_and_not_inside_other_words() {
        for said in [
            "Stop.",
            "stop",
            "Echo, stop!",
            "Jarvis, stop",
            "stop it please",
            "Stop the walkthrough.",
            "Arrête !",
            "arrête tout",
        ] {
            assert!(is_stop(said), "{said}");
        }
        for said in [
            "stop the music",
            "where is the next bus stop",
            "don't stop",
            "arrête la musique",
            "no",
        ] {
            assert!(!is_stop(said), "{said}");
        }
        assert!(is_desktop_cancel("never mind") && is_desktop_cancel("annule"));
    }
}
