use lyfe_voice::asr::{AsrCapabilities, AsrProvider};
use lyfe_voice::audio::CancellationToken;
use lyfe_voice::contract::{Language, Transcription, WordTiming};
use lyfe_voice::error::{VoiceError, VoiceResult};
use lyfe_voice::vad::AudioSegment;
use std::fs;
use std::path::Path;
use tinyasr::{Event, Models, Options, Session, Word};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TinyAsrDecodeMode {
    Streaming,
    FinishedRecording,
}

/// Leading silence added before TinyASR hears a segment.
///
/// TinyASR runs its own Silero VAD over the clip. When speech starts at the
/// first sample, that VAD does not mark the first ~0.5 s as speech, so the
/// full-context pass drops it. A short question that starts at once ("How
/// far away is the moon?", 1.6 s) came back with an empty transcript. 0.6 s
/// of silence in front makes it transcribe like the other questions.
pub const LEAD_SILENCE_MS: u32 = 600;

/// Prepends [`LEAD_SILENCE_MS`] of silence to 16 kHz samples.
fn with_lead_silence(samples: &[f32]) -> Vec<f32> {
    let lead = (tinyasr::SAMPLE_RATE as usize * LEAD_SILENCE_MS as usize) / 1000;
    let mut padded = Vec::with_capacity(lead + samples.len());
    padded.resize(lead, 0.0);
    padded.extend_from_slice(samples);
    padded
}

/// Word times come back relative to the padded audio; move them back.
fn unpad_words(words: &mut [Word]) {
    let lead = LEAD_SILENCE_MS as f32 / 1000.0;
    for word in words {
        word.start = (word.start - lead).max(0.0);
        word.end = (word.end - lead).max(0.0);
    }
}
pub struct TinyAsrProvider {
    models: Models,
    available: Vec<String>,
    beam: usize,
    decode_mode: TinyAsrDecodeMode,
    low_cpu: bool,
    decode_rtf: f32,
}

impl TinyAsrProvider {
    pub fn load(
        asr_model: impl AsRef<Path>,
        vad_model: impl AsRef<Path>,
        threads: usize,
        beam: usize,
    ) -> VoiceResult<Self> {
        let asr = fs::read(asr_model)?;
        let vad = fs::read(vad_model)?;
        let mut models = Models::load(tinyasr::Files {
            asr: &asr,
            vad: &vad,
        })
        .map_err(|message| VoiceError::Model(format!("TinyASR load failed: {message}")))?;
        models.set_threads(threads.max(1));
        let available = models
            .langs()
            .into_iter()
            .map(str::to_string)
            .collect::<Vec<_>>();
        Ok(Self {
            models,
            available,
            beam: beam.max(1),
            decode_mode: TinyAsrDecodeMode::Streaming,
            low_cpu: true,
            decode_rtf: 0.1,
        })
    }

    pub fn with_decode_mode(mut self, decode_mode: TinyAsrDecodeMode) -> Self {
        self.decode_mode = decode_mode;
        self
    }

    pub fn with_streaming_options(
        mut self,
        low_cpu: bool,
        decode_rtf: f32,
    ) -> VoiceResult<Self> {
        if !decode_rtf.is_finite() || decode_rtf <= 0.0 {
            return Err(VoiceError::InvalidConfig(
                "TinyASR decode RTF must be finite and positive".to_string(),
            ));
        }
        self.low_cpu = low_cpu;
        self.decode_rtf = decode_rtf;
        Ok(self)
    }

    fn language_codes(&self, requested: Language) -> VoiceResult<Vec<String>> {
        let requested_codes: Vec<&str> = match requested {
            Language::Auto => {
                return Err(VoiceError::Language(
                    "automatic language identification is not configured; select en or fr"
                        .to_string(),
                ));
            }
            Language::English => vec!["en"],
            Language::French => vec!["fr"],
        };
        let codes: Vec<String> = requested_codes
            .into_iter()
            .filter(|code| {
                self.available
                    .iter()
                    .any(|available| available.eq_ignore_ascii_case(code))
            })
            .map(str::to_string)
            .collect();
        if codes.is_empty() {
            return Err(VoiceError::Asr(format!(
                "model does not support requested language {}; available: {}",
                requested.as_str(),
                self.available.join(", ")
            )));
        }
        Ok(codes)
    }

    fn transcribe_streaming(
        &self,
        segment: &AudioSegment,
        language: Language,
        codes: &[String],
        cancel: &CancellationToken,
        on_partial: &mut dyn FnMut(Transcription),
    ) -> VoiceResult<Transcription> {
        let code_refs: Vec<&str> = codes.iter().map(String::as_str).collect();
        let mut options = Options::default();
        options.beam = self.beam;
        options.low_cpu = self.low_cpu;
        options.decode_rtf = self.decode_rtf;
        options.start_lang = codes[0].clone();
        let samples = with_lead_silence(&segment.samples);
        let mut session = Session::new(&self.models, &code_refs, options);
        let mut committed: Vec<Word> = Vec::new();
        let mut latest_partial: Vec<Word> = Vec::new();
        let mut detected = codes[0].clone();
        for chunk in samples.chunks(5_120) {
            cancel.check()?;
            let events = session.push(chunk);
            apply_events(
                events,
                segment,
                language,
                self.name(),
                &mut committed,
                &mut latest_partial,
                &mut detected,
                on_partial,
            );
        }
        cancel.check()?;
        let events = session.finish();
        apply_events(
            events,
            segment,
            language,
            self.name(),
            &mut committed,
            &mut latest_partial,
            &mut detected,
            on_partial,
        );
        detected = session.lang().to_string();
        if committed.is_empty() {
            committed = std::mem::take(&mut latest_partial);
        }
        unpad_words(&mut committed);
        unpad_words(&mut latest_partial);
        cancel.check()?;
        Ok(final_transcription(
            segment,
            language,
            self.name(),
            &committed,
            &detected,
        ))
    }

    fn transcribe_finished(
        &self,
        segment: &AudioSegment,
        language: Language,
        code_refs: &[&str],
        cancel: &CancellationToken,
    ) -> VoiceResult<Transcription> {
        let samples = with_lead_silence(&segment.samples);
        let mut finished =
            tinyasr::Transcription::new(&self.models, &samples, code_refs, self.beam);
        let mut committed = Vec::new();
        while let Some(mut words) = finished.next() {
            cancel.check()?;
            unpad_words(&mut words);
            committed.extend(words);
        }
        let detected = finished.lang().to_string();
        cancel.check()?;
        Ok(final_transcription(
            segment,
            language,
            self.name(),
            &committed,
            &detected,
        ))
    }
}

impl AsrProvider for TinyAsrProvider {
    fn name(&self) -> &str {
        "tinyasr/0.1.0"
    }

    fn capabilities(&self) -> AsrCapabilities {
        AsrCapabilities {
            offline: true,
            streaming: self.decode_mode == TinyAsrDecodeMode::Streaming,
            word_timestamps: true,
            confidence: false,
        }
    }

    fn supported_languages(&self) -> Vec<Language> {
        self.available
            .iter()
            .map(|code| Language::from_code(code))
            .filter(|language| *language != Language::Auto)
            .collect()
    }

    fn transcribe(
        &self,
        segment: &AudioSegment,
        language: Language,
        cancel: &CancellationToken,
        on_partial: &mut dyn FnMut(Transcription),
    ) -> VoiceResult<Transcription> {
        if segment.sample_rate != tinyasr::SAMPLE_RATE {
            return Err(VoiceError::Asr(format!(
                "TinyASR requires 16000 Hz mono audio, received {}",
                segment.sample_rate
            )));
        }
        cancel.check()?;
        let codes = self.language_codes(language)?;
        let code_refs: Vec<&str> = codes.iter().map(String::as_str).collect();
        let transcription = match self.decode_mode {
            TinyAsrDecodeMode::Streaming => {
                self.transcribe_streaming(segment, language, &codes, cancel, on_partial)?
            }
            TinyAsrDecodeMode::FinishedRecording => {
                let finished = self.transcribe_finished(segment, language, &code_refs, cancel)?;
                if finished.text.trim().is_empty() && !cancel.is_cancelled() {
                    // The full-context pass can drop a whole short clip when its
                    // own VAD finds no speech in it (for example a fast question
                    // starting at the first sample). The streaming pass emits
                    // partial words, so it still hears the clip.
                    self.transcribe_streaming(
                        segment,
                        language,
                        &codes,
                        cancel,
                        &mut |_| {},
                    )?
                } else {
                    finished
                }
            }
        };
        if transcription.text.trim().is_empty() {
            return Err(VoiceError::Asr(
                "provider produced an empty final transcript".to_string(),
            ));
        }
        Ok(transcription)
    }
}

fn apply_events(
    events: Vec<Event>,
    segment: &AudioSegment,
    requested: Language,
    provider: &str,
    committed: &mut Vec<Word>,
    latest_partial: &mut Vec<Word>,
    detected: &mut String,
    on_partial: &mut dyn FnMut(Transcription),
) {
    for event in events {
        match event {
            Event::Commit(words) => committed.extend(words),
            Event::Replace(words) => *committed = words,
            Event::Partial { open, tail } => {
                let mut words = committed.clone();
                words.extend(open);
                words.extend(tail);
                *latest_partial = words.clone();
                on_partial(build_transcription(
                    segment,
                    requested,
                    provider,
                    &words,
                    detected,
                    false,
                ));
            }
            Event::Language(code) => *detected = code,
            Event::Eou { .. } => {}
        }
    }
}

fn build_transcription(
    segment: &AudioSegment,
    requested: Language,
    provider: &str,
    words: &[Word],
    detected: &str,
    is_final: bool,
) -> Transcription {
    let mut text = String::new();
    let mut timings = Vec::with_capacity(words.len());
    for word in words {
        if !text.is_empty() && !word.join {
            text.push(' ');
        }
        text.push_str(&word.text);
        timings.push(WordTiming {
            text: word.text.clone(),
            start_ms: segment.start_ms().saturating_add((word.start.max(0.0) * 1000.0) as u64),
            end_ms: segment.start_ms().saturating_add((word.end.max(0.0) * 1000.0) as u64),
            confidence: None,
        });
    }
    let detected_language = Language::from_code(detected);
    let mut transcription = Transcription::new(
        segment.id,
        text.trim().to_string(),
        requested,
        provider.to_string(),
    );
    transcription.detected_language =
        (detected_language != Language::Auto).then_some(detected_language);
    transcription.words = timings;
    transcription.start_ms = segment.start_ms();
    transcription.end_ms = segment.end_ms();
    transcription.is_final = is_final;
    transcription
}

fn final_transcription(
    segment: &AudioSegment,
    requested: Language,
    provider: &str,
    words: &[Word],
    detected: &str,
) -> Transcription {
    build_transcription(
        segment, requested, provider, words, detected, true,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lead_silence_has_600_ms_of_zeros_before_the_speech() {
        let speech = [0.25_f32, -0.5, 0.75];
        let padded = with_lead_silence(&speech);
        let lead = tinyasr::SAMPLE_RATE as usize * LEAD_SILENCE_MS as usize / 1000;
        assert_eq!(padded.len(), lead + speech.len());
        assert!(padded[..lead].iter().all(|sample| *sample == 0.0));
        assert_eq!(&padded[lead..], &speech);
        assert_eq!(LEAD_SILENCE_MS, 600);
    }

    #[test]
    fn words_move_back_after_the_lead_silence_is_removed() {
        let mut words = vec![
            Word {
                text: "How".to_string(),
                start: 0.65,
                end: 0.9,
                join: false,
            },
            Word {
                text: "moon".to_string(),
                start: 1.2,
                end: 1.4,
                join: false,
            },
        ];
        unpad_words(&mut words);
        assert!((words[0].start - 0.05).abs() < 1e-5);
        assert!((words[0].end - 0.3).abs() < 1e-5);
        assert!((words[1].start - 0.6).abs() < 1e-5);
        assert!((words[1].end - 0.8).abs() < 1e-5);
    }
}
