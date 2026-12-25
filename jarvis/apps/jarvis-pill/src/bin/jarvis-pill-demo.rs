//! Plays a scripted Voice contract turn (wake, listen, think, speak, done,
//! then an error) without audio or a model.
//!
//!   jarvis-pill-demo                      Windows: real overlay; Linux: prints pill states
//!   jarvis-pill-demo --frames DIR [--scale 1.5]   any OS: writes PPM frames
//!   add --gemma, --pet ID, --reduced-motion, --full-access or --settings PATH to either

use std::time::{Duration, Instant};

use jarvis_pill::{apply_voice_event, paint, Colors, PillConfig, PillModel};
use lyfe_voice::contract::{
    AudioOutputEvent, Language, Transcription, VoiceEvent, VoiceInputEvent, WakeWordEvent,
    VOICE_CONTRACT_VERSION,
};
use lyfe_voice::error::ErrorInfo;
use settings::PerUserConfigBackend;

fn input(event: VoiceInputEvent) -> VoiceEvent {
    VoiceEvent::Input(event)
}

fn output(event: AudioOutputEvent) -> VoiceEvent {
    VoiceEvent::Output(event)
}

fn wake() -> VoiceEvent {
    input(VoiceInputEvent::WakeWord {
        contract_version: VOICE_CONTRACT_VERSION.to_string(),
        event: WakeWordEvent {
            name: "demo".into(),
            score: 1.0,
            timestamp_ms: 0,
        },
    })
}

fn push_to_talk() -> VoiceEvent {
    input(VoiceInputEvent::PushToTalk {
        contract_version: VOICE_CONTRACT_VERSION.to_string(),
        pressed: true,
    })
}

fn segment_started() -> VoiceEvent {
    input(VoiceInputEvent::SegmentStarted {
        contract_version: VOICE_CONTRACT_VERSION.to_string(),
        segment_id: 1,
        start_ms: 0,
    })
}

fn final_transcript() -> VoiceEvent {
    let mut transcription =
        Transcription::new(1, "hello".into(), Language::English, "scripted-demo".into());
    transcription.is_final = true;
    input(VoiceInputEvent::TranscriptionFinal {
        contract_version: VOICE_CONTRACT_VERSION.to_string(),
        transcription,
    })
}

fn playback_started() -> VoiceEvent {
    output(AudioOutputEvent::PlaybackStarted {
        contract_version: VOICE_CONTRACT_VERSION.to_string(),
        request_id: 1,
        sample_rate: 22_050,
        duration_ms: 2_400,
    })
}

fn playback_finished() -> VoiceEvent {
    output(AudioOutputEvent::PlaybackFinished {
        contract_version: VOICE_CONTRACT_VERSION.to_string(),
        request_id: 1,
    })
}

fn voice_error() -> VoiceEvent {
    input(VoiceInputEvent::Error {
        contract_version: VOICE_CONTRACT_VERSION.to_string(),
        error: ErrorInfo {
            code: "audio_input".into(),
            message: "scripted microphone failure".into(),
            segment_id: None,
            recoverable: true,
        },
    })
}

fn script() -> Vec<(u64, VoiceEvent)> {
    vec![
        (0, wake()),
        (700, segment_started()),
        (2300, final_transcript()),
        (4100, playback_started()),
        (6500, playback_finished()),
        (8000, push_to_talk()),
        (8900, voice_error()),
    ]
}

const END_MS: u64 = 12_000;

/// Made-up speech envelope standing in for Voice's `rms_dbfs`.
fn fake_dbfs(ms: u64) -> f32 {
    if !(700..2300).contains(&ms) {
        return -70.0;
    }
    let t = ms as f32 / 1000.0;
    -40.0 + 22.0 * ((t * 9.0).sin() * 0.5 + 0.5) * ((t * 2.3).sin() * 0.4 + 0.6)
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let flag = |name: &str| {
        args.iter()
            .position(|a| a == name)
            .and_then(|i| args.get(i + 1))
            .cloned()
    };
    let mut config = match flag("--settings") {
        Some(path) => {
            let mut backend = PerUserConfigBackend::new(path);
            jarvis_pill::settings::config_from_backend(&mut backend).unwrap_or_else(|error| {
                eprintln!("could not load pill settings: {error}");
                std::process::exit(2);
            })
        }
        None => PillConfig::default(),
    };
    if args.iter().any(|a| a == "--reduced-motion") {
        config.reduced_motion = true;
    }
    if let Some(id) = flag("--pet") {
        config.pet = design_tokens::pets::find(&id);
    }
    config.full_access = args.iter().any(|a| a == "--full-access");
    println!(
        "pill settings: enabled={} show_over_fullscreen={} reduced_motion={}",
        config.enabled, config.show_over_fullscreen, config.reduced_motion
    );
    let guest = args.iter().any(|a| a == "--gemma").then_some("Gemma");
    match flag("--frames") {
        Some(dir) => {
            let scale = flag("--scale").and_then(|s| s.parse().ok()).unwrap_or(1.5);
            write_frames(&dir, scale, config, guest);
        }
        None => run_overlay(config, guest),
    }
}

/// 30 fps PPM frames composited over a plain grey desktop.
fn write_frames(dir: &str, scale: f32, config: PillConfig, guest: Option<&'static str>) {
    std::fs::create_dir_all(dir).expect("create frames dir");
    let colors = Colors::from_tokens();
    let start = Instant::now();
    let mut model = PillModel::new(config, start);
    model.set_guest(guest, start);
    let mut script = script().into_iter().peekable();
    let step = 1000 / 30;
    for (n, ms) in (0..END_MS).step_by(step as usize).enumerate() {
        let now = start + Duration::from_millis(ms);
        while script.peek().is_some_and(|(at, _)| *at <= ms) {
            let event = script.next().unwrap().1;
            let _ = apply_voice_event(&mut model, &event, now);
        }
        model.set_mic_level_dbfs(fake_dbfs(ms), now);
        model.tick(now);
        let (w, h) = jarvis_pill::paint::canvas_size(scale);
        let canvas = model.frame(now).map(|f| paint(&f, scale, &colors));
        let bg = [0xC8u8, 0xCC, 0xD4];
        let mut out = format!("P6\n{w} {h}\n255\n").into_bytes();
        for i in 0..(w * h) as usize {
            for (k, b) in bg.iter().enumerate() {
                let (src, a) = canvas.as_ref().map_or((0.0, 0.0), |c| {
                    (
                        c.pixels[i * 4 + 2 - k] as f32,
                        c.pixels[i * 4 + 3] as f32 / 255.0,
                    )
                });
                out.push((src + *b as f32 * (1.0 - a)).round() as u8);
            }
        }
        std::fs::write(format!("{dir}/frame{n:04}.ppm"), out).expect("write frame");
    }
    println!("wrote {} frames to {dir}", END_MS / step);
}

#[cfg(windows)]
fn run_overlay(config: PillConfig, guest: Option<&'static str>) {
    use jarvis_pill::windows::Overlay;
    use jarvis_pill::PillRenderer;
    use notifications_core::windows::WindowsPresence;
    use notifications_core::{PolicyState, SystemPresenceSource};

    let mut overlay = Overlay::new().expect("create overlay window");
    let presence = WindowsPresence;
    let start = Instant::now();
    let mut model = PillModel::new(config, start);
    model.set_guest(guest, start);
    let mut script = script().into_iter().peekable();
    loop {
        let now = Instant::now();
        let ms = (now - start).as_millis() as u64;
        if ms >= END_MS {
            break;
        }
        model.set_presence(presence.system_presence(), PolicyState::Normal);
        while script.peek().is_some_and(|(at, _)| *at <= ms) {
            let event = script.next().unwrap().1;
            let _ = apply_voice_event(&mut model, &event, now);
        }
        model.set_mic_level_dbfs(fake_dbfs(ms), now);
        model.tick(now);
        match model.frame(now) {
            Some(frame) => overlay.show(&frame).expect("draw pill"),
            None => overlay.hide().expect("hide pill"),
        }
        overlay.pump();
        // Real callers sleep until next_wakeup or the next event; the demo
        // also needs to wake for its script, so it just runs at ~60 Hz.
        std::thread::sleep(Duration::from_millis(16));
    }
}

#[cfg(not(windows))]
fn run_overlay(config: PillConfig, guest: Option<&'static str>) {
    println!(
        "The pill overlay window is Windows-only. On Linux the demo prints pill states; use --frames DIR to render frames."
    );
    let start = Instant::now();
    let mut model = PillModel::new(config, start);
    model.set_guest(guest, start);
    let mut script = script().into_iter().peekable();
    let mut last = String::new();
    loop {
        let now = Instant::now();
        let ms = (now - start).as_millis() as u64;
        if ms >= END_MS {
            break;
        }
        while script.peek().is_some_and(|(at, _)| *at <= ms) {
            let event = script.next().unwrap().1;
            let _ = apply_voice_event(&mut model, &event, now);
        }
        model.set_mic_level_dbfs(fake_dbfs(ms), now);
        model.tick(now);
        let line = match model.frame(now) {
            Some(frame) => format!(
                "pill state={:?} guest={} level={} dots={} progress={:?} error={:?}",
                frame.state,
                frame.guest.unwrap_or("JARVIS"),
                (frame.level * 20.0).round() as u8,
                frame.dots,
                frame.progress.map(|value| (value * 20.0).round() as u8),
                frame.error
            ),
            None => "pill Hidden".to_string(),
        };
        if line != last {
            println!("t={ms}ms {line}");
            last = line;
        }
        std::thread::sleep(Duration::from_millis(16));
    }
    println!("pill demo complete: scripted turn finished.");
}
