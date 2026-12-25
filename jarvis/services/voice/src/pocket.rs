//! Pocket TTS (kyutai-labs, MIT), kept running so its model is loaded once.
//!
//! It is a program of its own that answers `POST /tts` on this PC with a WAV.
//! It gets a free port, no access to the internet, and holds one language at a
//! time. Without it, or while it rests, `fallback` speaks.

use crate::audio::{AudioData, CancellationToken};
use crate::contract::{Language, TtsRequest};
use crate::error::{VoiceError, VoiceResult};
use crate::process_tree::ProcessTree;
use crate::tts::{TtsCapabilities, TtsProvider};
use std::io::{ErrorKind, Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

const POLL: Duration = Duration::from_millis(20);
const TIMEOUT: Duration = Duration::from_secs(30);
/// Ten minutes of its speech.
const MAX_ANSWER_BYTES: usize = 24_000 * 2 * 600;

pub struct PocketTtsProvider {
    executable: PathBuf,
    /// The Hugging Face cache folder with the models and voices.
    home: PathBuf,
    voice: String,
    fallback: Arc<dyn TtsProvider>,
    server: Mutex<Option<Server>>,
    resting: AtomicBool,
    /// So a missing file is reported once, not with every sentence.
    complained: AtomicBool,
}

struct Server {
    language: Language,
    port: u16,
    // Killed on drop, with everything it started.
    process: ProcessTree,
}

impl PocketTtsProvider {
    pub fn new(
        executable: PathBuf,
        home: PathBuf,
        voice: String,
        fallback: Arc<dyn TtsProvider>,
    ) -> Self {
        Self {
            executable,
            home,
            voice,
            fallback,
            server: Mutex::new(None),
            resting: AtomicBool::new(false),
            complained: AtomicBool::new(false),
        }
    }

    /// Starts loading the voice, so the first sentence does not wait for it.
    pub fn warm_up(&self, language: Language) -> VoiceResult<()> {
        self.resting.store(false, Ordering::Release);
        let mut server = self.server.lock().expect("Pocket TTS lock");
        if server.is_none() {
            *server = Some(self.start(language)?);
        }
        Ok(())
    }

    /// Frees its memory until `warm_up`. A sentence that is being made stops
    /// this from working at once, so call it again.
    pub fn rest(&self) {
        self.resting.store(true, Ordering::Release);
        if let Ok(mut server) = self.server.try_lock() {
            *server = None;
        }
    }

    fn start(&self, language: Language) -> VoiceResult<Server> {
        let model = match language {
            Language::French => "french",
            _ => "english",
        };
        let port = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?
            .local_addr()?
            .port();
        let mut command = Command::new(&self.executable);
        command
            .args(["serve", "--host", "127.0.0.1", "--port"])
            .arg(port.to_string())
            .args(["--language", model, "--default-voice", &self.voice])
            .env("HF_HOME", &self.home)
            .env("HF_HUB_OFFLINE", "1")
            .stdin(Stdio::null())
            .stdout(Stdio::null());
        // stderr is inherited so a server that fails to start says why.
        let process = ProcessTree::spawn(&mut command).map_err(|error| {
            VoiceError::Tts(format!(
                "could not start {}: {error}",
                self.executable.display()
            ))
        })?;
        Ok(Server {
            language,
            port,
            process,
        })
    }

    fn speak(&self, request: &TtsRequest, cancel: &CancellationToken) -> VoiceResult<AudioData> {
        let mut slot = self.server.lock().expect("Pocket TTS lock");
        let running = slot.as_mut().is_some_and(|server| {
            server.language == request.language && matches!(server.process.try_wait(), Ok(None))
        });
        if !running {
            // The old one leaves memory before the new one loads.
            *slot = None;
            *slot = Some(self.start(request.language)?);
        }
        let server = slot.as_mut().expect("a server was just started");
        let result = server.ask(&request.text, cancel);
        if !matches!(result, Ok(_) | Err(VoiceError::Cancelled)) {
            *slot = None;
        }
        result
    }
}

impl Server {
    fn ask(&mut self, text: &str, cancel: &CancellationToken) -> VoiceResult<AudioData> {
        let started = Instant::now();
        let waited = |cancel: &CancellationToken| {
            cancel.check()?;
            if started.elapsed() >= TIMEOUT {
                return Err(VoiceError::Timeout("Pocket TTS took too long".into()));
            }
            Ok(())
        };
        let mut stream = loop {
            // It listens once the model is loaded.
            match TcpStream::connect((Ipv4Addr::LOCALHOST, self.port)) {
                Ok(stream) => break stream,
                Err(_) => waited(cancel)?,
            }
            if let Some(status) = self.process.try_wait()? {
                return Err(VoiceError::Tts(format!("Pocket TTS stopped ({status})")));
            }
            thread::sleep(POLL);
        };
        let body = format!("text={}", form_value(text));
        // HTTP/1.0: the answer is the plain bytes up to the end of the stream.
        write!(
            stream,
            "POST /tts HTTP/1.0\r\nHost: 127.0.0.1\r\n\
             Content-Type: application/x-www-form-urlencoded\r\n\
             Content-Length: {}\r\n\r\n{body}",
            body.len()
        )?;
        stream.set_read_timeout(Some(POLL))?;
        let (mut answer, mut part) = (Vec::new(), [0; 16 * 1024]);
        loop {
            waited(cancel)?;
            match stream.read(&mut part) {
                Ok(0) => break,
                Ok(length) => answer.extend_from_slice(&part[..length]),
                Err(error)
                    if matches!(
                        error.kind(),
                        ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted
                    ) => {}
                Err(error) => return Err(error.into()),
            }
            if answer.len() > MAX_ANSWER_BYTES {
                return Err(VoiceError::Tts("Pocket TTS sent too much".into()));
            }
        }
        read_answer(&answer)
    }
}

fn form_value(text: &str) -> String {
    text.bytes()
        .map(|byte| match byte {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' => char::from(byte).to_string(),
            _ => format!("%{byte:02X}"),
        })
        .collect()
}

/// The WAV in an HTTP answer. Its header was written before the length was
/// known, so everything after "data" is sound.
fn read_answer(answer: &[u8]) -> VoiceResult<AudioData> {
    let bad = |what: &str| VoiceError::Tts(format!("Pocket TTS sent {what}"));
    let find = |bytes: &[u8], mark: &[u8]| bytes.windows(mark.len()).position(|part| part == mark);
    let end = find(answer, b"\r\n\r\n").ok_or_else(|| bad("no answer"))?;
    let status = String::from_utf8_lossy(&answer[..end]);
    if status.split_whitespace().nth(1) != Some("200") {
        return Err(bad(status.lines().next().unwrap_or("an error")));
    }
    let wav = &answer[end + 4..];
    let data = find(wav, b"data").ok_or_else(|| bad("no sound"))?;
    let format = [
        wav.get(20..22),
        wav.get(22..24),
        wav.get(34..36),
    ];
    let rate = wav.get(24..28).and_then(|rate| rate.try_into().ok());
    let (Some(rate), Some(sound)) = (rate, wav.get(data + 8..)) else {
        return Err(bad("half a sound"));
    };
    // Whole 16-bit numbers, one channel.
    if format != [Some(&[1, 0][..]), Some(&[1, 0][..]), Some(&[16, 0][..])] || sound.len() < 2 {
        return Err(bad("an unknown kind of sound"));
    }
    let samples = sound
        .chunks_exact(2)
        .map(|pair| f32::from(i16::from_le_bytes([pair[0], pair[1]])) / 32_768.0)
        .collect();
    AudioData::new(samples, u32::from_le_bytes(rate), 1)
}

impl TtsProvider for PocketTtsProvider {
    fn name(&self) -> &str {
        "pocket-tts"
    }

    fn capabilities(&self) -> TtsCapabilities {
        TtsCapabilities {
            offline: true,
            streaming: false,
        }
    }

    fn supported_languages(&self) -> Vec<Language> {
        vec![Language::English, Language::French]
    }

    fn synthesize(
        &self,
        request: &TtsRequest,
        cancel: &CancellationToken,
    ) -> VoiceResult<AudioData> {
        request.validate().map_err(VoiceError::InvalidConfig)?;
        cancel.check()?;
        if self.resting.load(Ordering::Acquire) {
            return self.fallback.synthesize(request, cancel);
        }
        match self.speak(request, cancel) {
            Ok(audio) => {
                self.complained.store(false, Ordering::Relaxed);
                Ok(audio)
            }
            Err(VoiceError::Cancelled) => Err(VoiceError::Cancelled),
            Err(error) => {
                if !self.complained.swap(true, Ordering::Relaxed) {
                    eprintln!("voice: using {} instead: {error}", self.fallback.name());
                }
                self.fallback.synthesize(request, cancel)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tts::MockTtsProvider;

    fn provider(executable: &str) -> PocketTtsProvider {
        PocketTtsProvider::new(
            executable.into(),
            std::env::var_os("POCKET_HOME").unwrap_or_default().into(),
            "peter_yearsley".into(),
            Arc::new(MockTtsProvider::default()),
        )
    }

    fn say(provider: &PocketTtsProvider, text: &str, language: Language) -> AudioData {
        provider
            .synthesize(
                &TtsRequest::new(1, text.into(), language),
                &CancellationToken::new(),
            )
            .unwrap()
    }

    #[test]
    fn the_sound_is_read_from_a_header_without_a_length() {
        let mut answer = b"HTTP/1.0 200 OK\r\ncontent-type: audio/wav\r\n\r\n".to_vec();
        answer.extend(b"RIFF\xff\xff\xff\xffWAVEfmt \x10\0\0\0\x01\0\x01\0");
        answer.extend(24_000u32.to_le_bytes());
        answer.extend(48_000u32.to_le_bytes());
        answer.extend(b"\x02\0\x10\0data\xff\xff\xff\xff\0\0\0\x40");
        let audio = read_answer(&answer).unwrap();
        assert_eq!((audio.sample_rate, audio.samples), (24_000, vec![0.0, 0.5]));
        for bad in [&answer[..60], b"HTTP/1.0 500 Oops\r\n\r\n", b""] {
            assert!(read_answer(bad).is_err());
        }
        assert_eq!(form_value("Où ?"), "O%C3%B9%20%3F");
    }

    #[test]
    fn another_voice_speaks_when_it_is_missing_or_resting() {
        let mock = MockTtsProvider::default().sample_rate;
        let provider = provider("/missing/pocket-tts");
        assert_eq!(say(&provider, "Hello", Language::English).sample_rate, mock);
        assert!(provider.warm_up(Language::English).is_err());
        provider.rest();
        assert_eq!(say(&provider, "Hello", Language::English).sample_rate, mock);
    }

    /// POCKET_TTS names the program, POCKET_HOME its Hugging Face folder.
    #[test]
    #[ignore = "needs the real Pocket TTS and its models"]
    fn the_real_program_speaks_both_languages_and_stops_when_cancelled() {
        let provider = provider(&std::env::var("POCKET_TTS").unwrap());
        provider.warm_up(Language::English).unwrap();
        for (text, language) in [
            ("Good morning. Spotify is open.", Language::English),
            ("On it.", Language::English),
            ("Bien sûr. Spotify est ouvert.", Language::French),
            ("Il est neuf heures.", Language::French),
        ] {
            let started = Instant::now();
            let audio = say(&provider, text, language);
            assert_eq!(audio.sample_rate, 24_000, "the other voice spoke");
            eprintln!(
                "{text:?}: {} ms of speech in {} ms",
                audio.duration_ms(),
                started.elapsed().as_millis()
            );
        }
        let cancel = CancellationToken::new();
        cancel.cancel();
        let request = TtsRequest::new(1, "Stop".into(), Language::French);
        assert!(provider.synthesize(&request, &cancel).is_err());
        provider.rest();
        assert!(provider.server.lock().unwrap().is_none());
    }
}
