pub mod asr;
pub mod audio;
pub mod benchmark;
pub mod contract;
pub mod core;
pub mod core_contract;
pub mod error;
pub mod io;
pub mod metrics;
pub mod pipeline;
pub mod pocket;
mod process;
mod process_tree;
pub mod resources;
pub mod speech_queue;
pub mod tts;
pub mod vad;
pub mod wake_word;

#[cfg(feature = "native-audio")]
pub mod cpal_io;

pub use asr::AsrProvider;
pub use audio::{AudioData, CancellationToken};
pub use contract::{Language, Transcription, TtsRequest, VoiceEvent};
pub use core::CoreAdapter;
pub use error::{VoiceError, VoiceResult};
pub use io::{AudioInput, AudioOutput};
pub use pipeline::{PipelineConfig, VoicePipeline};
pub use tts::TtsProvider;
pub use wake_word::WakeWordDetector;
