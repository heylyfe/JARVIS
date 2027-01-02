use crate::options::{Backend, Options};
use crate::session::SpeechEngine;
use std::ops::Range;
use std::path::Path;
use transcribe_cpp::{
    Backend as NativeBackend, Feature, Model, ModelOptions, Role, RunOptions, Session,
    SessionOptions, TranscriptStyle, VadOptions, VadSession, VadSessionOptions,
};

pub struct TranscribeCpp {
    vad: VadSession,
    speech: Session,
    style: TranscriptStyle,
    /// False for models that cannot be told the language, such as Parakeet.
    language_hint: bool,
}

impl TranscribeCpp {
    pub fn load(options: &Options) -> Result<Self, String> {
        let backend = match options.backend {
            Backend::Cpu => NativeBackend::Cpu,
            Backend::Vulkan if !cfg!(feature = "vulkan") => {
                return Err(
                    "this worker was built without Vulkan; rebuild with --features vulkan or use --backend cpu"
                        .into(),
                )
            }
            Backend::Vulkan if !transcribe_cpp::backend_available(NativeBackend::Vulkan) => {
                return Err("no Vulkan graphics device was found; use --backend cpu".into())
            }
            Backend::Vulkan => NativeBackend::Vulkan,
        };
        let vad = load_model(&options.vad, "--vad", NativeBackend::Cpu, Role::Vad)?
            .vad_session_with(&VadSessionOptions { n_threads: 1 })
            .map_err(|error| format!("could not start the voice detector: {error}"))?;
        let model = load_model(&options.model, "--model", backend, Role::Asr)?;
        let language_hint = model
            .capabilities()
            .map(|capabilities| !capabilities.languages.is_empty())
            .unwrap_or(true);
        let style = if model.supports(Feature::TranscriptStyle) {
            TranscriptStyle::Clean
        } else {
            TranscriptStyle::Default
        };
        let speech = model
            .session_with(&SessionOptions {
                n_threads: options.threads,
                ..Default::default()
            })
            .map_err(|error| format!("could not start the speech model: {error}"))?;
        Ok(Self {
            vad,
            speech,
            style,
            language_hint,
        })
    }
}

fn load_model(
    path: &Path,
    flag: &str,
    backend: NativeBackend,
    role: Role,
) -> Result<Model, String> {
    let model = Model::load_with(
        path,
        &ModelOptions {
            backend,
            ..Default::default()
        },
    )
    .map_err(|error| format!("could not load {flag} {}: {error}", path.display()))?;
    if !model.roles().contains(role) {
        return Err(format!(
            "{flag} {} is the wrong kind of model",
            path.display()
        ));
    }
    Ok(model)
}

impl SpeechEngine for TranscribeCpp {
    fn find_speech(
        &mut self,
        pcm: &[f32],
        max_samples: usize,
    ) -> Result<Vec<Range<usize>>, String> {
        let options = VadOptions {
            // The 250 ms default drops one-word answers such as "oui".
            min_speech_ms: 100,
            max_speech_ms: (max_samples / 16) as i32,
            ..Default::default()
        };
        let result = self
            .vad
            .run(pcm, &options)
            .map_err(|error| error.to_string())?;
        Ok(result
            .segments
            .iter()
            .map(|part| part.start_sample as usize..part.end_sample as usize)
            .collect())
    }

    fn transcribe(&mut self, pcm: &[f32], language: &str) -> Result<String, String> {
        let options = RunOptions {
            language: self.language_hint.then(|| language.to_string()),
            transcript_style: self.style,
            ..Default::default()
        };
        self.speech
            .run(pcm, &options)
            .map(|transcript| transcript.text)
            .map_err(|error| error.to_string())
    }
}
