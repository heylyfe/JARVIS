mod engine;
mod options;
mod session;

use lyfe_voice::asr::{ServedReply, ServedRequest};
use lyfe_voice::audio::{AudioData, CancellationToken};
use lyfe_voice::contract::Language as RequestLanguage;
use lyfe_voice::core_contract::{
    run_asr_stdio_worker, AudioFrame, Language, SpeechToText, TranscriptionEvent, VoiceSession,
};
use std::io::{BufRead, Write};
use std::path::Path;

fn run() -> Result<(), String> {
    let Some(options) = options::parse(std::env::args().skip(1))? else {
        println!("{}", options::USAGE);
        return Ok(());
    };
    match engine::TranscribeCpp::load(&options) {
        Ok(engine) => {
            if options.serve {
                serve(engine)
            } else {
                run_asr_stdio_worker(&mut session::Worker::new(engine))
                    .map_err(|error| error.to_string())
            }
        }
        Err(error) => {
            // The app reads the protocol, not stderr, so it has to hear why here.
            run_asr_stdio_worker(&mut session::Unavailable(error.clone()))
                .map_err(|error| error.to_string())?;
            Err(error)
        }
    }
}

fn request_language(language: RequestLanguage) -> Result<Language, String> {
    match language {
        RequestLanguage::English => Ok(Language::English),
        RequestLanguage::French => Ok(Language::French),
        other => Err(format!(
            "language must be en or fr, not {}",
            other.as_str()
        )),
    }
}

fn transcribe_file<E: session::SpeechEngine>(
    worker: &mut session::Worker<E>,
    input: &Path,
    language: Language,
) -> Result<String, String> {
    let audio = AudioData::read(input)
        .map_err(|error| error.to_string())?
        .resampled(16_000)
        .map_err(|error| error.to_string())?;
    let samples: Vec<i16> = audio
        .to_mono()
        .iter()
        .map(|sample| (sample.clamp(-1.0, 1.0) * 32_767.0).round() as i16)
        .collect();
    let cancel = CancellationToken::new();
    worker
        .start_session(
            VoiceSession {
                session_id: 1,
                requested_language: Some(language),
                streaming: false,
                wake_word_enabled: false,
                push_to_talk: true,
            },
            &cancel,
        )
        .map_err(|error| error.to_string())?;
    for (index, chunk) in samples.chunks(160).enumerate() {
        let sequence = index as u64 + 1;
        let pushed = worker.push_audio(
            AudioFrame {
                session_id: 1,
                sequence,
                timestamp_ms: sequence * 10,
                sample_rate_hz: 16_000,
                channels: 1,
                samples: chunk,
            },
            &cancel,
        );
        if let Err(error) = pushed {
            return Err(error.to_string());
        }
    }
    let events = worker
        .finish_session(1, &cancel)
        .map_err(|error| error.to_string())?;
    Ok(events
        .into_iter()
        .filter_map(|event| match event {
            TranscriptionEvent::Final(result) => Some(result.text),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join(" "))
}

/// Keeps the model loaded and answers one JSON request a line until stdin closes.
fn serve<E: session::SpeechEngine>(engine: E) -> Result<(), String> {
    let mut worker = session::Worker::new(engine);
    let mut stdout = std::io::stdout().lock();
    for line in std::io::stdin().lock().lines() {
        let line = line.map_err(|error| error.to_string())?;
        let reply = serde_json::from_str::<ServedRequest>(&line)
            .map_err(|error| error.to_string())
            .and_then(|request| {
                let language = request_language(request.language)?;
                transcribe_file(&mut worker, &request.input, language)
            });
        let reply = match reply {
            Ok(text) => ServedReply::Text(text),
            Err(error) => ServedReply::Error(error),
        };
        let reply = serde_json::to_string(&reply).map_err(|error| error.to_string())?;
        writeln!(stdout, "{reply}").map_err(|error| error.to_string())?;
        stdout.flush().map_err(|error| error.to_string())?;
    }
    Ok(())
}

fn main() {
    if let Err(error) = run() {
        eprintln!("transcribe-worker: {error}");
        std::process::exit(1);
    }
}
