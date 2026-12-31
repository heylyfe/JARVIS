use crate::core_adapter::HostCoreAdapter;
use crate::desktop_agent::DesktopTask;
use crate::hotkey::HotkeyBackend;
use crate::resource::ActivityPoll;
use crate::watch::HostWatch;
use jarvis_pill::{apply_voice_event, PillConfig, PillFrame, PillInput, PillModel, PillState};
use lyfe_voice::asr::AsrProvider;
use lyfe_voice::contract::{AudioOutputEvent, Language, VoiceEvent, VoiceInputEvent};
use lyfe_voice::error::{VoiceError, VoiceResult};
use lyfe_voice::io::{AudioDeviceInfo, AudioInput, AudioOutput};
use lyfe_voice::metrics::MetricsSnapshot;
use lyfe_voice::pipeline::VoicePipeline;
use lyfe_voice::tts::TtsProvider;
use lyfe_voice::vad::rms_dbfs;
use lyfe_voice::wake_word::WakeWordDetector;
use lyfe_voice::{AudioData, CancellationToken};
use notifications_core::{PolicyState, SystemPresence, SystemPresenceSource};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub enum HostControl {
    TogglePushToTalk,
    SetPushToTalk(bool),
    SubmitText(String),
    /// The panic key: stop every mouse and keyboard action Echo is doing.
    FreezeEcho,
    Quit,
}

pub trait HostRenderer {
    fn show(&mut self, frame: &PillFrame) -> Result<(), String>;
    fn hide(&mut self) -> Result<(), String>;
    /// What the microphone heard, for a renderer with room for text.
    fn heard(&mut self, _text: &str) {}
    fn pump(&mut self) {}
}

pub struct VoiceHost {
    pipeline: Arc<VoicePipeline>,
    core: Arc<HostCoreAdapter>,
    events: Receiver<VoiceEvent>,
    meter: Arc<AtomicU32>,
}

impl VoiceHost {
    pub fn new(
        config: lyfe_voice::PipelineConfig,
        input: Arc<dyn AudioInput>,
        asr: Arc<dyn AsrProvider>,
        tts: Arc<dyn TtsProvider>,
        output: Arc<dyn AudioOutput>,
        wake_word: Box<dyn WakeWordDetector>,
    ) -> VoiceResult<Self> {
        Self::with_core(
            config,
            input,
            asr,
            Arc::new(HostCoreAdapter::new()?),
            tts,
            output,
            wake_word,
        )
    }

    pub fn submit_text(&self, text: &str, language: Language) -> VoiceResult<u64> {
        self.pipeline.submit_text(text, language)
    }

    pub fn pending_confirmation_id(&self) -> VoiceResult<Option<String>> {
        self.core.pending_confirmation_id()
    }

    pub fn with_core(
        config: lyfe_voice::PipelineConfig,
        input: Arc<dyn AudioInput>,
        asr: Arc<dyn AsrProvider>,
        core: Arc<HostCoreAdapter>,
        tts: Arc<dyn TtsProvider>,
        output: Arc<dyn AudioOutput>,
        wake_word: Box<dyn WakeWordDetector>,
    ) -> VoiceResult<Self> {
        let (event_sender, events) = mpsc::channel();
        let meter = Arc::new(AtomicU32::new((-120.0_f32).to_bits()));
        let input = Arc::new(MeteredInput {
            inner: input,
            meter: Arc::clone(&meter),
        });
        let pipeline = Arc::new(VoicePipeline::new(
            config,
            input,
            asr,
            core.clone(),
            tts,
            output,
            wake_word,
            event_sender,
        )?);
        Ok(Self {
            pipeline,
            core,
            events,
            meter,
        })
    }
}

struct MeteredInput {
    inner: Arc<dyn AudioInput>,
    meter: Arc<AtomicU32>,
}

impl AudioInput for MeteredInput {
    fn name(&self) -> &str {
        self.inner.name()
    }

    fn list_devices(&self) -> VoiceResult<Vec<AudioDeviceInfo>> {
        self.inner.list_devices()
    }

    fn capture(
        &self,
        device_id: Option<&str>,
        target_sample_rate: u32,
        cancel: &CancellationToken,
        on_audio: &mut dyn FnMut(AudioData) -> VoiceResult<()>,
    ) -> VoiceResult<()> {
        self.inner
            .capture(device_id, target_sample_rate, cancel, &mut |audio| {
                self.meter
                    .store(rms_dbfs(&audio.to_mono()).to_bits(), Ordering::Release);
                on_audio(audio)
            })
    }
}

pub struct FakeAudioInput {
    chunks: Vec<AudioData>,
    delay: Duration,
}

impl FakeAudioInput {
    pub fn new(chunks: Vec<AudioData>, delay: Duration) -> Self {
        Self { chunks, delay }
    }

    pub fn mic_test() -> Self {
        let chunks = (0..100)
            .map(|index| {
                let amplitude = if (10..70).contains(&index) {
                    0.15 + 0.35 * (index as f32 * 0.17).sin().abs()
                } else {
                    0.0
                };
                let samples = (0..320)
                    .map(|sample| amplitude * (sample as f32 * 0.07 + index as f32 * 0.11).sin())
                    .collect();
                AudioData::mono(samples, 16_000)
            })
            .collect();
        Self::new(chunks, Duration::from_millis(20))
    }
}

/// No microphone: keeps the voice pipeline idle while the console handles typed
/// commands. Capturing only waits for cancellation, so it uses no audio device.
#[derive(Clone, Copy, Debug, Default)]
pub struct SilentAudioInput;

impl AudioInput for SilentAudioInput {
    fn name(&self) -> &str {
        "console-only"
    }

    fn list_devices(&self) -> VoiceResult<Vec<AudioDeviceInfo>> {
        Ok(Vec::new())
    }

    fn capture(
        &self,
        _device_id: Option<&str>,
        _target_sample_rate: u32,
        cancel: &CancellationToken,
        _on_audio: &mut dyn FnMut(AudioData) -> VoiceResult<()>,
    ) -> VoiceResult<()> {
        loop {
            cancel.check()?;
            thread::sleep(Duration::from_millis(25));
        }
    }
}

impl AudioInput for FakeAudioInput {
    fn name(&self) -> &str {
        "fake-mic-test"
    }

    fn list_devices(&self) -> VoiceResult<Vec<AudioDeviceInfo>> {
        Ok(vec![AudioDeviceInfo {
            id: "fake-mic-test".to_string(),
            name: "Fake microphone (scripted audio)".to_string(),
            is_default: true,
        }])
    }

    fn capture(
        &self,
        _device_id: Option<&str>,
        _target_sample_rate: u32,
        cancel: &CancellationToken,
        on_audio: &mut dyn FnMut(AudioData) -> VoiceResult<()>,
    ) -> VoiceResult<()> {
        for chunk in &self.chunks {
            cancel.check()?;
            on_audio(chunk.clone())?;
            if !self.delay.is_zero() {
                thread::sleep(self.delay);
            }
        }
        Ok(())
    }
}

#[allow(clippy::too_many_arguments)]
pub fn run_host<R, A, P>(
    host: VoiceHost,
    renderer: &mut R,
    activity: &mut A,
    presence: &P,
    hotkey: &mut dyn HotkeyBackend,
    pill_config: PillConfig,
    controls: Receiver<HostControl>,
    initial_push_to_talk: bool,
) -> Result<MetricsSnapshot, String>
where
    R: HostRenderer,
    A: ActivityPoll,
    P: SystemPresenceSource,
{
    run_host_watched(
        host,
        renderer,
        activity,
        presence,
        hotkey,
        pill_config,
        controls,
        initial_push_to_talk,
        None,
    )
}

/// Like [`run_host`], and also reads the settings server's quiet-hours setting
/// and pill notices from disk about once a second.
#[allow(clippy::too_many_arguments)]
pub fn run_host_watched<R, A, P>(
    host: VoiceHost,
    renderer: &mut R,
    activity: &mut A,
    presence: &P,
    hotkey: &mut dyn HotkeyBackend,
    pill_config: PillConfig,
    controls: Receiver<HostControl>,
    initial_push_to_talk: bool,
    mut watch: Option<HostWatch>,
) -> Result<MetricsSnapshot, String>
where
    R: HostRenderer,
    A: ActivityPoll,
    P: SystemPresenceSource,
{
    let VoiceHost {
        pipeline,
        core,
        events,
        meter,
    } = host;
    if initial_push_to_talk {
        pipeline.set_push_to_talk(true);
    }
    let worker_pipeline = Arc::clone(&pipeline);
    let worker = match thread::Builder::new()
        .name("jarvis-voice".to_string())
        .spawn(move || worker_pipeline.run())
    {
        Ok(worker) => worker,
        Err(error) => {
            pipeline.cancel();
            core.cancel();
            let _ = renderer.hide();
            return Err(format!("cannot start Voice thread: {error}"));
        }
    };
    let mut model = PillModel::new(pill_config, Instant::now());
    let result = event_loop(
        &pipeline,
        &events,
        &core,
        &meter,
        &worker,
        renderer,
        activity,
        presence,
        hotkey,
        &mut model,
        &mut watch,
        &controls,
        initial_push_to_talk,
    );
    pipeline.cancel();
    core.cancel();
    let joined = worker.join();
    let hidden = renderer.hide();
    let metrics = pipeline.metrics().snapshot();
    result?;
    // Quitting right away can cancel the worker before its first line.
    if let Err(error) = joined.map_err(|_| "Voice thread panicked".to_string())? {
        if !matches!(error, VoiceError::Cancelled) {
            return Err(error.to_string());
        }
    }
    hidden?;
    Ok(metrics)
}

#[allow(clippy::too_many_arguments)]
fn event_loop<R, A, P>(
    pipeline: &Arc<VoicePipeline>,
    events: &Receiver<VoiceEvent>,
    core: &HostCoreAdapter,
    meter: &AtomicU32,
    worker: &JoinHandle<VoiceResult<()>>,
    renderer: &mut R,
    activity: &mut A,
    presence: &P,
    hotkey: &mut dyn HotkeyBackend,
    model: &mut PillModel,
    watch: &mut Option<HostWatch>,
    controls: &Receiver<HostControl>,
    initial_push_to_talk: bool,
) -> Result<(), String>
where
    R: HostRenderer,
    A: ActivityPoll,
    P: SystemPresenceSource,
{
    let mut activity_state = PolicyState::Gaming;
    let mut presence_state = SystemPresence::Available;
    let mut announced = PolicyState::Normal;
    let mut last_activity = None;
    let mut last_presence = None;
    let mut pushed = initial_push_to_talk;
    let mut desktop_key = None;
    let mut desktop_active = false;
    let mut desktop_failed = false;
    let mut last_desktop_poll = None;
    let mut pending_notice: Option<String> = None;
    let mut last_countdown: Option<String> = None;
    loop {
        hotkey.pump()?;
        let now = Instant::now();
        if last_activity
            .is_none_or(|at| now.saturating_duration_since(at) >= Duration::from_secs(1))
        {
            match activity.poll() {
                Ok(state) => activity_state = state,
                Err(error) => {
                    activity_state = PolicyState::Gaming;
                    eprintln!("jarvis-host: Resource Engine unavailable; hiding pill: {error}");
                }
            }
            last_activity = Some(now);
            if let Some(line) = rest_line(announced, activity_state, activity.why()) {
                eprintln!("jarvis-host: {line}");
            }
            announced = activity_state;
        }
        if last_presence
            .is_none_or(|at| now.saturating_duration_since(at) >= Duration::from_millis(200))
        {
            presence_state = presence.system_presence();
            last_presence = Some(now);
        }
        model.set_presence(presence_state, activity_state);
        let screen_free =
            presence_state == SystemPresence::Available && activity_state != PolicyState::Gaming;
        core.rest_model(activity_state != PolicyState::Normal || core.game_mode());
        if let Some(watch) = watch.as_mut() {
            let update = watch.poll(now);
            model.set_dimmed(update.quiet);
            for text in update.notices {
                let _ = model.apply(PillInput::Notice { text }, now);
            }
        }
        let now_ms = current_time_ms();
        let timer_alert_quiet = watch
            .as_ref()
            .is_some_and(|watch| watch.current_quiet());
        for alert in core.poll_voice_timers(now_ms) {
            let mut spoke = false;
            if !timer_alert_quiet {
                match pipeline.speak_notice(&alert.speech, Language::English) {
                    Ok(()) => spoke = true,
                    Err(error) => {
                        eprintln!("jarvis-host: could not speak timer alert: {error}");
                    }
                }
            }
            if spoke {
                pending_notice = Some(alert.pill);
            } else {
                let _ = model.apply(PillInput::Notice { text: alert.pill }, now);
            }
        }
        if let Err(error) = core.set_screen_free(screen_free) {
            eprintln!("jarvis-host: could not stop Echo for a full-screen app: {error}");
        }
        if last_desktop_poll.is_none_or(|at: Instant| {
            now.saturating_duration_since(at) >= Duration::from_millis(250)
        }) {
            match core.poll_desktop_task() {
                Ok(task) => {
                    desktop_failed = false;
                    if let Some(task) = task {
                        let key = desktop_key_for(&task);
                        if desktop_key.as_ref() != Some(&key)
                            && !task.is_open()
                            && task.job_card.is_some()
                        {
                            core.record_echo_job(&task, u64::try_from(current_time_ms()).unwrap_or(0));
                        }
                        update_desktop_pill(
                            model,
                            &task,
                            now,
                            &mut desktop_key,
                            &mut desktop_active,
                        );
                    }
                }
                Err(error) => {
                    eprintln!("jarvis-host: Desktop Agent status failed: {error}");
                    if !desktop_failed {
                        let _ = model.apply(
                            PillInput::Failed {
                                reason: "Desktop Agent status unavailable".into(),
                            },
                            now,
                        );
                    }
                    desktop_failed = true;
                }
            }
            last_desktop_poll = Some(now);
        }
        for control in controls.try_iter() {
            match control {
                HostControl::TogglePushToTalk => {
                    pushed = !pushed;
                    pipeline.set_push_to_talk(pushed);
                }
                HostControl::SetPushToTalk(pressed) => {
                    if pushed != pressed {
                        pushed = pressed;
                        pipeline.set_push_to_talk(pressed);
                    }
                }
                HostControl::SubmitText(text) => {
                    // An answer can take seconds; the pill and keys go on.
                    let pipeline = Arc::clone(pipeline);
                    thread::spawn(move || {
                        if let Err(error) = pipeline.submit_text(&text, Language::English) {
                            eprintln!("jarvis-host: Core command failed: {error}");
                            if let Some(notice) = typed_input_notice(&error) {
                                if let Err(say) = pipeline.speak_notice(notice, Language::English) {
                                    eprintln!("jarvis-host: could not speak the notice: {say}");
                                }
                            }
                        }
                    });
                }
                HostControl::FreezeEcho => {
                    const STOPPED: &str = "Echo stopped. Actions are frozen. It does not close apps or undo clicks already done.";
                    match core.freeze_echo() {
                        Ok(true) => match pipeline.speak_notice(STOPPED, Language::English) {
                            Ok(()) => pending_notice = Some(STOPPED.to_string()),
                            Err(_) => {
                                let _ = model.apply(
                                    PillInput::Notice {
                                        text: STOPPED.to_string(),
                                    },
                                    now,
                                );
                            }
                        },
                        _ => {
                            let _ = model.apply(
                                PillInput::Notice {
                                    text: "Echo is not running, so there is nothing to freeze."
                                        .to_string(),
                                },
                                now,
                            );
                        }
                    }
                }
                HostControl::Quit => return Ok(()),
            }
        }
        for event in events.try_iter() {
            show_heard(renderer, &event);
            let playback_finished = forward_host_event(
                core,
                model,
                &event,
                now,
                &mut desktop_key,
                &mut desktop_active,
            );
            if playback_finished {
                if let Some(text) = pending_notice.take() {
                    if matches!(model.state(), PillState::Done | PillState::Hidden) {
                        let _ = model.apply(PillInput::Notice { text }, now);
                    } else {
                        pending_notice = Some(text);
                    }
                }
                if let Some(text) = core.take_pill_notice() {
                    if matches!(model.state(), PillState::Done | PillState::Hidden) {
                        let _ = model.apply(PillInput::Notice { text }, now);
                    } else {
                        pending_notice = Some(text);
                    }
                }
            }
        }
        let countdown = core.timer_countdown(now_ms);
        if countdown != last_countdown {
            let _ = model.apply(
                PillInput::Countdown {
                    text: countdown.clone(),
                },
                now,
            );
            last_countdown = countdown;
        }
        if worker.is_finished() {
            return Ok(());
        }
        let wait = model
            .next_wakeup(now)
            .map(|next| next.saturating_duration_since(now))
            .unwrap_or(Duration::from_millis(100))
            .clamp(Duration::from_millis(16), Duration::from_millis(100));
        match events.recv_timeout(wait) {
            Ok(event) => {
                show_heard(renderer, &event);
                let now = Instant::now();
                let playback_finished = forward_host_event(
                    core,
                    model,
                    &event,
                    now,
                    &mut desktop_key,
                    &mut desktop_active,
                );
                if playback_finished {
                    if let Some(text) = pending_notice.take() {
                        if matches!(model.state(), PillState::Done | PillState::Hidden) {
                            let _ = model.apply(PillInput::Notice { text }, now);
                        } else {
                            pending_notice = Some(text);
                        }
                    }
                    if let Some(text) = core.take_pill_notice() {
                        if matches!(model.state(), PillState::Done | PillState::Hidden) {
                            let _ = model.apply(PillInput::Notice { text }, now);
                        } else {
                            pending_notice = Some(text);
                        }
                    }
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return Ok(()),
        }
        let now = Instant::now();
        model.set_mic_level_dbfs(f32::from_bits(meter.load(Ordering::Acquire)), now);
        model.tick(now);
        model.set_guest(core.guest(now), now);
        match model.frame(now) {
            Some(frame) => renderer.show(&frame)?,
            None => renderer.hide()?,
        }
        renderer.pump();
    }
}

fn show_heard<R: HostRenderer>(renderer: &mut R, event: &VoiceEvent) {
    if let VoiceEvent::Input(VoiceInputEvent::TranscriptionFinal { transcription, .. }) = event {
        // Typed text is on the screen already.
        if transcription.provider != "text-input" && !transcription.text.trim().is_empty() {
            renderer.heard(&transcription.text);
        }
    }
}

type DesktopKey = (u64, String, Option<String>);

fn desktop_key_for(task: &DesktopTask) -> DesktopKey {
    (task.id, task.state.clone(), task.outcome.clone())
}

fn update_desktop_pill(
    model: &mut PillModel,
    task: &DesktopTask,
    now: Instant,
    desktop_key: &mut Option<DesktopKey>,
    desktop_active: &mut bool,
) {
    let key = desktop_key_for(task);
    if desktop_key.as_ref() == Some(&key) {
        return;
    }
    *desktop_key = Some(key);
    *desktop_active = task.is_open();
    let input = if task.is_running() {
        PillInput::Acting
    } else if matches!(task.state.as_str(), "stopped" | "paused") || task.was_refused() {
        // While paused, Echo's own pill asks, in the same place.
        PillInput::Cancelled
    } else if task.outcome.as_deref() == Some("needs_input") {
        PillInput::Failed {
            reason: "Echo could not finish".into(),
        }
    } else {
        PillInput::Answered
    };
    let _ = model.apply(input, now);
}

fn forward_host_event(
    core: &HostCoreAdapter,
    model: &mut PillModel,
    event: &VoiceEvent,
    now: Instant,
    desktop_key: &mut Option<DesktopKey>,
    desktop_active: &mut bool,
) -> bool {
    let playback_finished = matches!(
        event,
        VoiceEvent::Output(AudioOutputEvent::PlaybackFinished { .. })
    );
    let wake = matches!(
        event,
        VoiceEvent::Input(VoiceInputEvent::PushToTalk { pressed: true, .. })
            | VoiceEvent::Input(VoiceInputEvent::WakeWord { .. })
    );
    if wake {
        core.interrupt_answer();
        core.keep_guest();
    }
    if wake && *desktop_active {
        match core.hold_desktop_task() {
            Ok(task) => {
                *desktop_active = false;
                if let Some(task) = task {
                    *desktop_key = Some(desktop_key_for(&task));
                }
            }
            Err(error) => {
                eprintln!("jarvis-host: could not stop Desktop Agent before a new wake: {error}");
                let _ = model.apply(
                    PillInput::Failed {
                        reason: "Desktop Agent could not be stopped".into(),
                    },
                    now,
                );
                return false;
            }
        }
    }
    forward_event(model, event, now);
    if *desktop_active && model.state() == PillState::Done {
        let _ = model.apply(PillInput::Acting, now);
    } else if core.answering() && model.state() == PillState::Done {
        // Only its first sentences were said.
        let _ = model.apply(PillInput::Heard, now);
    }
    playback_finished
}

fn current_time_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX))
        .unwrap_or(0)
}

/// What to print when the language model and voice leave memory or come back.
fn rest_line(before: PolicyState, now: PolicyState, why: Option<String>) -> Option<String> {
    if before == now {
        return None;
    }
    Some(match now {
        PolicyState::Normal => {
            "the language model and JARVIS's voice are loading again".to_string()
        }
        _ => format!(
            "the language model and JARVIS's voice are resting: {}",
            why.unwrap_or_else(|| "the PC needs its memory".to_string())
        ),
    })
}

fn forward_event(model: &mut PillModel, event: &VoiceEvent, now: Instant) {
    let notification = apply_voice_event(model, event, now);
    if let Some(message) = error_console_line(event) {
        eprintln!("jarvis-host: {message}");
    } else if let Some(notification) = notification {
        eprintln!("jarvis-host: {}", notification.body);
    }
}

/// Voice errors keep their plain "Microphone problem:" / "Speaker problem:"
/// message in the console even when the pill shows the failure on screen.
/// Cancellation is not a failure.
fn error_console_line(event: &VoiceEvent) -> Option<&str> {
    match event {
        VoiceEvent::Input(VoiceInputEvent::Error { error, .. })
        | VoiceEvent::Output(AudioOutputEvent::Error { error, .. })
            if error.code != "cancelled" =>
        {
            Some(&error.message)
        }
        _ => None,
    }
}

/// A typed message can be refused before Core sees it (the pipeline caps text
/// at 8000 characters). Say a short plain reply instead of only logging it.
fn typed_input_notice(error: &VoiceError) -> Option<&'static str> {
    match error {
        VoiceError::InvalidConfig(message) if message.contains("text input exceeds") => {
            Some("That message is too long. Please shorten it.")
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resting_and_loading_again_are_each_said_once() {
        use PolicyState::{Normal, Pressure};
        let low = Some("the PC is low on memory".to_string());
        assert_eq!(rest_line(Normal, Normal, None), None);
        assert_eq!(
            rest_line(Normal, Pressure, low.clone()).unwrap(),
            "the language model and JARVIS's voice are resting: the PC is low on memory"
        );
        assert_eq!(rest_line(Pressure, Pressure, low), None);
        assert!(rest_line(Pressure, Normal, None)
            .unwrap()
            .ends_with("loading again"));
    }

    #[test]
    fn device_errors_keep_their_plain_console_message() {
        use lyfe_voice::contract::VOICE_CONTRACT_VERSION;
        use lyfe_voice::error::ErrorInfo;

        let output = VoiceEvent::Output(AudioOutputEvent::Error {
            contract_version: VOICE_CONTRACT_VERSION.to_string(),
            request_id: 1,
            error: ErrorInfo::new(&VoiceError::AudioOutput("device lost".into()), None),
        });
        assert_eq!(
            error_console_line(&output),
            Some("Speaker problem: device lost")
        );
        let input = VoiceEvent::Input(VoiceInputEvent::Error {
            contract_version: VOICE_CONTRACT_VERSION.to_string(),
            error: ErrorInfo::new(&VoiceError::AudioInput("device lost".into()), None),
        });
        assert_eq!(
            error_console_line(&input),
            Some("Microphone problem: device lost")
        );
        let cancelled = VoiceEvent::Input(VoiceInputEvent::Error {
            contract_version: VOICE_CONTRACT_VERSION.to_string(),
            error: ErrorInfo::new(&VoiceError::Cancelled, None),
        });
        assert_eq!(error_console_line(&cancelled), None);
        let normal = VoiceEvent::Input(VoiceInputEvent::ListeningStarted {
            contract_version: VOICE_CONTRACT_VERSION.to_string(),
            mode: "push_to_talk".into(),
        });
        assert_eq!(error_console_line(&normal), None);
    }

    #[test]
    fn an_over_8000_character_message_gets_a_plain_spoken_notice() {
        let error = VoiceError::InvalidConfig("text input exceeds 8000 characters".into());
        assert_eq!(
            typed_input_notice(&error),
            Some("That message is too long. Please shorten it.")
        );
        assert!(typed_input_notice(&VoiceError::InvalidConfig("text input is empty".into())).is_none());
    }
}
