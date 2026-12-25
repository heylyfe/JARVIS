use super::{
    AudioFrame, ContractError, ErrorCategory, SpeechEvent, SpeechRequest, SpeechToText,
    TextToSpeech, TranscriptionEvent, VoiceSession, CORE_CONTRACT_ID, validate_audio_frame,
};
use crate::audio::CancellationToken;
use crate::error::{VoiceError, VoiceResult};
use crate::process_tree::ProcessTree;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io::{self, BufRead, Write};
use std::path::PathBuf;
use std::process::{ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

const MAX_WIRE_BYTES: usize = 16 * 1024 * 1024;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct OwnedAudioFrame {
    pub session_id: u64,
    pub sequence: u64,
    pub timestamp_ms: u64,
    pub sample_rate_hz: u32,
    pub channels: u16,
    pub samples: Vec<i16>,
}

impl OwnedAudioFrame {
    fn from_frame(frame: AudioFrame<'_>) -> Self {
        Self {
            session_id: frame.session_id,
            sequence: frame.sequence,
            timestamp_ms: frame.timestamp_ms,
            sample_rate_hz: frame.sample_rate_hz,
            channels: frame.channels,
            samples: frame.samples.to_vec(),
        }
    }

    fn as_frame(&self) -> AudioFrame<'_> {
        AudioFrame {
            session_id: self.session_id,
            sequence: self.sequence,
            timestamp_ms: self.timestamp_ms,
            sample_rate_hz: self.sample_rate_hz,
            channels: self.channels,
            samples: &self.samples,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum WorkerCommand {
    StartSession {
        session: VoiceSession,
    },
    AudioFrame {
        frame: OwnedAudioFrame,
    },
    FinishSession {
        session_id: u64,
    },
    CancelSession {
        session_id: u64,
    },
    Speak {
        request: SpeechRequest,
    },
    CancelSpeech {
        utterance_id: u64,
    },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct WireRequest {
    pub protocol: String,
    pub request_id: u64,
    pub command: WorkerCommand,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum WorkerResponseBody {
    Transcription {
        event: TranscriptionEvent,
    },
    Speech {
        event: SpeechEvent,
    },
    Complete,
    Error {
        error: ContractError,
    },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct WireResponse {
    pub protocol: String,
    pub request_id: u64,
    pub response: WorkerResponseBody,
}

#[derive(Clone, Debug)]
pub struct WorkerProcessConfig {
    pub executable: PathBuf,
    pub args: Vec<String>,
    pub request_timeout: Duration,
}

impl WorkerProcessConfig {
    pub fn new(
        executable: impl Into<PathBuf>,
        args: Vec<String>,
        request_timeout: Duration,
    ) -> VoiceResult<Self> {
        let executable = executable.into();
        if executable.as_os_str().is_empty() || request_timeout.is_zero() {
            return Err(VoiceError::InvalidConfig(
                "worker executable and positive request timeout are required".to_string(),
            ));
        }
        Ok(Self {
            executable,
            args,
            request_timeout,
        })
    }
}

struct ProcessConnection {
    child: ProcessTree,
    stdin: ChildStdin,
    responses: Receiver<VoiceResult<WireResponse>>,
    next_request_id: u64,
    request_timeout: Duration,
}

impl ProcessConnection {
    fn spawn(config: &WorkerProcessConfig) -> VoiceResult<Self> {
        let mut command = Command::new(&config.executable);
        // stderr is inherited so a worker that dies at startup explains why on
        // the host console instead of failing silently.
        command
            .args(&config.args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped());
        let mut child = ProcessTree::spawn(&mut command).map_err(|error| {
            VoiceError::Core(format!(
                "failed to start voice worker {}: {error}",
                config.executable.display()
            ))
        })?;
        let initialized = (|| {
            let stdin = child.stdin.take().ok_or_else(|| {
                VoiceError::Core("voice worker stdin is unavailable".to_string())
            })?;
            let stdout = child.stdout.take().ok_or_else(|| {
                VoiceError::Core("voice worker stdout is unavailable".to_string())
            })?;
            let (sender, responses) = mpsc::channel();
            thread::Builder::new()
                .name("voice-worker-reader".to_string())
                .spawn(move || {
                    let mut reader = io::BufReader::new(stdout);
                    let mut bytes = Vec::new();
                    loop {
                        match read_limited_line_into(&mut reader, &mut bytes) {
                            Ok(0) => break,
                            Ok(_) => {
                                let response = serde_json::from_slice::<WireResponse>(&bytes)
                                    .map_err(|error| {
                                        VoiceError::Core(format!(
                                            "invalid voice worker response: {error}"
                                        ))
                                    });
                                if sender.send(response).is_err() {
                                    break;
                                }
                            }
                            Err(error) => {
                                let _ = sender.send(Err(error));
                                break;
                            }
                        }
                    }
                })
                .map_err(|error| {
                    VoiceError::Core(format!("cannot start worker reader: {error}"))
                })?;
            Ok((stdin, responses))
        })();
        let (stdin, responses) = match initialized {
            Ok(initialized) => initialized,
            Err(error) => {
                child.kill();
                return Err(error);
            }
        };
        Ok(Self {
            child,
            stdin,
            responses,
            next_request_id: 1,
            request_timeout: config.request_timeout,
        })
    }

    fn request_stream(
        &mut self,
        command: WorkerCommand,
        cancel: &CancellationToken,
        on_event: &mut dyn FnMut(WorkerResponseBody) -> VoiceResult<()>,
    ) -> VoiceResult<()> {
        cancel.check()?;
        let request_id = self.next_request_id;
        self.next_request_id += 1;
        let request = WireRequest {
            protocol: CORE_CONTRACT_ID.to_string(),
            request_id,
            command,
        };
        let mut encoded = serde_json::to_vec(&request)
            .map_err(|error| VoiceError::Core(error.to_string()))?;
        encoded.push(b'\n');
        if let Err(_error) = self.stdin.write_all(&encoded).and_then(|_| self.stdin.flush()) {
            return self.fail(VoiceError::Disconnected);
        }
        let started = Instant::now();
        loop {
            if let Err(error) = cancel.check() {
                return self.fail(error);
            }
            if started.elapsed() >= self.request_timeout {
                return self.fail(VoiceError::Timeout(format!(
                    "voice worker exceeded {} ms",
                    self.request_timeout.as_millis()
                )));
            }
            match self.responses.recv_timeout(Duration::from_millis(20)) {
                Ok(Ok(response)) => {
                    if response.protocol != CORE_CONTRACT_ID || response.request_id != request_id {
                        return self.fail(VoiceError::Core(
                            "voice worker response protocol or request ID mismatch".to_string(),
                        ));
                    }
                    match response.response {
                        WorkerResponseBody::Complete => return Ok(()),
                        WorkerResponseBody::Error { error } => {
                            return self.fail(error.into_voice_error());
                        }
                        event => {
                            if let Err(error) = on_event(event) {
                                return self.fail(error);
                            }
                        }
                    }
                }
                Ok(Err(error)) => return self.fail(error),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => {
                    return self.fail(VoiceError::Disconnected);
                }
            }
        }
    }

    fn fail<T>(&mut self, error: VoiceError) -> VoiceResult<T> {
        self.kill();
        Err(error)
    }

    fn kill(&mut self) {
        self.child.kill();
    }
}

impl Drop for ProcessConnection {
    fn drop(&mut self) {
        self.kill();
    }
}

pub struct ProcessSpeechToText {
    config: WorkerProcessConfig,
    sessions: HashMap<u64, ProcessConnection>,
}

impl ProcessSpeechToText {
    pub fn new(config: WorkerProcessConfig) -> Self {
        Self {
            config,
            sessions: HashMap::new(),
        }
    }
}

impl SpeechToText for ProcessSpeechToText {
    fn start_session(
        &mut self,
        session: VoiceSession,
        cancel: &CancellationToken,
    ) -> VoiceResult<()> {
        cancel.check()?;
        if session.session_id == 0 {
            return Err(VoiceError::InvalidConfig(
                "session_id must be non-zero".to_string(),
            ));
        }
        if self.sessions.contains_key(&session.session_id) {
            return Err(VoiceError::QueueFull);
        }
        let mut connection = ProcessConnection::spawn(&self.config)?;
        connection.request_stream(
            WorkerCommand::StartSession { session: session.clone() },
            cancel,
            &mut |_| {
                Err(VoiceError::Core(
                    "ASR worker sent an unexpected event during session start".to_string(),
                ))
            },
        )?;
        self.sessions.insert(session.session_id, connection);
        Ok(())
    }

    fn push_audio(
        &mut self,
        frame: AudioFrame<'_>,
        cancel: &CancellationToken,
    ) -> VoiceResult<Vec<TranscriptionEvent>> {
        validate_audio_frame(&frame)?;
        let session_id = frame.session_id;
        let connection = self.sessions.get_mut(&session_id).ok_or_else(|| {
            VoiceError::Core(format!("unknown voice session {session_id}"))
        })?;
        let mut events = Vec::new();
        connection.request_stream(
            WorkerCommand::AudioFrame {
                frame: OwnedAudioFrame::from_frame(frame),
            },
            cancel,
            &mut |response| match response {
                WorkerResponseBody::Transcription { event } => {
                    events.push(event);
                    Ok(())
                }
                _ => Err(VoiceError::Core(
                    "ASR worker sent a non-transcription event".to_string(),
                )),
            },
        )?;
        Ok(events)
    }

    fn finish_session(
        &mut self,
        session_id: u64,
        cancel: &CancellationToken,
    ) -> VoiceResult<Vec<TranscriptionEvent>> {
        let mut connection = self.sessions.remove(&session_id).ok_or_else(|| {
            VoiceError::Core(format!("unknown voice session {session_id}"))
        })?;
        let mut events = Vec::new();
        connection.request_stream(
            WorkerCommand::FinishSession { session_id },
            cancel,
            &mut |response| match response {
                WorkerResponseBody::Transcription { event } => {
                    events.push(event);
                    Ok(())
                }
                _ => Err(VoiceError::Core(
                    "ASR worker sent a non-transcription event".to_string(),
                )),
            },
        )?;
        Ok(events)
    }

    fn cancel_session(&mut self, session_id: u64) -> VoiceResult<()> {
        let Some(mut connection) = self.sessions.remove(&session_id) else {
            return Ok(());
        };
        connection.request_stream(
            WorkerCommand::CancelSession { session_id },
            &CancellationToken::new(),
            &mut |_| Ok(()),
        )
    }
}

pub struct ProcessTextToSpeech {
    config: WorkerProcessConfig,
    active: HashMap<u64, ProcessConnection>,
}

impl ProcessTextToSpeech {
    pub fn new(config: WorkerProcessConfig) -> Self {
        Self {
            config,
            active: HashMap::new(),
        }
    }
}

impl TextToSpeech for ProcessTextToSpeech {
    fn speak(
        &mut self,
        request: SpeechRequest,
        cancel: &CancellationToken,
        sink: &mut dyn FnMut(SpeechEvent),
    ) -> VoiceResult<()> {
        cancel.check()?;
        if request.utterance_id == 0 || request.session_id == 0 {
            return Err(VoiceError::InvalidConfig(
                "utterance and session IDs must be non-zero".to_string(),
            ));
        }
        if self.active.contains_key(&request.utterance_id) {
            return Err(VoiceError::QueueFull);
        }
        let utterance_id = request.utterance_id;
        let connection = ProcessConnection::spawn(&self.config)?;
        self.active.insert(utterance_id, connection);
        let result = self
            .active
            .get_mut(&utterance_id)
            .expect("active speech inserted")
            .request_stream(WorkerCommand::Speak { request }, cancel, &mut |response| {
                match response {
                    WorkerResponseBody::Speech { event } => {
                        sink(event);
                        Ok(())
                    }
                    _ => Err(VoiceError::Core(
                        "TTS worker sent a non-speech event".to_string(),
                    )),
                }
            });
        self.active.remove(&utterance_id);
        result
    }

    fn cancel_speech(&mut self, utterance_id: u64) -> VoiceResult<()> {
        let Some(mut connection) = self.active.remove(&utterance_id) else {
            return Ok(());
        };
        connection.request_stream(
            WorkerCommand::CancelSpeech { utterance_id },
            &CancellationToken::new(),
            &mut |_| Ok(()),
        )
    }
}

pub fn run_asr_stdio_worker(handler: &mut dyn SpeechToText) -> VoiceResult<()> {
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut reader = stdin.lock();
    let mut writer = stdout.lock();
    while let Some(request) = read_wire_request(&mut reader)? {
        let request_id = request.request_id;
        if request.protocol != CORE_CONTRACT_ID {
            write_response(
                &mut writer,
                request_id,
                WorkerResponseBody::Error {
                    error: ContractError::new(
                        0,
                        None,
                        ErrorCategory::Internal,
                        "unsupported voice contract protocol",
                    ),
                },
            )?;
            return Ok(());
        }
        let cancel = CancellationToken::new();
        let mut session_id = 0;
        let result = match request.command {
            WorkerCommand::StartSession { session } => {
                session_id = session.session_id;
                handler.start_session(session, &cancel).map(|_| Vec::new())
            }
            WorkerCommand::AudioFrame { frame } => {
                session_id = frame.session_id;
                let frame = frame.as_frame();
                validate_audio_frame(&frame)
                    .and_then(|_| handler.push_audio(frame, &cancel))
            }
            WorkerCommand::FinishSession { session_id: id } => {
                session_id = id;
                handler.finish_session(id, &cancel)
            }
            WorkerCommand::CancelSession { session_id: id } => {
                session_id = id;
                handler.cancel_session(id).map(|_| Vec::new())
            }
            _ => Err(VoiceError::Core(
                "command is not valid for an ASR worker".to_string(),
            )),
        };
        match result {
            Ok(mut events) => {
                for event in events.drain(..) {
                    write_response(
                        &mut writer,
                        request_id,
                        WorkerResponseBody::Transcription { event },
                    )?;
                }
                write_response(&mut writer, request_id, WorkerResponseBody::Complete)?;
            }
            Err(error) => write_response(
                &mut writer,
                request_id,
                WorkerResponseBody::Error {
                    error: ContractError::from_voice(session_id, None, &error),
                },
            )?,
        }
    }
    Ok(())
}

pub fn run_tts_stdio_worker(handler: &mut dyn TextToSpeech) -> VoiceResult<()> {
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut reader = stdin.lock();
    let mut writer = stdout.lock();
    while let Some(request) = read_wire_request(&mut reader)? {
        let request_id = request.request_id;
        if request.protocol != CORE_CONTRACT_ID {
            write_response(
                &mut writer,
                request_id,
                WorkerResponseBody::Error {
                    error: ContractError::new(
                        0,
                        None,
                        ErrorCategory::Internal,
                        "unsupported voice contract protocol",
                    ),
                },
            )?;
            return Ok(());
        }
        let cancel = CancellationToken::new();
        let mut session_id = 0;
        let result = match request.command {
            WorkerCommand::Speak { request } => {
                session_id = request.session_id;
                let mut write_error = None;
                let result = handler.speak(request, &cancel, &mut |event| {
                    if write_error.is_none() {
                        if let Err(error) = write_response(
                            &mut writer,
                            request_id,
                            WorkerResponseBody::Speech { event },
                        ) {
                            write_error = Some(error);
                        }
                    }
                });
                if let Some(error) = write_error {
                    Err(error)
                } else {
                    result
                }
            }
            WorkerCommand::CancelSpeech { utterance_id } => {
                handler.cancel_speech(utterance_id)
            }
            _ => Err(VoiceError::Core(
                "command is not valid for a TTS worker".to_string(),
            )),
        };
        match result {
            Ok(()) => write_response(&mut writer, request_id, WorkerResponseBody::Complete)?,
            Err(error) => write_response(
                &mut writer,
                request_id,
                WorkerResponseBody::Error {
                    error: ContractError::from_voice(session_id, None, &error),
                },
            )?,
        }
    }
    Ok(())
}

fn read_wire_request(reader: &mut dyn BufRead) -> VoiceResult<Option<WireRequest>> {
    let mut bytes = Vec::new();
    if read_limited_line_into(reader, &mut bytes)? == 0 {
        return Ok(None);
    }
    serde_json::from_slice(&bytes)
        .map(Some)
        .map_err(|error| VoiceError::Core(format!("invalid voice worker request: {error}")))
}

fn write_response(
    writer: &mut dyn Write,
    request_id: u64,
    response: WorkerResponseBody,
) -> VoiceResult<()> {
    let response = WireResponse {
        protocol: CORE_CONTRACT_ID.to_string(),
        request_id,
        response,
    };
    let mut encoded = serde_json::to_vec(&response)
        .map_err(|error| VoiceError::Core(error.to_string()))?;
    encoded.push(b'\n');
    writer.write_all(&encoded)?;
    writer.flush()?;
    Ok(())
}

fn read_limited_line_into(
    reader: &mut dyn BufRead,
    output: &mut Vec<u8>,
) -> VoiceResult<usize> {
    output.clear();
    loop {
        let available = reader.fill_buf()?;
        if available.is_empty() {
            return Ok(output.len());
        }
        if let Some(newline) = available.iter().position(|byte| *byte == b'\n') {
            if output.len() + newline + 1 > MAX_WIRE_BYTES {
                return Err(VoiceError::Core("voice worker message is too large".to_string()));
            }
            output.extend_from_slice(&available[..=newline]);
            reader.consume(newline + 1);
            return Ok(output.len());
        }
        if output.len() + available.len() > MAX_WIRE_BYTES {
            return Err(VoiceError::Core("voice worker message is too large".to_string()));
        }
        output.extend_from_slice(available);
        let consumed = available.len();
        reader.consume(consumed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core_contract::Language;

    #[test]
    fn wire_events_keep_canonical_types_and_categories() {
        let event = SpeechEvent::AudioChunk {
            utterance_id: 9,
            sequence: 0,
            sample_rate_hz: 16_000,
            channels: 1,
            pcm_i16: vec![1, -1],
        };
        let response = WireResponse {
            protocol: CORE_CONTRACT_ID.to_string(),
            request_id: 4,
            response: WorkerResponseBody::Speech { event },
        };
        let encoded = serde_json::to_string(&response).unwrap();
        assert!(encoded.contains("audio_chunk"));
        let decoded: WireResponse = serde_json::from_str(&encoded).unwrap();
        assert_eq!(decoded.request_id, 4);
        assert!(matches!(
            decoded.response,
            WorkerResponseBody::Speech {
                event: SpeechEvent::AudioChunk { sequence: 0, .. }
            }
        ));

        let error = ContractError::new(7, None, ErrorCategory::Busy, "busy");
        let encoded = serde_json::to_string(&error).unwrap();
        assert!(encoded.contains("busy"));
        assert_eq!(
            serde_json::from_str::<ContractError>(&encoded)
                .unwrap()
                .category,
            ErrorCategory::Busy
        );
        assert_eq!(Language::English.as_str(), "en");
    }
}
