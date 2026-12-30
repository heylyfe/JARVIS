use crate::audio::{AudioData, CancellationToken};
use crate::contract::{
    AudioOutputEvent, TtsRequest, VoiceEvent, VOICE_CONTRACT_VERSION,
};
use crate::error::{ErrorInfo, VoiceError, VoiceResult};
use crate::io::AudioOutput;
use crate::metrics::PipelineMetrics;
use crate::tts::TtsProvider;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender, TrySendError};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

enum SpeechCommand {
    Speak {
        request: TtsRequest,
        generation: u64,
        cancel: CancellationToken,
    },
    Stop,
}

struct ActiveSpeech {
    generation: u64,
    cancel: CancellationToken,
}

/// One answer that is spoken in parts. Once something interrupts it, its later
/// parts are dropped instead of talking over the person.
pub struct Answer {
    generation: u64,
    started: bool,
}

impl Answer {
    pub fn started(&self) -> bool {
        self.started
    }
}

pub struct SpeechQueue {
    sender: Mutex<Option<SyncSender<SpeechCommand>>>,
    worker: Mutex<Option<JoinHandle<()>>>,
    generation: Arc<AtomicU64>,
    /// The part that is playing, and the next one that is being made.
    current: Arc<Mutex<Vec<ActiveSpeech>>>,
    state_changed: Arc<Condvar>,
}

impl SpeechQueue {
    pub fn start(
        provider: Arc<dyn TtsProvider>,
        output: Arc<dyn AudioOutput>,
        device_id: Option<String>,
        capacity: usize,
        events: mpsc::Sender<VoiceEvent>,
        metrics: PipelineMetrics,
    ) -> VoiceResult<Self> {
        if capacity == 0 {
            return Err(VoiceError::InvalidConfig(
                "speech queue capacity must be positive".to_string(),
            ));
        }
        let (sender, receiver) = mpsc::sync_channel(capacity);
        let generation = Arc::new(AtomicU64::new(1));
        let current = Arc::new(Mutex::new(Vec::new()));
        let state_changed = Arc::new(Condvar::new());
        let worker_generation = Arc::clone(&generation);
        let worker_current = Arc::clone(&current);
        let worker_state_changed = Arc::clone(&state_changed);
        let worker = thread::Builder::new()
            .name("voice-speech".to_string())
            .spawn(move || {
                speech_worker(
                    receiver,
                    provider,
                    output,
                    device_id,
                    events,
                    metrics,
                    worker_generation,
                    worker_current,
                    worker_state_changed,
                );
            })?;
        Ok(Self {
            sender: Mutex::new(Some(sender)),
            worker: Mutex::new(Some(worker)),
            generation,
            current,
            state_changed,
        })
    }

    pub fn speak(&self, request: TtsRequest) -> VoiceResult<()> {
        request.validate().map_err(VoiceError::InvalidConfig)?;
        if request.interrupt_previous {
            self.cancel_all();
        }
        let generation = self.generation.load(Ordering::Acquire);
        self.send(request, generation, true).map(|_| ())
    }

    pub fn answer(&self) -> Answer {
        Answer {
            generation: self.generation.load(Ordering::Acquire),
            started: false,
        }
    }

    /// Speaks the next part of an answer. The first part stops older speech.
    /// False means the queue was full and `wait` was off.
    pub fn say_part(
        &self,
        request: TtsRequest,
        answer: &mut Answer,
        wait: bool,
    ) -> VoiceResult<bool> {
        request.validate().map_err(VoiceError::InvalidConfig)?;
        if !std::mem::replace(&mut answer.started, true) {
            let next_generation = answer.generation + 1;
            if self
                .generation
                .compare_exchange(
                    answer.generation,
                    next_generation,
                    Ordering::AcqRel,
                    Ordering::Acquire,
                )
                .is_err()
                || self.generation.load(Ordering::Acquire) != next_generation
            {
                return Ok(true);
            }
            let result = self.send(request, next_generation, wait);
            match result {
                Ok(true) => {
                    answer.generation = next_generation;
                    // Only stop older speech after the new part is queued.
                    self.cancel_active(next_generation);
                    Ok(true)
                }
                Ok(false) => {
                    answer.started = false;
                    let _ = self.generation.compare_exchange(
                        next_generation,
                        answer.generation,
                        Ordering::AcqRel,
                        Ordering::Acquire,
                    );
                    Ok(false)
                }
                Err(error) => {
                    answer.started = false;
                    let _ = self.generation.compare_exchange(
                        next_generation,
                        answer.generation,
                        Ordering::AcqRel,
                        Ordering::Acquire,
                    );
                    Err(error)
                }
            }
        } else {
            if self.generation.load(Ordering::Acquire) != answer.generation {
                return Ok(true);
            }
            self.send(request, answer.generation, wait)
        }
    }

    fn send(&self, request: TtsRequest, generation: u64, wait: bool) -> VoiceResult<bool> {
        let cancel = CancellationToken::new();
        let sender = self
            .sender
            .lock()
            .expect("speech sender lock")
            .as_ref()
            .cloned()
            .ok_or(VoiceError::Disconnected)?;
        let command = SpeechCommand::Speak {
            request,
            generation,
            cancel,
        };
        if wait {
            return sender
                .send(command)
                .map(|_| true)
                .map_err(|_| VoiceError::Disconnected);
        }
        match sender.try_send(command) {
            Ok(()) => Ok(true),
            Err(TrySendError::Full(_)) => Ok(false),
            Err(TrySendError::Disconnected(_)) => Err(VoiceError::Disconnected),
        }
    }

    /// Stops speech that is older than this generation.
    fn cancel_active(&self, generation: u64) {
        let current = self.current.lock().expect("current speech lock");
        for active in current
            .iter()
            .filter(|active| active.generation < generation)
        {
            active.cancel.cancel();
        }
    }

    pub fn cancel_all(&self) {
        let generation = self.generation.fetch_add(1, Ordering::AcqRel) + 1;
        self.cancel_active(generation);
    }

    pub fn interrupt(&self, timeout: Duration) -> VoiceResult<Option<Duration>> {
        let started = Instant::now();
        let invalidated_generation = self.generation.fetch_add(1, Ordering::AcqRel) + 1;
        let mut current = self.current.lock().expect("current speech lock");
        let older = |current: &[ActiveSpeech]| {
            current
                .iter()
                .any(|active| active.generation < invalidated_generation)
        };
        for active in current
            .iter()
            .filter(|active| active.generation < invalidated_generation)
        {
            active.cancel.cancel();
        }
        if !older(&current) {
            return Ok(None);
        }
        loop {
            if !older(&current) {
                return Ok(Some(started.elapsed()));
            }
            let remaining = timeout.checked_sub(started.elapsed()).ok_or_else(|| {
                VoiceError::Timeout(format!(
                    "speech did not stop within {} ms",
                    timeout.as_millis()
                ))
            })?;
            let (next, wait) = self
                .state_changed
                .wait_timeout(current, remaining)
                .expect("current speech wait");
            current = next;
            if wait.timed_out() && older(&current) {
                return Err(VoiceError::Timeout(format!(
                    "speech did not stop within {} ms",
                    timeout.as_millis()
                )));
            }
        }
    }

    pub fn shutdown(&self) {
        let sender = self
            .sender
            .lock()
            .expect("speech sender lock")
            .take();
        if let Some(sender) = sender {
            let _ = sender.send(SpeechCommand::Stop);
        }
        let worker = self.worker.lock().expect("speech worker lock").take();
        if let Some(worker) = worker {
            if worker.thread().id() != thread::current().id() {
                let _ = worker.join();
            }
        }
    }
}

impl Drop for SpeechQueue {
    fn drop(&mut self) {
        self.cancel_all();
        self.shutdown();
    }
}

/// Makes the sound of each request. The next one is made while the last one
/// plays, so an answer in parts has no gaps.
fn speech_worker(
    receiver: Receiver<SpeechCommand>,
    provider: Arc<dyn TtsProvider>,
    output: Arc<dyn AudioOutput>,
    device_id: Option<String>,
    events: mpsc::Sender<VoiceEvent>,
    metrics: PipelineMetrics,
    generation: Arc<AtomicU64>,
    current: Arc<Mutex<Vec<ActiveSpeech>>>,
    state_changed: Arc<Condvar>,
) {
    let done = |cancel: &CancellationToken| {
        current
            .lock()
            .expect("current speech lock")
            .retain(|active| !active.cancel.same_as(cancel));
        state_changed.notify_all();
    };
    let failed = |request: &TtsRequest, error: VoiceError| {
        let contract_version = VOICE_CONTRACT_VERSION.to_string();
        let request_id = request.request_id;
        let event = if matches!(error, VoiceError::Cancelled) {
            metrics.cancelled();
            AudioOutputEvent::Cancelled {
                contract_version,
                request_id,
            }
        } else {
            metrics.error();
            AudioOutputEvent::Error {
                contract_version,
                request_id,
                error: ErrorInfo::new(&error, request.segment_id),
            }
        };
        send_output(&events, event);
    };
    let play = |request: &TtsRequest, audio: AudioData, cancel: &CancellationToken| {
        cancel.check()?;
        send_output(
            &events,
            AudioOutputEvent::PlaybackStarted {
                contract_version: VOICE_CONTRACT_VERSION.to_string(),
                request_id: request.request_id,
                sample_rate: audio.sample_rate,
                duration_ms: audio.duration_ms(),
            },
        );
        let started = Instant::now();
        let result = output.play(device_id.as_deref(), audio, cancel);
        metrics.playback(started.elapsed());
        result
    };
    thread::scope(|scope| {
        let (made, ready) =
            mpsc::sync_channel::<(TtsRequest, AudioData, CancellationToken)>(0);
        scope.spawn(|| {
            for (request, audio, cancel) in ready {
                match play(&request, audio, &cancel) {
                    Ok(()) => send_output(
                        &events,
                        AudioOutputEvent::PlaybackFinished {
                            contract_version: VOICE_CONTRACT_VERSION.to_string(),
                            request_id: request.request_id,
                        },
                    ),
                    Err(error) => failed(&request, error),
                }
                done(&cancel);
            }
        });
        while let Ok(SpeechCommand::Speak {
            request,
            generation: command_generation,
            cancel,
        }) = receiver.recv()
        {
            {
                let mut active = current.lock().expect("current speech lock");
                if command_generation != generation.load(Ordering::Acquire)
                    || cancel.is_cancelled()
                {
                    continue;
                }
                active.push(ActiveSpeech {
                    generation: command_generation,
                    cancel: cancel.clone(),
                });
            }
            send_output(
                &events,
                AudioOutputEvent::SynthesisStarted {
                    contract_version: VOICE_CONTRACT_VERSION.to_string(),
                    request_id: request.request_id,
                },
            );
            let started = Instant::now();
            let synthesized = provider.synthesize(&request, &cancel);
            metrics.synthesis(started.elapsed());
            match synthesized {
                Ok(audio) => {
                    if made.send((request, audio, cancel)).is_err() {
                        break;
                    }
                }
                Err(error) => {
                    failed(&request, error);
                    done(&cancel);
                }
            }
        }
        drop(made);
    });
}

fn send_output(events: &mpsc::Sender<VoiceEvent>, event: AudioOutputEvent) {
    let _ = events.send(VoiceEvent::Output(event));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::contract::Language;
    use crate::io::MockAudioOutput;
    use crate::tts::{MockTtsProvider, TtsCapabilities, TtsProvider};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Condvar;
    use std::time::{Duration, Instant};

    struct BlockingTts {
        inner: MockTtsProvider,
        started: Arc<AtomicBool>,
        release: Arc<(Mutex<bool>, Condvar)>,
    }

    struct GatedOutput {
        started: Arc<AtomicBool>,
        release: Arc<(Mutex<bool>, Condvar)>,
    }

    struct ReleaseGateOnDrop {
        release: Arc<(Mutex<bool>, Condvar)>,
    }

    impl ReleaseGateOnDrop {
        fn release(&self) {
            let (lock, condition) = &*self.release;
            *lock.lock().expect("test gate lock") = true;
            condition.notify_all();
        }
    }

    impl Drop for ReleaseGateOnDrop {
        fn drop(&mut self) {
            self.release();
        }
    }

    impl AudioOutput for GatedOutput {
        fn name(&self) -> &str {
            "gated-test-output"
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
            self.started.store(true, Ordering::Release);
            let (lock, condition) = &*self.release;
            let mut released = lock.lock().expect("test gate lock");
            while !*released {
                released = condition.wait(released).expect("test gate wait");
            }
            drop(released);
            cancel.check()
        }
    }

    impl TtsProvider for BlockingTts {
        fn name(&self) -> &str {
            "blocking-test-tts"
        }

        fn capabilities(&self) -> TtsCapabilities {
            self.inner.capabilities()
        }

        fn supported_languages(&self) -> Vec<Language> {
            self.inner.supported_languages()
        }

        fn synthesize(
            &self,
            request: &TtsRequest,
            cancel: &CancellationToken,
        ) -> VoiceResult<AudioData> {
            self.started.store(true, Ordering::Release);
            let (lock, condition) = &*self.release;
            let mut released = lock.lock().expect("test gate lock");
            while !*released {
                released = condition.wait(released).expect("test gate wait");
            }
            drop(released);
            self.inner.synthesize(request, cancel)
        }
    }

    #[test]
    fn speech_is_synthesized_and_played() {
        let (events, receiver) = mpsc::channel();
        let output = Arc::new(MockAudioOutput::default());
        let queue = SpeechQueue::start(
            Arc::new(MockTtsProvider::default()),
            output.clone(),
            None,
            2,
            events,
            PipelineMetrics::default(),
        )
        .unwrap();
        queue
            .speak(TtsRequest::new(
                42,
                "Bonjour".to_string(),
                Language::French,
            ))
            .unwrap();
        queue.shutdown();
        assert_eq!(output.played().len(), 1);
        let events: Vec<_> = receiver.try_iter().collect();
        assert!(events.iter().any(|event| matches!(
            event,
            VoiceEvent::Output(AudioOutputEvent::PlaybackFinished { request_id: 42, .. })
        )));
    }

    #[test]
    fn interruption_invalidates_queued_work() {
        let (events, _) = mpsc::channel();
        let output = Arc::new(MockAudioOutput::default());
        let started = Arc::new(AtomicBool::new(false));
        let release = Arc::new((Mutex::new(false), Condvar::new()));
        let queue = SpeechQueue::start(
            Arc::new(BlockingTts {
                inner: MockTtsProvider::default(),
                started: started.clone(),
                release: release.clone(),
            }),
            output.clone(),
            None,
            4,
            events,
            PipelineMetrics::default(),
        )
        .unwrap();
        let mut first = TtsRequest::new(1, "first".to_string(), Language::English);
        first.interrupt_previous = false;
        queue.speak(first).unwrap();
        let deadline = Instant::now() + Duration::from_secs(1);
        while !started.load(Ordering::Acquire) {
            assert!(Instant::now() < deadline, "TTS worker did not start");
            thread::yield_now();
        }
        for id in 2..=3 {
            let mut request = TtsRequest::new(id, "queued".to_string(), Language::English);
            request.interrupt_previous = false;
            queue.speak(request).unwrap();
        }
        queue.speak(TtsRequest::new(
            4,
            "nouveau".to_string(),
            Language::French,
        ))
        .unwrap();
        let (lock, condition) = &*release;
        *lock.lock().expect("test gate lock") = true;
        condition.notify_all();
        queue.shutdown();
        let played = output.played();
        assert_eq!(played.len(), 1);
        assert_eq!(played[0].duration_ms(), 245);
    }

    #[test]
    fn the_next_part_is_made_while_one_plays() {
        let (events, seen) = mpsc::channel();
        let started = Arc::new(AtomicBool::new(false));
        let release = Arc::new((Mutex::new(false), Condvar::new()));
        let gate = ReleaseGateOnDrop {
            release: Arc::clone(&release),
        };
        let queue = SpeechQueue::start(
            Arc::new(MockTtsProvider::default()),
            Arc::new(GatedOutput {
                started: Arc::clone(&started),
                release,
            }),
            None,
            4,
            events,
            PipelineMetrics::default(),
        )
        .unwrap();
        for id in 1..=2 {
            let mut request = TtsRequest::new(id, "part".to_string(), Language::English);
            request.interrupt_previous = false;
            queue.speak(request).unwrap();
        }
        let second = || {
            matches!(
                seen.recv_timeout(Duration::from_secs(1)),
                Ok(VoiceEvent::Output(AudioOutputEvent::SynthesisStarted { request_id: 2, .. }))
            )
        };
        // Four events at most come before it, and playback is still held.
        assert!((0..4).any(|_| second()), "the second part had to wait");
        gate.release();
        queue.shutdown();
    }

    #[test]
    fn an_interrupted_answer_drops_its_later_parts() {
        let (events, _) = mpsc::channel();
        let output = Arc::new(MockAudioOutput::default());
        let queue = SpeechQueue::start(
            Arc::new(MockTtsProvider::default()),
            output.clone(),
            None,
            4,
            events,
            PipelineMetrics::default(),
        )
        .unwrap();
        let part = |id| TtsRequest::new(id, "part".to_string(), Language::English);
        let mut answer = queue.answer();
        assert!(!answer.started());
        assert!(queue.say_part(part(1), &mut answer, false).unwrap());
        assert!(queue.say_part(part(2), &mut answer, false).unwrap());
        let deadline = Instant::now() + Duration::from_secs(1);
        while output.played().len() < 2 {
            assert!(Instant::now() < deadline, "the second part cut off the first");
            thread::yield_now();
        }
        queue.interrupt(Duration::from_secs(1)).unwrap();
        assert!(queue.say_part(part(3), &mut answer, true).unwrap());
        // An answer that was interrupted before its first part stays silent too.
        let mut late = queue.answer();
        queue.cancel_all();
        assert!(queue.say_part(part(4), &mut late, false).unwrap());
        assert!(late.started());
        queue.shutdown();
        assert_eq!(output.played().len(), 2);
    }

    #[test]
    fn a_full_queue_does_not_cancel_speech_that_is_already_playing() {
        let (events, seen) = mpsc::channel();
        let started = Arc::new(AtomicBool::new(false));
        let release = Arc::new((Mutex::new(false), Condvar::new()));
        let queue = SpeechQueue::start(
            Arc::new(MockTtsProvider::default()),
            Arc::new(GatedOutput {
                started: Arc::clone(&started),
                release: Arc::clone(&release),
            }),
            None,
            1,
            events,
            PipelineMetrics::default(),
        )
        .unwrap();
        let part = |id| {
            let mut request = TtsRequest::new(id, "part".to_string(), Language::English);
            request.interrupt_previous = false;
            request
        };
        queue.speak(part(1)).unwrap();
        let deadline = Instant::now() + Duration::from_secs(1);
        while !started.load(Ordering::Acquire) {
            assert!(Instant::now() < deadline, "the first part did not start playing");
            thread::yield_now();
        }
        queue.speak(part(2)).unwrap();
        // Wait until the worker has picked up part 2. Playback is still held
        // by part 1, so part 2 blocks handing its audio over and part 3 fills
        // the one-slot speech queue.
        let deadline = Instant::now() + Duration::from_secs(1);
        loop {
            match seen.recv_timeout(Duration::from_millis(50)) {
                Ok(VoiceEvent::Output(AudioOutputEvent::SynthesisStarted {
                    request_id: 2,
                    ..
                })) => break,
                Ok(_) => {}
                Err(_) => assert!(
                    Instant::now() < deadline,
                    "the second part was not synthesized"
                ),
            }
        }
        queue.speak(part(3)).unwrap();
        let mut answer = queue.answer();
        assert!(
            !queue.say_part(part(4), &mut answer, false).unwrap(),
            "a full queue must refuse the new part"
        );
        let (lock, condition) = &*release;
        *lock.lock().expect("test gate lock") = true;
        condition.notify_all();
        let deadline = Instant::now() + Duration::from_secs(1);
        let mut finished_first = false;
        while Instant::now() < deadline && !finished_first {
            if let Ok(VoiceEvent::Output(event)) = seen.recv_timeout(Duration::from_millis(50)) {
                match event {
                    AudioOutputEvent::PlaybackFinished { request_id: 1, .. } => {
                        finished_first = true
                    }
                    AudioOutputEvent::Cancelled { request_id: 1, .. } => {
                        panic!("a refused new part cancelled the speech that was already playing")
                    }
                    _ => {}
                }
            }
        }
        assert!(finished_first, "the speech that was playing did not finish");
        queue.shutdown();
    }

    #[test]
    fn full_speech_queue_applies_backpressure() {
        let (events, _) = mpsc::channel();
        let output = Arc::new(MockAudioOutput::default());
        let started = Arc::new(AtomicBool::new(false));
        let release = Arc::new((Mutex::new(false), Condvar::new()));
        let queue = Arc::new(
            SpeechQueue::start(
                Arc::new(BlockingTts {
                    inner: MockTtsProvider::default(),
                    started: started.clone(),
                    release: release.clone(),
                }),
                output.clone(),
                None,
                1,
                events,
                PipelineMetrics::default(),
            )
            .unwrap(),
        );
        for id in 1..=2 {
            let mut request = TtsRequest::new(id, "speech".to_string(), Language::English);
            request.interrupt_previous = false;
            queue.speak(request).unwrap();
            if id == 1 {
                let deadline = Instant::now() + Duration::from_secs(1);
                while !started.load(Ordering::Acquire) {
                    assert!(Instant::now() < deadline, "TTS worker did not start");
                    thread::yield_now();
                }
            }
        }
        let third_finished = Arc::new(AtomicBool::new(false));
        let sender = Arc::clone(&queue);
        let finished = Arc::clone(&third_finished);
        let handle = thread::spawn(move || {
            let mut request = TtsRequest::new(3, "third".to_string(), Language::English);
            request.interrupt_previous = false;
            sender.speak(request).unwrap();
            finished.store(true, Ordering::Release);
        });
        thread::sleep(Duration::from_millis(20));
        assert!(!third_finished.load(Ordering::Acquire));
        let (lock, condition) = &*release;
        *lock.lock().expect("test gate lock") = true;
        condition.notify_all();
        handle.join().unwrap();
        queue.shutdown();
        assert!(third_finished.load(Ordering::Acquire));
        assert_eq!(output.played().len(), 3);
    }

    #[test]
    fn interrupt_reports_when_cancellation_acknowledgement_exceeds_bound() {
        let (events, _) = mpsc::channel();
        let started = Arc::new(AtomicBool::new(false));
        let release = Arc::new((Mutex::new(false), Condvar::new()));
        let queue = SpeechQueue::start(
            Arc::new(MockTtsProvider::default()),
            Arc::new(GatedOutput {
                started: Arc::clone(&started),
                release: Arc::clone(&release),
            }),
            None,
            2,
            events,
            PipelineMetrics::default(),
        )
        .unwrap();
        let release_on_drop = ReleaseGateOnDrop {
            release: Arc::clone(&release),
        };
        let mut request = TtsRequest::new(1, "speech".to_string(), Language::English);
        request.interrupt_previous = false;
        queue.speak(request).unwrap();
        let deadline = Instant::now() + Duration::from_secs(1);
        while !started.load(Ordering::Acquire) {
            assert!(Instant::now() < deadline, "playback did not start");
            thread::yield_now();
        }
        let timeout = Duration::from_millis(20);
        let interrupted = Instant::now();
        assert!(matches!(
            queue.interrupt(timeout),
            Err(VoiceError::Timeout(_))
        ));
        assert!(
            interrupted.elapsed() >= timeout.saturating_sub(Duration::from_millis(5)),
            "interrupt returned before the timeout minus timer tolerance"
        );
        release_on_drop.release();
        queue.shutdown();
    }
}
