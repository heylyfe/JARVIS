//! A speech worker that stays running, so its model is loaded only once.
//!
//! The worker reads one JSON request a line (`{"input": path, "language": "en"}`)
//! and answers each with one line, `{"text": ...}` or `{"error": ...}`.

use super::{AsrCapabilities, AsrProvider};
use crate::audio::{AudioData, CancellationToken};
use crate::contract::{Language, Transcription};
use crate::error::{VoiceError, VoiceResult};
use crate::process::TempDirectory;
use crate::process_tree::ProcessTree;
use crate::vad::AudioSegment;
use serde::{Deserialize, Serialize};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::PathBuf;
use std::process::{ChildStdin, Command, Stdio};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError};
use std::sync::Mutex;
use std::time::{Duration, Instant};

const MAX_LINE_BYTES: u64 = 1024 * 1024;

#[derive(Deserialize, Serialize)]
pub struct ServedRequest {
    pub input: PathBuf,
    pub language: Language,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ServedReply {
    Text(String),
    Error(String),
}

pub struct ServedAsrProvider {
    name: String,
    executable: PathBuf,
    arguments: Vec<String>,
    timeout: Duration,
    worker: Mutex<Option<Worker>>,
}

struct Worker {
    // Killed on drop, with everything it started.
    _process: ProcessTree,
    stdin: ChildStdin,
    replies: Receiver<String>,
}

impl ServedAsrProvider {
    pub fn new(
        name: impl Into<String>,
        executable: impl Into<PathBuf>,
        arguments: Vec<String>,
        timeout: Duration,
    ) -> Self {
        Self {
            name: name.into(),
            executable: executable.into(),
            arguments,
            timeout,
            worker: Mutex::new(None),
        }
    }

    /// Starts the worker, so the first sentence does not wait for the model.
    pub fn warm_up(&self) -> VoiceResult<()> {
        let mut worker = self.worker.lock().expect("speech worker lock");
        if worker.is_none() {
            *worker = Some(self.start()?);
        }
        Ok(())
    }

    /// Ends the worker and frees its memory until the next sentence. Does
    /// nothing while a sentence is being read.
    pub fn rest(&self) {
        if let Ok(mut worker) = self.worker.try_lock() {
            *worker = None;
        }
    }

    fn start(&self) -> VoiceResult<Worker> {
        let mut command = Command::new(&self.executable);
        // stderr is inherited so a worker that dies at startup explains why on
        // the host console instead of failing silently.
        command
            .args(&self.arguments)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped());
        let mut process = ProcessTree::spawn(&mut command).map_err(|error| {
            VoiceError::Asr(format!(
                "could not start {}: {error}",
                self.executable.display()
            ))
        })?;
        let (Some(stdin), Some(stdout)) = (process.stdin.take(), process.stdout.take()) else {
            return Err(VoiceError::Asr("speech worker has no pipes".into()));
        };
        let (sender, replies) = channel();
        std::thread::spawn(move || {
            let mut stdout = BufReader::new(stdout);
            loop {
                let mut line = String::new();
                match (&mut stdout).take(MAX_LINE_BYTES).read_line(&mut line) {
                    Ok(length) if length > 0 && line.ends_with('\n') => {}
                    _ => return,
                }
                if sender.send(line).is_err() {
                    return;
                }
            }
        });
        Ok(Worker {
            _process: process,
            stdin,
            replies,
        })
    }

    fn ask(
        &self,
        worker: &mut Worker,
        request: &str,
        cancel: &CancellationToken,
    ) -> VoiceResult<String> {
        writeln!(worker.stdin, "{request}")
            .and_then(|()| worker.stdin.flush())
            .map_err(|_| VoiceError::Disconnected)?;
        let started = Instant::now();
        loop {
            cancel.check()?;
            match worker.replies.recv_timeout(Duration::from_millis(5)) {
                Ok(line) => return Ok(line),
                Err(RecvTimeoutError::Disconnected) => return Err(VoiceError::Disconnected),
                Err(RecvTimeoutError::Timeout) if started.elapsed() >= self.timeout => {
                    return Err(VoiceError::Timeout("speech worker took too long".into()));
                }
                Err(RecvTimeoutError::Timeout) => {}
            }
        }
    }
}

impl AsrProvider for ServedAsrProvider {
    fn name(&self) -> &str {
        &self.name
    }

    fn capabilities(&self) -> AsrCapabilities {
        AsrCapabilities {
            offline: true,
            streaming: false,
            word_timestamps: false,
            confidence: false,
        }
    }

    fn supported_languages(&self) -> Vec<Language> {
        vec![Language::English, Language::French]
    }

    fn transcribe(
        &self,
        segment: &AudioSegment,
        language: Language,
        cancel: &CancellationToken,
        _on_partial: &mut dyn FnMut(Transcription),
    ) -> VoiceResult<Transcription> {
        cancel.check()?;
        let directory = TempDirectory::new().map_err(|error| VoiceError::Asr(error.to_string()))?;
        let input = directory.path().join("input.wav");
        AudioData::mono(segment.samples.clone(), segment.sample_rate).write_wav(&input)?;
        let request = serde_json::to_string(&ServedRequest { input, language })
            .map_err(|error| VoiceError::Asr(error.to_string()))?;

        let mut slot = self.worker.lock().expect("speech worker lock");
        // One that died since the last sentence gets one fresh start.
        let mut may_retry = slot.is_some();
        let line = loop {
            let mut worker = match slot.take() {
                Some(worker) => worker,
                None => self.start()?,
            };
            match self.ask(&mut worker, &request, cancel) {
                Ok(line) => {
                    *slot = Some(worker);
                    break line;
                }
                // Dropping the worker keeps a late answer away from the next sentence.
                Err(VoiceError::Disconnected) if may_retry => may_retry = false,
                Err(VoiceError::Disconnected) => {
                    return Err(VoiceError::Asr("speech worker stopped".into()));
                }
                Err(error) => return Err(error),
            }
        };
        drop(slot);
        let text = match serde_json::from_str(&line) {
            Ok(ServedReply::Text(text)) => text.trim().to_string(),
            Ok(ServedReply::Error(error)) => return Err(VoiceError::Asr(error)),
            Err(error) => return Err(VoiceError::Asr(format!("bad speech reply: {error}"))),
        };
        let mut transcription = Transcription::new(segment.id, text, language, self.name.clone());
        transcription.detected_language = (language != Language::Auto).then_some(language);
        transcription.start_ms = segment.start_ms();
        transcription.end_ms = segment.end_ms();
        transcription.is_final = true;
        Ok(transcription)
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::vad::SegmentEndReason;

    fn provider(script: &str) -> ServedAsrProvider {
        let arguments = vec!["-c".to_string(), script.to_string()];
        ServedAsrProvider::new("test", "/bin/sh", arguments, Duration::from_secs(5))
    }

    fn hear(provider: &ServedAsrProvider, cancel: &CancellationToken) -> VoiceResult<String> {
        let segment = AudioSegment {
            id: 1,
            samples: vec![0.0; 160],
            sample_rate: 16_000,
            start_sample: 0,
            end_sample: 160,
            reason: SegmentEndReason::EndOfStream,
        };
        provider
            .transcribe(&segment, Language::English, cancel, &mut |_| {})
            .map(|transcription| transcription.text)
    }

    /// Answers with its process id, so a restart shows.
    const PID: &str = r#"while read -r line; do echo "{\"text\":\"$$\"}"; done"#;

    #[test]
    fn one_worker_reads_every_sentence_until_it_rests() {
        let provider = provider(PID);
        let cancel = CancellationToken::new();
        provider.warm_up().unwrap();
        let first = hear(&provider, &cancel).unwrap();
        assert_eq!(hear(&provider, &cancel).unwrap(), first);
        provider.rest();
        assert_ne!(hear(&provider, &cancel).unwrap(), first);
    }

    #[test]
    fn a_worker_that_died_is_started_again_but_not_forever() {
        let once = provider(r#"read -r line; echo "{\"text\":\"$$\"}""#);
        let cancel = CancellationToken::new();
        let first = hear(&once, &cancel).unwrap();
        assert_ne!(hear(&once, &cancel).unwrap(), first);
        assert!(matches!(
            hear(&provider("exit 1"), &cancel),
            Err(VoiceError::Asr(_))
        ));
    }

    #[test]
    fn cancelling_drops_the_late_answer() {
        let provider = provider(
            r#"while read -r line; do sleep 0.3; echo "{\"text\":\"$$\"}"; done"#,
        );
        let cancel = CancellationToken::new();
        let first = hear(&provider, &cancel).unwrap();
        let stopped = cancel.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(50));
            stopped.cancel();
        });
        assert!(matches!(
            hear(&provider, &cancel),
            Err(VoiceError::Cancelled)
        ));
        let next = hear(&provider, &CancellationToken::new()).unwrap();
        assert_ne!(next, first, "a fresh worker answers the next sentence");
    }

    #[test]
    fn a_worker_error_is_reported() {
        let provider = provider(r#"while read -r line; do echo '{"error":"no model"}'; done"#);
        let error = hear(&provider, &CancellationToken::new()).unwrap_err();
        assert!(error.to_string().contains("no model"));
    }
}
