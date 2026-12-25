use lyfe_voice::audio::CancellationToken;
use lyfe_voice::core_contract::{
    Language, ProcessTextToSpeech, SpeechEvent, SpeechRequest, TextToSpeech, WorkerProcessConfig,
};
use std::path::PathBuf;
use std::time::Duration;

#[test]
fn real_espeak_worker_streams_non_silent_canonical_chunks() {
    let config = WorkerProcessConfig::new(
        PathBuf::from(env!("CARGO_BIN_EXE_espeak-ng-worker")),
        Vec::new(),
        Duration::from_secs(30),
    )
    .unwrap();
    let mut client = ProcessTextToSpeech::new(config);
    let request = SpeechRequest {
        utterance_id: 9,
        session_id: 7,
        text: "Bonjour. Ceci est un test. Une deux trois. Voila la fin.".to_string(),
        language: Language::French,
        voice_id: None,
        interruptible: true,
    };
    let mut sequences = Vec::new();
    let mut non_silent = false;
    let mut finished = false;
    client
        .speak(request, &CancellationToken::new(), &mut |event| match event {
            SpeechEvent::AudioChunk {
                sequence,
                sample_rate_hz,
                channels,
                pcm_i16,
                ..
            } => {
                assert_eq!(sample_rate_hz, 16_000);
                assert_eq!(channels, 1);
                sequences.push(sequence);
                non_silent |= pcm_i16.iter().any(|sample| sample.abs() > 327);
            }
            SpeechEvent::Finished { utterance_id: 9 } => finished = true,
            _ => {}
        })
        .unwrap();
    assert!(finished);
    assert!(non_silent);
    assert!(sequences.len() > 1);
    assert_eq!(sequences, (0..sequences.len() as u64).collect::<Vec<_>>());
}
