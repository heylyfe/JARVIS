use crate::asr::AsrProvider;
use crate::audio::{AudioData, CancellationToken};
use crate::contract::{
    Language, Transcription, TtsRequest, VoiceEvent, VoiceInputEvent, WakeWordEvent,
    VOICE_CONTRACT_VERSION,
};
use crate::core::{CoreAdapter, CoreDirective};
use crate::error::{ErrorInfo, VoiceError, VoiceResult};
use crate::io::{AudioInput, AudioOutput};
use crate::metrics::PipelineMetrics;
use crate::speech_queue::SpeechQueue;
use crate::tts::TtsProvider;
use crate::vad::{AudioSegment, VadConfig, VadEvent, VadSegmenter};
use crate::wake_word::WakeWordDetector;
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum CaptureMode {
    Continuous,
    PushToTalk,
    WakeWord { listen_timeout_ms: u64 },
}

impl CaptureMode {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Continuous => "continuous",
            Self::PushToTalk => "push_to_talk",
            Self::WakeWord { .. } => "wake_word",
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct PipelineConfig {
    pub sample_rate: u32,
    pub language: Language,
    pub capture_mode: CaptureMode,
    pub input_device_id: Option<String>,
    pub output_device_id: Option<String>,
    pub segment_queue_capacity: usize,
    pub speech_queue_capacity: usize,
    pub barge_in: bool,
    pub barge_in_stop_timeout_ms: u64,
    pub vad: VadConfig,
}

impl Default for PipelineConfig {
    fn default() -> Self {
        Self {
            sample_rate: 16_000,
            language: Language::Auto,
            capture_mode: CaptureMode::PushToTalk,
            input_device_id: None,
            output_device_id: None,
            segment_queue_capacity: 2,
            speech_queue_capacity: 2,
            barge_in: true,
            barge_in_stop_timeout_ms: 100,
            vad: VadConfig::default(),
        }
    }
}

/// One hour: far above any real wake-word listen window.
const MAX_LISTEN_TIMEOUT_MS: u64 = 60 * 60 * 1000;

impl PipelineConfig {
    pub fn validate(&self) -> VoiceResult<()> {
        if self.sample_rate == 0 {
            return Err(VoiceError::InvalidConfig(
                "pipeline sample rate must be positive".to_string(),
            ));
        }
        if self.vad.sample_rate != self.sample_rate {
            return Err(VoiceError::InvalidConfig(
                "pipeline and VAD sample rates must match".to_string(),
            ));
        }
        if self.segment_queue_capacity == 0 || self.speech_queue_capacity == 0 {
            return Err(VoiceError::InvalidConfig(
                "pipeline queue capacities must be positive".to_string(),
            ));
        }
        if self.barge_in_stop_timeout_ms == 0 {
            return Err(VoiceError::InvalidConfig(
                "barge-in stop timeout must be positive".to_string(),
            ));
        }
        // Upper bound: `Instant::now() + timeout` panics on overflow.
        if let CaptureMode::WakeWord { listen_timeout_ms } = self.capture_mode {
            if listen_timeout_ms == 0 || listen_timeout_ms > MAX_LISTEN_TIMEOUT_MS {
                return Err(VoiceError::InvalidConfig(format!(
                    "wake-word listen timeout must be 1 to {MAX_LISTEN_TIMEOUT_MS} ms"
                )));
            }
        }
        self.vad.validate()
    }
}

/// The shortest time between two readings while the person talks.
const DRAFT_EVERY_MS: u64 = 500;
/// Reading takes at most one part in this many of that time, so that the
/// finished request hardly ever waits for a draft.
const DRAFT_SHARE: u64 = 4;

enum WorkerCommand {
    /// What was said so far, while the person may still talk.
    Draft(AudioSegment),
    Segment(AudioSegment),
    /// Heard without the talk key: only "stop" counts.
    Stop(AudioSegment),
}

/// "Stop" is short. Longer talk is not even read.
const STOP_WITHIN_MS: u64 = 2_500;

pub struct VoicePipeline {
    config: PipelineConfig,
    input: Arc<dyn AudioInput>,
    asr: Arc<dyn AsrProvider>,
    core: Arc<dyn CoreAdapter>,
    speech: Arc<SpeechQueue>,
    wake_word: Mutex<Box<dyn WakeWordDetector>>,
    /// Finds words while the talk key is up and a "stop" would count.
    stop_vad: Mutex<VadSegmenter>,
    events: mpsc::Sender<VoiceEvent>,
    metrics: PipelineMetrics,
    cancel: CancellationToken,
    push_to_talk: AtomicBool,
    /// The end of the newest draft; older ones are not worth reading.
    newest_draft: Arc<AtomicU64>,
    /// Milliseconds between drafts while the person talks. 0 waits for a pause.
    draft_every: Arc<AtomicU64>,
    next_text_segment_id: AtomicU64,
}

impl VoicePipeline {
    pub fn new(
        config: PipelineConfig,
        input: Arc<dyn AudioInput>,
        asr: Arc<dyn AsrProvider>,
        core: Arc<dyn CoreAdapter>,
        tts: Arc<dyn TtsProvider>,
        output: Arc<dyn AudioOutput>,
        wake_word: Box<dyn WakeWordDetector>,
        events: mpsc::Sender<VoiceEvent>,
    ) -> VoiceResult<Self> {
        config.validate()?;
        let metrics = PipelineMetrics::default();
        let speech = Arc::new(SpeechQueue::start(
            tts,
            output,
            config.output_device_id.clone(),
            config.speech_queue_capacity,
            events.clone(),
            metrics.clone(),
        )?);
        let stop_vad = Mutex::new(VadSegmenter::new(config.vad.clone())?);
        Ok(Self {
            config,
            input,
            asr,
            core,
            speech,
            wake_word: Mutex::new(wake_word),
            stop_vad,
            events,
            metrics,
            cancel: CancellationToken::new(),
            push_to_talk: AtomicBool::new(false),
            newest_draft: Arc::default(),
            draft_every: Arc::default(),
            next_text_segment_id: AtomicU64::new(1_000_000_000),
        })
    }

    pub fn metrics(&self) -> PipelineMetrics {
        self.metrics.clone()
    }

    pub fn cancel(&self) {
        self.push_to_talk.store(false, Ordering::Release);
        self.cancel.cancel();
        self.speech.cancel_all();
    }

    pub fn cancellation_token(&self) -> CancellationToken {
        self.cancel.clone()
    }

    pub fn set_push_to_talk(&self, pressed: bool) {
        let was_pressed = self.push_to_talk.swap(pressed, Ordering::AcqRel);
        if was_pressed == pressed {
            return;
        }
        if pressed && self.config.barge_in {
            self.interrupt_speech(None);
        }
        send_input(
            &self.events,
            VoiceInputEvent::PushToTalk {
                contract_version: VOICE_CONTRACT_VERSION.to_string(),
                pressed,
            },
        );
    }

    pub fn cancel_speech(&self) {
        self.speech.cancel_all();
    }

    fn interrupt_speech(&self, segment_id: Option<u64>) {
        let timeout = Duration::from_millis(self.config.barge_in_stop_timeout_ms);
        match self.speech.interrupt(timeout) {
            Ok(Some(duration)) => self.metrics.barge_in_stop(duration),
            Ok(None) => {}
            Err(error) => {
                self.metrics.barge_in_timeout();
                self.report_error(&error, segment_id);
            }
        }
    }

    pub fn drain_speech(&self) {
        self.speech.shutdown();
    }

    /// Speaks one short line outside a question, such as a finished timer.
    pub fn speak_notice(&self, text: &str, language: Language) -> VoiceResult<()> {
        self.cancel.check()?;
        let text = text.trim();
        if text.is_empty() {
            return Err(VoiceError::InvalidConfig(
                "notice text is empty".to_string(),
            ));
        }
        if text.chars().count() > 8_000 {
            return Err(VoiceError::InvalidConfig(
                "notice text exceeds 8000 characters".to_string(),
            ));
        }
        let request_id = self.next_text_segment_id.fetch_add(1, Ordering::Relaxed);
        self.speech
            .speak(TtsRequest::new(request_id, text.to_string(), language))
    }

    pub fn submit_text(&self, text: &str, language: Language) -> VoiceResult<u64> {
        self.cancel.check()?;
        let text = text.trim();
        if text.is_empty() {
            return Err(VoiceError::InvalidConfig(
                "text input is empty".to_string(),
            ));
        }
        if text.chars().count() > 8_000 {
            return Err(VoiceError::InvalidConfig(
                "text input exceeds 8000 characters".to_string(),
            ));
        }
        let segment_id = self.next_text_segment_id.fetch_add(1, Ordering::Relaxed);
        let mut transcription = Transcription::new(
            segment_id,
            text.to_string(),
            language,
            "text-input".to_string(),
        );
        transcription.is_final = true;
        transcription.detected_language = (language != Language::Auto).then_some(language);
        let event = VoiceInputEvent::TranscriptionFinal {
            contract_version: VOICE_CONTRACT_VERSION.to_string(),
            transcription,
        };
        send_input(&self.events, event.clone());
        self.handle_core_event(event, None)?;
        Ok(segment_id)
    }

    pub fn run(&self) -> VoiceResult<()> {
        self.cancel.check()?;
        send_input(
            &self.events,
            VoiceInputEvent::ListeningStarted {
                contract_version: VOICE_CONTRACT_VERSION.to_string(),
                mode: self.config.capture_mode.as_str().to_string(),
            },
        );
        let (segment_sender, segment_receiver) =
            mpsc::sync_channel::<WorkerCommand>(self.config.segment_queue_capacity);
        let worker = self.spawn_worker(segment_receiver)?;
        let mut vad = VadSegmenter::new(self.config.vad.clone())?;
        let mut wake_until: Option<Instant> = None;
        let mut capture_error_reported = false;
        let capture_result = loop {
            if self.cancel.is_cancelled() {
                break Err(VoiceError::Cancelled);
            }
            let mut heard_audio = false;
            let result = self.input.capture(
                self.config.input_device_id.as_deref(),
                self.config.sample_rate,
                &self.cancel,
                &mut |audio| {
                    heard_audio = true;
                    self.capture_audio(
                        audio,
                        &mut vad,
                        &mut wake_until,
                        &segment_sender,
                    )
                },
            );
            if heard_audio {
                capture_error_reported = false;
            }
            match result {
                Ok(()) => break Ok(()),
                Err(VoiceError::Cancelled) => break Err(VoiceError::Cancelled),
                Err(error @ VoiceError::AudioInput(_)) => {
                    // A changed or lost device ends this stream. Drop the
                    // unfinished speech, show one plain error, then reopen the
                    // input so the next command after reconnect works.
                    vad.reset();
                    self.stop_vad.lock().expect("stop VAD lock").reset();
                    wake_until = None;
                    if !capture_error_reported {
                        self.report_error(&error, None);
                        capture_error_reported = true;
                    }
                    if !wait_for_capture_retry(&self.cancel) {
                        break Err(VoiceError::Cancelled);
                    }
                }
                Err(error) => break Err(error),
            }
        };
        let final_events = vad.finish();
        self.handle_vad_events(final_events, &segment_sender);
        drop(segment_sender);
        let worker_result = join_worker(worker);
        self.speech.shutdown();
        send_input(
            &self.events,
            VoiceInputEvent::ListeningStopped {
                contract_version: VOICE_CONTRACT_VERSION.to_string(),
                reason: if self.cancel.is_cancelled() {
                    "cancelled".to_string()
                } else {
                    "capture_ended".to_string()
                },
            },
        );
        worker_result?;
        match capture_result {
            Err(VoiceError::Cancelled) => {
                self.metrics.cancelled();
                send_input(
                    &self.events,
                    VoiceInputEvent::Cancelled {
                        contract_version: VOICE_CONTRACT_VERSION.to_string(),
                        segment_id: None,
                        reason: "capture cancelled".to_string(),
                    },
                );
                Ok(())
            }
            Err(error) => {
                self.report_error(&error, None);
                Err(error)
            }
            Ok(()) => Ok(()),
        }
    }

    fn capture_audio(
        &self,
        audio: AudioData,
        vad: &mut VadSegmenter,
        wake_until: &mut Option<Instant>,
        sender: &SyncSender<WorkerCommand>,
    ) -> VoiceResult<()> {
        self.cancel.check()?;
        let audio = if audio.sample_rate == self.config.sample_rate {
            audio
        } else {
            audio.resampled(self.config.sample_rate)?
        };
        let mono = AudioData::mono(audio.to_mono(), audio.sample_rate);
        self.metrics.audio(mono.samples.len());

        let detections = self
            .wake_word
            .lock()
            .expect("wake-word lock")
            .process(&mono, &self.cancel)?;
        for detection in detections {
            let timestamp_ms = vad_last_timestamp(vad, &mono);
            let event = WakeWordEvent {
                name: detection.name,
                score: detection.score,
                timestamp_ms,
            };
            if let CaptureMode::WakeWord { listen_timeout_ms } = self.config.capture_mode {
                *wake_until = Some(
                    Instant::now() + Duration::from_millis(listen_timeout_ms),
                );
            }
            if self.config.barge_in {
                self.interrupt_speech(None);
            }
            let input = VoiceInputEvent::WakeWord {
                contract_version: VOICE_CONTRACT_VERSION.to_string(),
                event,
            };
            send_input(&self.events, input);
        }

        let gate_open = match self.config.capture_mode {
            CaptureMode::Continuous => true,
            CaptureMode::PushToTalk => self.push_to_talk.load(Ordering::Acquire),
            CaptureMode::WakeWord { .. } => {
                let active = wake_until
                    .map(|deadline| Instant::now() < deadline)
                    .unwrap_or(false);
                active || vad.is_speaking()
            }
        };
        if !gate_open {
            if vad.is_speaking() || !matches!(self.config.capture_mode, CaptureMode::Continuous) {
                let events = vad.finish();
                self.handle_vad_events(events, sender);
                vad.reset();
            }
            if matches!(self.config.capture_mode, CaptureMode::PushToTalk) {
                self.listen_for_stop(&mono, sender);
            }
            return Ok(());
        }
        let events = vad.push(&mono.samples);
        self.handle_vad_events(events, sender);
        if self.core.wants_drafts() {
            let every = self.draft_every.load(Ordering::Acquire);
            let draft = vad.draft().or_else(|| {
                let every = u32::try_from(every).ok().filter(|every| *every > 0)?;
                vad.draft_while_talking(every)
            });
            if let Some(draft) = draft {
                self.newest_draft.store(draft.end_sample, Ordering::Release);
                // Without room there is real work waiting.
                let _ = sender.try_send(WorkerCommand::Draft(draft));
            }
        }
        Ok(())
    }

    /// Nothing of this is shown, kept or answered.
    fn listen_for_stop(&self, audio: &AudioData, sender: &SyncSender<WorkerCommand>) {
        let mut vad = self.stop_vad.lock().expect("stop VAD lock");
        if !self.core.listens_for_stop() {
            if vad.position_ms() > 0 {
                vad.reset();
            }
            return;
        }
        for event in vad.push(&audio.samples) {
            if let VadEvent::SegmentReady(segment) = event {
                if segment.duration_ms() <= STOP_WITHIN_MS {
                    let _ = sender.try_send(WorkerCommand::Stop(segment));
                }
            }
        }
    }

    fn handle_vad_events(
        &self,
        events: Vec<VadEvent>,
        sender: &SyncSender<WorkerCommand>,
    ) {
        for event in events {
            match event {
                VadEvent::SpeechStarted {
                    segment_id,
                    start_sample,
                } => {
                    self.metrics.segment_started();
                    if self.core.wants_drafts() {
                        self.draft_every.store(DRAFT_EVERY_MS, Ordering::Release);
                    }
                    if self.config.barge_in {
                        self.interrupt_speech(Some(segment_id));
                    }
                    let input = VoiceInputEvent::SegmentStarted {
                        contract_version: VOICE_CONTRACT_VERSION.to_string(),
                        segment_id,
                        start_ms: start_sample * 1000 / u64::from(self.config.sample_rate),
                    };
                    send_input(&self.events, input);
                }
                VadEvent::SegmentReady(segment) => {
                    // Drafts of less than this are not worth reading any more.
                    self.newest_draft.store(segment.end_sample, Ordering::Release);
                    if sender.send(WorkerCommand::Segment(segment)).is_err() {
                        self.metrics.segment_dropped();
                        self.report_error(&VoiceError::Disconnected, None);
                    }
                }
                VadEvent::SegmentDiscarded { .. } => self.metrics.segment_dropped(),
            }
        }
    }

    fn spawn_worker(&self, receiver: Receiver<WorkerCommand>) -> VoiceResult<JoinHandle<()>> {
        let asr = Arc::clone(&self.asr);
        let core = Arc::clone(&self.core);
        let speech = Arc::clone(&self.speech);
        let events = self.events.clone();
        let metrics = self.metrics.clone();
        let cancel = self.cancel.clone();
        let language = self.config.language;
        let newest_draft = Arc::clone(&self.newest_draft);
        let draft_every = Arc::clone(&self.draft_every);
        thread::Builder::new()
            .name("voice-processing".to_string())
            .spawn(move || {
                let mut drafted: Option<(u64, Transcription)> = None;
                while let Ok(command) = receiver.recv() {
                    if cancel.is_cancelled() {
                        metrics.cancelled();
                        continue;
                    }
                    match command {
                        WorkerCommand::Draft(segment) => {
                            if newest_draft.load(Ordering::Acquire) != segment.end_sample {
                                continue;
                            }
                            let started = Instant::now();
                            // An error comes again, and is told, with the whole segment.
                            drafted = asr
                                .transcribe(&segment, language, &cancel, &mut |_| {})
                                .ok()
                                .map(|said| (segment.end_sample, said));
                            let took = started.elapsed().as_millis() as u64;
                            let more = drafted.as_ref().is_some_and(|(_, said)| core.draft(said));
                            let every = match more {
                                true => DRAFT_EVERY_MS.max(took * DRAFT_SHARE),
                                false => 0,
                            };
                            draft_every.store(every, Ordering::Release);
                        }
                        WorkerCommand::Stop(segment) => {
                            if !core.listens_for_stop() {
                                continue;
                            }
                            if let Ok(said) =
                                asr.transcribe(&segment, language, &cancel, &mut |_| {})
                            {
                                core.heard_without_key(&said);
                            }
                        }
                        WorkerCommand::Segment(segment) => {
                            let said = drafted
                                .take()
                                .filter(|(end, said)| {
                                    *end == segment.end_sample && said.segment_id == segment.id
                                })
                                .map(|(_, said)| said);
                            process_segment(
                                asr.as_ref(),
                                core.as_ref(),
                                speech.as_ref(),
                                &events,
                                &metrics,
                                segment,
                                said,
                                language,
                                &cancel,
                            );
                        }
                    }
                }
            })
            .map_err(VoiceError::from)
    }

    fn handle_core_event(
        &self,
        event: VoiceInputEvent,
        segment_id: Option<u64>,
    ) -> VoiceResult<()> {
        handle_core_event_with(
            self.core.as_ref(),
            &self.speech,
            &self.events,
            &self.metrics,
            event,
            segment_id,
            &self.cancel,
        )
    }

    fn report_error(&self, error: &VoiceError, segment_id: Option<u64>) {
        report_error_with(&self.events, &self.metrics, error, segment_id);
    }
}

fn process_segment(
    asr: &dyn AsrProvider,
    core: &dyn CoreAdapter,
    speech: &SpeechQueue,
    events: &mpsc::Sender<VoiceEvent>,
    metrics: &PipelineMetrics,
    segment: AudioSegment,
    drafted: Option<Transcription>,
    language: Language,
    cancel: &CancellationToken,
) {
    let segment_id = segment.id;
    let started = Instant::now();
    let mut on_partial = |transcription: Transcription| {
        metrics.partial();
        let event = VoiceInputEvent::TranscriptionPartial {
            contract_version: VOICE_CONTRACT_VERSION.to_string(),
            transcription,
        };
        send_input(events, event);
    };
    let result = match drafted {
        Some(said) => Ok(said),
        None => asr.transcribe(&segment, language, cancel, &mut on_partial),
    };
    metrics.transcription(started.elapsed());
    match result {
        Ok(transcription) => {
            metrics.segment_completed();
            let event = VoiceInputEvent::TranscriptionFinal {
                contract_version: VOICE_CONTRACT_VERSION.to_string(),
                transcription,
            };
            send_input(events, event.clone());
            if let Err(error) = handle_core_event_with(
                core,
                speech,
                events,
                metrics,
                event,
                Some(segment_id),
                cancel,
            ) {
                report_error_with(events, metrics, &error, Some(segment_id));
            }
        }
        Err(VoiceError::Cancelled) => {
            metrics.cancelled();
            send_input(
                events,
                VoiceInputEvent::Cancelled {
                    contract_version: VOICE_CONTRACT_VERSION.to_string(),
                    segment_id: Some(segment_id),
                    reason: "transcription cancelled".to_string(),
                },
            );
        }
        Err(error) => report_error_with(events, metrics, &error, Some(segment_id)),
    }
}

fn handle_core_event_with(
    core: &dyn CoreAdapter,
    speech: &SpeechQueue,
    events: &mpsc::Sender<VoiceEvent>,
    metrics: &PipelineMetrics,
    event: VoiceInputEvent,
    segment_id: Option<u64>,
    cancel: &CancellationToken,
) -> VoiceResult<()> {
    let mut answer = speech.answer();
    let mut say = |request| speech.say_part(request, &mut answer, false);
    let directive = core.handle_event_early(&event, cancel, &mut say)?;
    match directive {
        CoreDirective::None => Ok(()),
        CoreDirective::Speak(request) => if answer.started() {
            speech.say_part(request, &mut answer, true).map(|_| ())
        } else {
            speech.speak(request)
        }
        .map_err(|error| {
            metrics.error();
            error
        }),
        CoreDirective::CancelSpeech { reason } => {
            speech.cancel_all();
            send_input(
                events,
                VoiceInputEvent::Cancelled {
                    contract_version: VOICE_CONTRACT_VERSION.to_string(),
                    segment_id,
                    reason,
                },
            );
            Ok(())
        }
    }
}

fn send_input(events: &mpsc::Sender<VoiceEvent>, event: VoiceInputEvent) {
    let _ = events.send(VoiceEvent::Input(event));
}

fn report_error_with(
    events: &mpsc::Sender<VoiceEvent>,
    metrics: &PipelineMetrics,
    error: &VoiceError,
    segment_id: Option<u64>,
) {
    metrics.error();
    send_input(
        events,
        VoiceInputEvent::Error {
            contract_version: VOICE_CONTRACT_VERSION.to_string(),
            error: ErrorInfo::new(error, segment_id),
        },
    );
}

fn join_worker(worker: JoinHandle<()>) -> VoiceResult<()> {
    worker
        .join()
        .map_err(|_| VoiceError::Disconnected)
}

/// Waits before reopening a lost input device; false if JARVIS is stopping.
const CAPTURE_RETRY_DELAY: Duration = Duration::from_millis(200);

fn wait_for_capture_retry(cancel: &CancellationToken) -> bool {
    let deadline = Instant::now() + CAPTURE_RETRY_DELAY;
    loop {
        if cancel.is_cancelled() {
            return false;
        }
        let now = Instant::now();
        if now >= deadline {
            return true;
        }
        thread::sleep((deadline - now).min(Duration::from_millis(25)));
    }
}

fn vad_last_timestamp(vad: &VadSegmenter, audio: &AudioData) -> u64 {
    vad.position_ms().saturating_add(audio.duration_ms())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::asr::MockAsrProvider;
    use crate::core::MockCoreAdapter;
    use crate::io::{FileAudioInput, MockAudioOutput};
    use crate::tts::MockTtsProvider;
    use crate::wake_word::DisabledWakeWord;
    use std::sync::Weak;

    #[test]
    fn wake_word_listen_timeout_is_bounded() {
        let mut config = PipelineConfig {
            capture_mode: CaptureMode::WakeWord {
                listen_timeout_ms: u64::MAX,
            },
            ..PipelineConfig::default()
        };
        assert!(config.validate().is_err());
        config.capture_mode = CaptureMode::WakeWord {
            listen_timeout_ms: 0,
        };
        assert!(config.validate().is_err());
        config.capture_mode = CaptureMode::WakeWord {
            listen_timeout_ms: 5_000,
        };
        assert!(config.validate().is_ok());
    }

    #[test]
    fn file_to_core_to_speech_pipeline_runs_end_to_end() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("input.wav");
        let mut samples = vec![0.0; 1_600];
        samples.extend(vec![0.4; 8_000]);
        samples.extend(vec![0.0; 8_000]);
        AudioData::mono(samples, 16_000)
            .write_wav(&path)
            .unwrap();
        let input = Arc::new(FileAudioInput::new(&path, 20, false).unwrap());
        let output = Arc::new(MockAudioOutput::default());
        let (events, receiver) = mpsc::channel();
        let mut config = PipelineConfig::default();
        config.capture_mode = CaptureMode::Continuous;
        config.language = Language::French;
        let pipeline = VoicePipeline::new(
            config,
            input,
            Arc::new(MockAsrProvider::new("Bonjour Jarvis", Language::French)),
            Arc::new(MockCoreAdapter::new()),
            Arc::new(MockTtsProvider::default()),
            output.clone(),
            Box::new(DisabledWakeWord),
            events,
        )
        .unwrap();
        pipeline.run().unwrap();
        assert_eq!(output.played().len(), 1);
        assert_eq!(pipeline.metrics().snapshot().segments_completed, 1);
        let events: Vec<_> = receiver.try_iter().collect();
        assert!(events.iter().any(|event| matches!(
            event,
            VoiceEvent::Input(VoiceInputEvent::TranscriptionFinal { .. })
        )));
        assert!(events.iter().any(|event| matches!(
            event,
            VoiceEvent::Output(crate::contract::AudioOutputEvent::PlaybackFinished { .. })
        )));
    }

    struct SlowAsr {
        inner: MockAsrProvider,
    }

    impl AsrProvider for SlowAsr {
        fn name(&self) -> &str {
            "slow-test-asr"
        }

        fn capabilities(&self) -> crate::asr::AsrCapabilities {
            self.inner.capabilities()
        }

        fn supported_languages(&self) -> Vec<Language> {
            self.inner.supported_languages()
        }

        fn transcribe(
            &self,
            segment: &AudioSegment,
            language: Language,
            cancel: &CancellationToken,
            on_partial: &mut dyn FnMut(Transcription),
        ) -> VoiceResult<Transcription> {
            thread::sleep(Duration::from_millis(50));
            self.inner
                .transcribe(segment, language, cancel, on_partial)
        }
    }

    #[test]
    fn slow_asr_applies_backpressure_without_dropping_segments() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("input.wav");
        let mut samples = Vec::new();
        for _ in 0..3 {
            samples.extend(vec![0.4; 4_800]);
            samples.extend(vec![0.0; 9_600]);
        }
        AudioData::mono(samples, 16_000)
            .write_wav(&path)
            .unwrap();
        let input = Arc::new(FileAudioInput::new(&path, 20, false).unwrap());
        let output = Arc::new(MockAudioOutput::default());
        let (events, _) = mpsc::channel();
        let mut config = PipelineConfig::default();
        config.capture_mode = CaptureMode::Continuous;
        config.segment_queue_capacity = 1;
        config.barge_in = false;
        let mut mock = MockAsrProvider::new("test", Language::English);
        mock.partial = false;
        let pipeline = VoicePipeline::new(
            config,
            input,
            Arc::new(SlowAsr { inner: mock }),
            Arc::new(MockCoreAdapter::new()),
            Arc::new(MockTtsProvider::default()),
            output,
            Box::new(DisabledWakeWord),
            events,
        )
        .unwrap();
        pipeline.run().unwrap();
        let metrics = pipeline.metrics().snapshot();
        assert_eq!(metrics.segments_started, 3);
        assert_eq!(metrics.segments_completed, 3);
        assert_eq!(metrics.dropped_segments, 0);
    }

    #[test]
    fn push_to_talk_discards_audio_until_pressed() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("input.wav");
        AudioData::mono(vec![0.4; 16_000], 16_000)
            .write_wav(&path)
            .unwrap();
        let input = Arc::new(FileAudioInput::new(&path, 20, false).unwrap());
        let output = Arc::new(MockAudioOutput::default());
        let (events, _) = mpsc::channel();
        let pipeline = VoicePipeline::new(
            PipelineConfig::default(),
            input,
            Arc::new(MockAsrProvider::new("test", Language::English)),
            Arc::new(MockCoreAdapter::new()),
            Arc::new(MockTtsProvider::default()),
            output.clone(),
            Box::new(DisabledWakeWord),
            events,
        )
        .unwrap();
        pipeline.run().unwrap();
        assert!(output.played().is_empty());
        assert_eq!(pipeline.metrics().snapshot().segments_started, 0);
    }

    struct ReconnectingInput {
        failures: u64,
        calls: std::sync::atomic::AtomicU64,
        samples: Vec<f32>,
    }

    impl AudioInput for ReconnectingInput {
        fn name(&self) -> &str {
            "reconnecting-input"
        }

        fn list_devices(&self) -> VoiceResult<Vec<crate::io::AudioDeviceInfo>> {
            Ok(Vec::new())
        }

        fn capture(
            &self,
            _device_id: Option<&str>,
            target_sample_rate: u32,
            cancel: &CancellationToken,
            on_audio: &mut dyn FnMut(AudioData) -> VoiceResult<()>,
        ) -> VoiceResult<()> {
            cancel.check()?;
            let call = self.calls.fetch_add(1, Ordering::AcqRel);
            if call < self.failures {
                return Err(VoiceError::AudioInput(
                    "device not available".to_string(),
                ));
            }
            on_audio(AudioData::mono(self.samples.clone(), target_sample_rate))?;
            Err(VoiceError::Cancelled)
        }
    }

    #[test]
    fn lost_microphone_is_reported_once_and_listening_resumes() {
        let mut samples = vec![0.0; 480];
        samples.extend(vec![0.4; 1_920]);
        samples.extend(vec![0.0; 1_920]);
        let input = Arc::new(ReconnectingInput {
            failures: 2,
            calls: std::sync::atomic::AtomicU64::new(0),
            samples,
        });
        let output = Arc::new(MockAudioOutput::default());
        let (events, receiver) = mpsc::channel();
        let mut config = PipelineConfig::default();
        config.capture_mode = CaptureMode::Continuous;
        config.vad = short_vad_config();
        let pipeline = VoicePipeline::new(
            config,
            input.clone(),
            Arc::new(MockAsrProvider::new("test", Language::English)),
            Arc::new(MockCoreAdapter::new()),
            Arc::new(MockTtsProvider::default()),
            output.clone(),
            Box::new(DisabledWakeWord),
            events,
        )
        .unwrap();
        pipeline.run().unwrap();
        assert_eq!(input.calls.load(Ordering::Acquire), 3);
        let metrics = pipeline.metrics().snapshot();
        assert_eq!(metrics.errors, 1);
        assert_eq!(metrics.segments_completed, 1);
        assert_eq!(output.played().len(), 1);
        let events: Vec<_> = receiver.try_iter().collect();
        let errors: Vec<_> = events
            .iter()
            .filter_map(|event| match event {
                VoiceEvent::Input(VoiceInputEvent::Error { error, .. }) => {
                    Some(error.message.clone())
                }
                _ => None,
            })
            .collect();
        assert_eq!(errors, ["Microphone problem: device not available"]);
        assert_eq!(
            events
                .iter()
                .filter(|event| matches!(
                    event,
                    VoiceEvent::Input(VoiceInputEvent::TranscriptionFinal { .. })
                ))
                .count(),
            1
        );
    }

    struct ScriptedPushToTalkInput {
        pipeline: Mutex<Weak<VoicePipeline>>,
        script: Vec<(bool, Vec<f32>)>,
        /// Between two pieces, so that the worker keeps up.
        pace: Duration,
    }

    impl AudioInput for ScriptedPushToTalkInput {
        fn name(&self) -> &str {
            "scripted-push-to-talk-input"
        }

        fn list_devices(&self) -> VoiceResult<Vec<crate::io::AudioDeviceInfo>> {
            Ok(Vec::new())
        }

        fn capture(
            &self,
            _device_id: Option<&str>,
            target_sample_rate: u32,
            cancel: &CancellationToken,
            on_audio: &mut dyn FnMut(AudioData) -> VoiceResult<()>,
        ) -> VoiceResult<()> {
            let pipeline = self
                .pipeline
                .lock()
                .expect("script pipeline lock")
                .upgrade()
                .ok_or(VoiceError::Disconnected)?;
            for (pressed, samples) in &self.script {
                cancel.check()?;
                pipeline.set_push_to_talk(*pressed);
                on_audio(AudioData::mono(samples.clone(), target_sample_rate))?;
                thread::sleep(self.pace);
            }
            Ok(())
        }
    }

    fn short_vad_config() -> VadConfig {
        VadConfig {
            sample_rate: 16_000,
            frame_ms: 30,
            speech_threshold_dbfs: -38.0,
            min_speech_ms: 60,
            end_silence_ms: 60,
            pre_roll_ms: 0,
            end_padding_ms: 0,
            max_segment_ms: 1_000,
        }
    }

    #[test]
    fn scripted_push_to_talk_starts_and_ends_one_utterance() {
        let input = Arc::new(ScriptedPushToTalkInput {
            pipeline: Mutex::new(Weak::new()),
            script: vec![
                (false, vec![0.4; 960]),
                (true, vec![0.4; 960]),
                (false, vec![0.0; 480]),
                (false, vec![0.4; 960]),
            ],
            pace: Duration::ZERO,
        });
        let output = Arc::new(MockAudioOutput::default());
        let (events, receiver) = mpsc::channel();
        let mut config = PipelineConfig::default();
        assert_eq!(config.capture_mode, CaptureMode::PushToTalk);
        config.vad = short_vad_config();
        let pipeline = Arc::new(
            VoicePipeline::new(
                config,
                input.clone(),
                Arc::new(MockAsrProvider::new("test", Language::English)),
                Arc::new(MockCoreAdapter::new()),
                Arc::new(MockTtsProvider::default()),
                output.clone(),
                Box::new(DisabledWakeWord),
                events,
            )
            .unwrap(),
        );
        *input.pipeline.lock().expect("script pipeline lock") = Arc::downgrade(&pipeline);
        pipeline.run().unwrap();
        let metrics = pipeline.metrics().snapshot();
        assert_eq!(metrics.segments_started, 1);
        assert_eq!(metrics.segments_completed, 1);
        assert_eq!(metrics.dropped_segments, 0);
        assert_eq!(metrics.barge_in_stops, 0);
        assert_eq!(output.played().len(), 1);
        let events: Vec<_> = receiver.try_iter().collect();
        assert_eq!(
            events
                .iter()
                .filter(|event| matches!(
                    event,
                    VoiceEvent::Input(VoiceInputEvent::SegmentStarted { .. })
                ))
                .count(),
            1
        );
        assert_eq!(
            events
                .iter()
                .filter(|event| matches!(
                    event,
                    VoiceEvent::Input(VoiceInputEvent::TranscriptionFinal { .. })
                ))
                .count(),
            1
        );
        let push_to_talk: Vec<bool> = events
            .iter()
            .filter_map(|event| match event {
                VoiceEvent::Input(VoiceInputEvent::PushToTalk { pressed, .. }) => Some(*pressed),
                _ => None,
            })
            .collect();
        assert_eq!(push_to_talk, [true, false]);
    }

    /// Counts how often it reads, and what the core heard at pauses.
    struct Counts {
        inner: MockAsrProvider,
        reads: AtomicU64,
        drafts: AtomicU64,
        /// Drafts it wants while the person talks.
        wants: u64,
        next: MockCoreAdapter,
    }

    impl AsrProvider for Counts {
        fn name(&self) -> &str {
            "counts"
        }

        fn capabilities(&self) -> crate::asr::AsrCapabilities {
            self.inner.capabilities()
        }

        fn supported_languages(&self) -> Vec<Language> {
            self.inner.supported_languages()
        }

        fn transcribe(
            &self,
            segment: &AudioSegment,
            language: Language,
            cancel: &CancellationToken,
            on_partial: &mut dyn FnMut(Transcription),
        ) -> VoiceResult<Transcription> {
            self.reads.fetch_add(1, Ordering::SeqCst);
            self.inner.transcribe(segment, language, cancel, on_partial)
        }
    }

    impl CoreAdapter for Counts {
        fn name(&self) -> &str {
            "counts"
        }

        fn handle_event(
            &self,
            event: &VoiceInputEvent,
            cancel: &CancellationToken,
        ) -> VoiceResult<crate::core::CoreDirective> {
            self.next.handle_event(event, cancel)
        }

        fn wants_drafts(&self) -> bool {
            true
        }

        fn draft(&self, _said: &Transcription) -> bool {
            self.drafts.fetch_add(1, Ordering::SeqCst) + 1 < self.wants
        }
    }

    #[test]
    fn long_speech_is_read_while_it_goes_on_until_the_core_knows_enough() {
        for (wants, drafts) in [(1, 1), (3, 3)] {
            let input = Arc::new(ScriptedPushToTalkInput {
                pipeline: Mutex::new(Weak::new()),
                script: (0..100).map(|_| (true, vec![0.4; 30 * 16])).collect(),
                pace: Duration::from_millis(3),
            });
            let counts = Arc::new(Counts {
                inner: MockAsrProvider::new("test", Language::English),
                reads: AtomicU64::new(0),
                drafts: AtomicU64::new(0),
                wants,
                next: MockCoreAdapter::new(),
            });
            let (events, _receiver) = mpsc::channel();
            let pipeline = Arc::new(
                VoicePipeline::new(
                    PipelineConfig::default(),
                    input.clone(),
                    counts.clone(),
                    counts.clone(),
                    Arc::new(MockTtsProvider::default()),
                    Arc::new(MockAudioOutput::default()),
                    Box::new(DisabledWakeWord),
                    events,
                )
                .unwrap(),
            );
            *input.pipeline.lock().unwrap() = Arc::downgrade(&pipeline);
            pipeline.run().unwrap();
            assert_eq!(counts.drafts.load(Ordering::SeqCst), drafts);
        }
    }

    #[derive(Default)]
    struct StopCore {
        listens: bool,
        heard: Mutex<Vec<String>>,
    }

    impl CoreAdapter for StopCore {
        fn name(&self) -> &str {
            "stop"
        }

        fn handle_event(
            &self,
            _event: &VoiceInputEvent,
            _cancel: &CancellationToken,
        ) -> VoiceResult<CoreDirective> {
            Ok(CoreDirective::None)
        }

        fn listens_for_stop(&self) -> bool {
            self.listens
        }

        fn heard_without_key(&self, said: &Transcription) {
            self.heard.lock().unwrap().push(said.text.clone());
        }
    }

    #[test]
    fn short_words_reach_the_stop_check_without_the_key_and_nothing_else_does() {
        for (listens, speech_ms, heard) in [(true, 300, 1), (false, 300, 0), (true, 4_000, 0)] {
            let mut script = vec![(false, vec![0.4; speech_ms * 16])];
            script.extend((0..40).map(|_| (false, vec![0.0; 30 * 16])));
            let input = Arc::new(ScriptedPushToTalkInput {
                pipeline: Mutex::new(Weak::new()),
                script,
                pace: Duration::ZERO,
            });
            let core = Arc::new(StopCore {
                listens,
                ..StopCore::default()
            });
            let (events, receiver) = mpsc::channel();
            let pipeline = Arc::new(
                VoicePipeline::new(
                    PipelineConfig::default(),
                    input.clone(),
                    Arc::new(MockAsrProvider::new("stop", Language::English)),
                    core.clone(),
                    Arc::new(MockTtsProvider::default()),
                    Arc::new(MockAudioOutput::default()),
                    Box::new(DisabledWakeWord),
                    events,
                )
                .unwrap(),
            );
            *input.pipeline.lock().unwrap() = Arc::downgrade(&pipeline);
            pipeline.run().unwrap();
            assert_eq!(core.heard.lock().unwrap().len(), heard);
            assert!(!receiver.try_iter().any(|event| matches!(
                event,
                VoiceEvent::Input(
                    VoiceInputEvent::SegmentStarted { .. }
                        | VoiceInputEvent::TranscriptionFinal { .. }
                )
            )));
        }
    }

    #[test]
    fn a_pause_is_read_early_and_not_again_when_nothing_follows() {
        let speech = |ms: usize| vec![0.4; ms * 16];
        let quiet = |ms: usize| vec![0.0; ms * 16];
        for (after, reads, drafts) in [(None, 1, 1), (Some(speech(90)), 2, 1)] {
            let mut script = vec![(true, speech(300))];
            // The pause comes in small pieces, as from a microphone.
            script.extend((0..8).map(|_| (true, quiet(30))));
            script.extend(after.map(|more| (true, more)));
            script.push((false, quiet(30)));
            let input = Arc::new(ScriptedPushToTalkInput {
                pipeline: Mutex::new(Weak::new()),
                script,
                pace: Duration::from_millis(3),
            });
            let counts = Arc::new(Counts {
                inner: MockAsrProvider::new("test", Language::English),
                reads: AtomicU64::new(0),
                drafts: AtomicU64::new(0),
                wants: 0,
                next: MockCoreAdapter::new(),
            });
            let (events, receiver) = mpsc::channel();
            let config = PipelineConfig {
                segment_queue_capacity: 8,
                ..PipelineConfig::default()
            };
            let pipeline = Arc::new(
                VoicePipeline::new(
                    config,
                    input.clone(),
                    counts.clone(),
                    counts.clone(),
                    Arc::new(MockTtsProvider::default()),
                    Arc::new(MockAudioOutput::default()),
                    Box::new(DisabledWakeWord),
                    events,
                )
                .unwrap(),
            );
            *input.pipeline.lock().unwrap() = Arc::downgrade(&pipeline);
            pipeline.run().unwrap();
            assert_eq!(counts.reads.load(Ordering::SeqCst), reads);
            assert_eq!(counts.drafts.load(Ordering::SeqCst), drafts);
            let finals = receiver.try_iter().filter(|event| {
                matches!(
                    event,
                    VoiceEvent::Input(VoiceInputEvent::TranscriptionFinal { .. })
                )
            });
            assert_eq!(finals.count(), 1);
        }
    }

    #[derive(Default)]
    struct BargeInObservation {
        playback_started: (Mutex<bool>, std::sync::Condvar),
        interrupt_started: Mutex<Option<Instant>>,
        stop_latency: Mutex<Option<Duration>>,
    }

    struct BargeInScriptInput {
        pipeline: Mutex<Weak<VoicePipeline>>,
        observation: Arc<BargeInObservation>,
    }

    impl AudioInput for BargeInScriptInput {
        fn name(&self) -> &str {
            "scripted-barge-in-input"
        }

        fn list_devices(&self) -> VoiceResult<Vec<crate::io::AudioDeviceInfo>> {
            Ok(Vec::new())
        }

        fn capture(
            &self,
            _device_id: Option<&str>,
            target_sample_rate: u32,
            cancel: &CancellationToken,
            on_audio: &mut dyn FnMut(AudioData) -> VoiceResult<()>,
        ) -> VoiceResult<()> {
            let pipeline = self
                .pipeline
                .lock()
                .expect("script pipeline lock")
                .upgrade()
                .ok_or(VoiceError::Disconnected)?;
            cancel.check()?;
            pipeline.set_push_to_talk(true);
            on_audio(AudioData::mono(vec![0.4; 960], target_sample_rate))?;
            pipeline.set_push_to_talk(false);
            on_audio(AudioData::mono(vec![0.0; 960], target_sample_rate))?;
            let (lock, condition) = &self.observation.playback_started;
            let mut started = lock.lock().expect("playback started lock");
            while !*started {
                let (next, wait) = condition
                    .wait_timeout(started, Duration::from_secs(2))
                    .expect("playback started wait");
                started = next;
                if wait.timed_out() && !*started {
                    return Err(VoiceError::Timeout(
                        "scripted playback did not start".to_string(),
                    ));
                }
            }
            drop(started);
            *self
                .observation
                .interrupt_started
                .lock()
                .expect("interrupt started lock") = Some(Instant::now());
            pipeline.set_push_to_talk(true);
            on_audio(AudioData::mono(
                vec![0.4; 480],
                target_sample_rate,
            ))?;
            pipeline.set_push_to_talk(false);
            Ok(())
        }
    }

    struct ScriptedBlockingOutput {
        observation: Arc<BargeInObservation>,
    }

    impl AudioOutput for ScriptedBlockingOutput {
        fn name(&self) -> &str {
            "scripted-blocking-output"
        }

        fn list_devices(&self) -> VoiceResult<Vec<crate::io::AudioDeviceInfo>> {
            Ok(Vec::new())
        }

        fn play(
            &self,
            _device_id: Option<&str>,
            audio: AudioData,
            cancel: &CancellationToken,
        ) -> VoiceResult<()> {
            audio.validate()?;
            cancel.check()?;
            let (lock, condition) = &self.observation.playback_started;
            *lock.lock().expect("playback started lock") = true;
            condition.notify_all();
            let deadline = Instant::now() + Duration::from_secs(2);
            loop {
                if cancel.is_cancelled() {
                    let started = self
                        .observation
                        .interrupt_started
                        .lock()
                        .expect("interrupt started lock")
                        .expect("interrupt timestamp");
                    *self
                        .observation
                        .stop_latency
                        .lock()
                        .expect("stop latency lock") = Some(started.elapsed());
                    return Err(VoiceError::Cancelled);
                }
                if Instant::now() >= deadline {
                    return Err(VoiceError::AudioOutput(
                        "scripted playback was not cancelled".to_string(),
                    ));
                }
                thread::sleep(Duration::from_millis(1));
            }
        }
    }

    #[test]
    fn scripted_new_utterance_stops_playback_within_bound() {
        let observation = Arc::new(BargeInObservation::default());
        let input = Arc::new(BargeInScriptInput {
            pipeline: Mutex::new(Weak::new()),
            observation: Arc::clone(&observation),
        });
        let output = Arc::new(ScriptedBlockingOutput {
            observation: Arc::clone(&observation),
        });
        let (events, receiver) = mpsc::channel();
        let mut config = PipelineConfig::default();
        assert_eq!(config.capture_mode, CaptureMode::PushToTalk);
        config.vad = short_vad_config();
        config.barge_in_stop_timeout_ms = 250;
        let pipeline = Arc::new(
            VoicePipeline::new(
                config,
                input.clone(),
                Arc::new(MockAsrProvider::new("first", Language::English)),
                Arc::new(MockCoreAdapter::new()),
                Arc::new(MockTtsProvider::default()),
                output,
                Box::new(DisabledWakeWord),
                events,
            )
            .unwrap(),
        );
        *input.pipeline.lock().expect("script pipeline lock") = Arc::downgrade(&pipeline);
        pipeline.run().unwrap();
        let stop_latency = observation
            .stop_latency
            .lock()
            .expect("stop latency lock")
            .expect("playback stop measurement");
        assert!(
            stop_latency <= Duration::from_millis(250),
            "playback stop took {stop_latency:?}"
        );
        let metrics = pipeline.metrics().snapshot();
        assert_eq!(metrics.segments_started, 2);
        assert_eq!(metrics.segments_completed, 1);
        assert_eq!(metrics.dropped_segments, 1);
        assert_eq!(metrics.errors, 0);
        assert_eq!(metrics.barge_in_stops, 1);
        assert!(metrics.barge_in_stop_max_us <= 250_000);
        assert_eq!(metrics.barge_in_timeouts, 0);
        let events: Vec<_> = receiver.try_iter().collect();
        assert!(events.iter().any(|event| matches!(
            event,
            VoiceEvent::Output(crate::contract::AudioOutputEvent::PlaybackStarted { .. })
        )));
        assert!(events.iter().any(|event| matches!(
            event,
            VoiceEvent::Output(crate::contract::AudioOutputEvent::Cancelled { request_id: 1, .. })
        )));
        assert!(!events.iter().any(|event| matches!(
            event,
            VoiceEvent::Output(crate::contract::AudioOutputEvent::PlaybackFinished { .. })
        )));
    }
}
