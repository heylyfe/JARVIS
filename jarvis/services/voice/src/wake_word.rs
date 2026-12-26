use crate::audio::{AudioData, CancellationToken};
use crate::error::VoiceError;
use crate::error::VoiceResult;
use crate::vad::rms_dbfs;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::f32::consts::PI;
use std::path::Path;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct WakeWordDetection {
    pub name: String,
    pub score: f32,
}

pub trait WakeWordDetector: Send {
    fn name(&self) -> &str;
    fn process(
        &mut self,
        audio: &AudioData,
        cancel: &CancellationToken,
    ) -> VoiceResult<Vec<WakeWordDetection>>;
    fn reset(&mut self);
}

#[derive(Debug, Default)]
pub struct DisabledWakeWord;

impl WakeWordDetector for DisabledWakeWord {
    fn name(&self) -> &str {
        "disabled"
    }

    fn process(
        &mut self,
        _audio: &AudioData,
        _cancel: &CancellationToken,
    ) -> VoiceResult<Vec<WakeWordDetection>> {
        Ok(Vec::new())
    }

    fn reset(&mut self) {}
}

#[derive(Clone, Debug)]
pub struct MockWakeWordDetector {
    pub threshold_dbfs: f32,
    triggered: bool,
}

impl MockWakeWordDetector {
    pub fn new(threshold_dbfs: f32) -> Self {
        Self {
            threshold_dbfs,
            triggered: false,
        }
    }
}

impl WakeWordDetector for MockWakeWordDetector {
    fn name(&self) -> &str {
        "mock-energy-wake-word"
    }

    fn process(
        &mut self,
        audio: &AudioData,
        cancel: &CancellationToken,
    ) -> VoiceResult<Vec<WakeWordDetection>> {
        cancel.check()?;
        if !self.triggered && rms_dbfs(&audio.samples) >= self.threshold_dbfs {
            self.triggered = true;
            return Ok(vec![WakeWordDetection {
                name: "mock".to_string(),
                score: 1.0,
            }]);
        }
        if rms_dbfs(&audio.samples) < self.threshold_dbfs {
            self.triggered = false;
        }
        Ok(Vec::new())
    }

    fn reset(&mut self) {
        self.triggered = false;
    }
}

// In-tree template wake word (replaces Rustpotter 3.0.2, whose candle 0.2
// dependency pulled vulnerable zip 0.6 / memmap2 0.7 with no upstream fix).
//
// The owner records a few short clips of the wake word. Each clip becomes a
// sequence of MFCC frames; live audio is compared against each sequence with
// open-begin dynamic time warping (DTW). No model download, no network, no
// dependencies beyond std.

const SAMPLE_RATE: u32 = 16_000;
const FRAME_LEN: usize = 400; // 25 ms
const HOP: usize = 160; // 10 ms
const FFT_LEN: usize = 512;
const MEL_BANDS: usize = 26;
const CEPSTRA: usize = 12; // c1..c12, c0 (loudness) dropped
const EVAL_EVERY_FRAMES: usize = 3; // score every 30 ms
const SPEECH_FLOOR_DBFS: f32 = -50.0;
const TRIM_BELOW_PEAK_DB: f32 = 30.0;
const MIN_REFERENCE_FRAMES: usize = 20; // 200 ms of speech
const MAX_REFERENCE_FRAMES: usize = 300; // 3 s

/// Settings for [`TemplateWakeWord`].
#[derive(Clone, Debug, PartialEq)]
pub struct TemplateWakeWordConfig {
    /// Similarity in 0..=1 that a frame window must reach (1 = identical).
    pub threshold: f32,
    /// Consecutive 30 ms evaluations at or above `threshold` before firing.
    pub min_scores: usize,
    /// Quiet time after a detection before the detector can fire again.
    pub refractory_ms: u32,
}

impl Default for TemplateWakeWordConfig {
    fn default() -> Self {
        Self {
            // Raised from 0.85 after an eSpeak voice soak: 0.85 accepted
            // 11 of 24 non-wake clips (for example "harvest" scored 0.948).
            // 0.95 kept all four wake clips and rejected all 24 distractors.
            threshold: 0.95,
            min_scores: 2,
            refractory_ms: 1_000,
        }
    }
}

impl TemplateWakeWordConfig {
    fn validate(&self) -> VoiceResult<()> {
        if !(0.0..=1.0).contains(&self.threshold) || self.min_scores == 0 {
            return Err(VoiceError::InvalidConfig(
                "wake-word threshold must be in 0..=1 and min_scores positive".to_string(),
            ));
        }
        Ok(())
    }
}

/// Offline wake-word detector that matches live audio against reference clips
/// recorded by the owner (16 kHz mono after resampling).
pub struct TemplateWakeWord {
    wake_word: String,
    provider_name: String,
    config: TemplateWakeWordConfig,
    references: Vec<Vec<[f32; CEPSTRA]>>,
    mfcc: Mfcc,
    pending: Vec<f32>,
    frames: VecDeque<([f32; CEPSTRA], f32)>,
    min_window: usize,
    max_window: usize,
    since_eval: usize,
    streak: usize,
    refractory_frames: usize,
}

impl TemplateWakeWord {
    /// Builds a detector from reference clips already in memory.
    pub fn from_audio(
        name: impl Into<String>,
        references: &[AudioData],
        config: TemplateWakeWordConfig,
    ) -> VoiceResult<Self> {
        config.validate()?;
        if references.is_empty() {
            return Err(VoiceError::InvalidConfig(
                "wake word needs at least one reference clip".to_string(),
            ));
        }
        let mfcc = Mfcc::new();
        let mut templates = Vec::with_capacity(references.len());
        for (index, reference) in references.iter().enumerate() {
            let audio = to_16k_mono(reference)?;
            let frames = trim_quiet(mfcc.frames(&audio.samples));
            if frames.len() < MIN_REFERENCE_FRAMES || frames.len() > MAX_REFERENCE_FRAMES {
                return Err(VoiceError::WakeWord(format!(
                    "reference clip {index} has {} ms of speech; use 0.2 to 3 s",
                    frames.len() * HOP * 1_000 / SAMPLE_RATE as usize
                )));
            }
            templates.push(normalize(frames.iter().map(|(c, _)| *c).collect()));
        }
        let shortest = templates.iter().map(Vec::len).min().unwrap_or(0);
        let longest = templates.iter().map(Vec::len).max().unwrap_or(0);
        let name = name.into();
        Ok(Self {
            provider_name: format!("lyfe-template:{name}"),
            wake_word: name,
            config,
            references: templates,
            mfcc,
            pending: Vec::new(),
            frames: VecDeque::new(),
            min_window: shortest,
            // Allow the spoken word to be up to 1.5x slower than the reference.
            max_window: longest * 3 / 2,
            since_eval: 0,
            streak: 0,
            refractory_frames: 0,
        })
    }

    /// Builds a detector from WAV reference clips on disk.
    pub fn load<P: AsRef<Path>>(
        name: impl Into<String>,
        reference_wavs: &[P],
        config: TemplateWakeWordConfig,
    ) -> VoiceResult<Self> {
        let clips = reference_wavs
            .iter()
            .map(AudioData::read_wav)
            .collect::<VoiceResult<Vec<_>>>()?;
        Self::from_audio(name, &clips, config)
    }

    /// Best similarity of the current window against any reference.
    fn score(&self, cancel: &CancellationToken) -> VoiceResult<f32> {
        let window = normalize(self.frames.iter().map(|(c, _)| *c).collect());
        let mut best = 0.0_f32;
        for reference in &self.references {
            cancel.check()?;
            best = best.max(1.0 - open_begin_dtw(reference, &window));
        }
        Ok(best)
    }
}

impl WakeWordDetector for TemplateWakeWord {
    fn name(&self) -> &str {
        &self.provider_name
    }

    fn process(
        &mut self,
        audio: &AudioData,
        cancel: &CancellationToken,
    ) -> VoiceResult<Vec<WakeWordDetection>> {
        let audio = to_16k_mono(audio)?;
        self.pending.extend_from_slice(&audio.samples);
        let mut detections = Vec::new();
        let mut start = 0;
        while self.pending.len() - start >= FRAME_LEN {
            cancel.check()?;
            let frame = self.mfcc.frame(&self.pending[start..start + FRAME_LEN]);
            start += HOP;
            self.frames.push_back(frame);
            if self.frames.len() > self.max_window {
                self.frames.pop_front();
            }
            if self.refractory_frames > 0 {
                self.refractory_frames -= 1;
                continue;
            }
            self.since_eval += 1;
            if self.since_eval < EVAL_EVERY_FRAMES || self.frames.len() < self.min_window {
                continue;
            }
            self.since_eval = 0;
            let loud = self.frames.iter().any(|(_, db)| *db >= SPEECH_FLOOR_DBFS);
            let score = if loud { self.score(cancel)? } else { 0.0 };
            if score >= self.config.threshold {
                self.streak += 1;
            } else {
                self.streak = 0;
            }
            if self.streak >= self.config.min_scores {
                detections.push(WakeWordDetection {
                    name: self.wake_word.clone(),
                    score,
                });
                self.streak = 0;
                self.frames.clear();
                self.refractory_frames =
                    self.config.refractory_ms as usize * SAMPLE_RATE as usize / 1_000 / HOP;
            }
        }
        self.pending.drain(..start);
        Ok(detections)
    }

    fn reset(&mut self) {
        self.pending.clear();
        self.frames.clear();
        self.since_eval = 0;
        self.streak = 0;
        self.refractory_frames = 0;
    }
}

fn to_16k_mono(audio: &AudioData) -> VoiceResult<AudioData> {
    audio.validate()?;
    let mono = AudioData::mono(audio.to_mono(), audio.sample_rate);
    if mono.sample_rate == SAMPLE_RATE {
        Ok(mono)
    } else {
        mono.resampled(SAMPLE_RATE)
    }
}

/// Drops leading and trailing frames far below the clip's loudest frame.
fn trim_quiet(frames: Vec<([f32; CEPSTRA], f32)>) -> Vec<([f32; CEPSTRA], f32)> {
    let peak = frames.iter().map(|(_, db)| *db).fold(f32::MIN, f32::max);
    let floor = (peak - TRIM_BELOW_PEAK_DB).max(SPEECH_FLOOR_DBFS);
    let keep = |(_, db): &&([f32; CEPSTRA], f32)| *db >= floor;
    let Some(first) = frames.iter().position(|f| keep(&f)) else {
        return Vec::new();
    };
    let last = frames.iter().rposition(|f| keep(&f)).unwrap_or(first);
    frames[first..=last].to_vec()
}

/// Cepstral mean normalisation, then unit length, so cosine = dot product.
fn normalize(mut frames: Vec<[f32; CEPSTRA]>) -> Vec<[f32; CEPSTRA]> {
    if frames.is_empty() {
        return frames;
    }
    let mut mean = [0.0_f32; CEPSTRA];
    for frame in &frames {
        for (m, c) in mean.iter_mut().zip(frame) {
            *m += c;
        }
    }
    let count = frames.len() as f32;
    for frame in &mut frames {
        for (c, m) in frame.iter_mut().zip(&mean) {
            *c -= m / count;
        }
        let norm = frame.iter().map(|c| c * c).sum::<f32>().sqrt();
        if norm > 1e-6 {
            frame.iter_mut().for_each(|c| *c /= norm);
        }
    }
    frames
}

/// Average cosine distance (0 = same, 1 = opposite) of the best alignment of
/// the whole reference against a stretch of `window`. The stretch may start
/// anywhere but must end at the window's last frame, so the score means "the
/// wake word just ended".
fn open_begin_dtw(reference: &[[f32; CEPSTRA]], window: &[[f32; CEPSTRA]]) -> f32 {
    if reference.is_empty() || window.is_empty() {
        return 1.0;
    }
    let dist = |a: &[f32; CEPSTRA], b: &[f32; CEPSTRA]| {
        (1.0 - a.iter().zip(b).map(|(x, y)| x * y).sum::<f32>()) / 2.0
    };
    // cost[j], len[j]: accumulated cost and path length ending at (i, j).
    let mut prev = vec![(f32::INFINITY, 0_u32); window.len()];
    let mut cur = prev.clone();
    for (i, r) in reference.iter().enumerate() {
        for (j, w) in window.iter().enumerate() {
            let d = dist(r, w);
            let best = if i == 0 {
                (0.0, 0) // open begin: may start at any window frame
            } else {
                let mut best = prev[j];
                if j > 0 {
                    for candidate in [prev[j - 1], cur[j - 1]] {
                        if candidate.0 < best.0 {
                            best = candidate;
                        }
                    }
                }
                best
            };
            cur[j] = (best.0 + d, best.1 + 1);
        }
        std::mem::swap(&mut prev, &mut cur);
    }
    let (cost, len) = prev[window.len() - 1];
    if len == 0 || !cost.is_finite() {
        1.0
    } else {
        (cost / len as f32).clamp(0.0, 1.0)
    }
}

/// Minimal MFCC front end: pre-emphasis, Hamming window, 512-point FFT,
/// 26 mel bands (60 Hz to 7.6 kHz), log, DCT-II.
struct Mfcc {
    window: Vec<f32>,
    filters: Vec<Vec<(usize, f32)>>,
    dct: Vec<[f32; MEL_BANDS]>,
}

impl Mfcc {
    fn new() -> Self {
        let window = (0..FRAME_LEN)
            .map(|n| 0.54 - 0.46 * (2.0 * PI * n as f32 / (FRAME_LEN - 1) as f32).cos())
            .collect();
        let mel = |hz: f32| 2595.0 * (1.0 + hz / 700.0).log10();
        let hz = |mel: f32| 700.0 * (10f32.powf(mel / 2595.0) - 1.0);
        let (low, high) = (mel(60.0), mel(7_600.0));
        let bins: Vec<f32> = (0..MEL_BANDS + 2)
            .map(|k| {
                let m = low + (high - low) * k as f32 / (MEL_BANDS + 1) as f32;
                hz(m) * FFT_LEN as f32 / SAMPLE_RATE as f32
            })
            .collect();
        let filters = (0..MEL_BANDS)
            .map(|b| {
                let (l, c, r) = (bins[b], bins[b + 1], bins[b + 2]);
                (l.floor() as usize..=r.ceil() as usize)
                    .filter_map(|k| {
                        let f = k as f32;
                        let w = if f <= c {
                            (f - l) / (c - l)
                        } else {
                            (r - f) / (r - c)
                        };
                        (w > 0.0 && k <= FFT_LEN / 2).then_some((k, w))
                    })
                    .collect()
            })
            .collect();
        let dct = (1..=CEPSTRA)
            .map(|k| {
                let mut row = [0.0; MEL_BANDS];
                for (n, v) in row.iter_mut().enumerate() {
                    *v = (PI * k as f32 * (n as f32 + 0.5) / MEL_BANDS as f32).cos();
                }
                row
            })
            .collect();
        Self {
            window,
            filters,
            dct,
        }
    }

    fn frames(&self, samples: &[f32]) -> Vec<([f32; CEPSTRA], f32)> {
        samples
            .windows(FRAME_LEN)
            .step_by(HOP)
            .map(|frame| self.frame(frame))
            .collect()
    }

    /// Returns the cepstra and the frame's loudness in dBFS.
    fn frame(&self, samples: &[f32]) -> ([f32; CEPSTRA], f32) {
        let loudness = rms_dbfs(samples);
        let mut re = [0.0_f32; FFT_LEN];
        let mut im = [0.0_f32; FFT_LEN];
        let mut previous = 0.0;
        for (n, (out, sample)) in re.iter_mut().zip(samples).enumerate() {
            let sample = if sample.is_finite() { *sample } else { 0.0 };
            *out = (sample - 0.97 * previous) * self.window[n];
            previous = sample;
        }
        fft(&mut re, &mut im);
        let mut energies = [0.0_f32; MEL_BANDS];
        for (energy, filter) in energies.iter_mut().zip(&self.filters) {
            let sum: f32 = filter
                .iter()
                .map(|&(k, w)| w * (re[k] * re[k] + im[k] * im[k]))
                .sum();
            *energy = (sum + 1e-10).ln();
        }
        let mut cepstra = [0.0_f32; CEPSTRA];
        for (c, row) in cepstra.iter_mut().zip(&self.dct) {
            *c = row.iter().zip(&energies).map(|(a, b)| a * b).sum();
        }
        (cepstra, loudness)
    }
}

/// In-place iterative radix-2 FFT.
fn fft(re: &mut [f32; FFT_LEN], im: &mut [f32; FFT_LEN]) {
    let bits = FFT_LEN.trailing_zeros();
    for i in 0..FFT_LEN {
        let j = i.reverse_bits() >> (usize::BITS - bits);
        if j > i {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    let mut size = 2;
    while size <= FFT_LEN {
        let step = -2.0 * PI / size as f32;
        for start in (0..FFT_LEN).step_by(size) {
            for k in 0..size / 2 {
                let (sin, cos) = (step * k as f32).sin_cos();
                let (a, b) = (start + k, start + k + size / 2);
                let tr = re[b] * cos - im[b] * sin;
                let ti = re[b] * sin + im[b] * cos;
                re[b] = re[a] - tr;
                im[b] = im[a] - ti;
                re[a] += tr;
                im[a] += ti;
            }
        }
        size *= 2;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A "word": tone pairs over a 120 Hz buzz, one pair per syllable.
    fn word(syllables: &[(f32, f32)], syllable_ms: u32, rate: u32) -> Vec<f32> {
        let per = (rate * syllable_ms / 1_000) as usize;
        let mut out = Vec::new();
        for &(f1, f2) in syllables {
            for n in 0..per {
                let t = n as f32 / rate as f32;
                let envelope = (PI * n as f32 / per as f32).sin().sqrt();
                let s = 0.2 * (2.0 * PI * 120.0 * t).sin()
                    + 0.3 * (2.0 * PI * f1 * t).sin()
                    + 0.2 * (2.0 * PI * f2 * t).sin();
                out.push(0.5 * envelope * s);
            }
        }
        out
    }

    fn noise(len: usize, amplitude: f32, seed: u32) -> Vec<f32> {
        let mut state = seed;
        (0..len)
            .map(|_| {
                state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                amplitude * ((state >> 8) as f32 / (1 << 24) as f32 * 2.0 - 1.0)
            })
            .collect()
    }

    fn padded(core: Vec<f32>, noise_amplitude: f32) -> Vec<f32> {
        let mut samples = vec![0.0; 8_000];
        samples.extend(core);
        samples.extend(vec![0.0; 8_000]);
        let hiss = noise(samples.len(), noise_amplitude, 7);
        samples.iter().zip(hiss).map(|(s, n)| s + n).collect()
    }

    const JARVIS: [(f32, f32); 4] = [
        (500.0, 1500.0),
        (800.0, 1200.0),
        (300.0, 2300.0),
        (700.0, 1100.0),
    ];
    const OTHER: [(f32, f32); 4] = [
        (2600.0, 3400.0),
        (400.0, 900.0),
        (1900.0, 2800.0),
        (250.0, 600.0),
    ];

    fn detector() -> TemplateWakeWord {
        let references = [
            AudioData::mono(word(&JARVIS, 150, 16_000), 16_000),
            AudioData::mono(word(&JARVIS, 170, 16_000), 16_000),
        ];
        TemplateWakeWord::from_audio("jarvis", &references, TemplateWakeWordConfig::default())
            .unwrap()
    }

    fn run(
        detector: &mut TemplateWakeWord,
        samples: Vec<f32>,
        rate: u32,
        chunk: usize,
    ) -> Vec<WakeWordDetection> {
        let cancel = CancellationToken::new();
        samples
            .chunks(chunk)
            .flat_map(|c| {
                detector
                    .process(&AudioData::mono(c.to_vec(), rate), &cancel)
                    .unwrap()
            })
            .collect()
    }

    #[test]
    fn detects_slower_noisy_wake_word_once() {
        let hits = run(
            &mut detector(),
            padded(word(&JARVIS, 190, 16_000), 0.01),
            16_000,
            320,
        );
        assert_eq!(hits.len(), 1, "{hits:?}");
        assert_eq!(hits[0].name, "jarvis");
        assert!(hits[0].score >= 0.85);
    }

    #[test]
    fn ignores_other_words_silence_and_noise() {
        let mut d = detector();
        assert!(run(&mut d, padded(word(&OTHER, 160, 16_000), 0.01), 16_000, 320).is_empty());
        assert!(run(&mut d, vec![0.0; 32_000], 16_000, 320).is_empty());
        assert!(run(&mut d, noise(32_000, 0.3, 3), 16_000, 320).is_empty());
    }

    #[test]
    fn chunk_size_does_not_change_result() {
        let audio = padded(word(&JARVIS, 160, 16_000), 0.01);
        let small = run(&mut detector(), audio.clone(), 16_000, 160);
        let large = run(&mut detector(), audio, 16_000, 48_000);
        assert_eq!(small, large);
        assert_eq!(small.len(), 1);
    }

    #[test]
    fn resamples_other_rates() {
        let hits = run(
            &mut detector(),
            padded(word(&JARVIS, 160, 48_000), 0.0),
            48_000,
            960,
        );
        assert_eq!(hits.len(), 1);
    }

    #[test]
    fn reset_clears_partial_word() {
        let mut d = detector();
        let audio = padded(word(&JARVIS, 160, 16_000), 0.0);
        let half = audio.len() / 2;
        let cancel = CancellationToken::new();
        d.process(&AudioData::mono(audio[..half].to_vec(), 16_000), &cancel)
            .unwrap();
        d.reset();
        assert!(run(&mut d, audio[half..].to_vec(), 16_000, 320).is_empty());
    }

    #[test]
    fn cancellation_stops_processing() {
        let mut d = detector();
        let cancel = CancellationToken::new();
        cancel.cancel();
        let audio = AudioData::mono(padded(word(&JARVIS, 160, 16_000), 0.0), 16_000);
        assert!(matches!(
            d.process(&audio, &cancel),
            Err(VoiceError::Cancelled)
        ));
    }

    #[test]
    fn rejects_bad_configuration() {
        let good = [AudioData::mono(word(&JARVIS, 150, 16_000), 16_000)];
        let none: [AudioData; 0] = [];
        assert!(
            TemplateWakeWord::from_audio("x", &none, TemplateWakeWordConfig::default()).is_err()
        );
        for config in [
            TemplateWakeWordConfig {
                threshold: 1.5,
                ..Default::default()
            },
            TemplateWakeWordConfig {
                min_scores: 0,
                ..Default::default()
            },
        ] {
            assert!(TemplateWakeWord::from_audio("x", &good, config).is_err());
        }
        let short = [AudioData::mono(word(&JARVIS[..1], 100, 16_000), 16_000)];
        assert!(
            TemplateWakeWord::from_audio("x", &short, TemplateWakeWordConfig::default()).is_err()
        );
        let silent = [AudioData::mono(vec![0.0; 16_000], 16_000)];
        assert!(
            TemplateWakeWord::from_audio("x", &silent, TemplateWakeWordConfig::default()).is_err()
        );
    }

    #[test]
    fn loads_reference_wavs() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("ref.wav");
        AudioData::mono(word(&JARVIS, 150, 16_000), 16_000)
            .write_wav(&path)
            .unwrap();
        let mut d =
            TemplateWakeWord::load("jarvis", &[&path], TemplateWakeWordConfig::default()).unwrap();
        assert_eq!(d.name(), "lyfe-template:jarvis");
        assert_eq!(
            run(&mut d, padded(word(&JARVIS, 160, 16_000), 0.0), 16_000, 320).len(),
            1
        );
        assert!(
            TemplateWakeWord::load(
                "x",
                &[dir.path().join("missing.wav")],
                TemplateWakeWordConfig::default()
            )
            .is_err()
        );
    }

    #[test]
    fn fft_finds_pure_tone() {
        let mut re = [0.0; FFT_LEN];
        let mut im = [0.0; FFT_LEN];
        for (n, v) in re.iter_mut().enumerate() {
            *v = (2.0 * PI * 32.0 * n as f32 / FFT_LEN as f32).cos();
        }
        fft(&mut re, &mut im);
        let peak = (0..FFT_LEN / 2)
            .max_by(|a, b| (re[*a].hypot(im[*a])).total_cmp(&re[*b].hypot(im[*b])))
            .unwrap();
        assert_eq!(peak, 32);
    }
}
