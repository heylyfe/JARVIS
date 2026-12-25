//! Maps Voice events (`JARVIS-VOICE-CONTRACT 1`) to pill inputs.

use lyfe_voice::contract::{AudioOutputEvent, VoiceEvent, VoiceInputEvent};
use notifications_core::Notification;
use std::time::Instant;

use crate::{PillInput, PillModel};

/// `None` for events that do not change the pill (partials, synthesis start,
/// listening started at pipeline launch, push-to-talk release).
pub fn input_from_voice(event: &VoiceEvent) -> Option<PillInput> {
    match event {
        VoiceEvent::Input(input) => match input {
            VoiceInputEvent::PushToTalk { pressed: true, .. } => Some(PillInput::Woken),
            VoiceInputEvent::PushToTalk { pressed: false, .. } => None,
            VoiceInputEvent::WakeWord { .. } => Some(PillInput::Woken),
            VoiceInputEvent::SegmentStarted { .. } => Some(PillInput::SpeechStarted),
            VoiceInputEvent::TranscriptionFinal { transcription, .. } => {
                Some(if transcription.text.trim().is_empty() {
                    PillInput::Cancelled
                } else {
                    PillInput::Heard
                })
            }
            VoiceInputEvent::Cancelled { .. } | VoiceInputEvent::ListeningStopped { .. } => {
                Some(PillInput::Cancelled)
            }
            // Cancellation is reported as an error code too; it is not a failure.
            VoiceInputEvent::Error { error, .. } if error.code == "cancelled" => {
                Some(PillInput::Cancelled)
            }
            VoiceInputEvent::Error { error, .. } => Some(PillInput::Failed {
                reason: reason(&error.code),
            }),
            VoiceInputEvent::ListeningStarted { .. }
            | VoiceInputEvent::TranscriptionPartial { .. } => None,
        },
        VoiceEvent::Output(output) => match output {
            AudioOutputEvent::SynthesisStarted { .. } => None,
            AudioOutputEvent::PlaybackStarted { duration_ms, .. } => {
                Some(PillInput::SpeakingStarted {
                    duration_ms: Some(*duration_ms),
                })
            }
            AudioOutputEvent::PlaybackFinished { .. } => Some(PillInput::SpeakingFinished),
            AudioOutputEvent::Cancelled { .. } => Some(PillInput::Cancelled),
            AudioOutputEvent::Error { error, .. } => Some(PillInput::Failed {
                reason: reason(&error.code),
            }),
        },
    }
}

pub fn apply_voice_event(
    model: &mut PillModel,
    event: &VoiceEvent,
    now: Instant,
) -> Option<Notification> {
    model.apply(input_from_voice(event)?, now)
}

/// Short, fixed text per error code. Raw messages can hold paths, so they
/// are never put on screen.
fn reason(code: &str) -> String {
    match code {
        "timeout" => "Took too long",
        "busy" | "queue_full" => "Busy, try again",
        "audio_input" => "Microphone problem",
        "audio_output" | "tts" => "Can't speak right now",
        "asr" | "language" => "Didn't catch that",
        "core" | "model" => "JARVIS isn't ready",
        _ => "Something went wrong",
    }
    .to_string()
}
