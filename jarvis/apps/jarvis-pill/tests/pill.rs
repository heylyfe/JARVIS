use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use design_tokens::pets;
use jarvis_pill::paint::{canvas_size, TOP_MARGIN};
use jarvis_pill::{
    apply_voice_event, ease_standard, input_from_voice, paint, Colors, PillConfig, PillInput,
    PillModel, PillState, Shape, NOTICE_HOLD, PET_LOOK_UP, PET_SLEEP_AFTER,
};
use lyfe_voice::contract::{
    AudioOutputEvent, Language, Transcription, VoiceEvent, VoiceInputEvent, WakeWordEvent,
    VOICE_CONTRACT_VERSION,
};
use lyfe_voice::error::ErrorInfo;
use notifications_core::{PolicyState, Severity, SystemPresence};
use settings::{
    SettingValue, JARVIS_PILL_COMPANION, JARVIS_PILL_ENABLED, JARVIS_PILL_REDUCED_MOTION,
    JARVIS_PILL_SHOW_OVER_FULLSCREEN, REDUCED_MOTION_SETTING,
};

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

fn model(config: PillConfig) -> (PillModel, Instant) {
    let t0 = Instant::now();
    (PillModel::new(config, t0), t0)
}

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
            name: "fake".into(),
            score: 1.0,
            timestamp_ms: 0,
        },
    })
}

fn push_to_talk(pressed: bool) -> VoiceEvent {
    input(VoiceInputEvent::PushToTalk {
        contract_version: VOICE_CONTRACT_VERSION.to_string(),
        pressed,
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
        Transcription::new(1, "hello".into(), Language::English, "fake-pipeline".into());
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
        duration_ms: 900,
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
            message: "fake microphone failure".into(),
            segment_id: None,
            recoverable: true,
        },
    })
}

fn run_fake_pipeline(events: Vec<VoiceEvent>) -> (PillModel, Instant) {
    let (sender, receiver) = std::sync::mpsc::channel();
    let producer = std::thread::spawn(move || {
        for event in events {
            sender.send(event).unwrap();
        }
    });
    let t0 = Instant::now();
    let mut model = PillModel::new(
        PillConfig {
            reduced_motion: true,
            ..PillConfig::default()
        },
        t0,
    );
    for (index, event) in receiver.iter().enumerate() {
        assert!(apply_voice_event(&mut model, &event, t0 + ms(index as u64)).is_none());
    }
    producer.join().unwrap();
    (model, t0)
}

#[test]
fn fake_pipeline_wake_opens_listening() {
    let (model, _) = run_fake_pipeline(vec![wake()]);
    assert_eq!(model.state(), PillState::Listening);
}

#[test]
fn fake_pipeline_segment_started_keeps_listening_open() {
    let (mut model, t0) = run_fake_pipeline(vec![wake(), segment_started()]);
    model.tick(t0 + ms(5_500));
    assert_eq!(model.state(), PillState::Listening);
}

#[test]
fn fake_pipeline_final_transcript_shows_thinking() {
    let (model, _) = run_fake_pipeline(vec![wake(), final_transcript()]);
    assert_eq!(model.state(), PillState::Thinking);
}

#[test]
fn acting_is_distinct_and_does_not_pop_a_hidden_pill() {
    let (mut hidden, t0) = model(PillConfig::default());
    hidden.apply(PillInput::Acting, t0);
    assert_eq!(hidden.state(), PillState::Hidden);

    let (mut model, t0) = model(PillConfig {
        reduced_motion: true,
        ..PillConfig::default()
    });
    model.apply(PillInput::Woken, t0);
    model.apply(PillInput::Heard, t0 + ms(10));
    model.apply(PillInput::Acting, t0 + ms(20));
    assert_eq!(model.state(), PillState::Acting);
    assert_eq!(model.next_wakeup(t0 + ms(20)), None);
    model.apply(PillInput::Answered, t0 + ms(30));
    assert_eq!(model.state(), PillState::Done);
}

#[test]
fn fake_pipeline_playback_started_shows_speaking() {
    let (model, _) = run_fake_pipeline(vec![wake(), final_transcript(), playback_started()]);
    assert_eq!(model.state(), PillState::Speaking);
}

#[test]
fn fake_pipeline_playback_finished_shows_done() {
    let (model, _) = run_fake_pipeline(vec![
        wake(),
        final_transcript(),
        playback_started(),
        playback_finished(),
    ]);
    assert_eq!(model.state(), PillState::Done);
}

#[test]
fn fake_pipeline_voice_error_shows_error() {
    let (model, t0) = run_fake_pipeline(vec![wake(), voice_error()]);
    assert_eq!(model.state(), PillState::Error);
    assert_eq!(
        model.frame(t0 + ms(2)).unwrap().error.as_deref(),
        Some("Microphone problem")
    );
}

#[test]
fn fake_pipeline_push_to_talk_release_preserves_turn() {
    let (mut model, t0) = run_fake_pipeline(vec![push_to_talk(true)]);
    assert_eq!(model.state(), PillState::Listening);
    assert!(apply_voice_event(&mut model, &push_to_talk(false), t0 + ms(1)).is_none());
    assert_eq!(model.state(), PillState::Listening);
    assert!(apply_voice_event(&mut model, &final_transcript(), t0 + ms(2)).is_none());
    assert_eq!(model.state(), PillState::Thinking);
}

#[test]
fn fake_pipeline_push_to_talk_without_speech_times_out() {
    let (mut model, t0) = run_fake_pipeline(vec![push_to_talk(true), push_to_talk(false)]);
    model.tick(t0 + ms(5_500));
    assert_eq!(model.state(), PillState::Hidden);
}

#[derive(Default)]
struct FakeSettingsBackend {
    values: BTreeMap<String, SettingValue>,
}

impl settings::SettingsBackend for FakeSettingsBackend {
    fn kind(&self) -> settings::BackendKind {
        settings::BackendKind::AppPreferences
    }

    fn read(&mut self, key: &str) -> Result<Option<SettingValue>, settings::BackendError> {
        Ok(self.values.get(key).cloned())
    }

    fn write(
        &mut self,
        key: &str,
        value: &SettingValue,
        _privileged: bool,
    ) -> Result<(), settings::BackendError> {
        self.values.insert(key.to_string(), value.clone());
        Ok(())
    }
}

#[test]
fn settings_toggles_load_from_values_and_backend() {
    let empty = BTreeMap::new();
    assert_eq!(
        jarvis_pill::settings::config_from_values(&empty).unwrap(),
        PillConfig::default()
    );

    let mut values = BTreeMap::from([
        (JARVIS_PILL_ENABLED.to_string(), SettingValue::Bool(false)),
        (
            JARVIS_PILL_SHOW_OVER_FULLSCREEN.to_string(),
            SettingValue::Bool(true),
        ),
        (
            JARVIS_PILL_REDUCED_MOTION.to_string(),
            SettingValue::Bool(false),
        ),
        (REDUCED_MOTION_SETTING.to_string(), SettingValue::Bool(true)),
    ]);
    let config = jarvis_pill::settings::config_from_values(&values).unwrap();
    assert!(!config.enabled);
    assert!(config.show_over_fullscreen);
    assert!(config.reduced_motion, "global reduced motion wins");

    let mut backend = FakeSettingsBackend {
        values: values.clone(),
    };
    assert_eq!(
        jarvis_pill::settings::config_from_backend(&mut backend).unwrap(),
        config
    );

    values.insert(
        JARVIS_PILL_REDUCED_MOTION.to_string(),
        SettingValue::Bool(true),
    );
    values.insert(
        REDUCED_MOTION_SETTING.to_string(),
        SettingValue::Bool(false),
    );
    assert!(
        jarvis_pill::settings::config_from_values(&values)
            .unwrap()
            .reduced_motion
    );
    values.insert(JARVIS_PILL_ENABLED.to_string(), SettingValue::Integer(1));
    assert!(jarvis_pill::settings::config_from_values(&values).is_err());
}

#[test]
fn full_turn_walks_every_state_then_hides() {
    let (mut m, t0) = model(PillConfig::default());
    assert!(m.frame(t0).is_none(), "nothing on screen before wake");
    assert_eq!(m.next_wakeup(t0), None, "hidden pill asks for no frames");

    m.apply(PillInput::Woken, t0);
    let growing = m.frame(t0 + ms(100)).unwrap();
    assert_eq!(growing.state, PillState::Listening);
    assert!(growing.shape.width < Shape::for_state(PillState::Listening).width);
    assert_eq!(
        m.frame(t0 + ms(300)).unwrap().shape,
        Shape::for_state(PillState::Listening)
    );

    m.apply(PillInput::SpeechStarted, t0 + ms(500));
    m.apply(PillInput::Heard, t0 + ms(9_000)); // speech keeps listening open past the timeout
    assert_eq!(m.state(), PillState::Thinking);

    m.apply(
        PillInput::SpeakingStarted {
            duration_ms: Some(2_000),
        },
        t0 + ms(10_000),
    );
    let half = m.frame(t0 + ms(11_000)).unwrap();
    assert_eq!(half.state, PillState::Speaking);
    assert!((half.progress.unwrap() - 0.5).abs() < 0.01);

    m.apply(PillInput::SpeakingFinished, t0 + ms(12_000));
    assert_eq!(m.state(), PillState::Done);
    let hold_end = m.next_wakeup(t0 + ms(12_500)).unwrap();
    assert!(hold_end <= t0 + ms(12_900));

    m.tick(t0 + ms(12_900));
    assert_eq!(m.state(), PillState::Hidden);
    let shrinking = m.frame(t0 + ms(13_000)).unwrap();
    assert!(shrinking.shape.opacity < 1.0 && shrinking.shape.opacity > 0.0);
    assert!(
        m.frame(t0 + ms(13_200)).is_none(),
        "gone after the collapse"
    );
}

#[test]
fn wake_without_speech_collapses_after_listen_timeout() {
    let (mut m, t0) = model(PillConfig::default());
    m.apply(PillInput::Woken, t0);
    m.tick(t0 + ms(5_400));
    assert_eq!(m.state(), PillState::Listening);
    m.tick(t0 + ms(5_500));
    assert_eq!(m.state(), PillState::Hidden);
}

#[test]
fn stuck_thinking_becomes_an_error() {
    let (mut m, t0) = model(PillConfig::default());
    m.apply(PillInput::Woken, t0);
    m.apply(PillInput::Heard, t0 + ms(1_000));
    m.tick(t0 + ms(61_000));
    let f = m.frame(t0 + ms(61_500)).unwrap();
    assert_eq!(f.state, PillState::Error);
    assert_eq!(f.error.as_deref(), Some("No answer"));
}

#[test]
fn jarvis_off_shows_nothing_and_hides_mid_animation() {
    let (mut m, t0) = model(PillConfig {
        enabled: false,
        ..PillConfig::default()
    });
    m.apply(PillInput::Woken, t0);
    assert!(m.frame(t0 + ms(100)).is_none());

    let (mut m, t0) = model(PillConfig::default());
    m.apply(PillInput::Woken, t0);
    assert!(m.frame(t0 + ms(100)).is_some());
    m.set_enabled(false, t0 + ms(100));
    assert!(m.frame(t0 + ms(101)).is_none());
    assert_eq!(m.next_wakeup(t0 + ms(101)), None);
}

#[test]
fn stray_events_do_not_pop_the_pill_up() {
    let (mut m, t0) = model(PillConfig::default());
    for input in [
        PillInput::Heard,
        PillInput::SpeakingFinished,
        PillInput::Answered,
        PillInput::Cancelled,
    ] {
        m.apply(input, t0);
        assert!(m.frame(t0).is_none());
    }
}

#[test]
fn reduced_motion_snaps_and_never_animates() {
    let (mut m, t0) = model(PillConfig {
        reduced_motion: true,
        ..PillConfig::default()
    });
    m.apply(PillInput::Woken, t0);
    let f = m.frame(t0).unwrap();
    assert_eq!(f.shape, Shape::for_state(PillState::Listening));
    assert_eq!(f.content_opacity, 1.0);
    m.set_mic_level_dbfs(-10.0, t0);
    assert_eq!(m.frame(t0).unwrap().level, 0.0, "meter stays still");
    // Only the listen timeout is pending, no frame ticks.
    assert_eq!(m.next_wakeup(t0), Some(t0 + ms(5_500)));

    m.apply(PillInput::Heard, t0 + ms(100));
    assert_eq!(m.frame(t0 + ms(100)).unwrap().dots, 3);
    m.apply(
        PillInput::SpeakingStarted {
            duration_ms: Some(1_000),
        },
        t0 + ms(200),
    );
    assert_eq!(m.frame(t0 + ms(700)).unwrap().progress, None);
    m.apply(PillInput::Cancelled, t0 + ms(300));
    assert!(m.frame(t0 + ms(300)).is_none(), "collapse is instant");
}

#[test]
fn pet_moves_while_jarvis_works_and_hops_once_when_done() {
    let (mut m, t0) = model(PillConfig::default());
    m.apply(PillInput::Woken, t0);
    let pose = |m: &PillModel, n| m.frame(t0 + ms(n)).unwrap().pet.unwrap();
    assert!(!pose(&m, 700).moving, "it sits still to listen");

    m.apply(PillInput::Heard, t0 + ms(1_000));
    let moving = [1_100, 1_600, 2_100].map(|n| pose(&m, n).moving);
    assert_eq!(moving, [false, true, false]);
    // Past the dots: only the pet asks for frames, two a second.
    assert_eq!(m.next_wakeup(t0 + ms(5_100)), Some(t0 + ms(5_500)));

    m.apply(PillInput::Answered, t0 + ms(6_000));
    let hop = [6_100, 6_200, 6_400, 6_800].map(|n| pose(&m, n).hop);
    assert_eq!(hop, [false, true, false, false]);
    assert_eq!(m.next_wakeup(t0 + ms(6_400)), Some(t0 + ms(6_900)));
}

#[test]
fn pet_sleeps_when_idle_looks_up_on_wake_and_hops_once_for_notices() {
    let (mut m, t0) = model(PillConfig::default());
    assert!(!m.is_sleeping(t0 + ms(1_000)));
    assert!(m.is_sleeping(t0 + PET_SLEEP_AFTER), "idle pet sleeps");
    assert_eq!(m.next_wakeup(t0 + PET_SLEEP_AFTER), None, "no loop while asleep or hidden");

    let woke = t0 + PET_SLEEP_AFTER + ms(10);
    m.apply(PillInput::Woken, woke);
    assert!(!m.is_sleeping(woke), "a wake word wakes the pet");
    let looking = m.frame(woke + ms(100)).unwrap().pet.unwrap();
    assert!(looking.look_up, "pet looks up after the wake word");
    assert!(!looking.hop);
    let settled = m.frame(woke + PET_LOOK_UP).unwrap().pet.unwrap();
    assert!(!settled.look_up, "look-up ends; no endless loop");

    m.apply(PillInput::Cancelled, woke + ms(1_000));
    let notice_at = woke + ms(2_000);
    m.apply(
        PillInput::Notice {
            text: "Download finished".into(),
        },
        notice_at,
    );
    let frame = m.frame(notice_at + ms(300)).unwrap();
    assert_eq!(frame.state, PillState::Done);
    assert_eq!(frame.notice.as_deref(), Some("Download finished"));
    assert!(frame.shape.width > Shape::for_state(PillState::Done).width,
        "notice room fits the words");
    let hops = [0, 100, 200, 400].map(|d| m.frame(notice_at + ms(d)).unwrap().pet.unwrap().hop);
    assert_eq!(hops, [false, false, true, false], "one hop, then still");
    let colors = Colors::from_tokens();
    let text = jarvis_pill::paint::pill_notice_text(&frame, 1.0, &colors).unwrap();
    assert_eq!(text.text, "Download finished");
    m.tick(notice_at + NOTICE_HOLD);
    assert_eq!(m.state(), PillState::Hidden);

    // The switch turns every reaction off: no sleep, no look-up, no hop.
    let (mut still, t0) = model(PillConfig {
        pet_reactions: false,
        ..PillConfig::default()
    });
    assert!(!still.is_sleeping(t0 + PET_SLEEP_AFTER + ms(10)));
    still.apply(PillInput::Woken, t0 + ms(100));
    let pose = still.frame(t0 + ms(150)).unwrap().pet.unwrap();
    assert!(!pose.look_up && !pose.moving && !pose.hop);
    still.apply(PillInput::Answered, t0 + ms(200));
    let pose = still.frame(t0 + ms(300)).unwrap().pet.unwrap();
    assert!(!pose.hop && !pose.moving, "no hop when reactions are off");

    let key = jarvis_pill::settings::JARVIS_PILL_PET_REACTIONS;
    assert!(PillConfig::default().pet_reactions);
    let read = |value: SettingValue| {
        let values = BTreeMap::from([(key.to_string(), value)]);
        jarvis_pill::settings::config_from_values(&values).unwrap().pet_reactions
    };
    assert!(!read(SettingValue::Bool(false)));
    assert!(read(SettingValue::Bool(true)));
}

#[test]
fn reduced_motion_keeps_the_pet_still() {
    let (mut m, t0) = model(PillConfig {
        reduced_motion: true,
        ..PillConfig::default()
    });
    m.apply(PillInput::Woken, t0);
    m.apply(PillInput::Heard, t0);
    for n in [0, 600, 900] {
        assert!(!m.frame(t0 + ms(n)).unwrap().pet.unwrap().moving);
    }
    assert_eq!(m.next_wakeup(t0), Some(t0 + ms(60_000)));
}

#[test]
fn settings_choose_the_pet_and_it_is_drawn_inside_the_pill() {
    let chosen = |id: &str| {
        let values = BTreeMap::from([(JARVIS_PILL_COMPANION.to_string(), SettingValue::from(id))]);
        jarvis_pill::settings::config_from_values(&values)
    };
    assert_eq!(chosen("frog").unwrap().pet, pets::find("frog"));
    assert_eq!(chosen(pets::NONE).unwrap().pet, None);
    let mine = format!("PET1|Dot|{0}|{0}", "4".repeat(256));
    assert_eq!(chosen(&mine).unwrap().pet.unwrap().name, "Dot");
    let unknown = chosen("dinosaur").unwrap().pet;
    assert_eq!(unknown, pets::find(pets::DEFAULT));

    let colors = Colors::from_tokens();
    for scale in [1.0, 1.25, 1.5, 2.0] {
        let drawn = |id| {
            let config = PillConfig {
                reduced_motion: true,
                ..chosen(id).unwrap()
            };
            let (mut m, t0) = model(config);
            m.apply(PillInput::Woken, t0);
            paint(&m.frame(t0).unwrap(), scale, &colors)
        };
        let (frog, dot) = (drawn("frog"), drawn(pets::NONE));
        assert_ne!(frog.pixels, dot.pixels);
        // The pet covers no pixel the pill does not.
        let mut pairs = frog.pixels.chunks(4).zip(dot.pixels.chunks(4));
        assert!(pairs.all(|(a, b)| a[3] <= b[3]), "at {scale}");
    }
}

#[test]
fn pet_size_is_read_from_settings_and_scales_the_drawing() {
    let key = jarvis_pill::settings::JARVIS_PILL_PET_SIZE;
    let read = |value: SettingValue| {
        let values = BTreeMap::from([(key.to_string(), value)]);
        jarvis_pill::settings::config_from_values(&values)
    };
    assert_eq!(PillConfig::default().pet_px, 2);
    assert_eq!(read(SettingValue::Integer(1)).unwrap().pet_px, 1);
    assert_eq!(read(SettingValue::Integer(3)).unwrap().pet_px, 3);
    assert_eq!(read(SettingValue::Integer(9)).unwrap().pet_px, 2, "unknown size falls back");
    assert!(read(SettingValue::from("big")).is_err());

    let colors = Colors::from_tokens();
    // A clear pet keeps the same pill shape and content position as the frog,
    // so only the pet's own pixels differ between the two drawings.
    let clear = format!("PET1|Clear|{0}|{0}", ".".repeat(256));
    let clear_pet = pets::find(&clear).unwrap();
    let mut drawn_areas = Vec::new();
    for size in [1u8, 2, 3] {
        let config = PillConfig {
            pet: pets::find("frog"),
            pet_px: size,
            reduced_motion: true,
            ..PillConfig::default()
        };
        let (mut m, t0) = model(config.clone());
        m.apply(PillInput::Woken, t0);
        let frame = m.frame(t0).unwrap();
        assert_eq!(frame.pet_px, size);
        if size == 3 {
            assert_eq!(frame.shape.height, 56.0, "large pet gets a taller pill");
            assert!(frame.shape.width > Shape::for_state(PillState::Listening).width);
        } else {
            assert_eq!(frame.shape.height, 40.0);
        }
        let with_pet = paint(&frame, 1.0, &colors);
        let bare_config = PillConfig { pet: Some(clear_pet.clone()), ..config };
        let (mut bare, _) = model(bare_config);
        bare.apply(PillInput::Woken, t0);
        let without = paint(&bare.frame(t0).unwrap(), 1.0, &colors);
        let left = (with_pet.width as f32 / 2.0 - frame.shape.width / 2.0) as usize;
        let start = left + 8;
        let end = (left + 10 + 16 * size as usize + 6).min(with_pet.width as usize);
        let mut changed = 0usize;
        for y in 0..with_pet.height as usize {
            for x in start..end {
                let i = (y * with_pet.width as usize + x) * 4;
                if with_pet.pixels[i..i + 4] != without.pixels[i..i + 4] {
                    changed += 1;
                }
            }
        }
        drawn_areas.push(changed);
        assert!(changed > 0, "size {size} must draw the pet");
    }
    assert_eq!(drawn_areas[1], drawn_areas[0] * 4, "medium is twice as wide and tall");
    assert_eq!(drawn_areas[2], drawn_areas[0] * 9, "large is three times as wide and tall");
}

#[test]
fn pet_sizes_fit_the_fixed_overlay_canvas_at_fractional_scales() {
    let colors = Colors::from_tokens();
    for scale in [1.0, 1.25, 1.5, 1.75, 2.0] {
        let (w, h) = canvas_size(scale);
        for size in [1u8, 2, 3] {
            let config = PillConfig {
                pet: pets::find("frog"),
                pet_px: size,
                reduced_motion: true,
                ..PillConfig::default()
            };
            let (mut m, t0) = model(config);
            m.apply(PillInput::Woken, t0);
            let frame = m.frame(t0).unwrap();
            let cx = w as f32 / 2.0;
            let cy = (TOP_MARGIN + frame.shape.height / 2.0) * scale;
            let half_w = frame.shape.width * scale / 2.0;
            let half_h = frame.shape.height * scale / 2.0;
            assert!(
                cx - half_w >= 0.0
                    && cx + half_w <= w as f32
                    && cy - half_h >= 0.0
                    && cy + half_h <= h as f32,
                "{size}x pet pill {:.1}x{:.1} does not fit {w}x{h} at {scale}",
                frame.shape.width * scale,
                frame.shape.height * scale
            );
            let canvas = paint(&frame, scale, &colors);
            for y in 0..canvas.height {
                for x in 0..canvas.width {
                    let alpha = canvas.pixels[((y * canvas.width + x) * 4 + 3) as usize];
                    if alpha == 0 {
                        continue;
                    }
                    let (xf, yf) = (x as f32 + 0.5, y as f32 + 0.5);
                    assert!(
                        xf >= cx - half_w - 1.0
                            && xf <= cx + half_w + 1.0
                            && yf >= cy - half_h - 1.0
                            && yf <= cy + half_h + 1.0,
                        "{size}x pet paints outside its pill at {scale}: {x},{y}"
                    );
                }
            }
        }
    }
}

#[test]
fn thinking_dots_fill_once_and_stop() {
    let (mut m, t0) = model(PillConfig {
        pet: None,
        ..PillConfig::default()
    });
    m.apply(PillInput::Woken, t0);
    m.apply(PillInput::Heard, t0);
    let dots: Vec<u8> = [0, 700, 1_300, 5_000, 30_000]
        .iter()
        .map(|&n| m.frame(t0 + ms(n)).unwrap().dots)
        .collect();
    assert_eq!(dots, [1, 2, 3, 3, 3]);
    // After the fill, only the think timeout is pending.
    assert_eq!(m.next_wakeup(t0 + ms(5_000)), Some(t0 + ms(60_000)));
}

#[test]
fn mic_meter_rises_fast_falls_slow_and_only_while_listening() {
    let (mut m, t0) = model(PillConfig::default());
    m.set_mic_level_dbfs(-12.0, t0);
    m.apply(PillInput::Woken, t0);
    assert_eq!(m.frame(t0).unwrap().level, 0.0);

    m.set_mic_level_dbfs(-12.0, t0 + ms(10));
    assert_eq!(m.frame(t0 + ms(10)).unwrap().level, 1.0);
    m.set_mic_level_dbfs(-80.0, t0 + ms(60));
    let after_fall = m.frame(t0 + ms(60)).unwrap().level;
    assert!(
        after_fall > 0.6 && after_fall < 1.0,
        "slow release, got {after_fall}"
    );

    m.apply(PillInput::Heard, t0 + ms(100));
    assert_eq!(m.frame(t0 + ms(100)).unwrap().level, 0.0);
}

#[test]
fn games_and_lock_screen_hide_the_pill_and_failures_go_to_notifications() {
    let (mut m, t0) = model(PillConfig::default());
    m.set_presence(SystemPresence::Available, PolicyState::Gaming);
    m.apply(PillInput::Woken, t0);
    assert!(m.frame(t0 + ms(100)).is_none());
    let note = m.apply(
        PillInput::Failed {
            reason: "Microphone problem".into(),
        },
        t0 + ms(200),
    );
    let note = note.expect("unseen failure becomes a notification");
    assert_eq!(note.severity, Severity::Warning);
    assert!(note.validate().is_ok());

    m.set_presence(SystemPresence::Away, PolicyState::Normal);
    m.apply(PillInput::Woken, t0 + ms(300));
    assert!(m.frame(t0 + ms(400)).is_none());

    m.set_presence(SystemPresence::Available, PolicyState::Normal);
    assert!(m.frame(t0 + ms(400)).is_some(), "back once presence clears");

    let (mut m, t0) = model(PillConfig {
        show_over_fullscreen: true,
        ..PillConfig::default()
    });
    m.set_presence(SystemPresence::Busy, PolicyState::Normal);
    m.apply(PillInput::Woken, t0);
    assert!(
        m.frame(t0 + ms(100)).is_some(),
        "opt-in shows over full screen"
    );
    assert!(m
        .apply(PillInput::Failed { reason: "x".into() }, t0)
        .is_none());
}

#[test]
fn voice_events_map_to_pill_inputs() {
    let v = "1".to_string();
    let error = |code: &str| ErrorInfo {
        code: code.into(),
        message: r"C:\Users\secret\model.bin missing".into(),
        segment_id: None,
        recoverable: true,
    };
    let input = |e| input_from_voice(&VoiceEvent::Input(e));
    let output = |e| input_from_voice(&VoiceEvent::Output(e));

    assert_eq!(
        input(VoiceInputEvent::SegmentStarted {
            contract_version: v.clone(),
            segment_id: 1,
            start_ms: 0
        }),
        Some(PillInput::SpeechStarted)
    );
    assert_eq!(
        input(VoiceInputEvent::ListeningStarted {
            contract_version: v.clone(),
            mode: "wake_word".into()
        }),
        None
    );
    assert_eq!(
        input(VoiceInputEvent::Error {
            contract_version: v.clone(),
            error: error("cancelled")
        }),
        Some(PillInput::Cancelled)
    );
    // Raw messages (paths) never reach the screen.
    assert_eq!(
        input(VoiceInputEvent::Error {
            contract_version: v.clone(),
            error: error("audio_input")
        }),
        Some(PillInput::Failed {
            reason: "Microphone problem".into()
        })
    );
    assert_eq!(
        output(AudioOutputEvent::PlaybackStarted {
            contract_version: v.clone(),
            request_id: 1,
            sample_rate: 22_050,
            duration_ms: 900
        }),
        Some(PillInput::SpeakingStarted {
            duration_ms: Some(900)
        })
    );
    assert_eq!(
        output(AudioOutputEvent::SynthesisStarted {
            contract_version: v.clone(),
            request_id: 1
        }),
        None
    );
    assert_eq!(
        output(AudioOutputEvent::PlaybackFinished {
            contract_version: v,
            request_id: 1
        }),
        Some(PillInput::SpeakingFinished)
    );
}

#[test]
fn full_access_marker_is_clear_and_does_not_require_a_wake() {
    let (mut m, t0) = model(PillConfig::default());
    assert!(m.frame(t0).is_none());
    m.set_full_access(true);
    let marker = m.frame(t0).unwrap();
    assert!(marker.full_access);
    assert_eq!(marker.state, PillState::Hidden);
    assert_eq!(marker.shape.width, 40.0);
    assert_eq!(marker.shape.height, 40.0);
    assert_eq!(marker.shape.opacity, 1.0);
    assert_eq!(m.next_wakeup(t0), None);
    let canvas = paint(&marker, 1.0, &Colors::from_tokens());
    let center = ((canvas.height / 2) * canvas.width + canvas.width / 2) as usize;
    assert_eq!(canvas.pixels[center * 4 + 3], 255);

    m.apply(PillInput::Woken, t0 + ms(100));
    let visible = m.frame(t0 + ms(400)).unwrap();
    assert!(visible.full_access);
    assert_eq!(visible.state, PillState::Listening);
    m.set_full_access(false);
    assert!(!m.frame(t0 + ms(500)).unwrap().full_access);
    m.set_enabled(false, t0 + ms(600));
    assert!(m.frame(t0 + ms(700)).is_none());
}

#[test]
fn painter_is_solid_inside_and_clear_outside_at_any_scale() {
    let (mut m, t0) = model(PillConfig::default());
    m.apply(PillInput::Woken, t0);
    let frame = m.frame(t0 + ms(1_000)).unwrap();
    let colors = Colors::from_tokens();
    for scale in [1.0, 1.25, 1.5, 2.0, 3.0] {
        let c = paint(&frame, scale, &colors);
        assert_eq!((c.width, c.height), canvas_size(scale));
        let alpha = |x: u32, y: u32| c.pixels[((y * c.width + x) * 4 + 3) as usize];
        assert_eq!(alpha(0, 0), 0, "corner is see-through");
        // Point inside the outline, between the mark and the meter: solid ink.
        let (x, y) = (
            c.width / 2 - (40.0 * scale) as u32,
            ((8.0 + 20.0) * scale) as u32,
        );
        assert_eq!(
            alpha(x, y),
            255,
            "surface is solid, no translucency (scale {scale})"
        );
        let i = ((y * c.width + x) * 4) as usize;
        assert_eq!(
            &c.pixels[i..i + 3],
            &[colors.surface.b, colors.surface.g, colors.surface.r]
        );
    }
}

#[test]
fn standard_easing_has_fixed_ends_and_rises() {
    assert!(ease_standard(0.0).abs() < 1e-4);
    assert!((ease_standard(1.0) - 1.0).abs() < 1e-4);
    let mut last = 0.0;
    for i in 1..=20 {
        let y = ease_standard(i as f32 / 20.0);
        assert!(y >= last);
        last = y;
    }
}

#[test]
fn a_guest_changes_the_colour_and_says_the_name() {
    let t0 = Instant::now();
    let config = PillConfig {
        reduced_motion: true,
        ..PillConfig::default()
    };
    let mut model = PillModel::new(config, t0);
    model.set_guest(Some("Gemma"), t0);
    assert!(model.frame(t0).is_none(), "calling a guest shows no pill");
    let _ = model.apply(PillInput::Woken, t0);
    let colors = jarvis_pill::Colors::from_tokens();
    let guest = model.frame(t0).unwrap();
    model.set_guest(None, t0);
    let own = model.frame(t0).unwrap();

    // The pill's top edge in the middle, and a plain spot below it.
    let pixel = |frame: &jarvis_pill::PillFrame, y: u32| {
        let canvas = jarvis_pill::paint(frame, 1.0, &colors);
        let at = ((y * canvas.width + canvas.width / 2) * 4) as usize;
        [2, 1, 0, 3].map(|channel| canvas.pixels[at + channel])
    };
    let solid = |c: design_tokens::Rgb| [c.r, c.g, c.b, 255];
    let edge = jarvis_pill::paint::TOP_MARGIN as u32;
    assert_eq!(pixel(&guest, edge + 1), solid(colors.guest));
    assert_eq!(pixel(&own, edge), solid(colors.border));
    assert_eq!(pixel(&guest, edge + 4), solid(colors.surface));

    let name = jarvis_pill::paint::pill_text(&guest, 1.0, &colors).unwrap();
    assert_eq!((name.text.as_str(), name.color), ("Gemma", colors.guest));
    assert_eq!(jarvis_pill::paint::pill_text(&own, 1.0, &colors), None);
    assert_eq!(
        guest.shape.width,
        own.shape.width + jarvis_pill::GUEST_WIDTH
    );
    let _ = model.apply(PillInput::Heard, t0);
    model.set_guest(Some("Gemma"), t0);
    let _ = model.apply(PillInput::SpeakingStarted { duration_ms: None }, t0);
    assert!(model.frame(t0).unwrap().shape.width <= jarvis_pill::Shape::MAX.width);
}

#[test]
fn a_guest_who_comes_or_leaves_stretches_the_open_pill() {
    let t0 = Instant::now();
    let mut model = PillModel::new(PillConfig::default(), t0);
    let _ = model.apply(PillInput::Woken, t0);
    let t1 = t0 + Duration::from_millis(400);
    let before = model.frame(t1).unwrap().shape.width;
    model.set_guest(Some("Gemma"), t1);
    assert_eq!(model.frame(t1).unwrap().shape.width, before, "no jump");
    let t2 = t1 + Duration::from_millis(250);
    let after = model.frame(t2).unwrap().shape.width;
    assert_eq!(after, before + jarvis_pill::GUEST_WIDTH);
}

#[test]
fn a_running_timer_stays_on_the_pill_and_counts_down() {
    let t0 = Instant::now();
    let mut model = PillModel::new(
        PillConfig {
            reduced_motion: true,
            ..PillConfig::default()
        },
        t0,
    );
    model.apply(
        PillInput::Countdown {
            text: Some("Timer 20:00".into()),
        },
        t0,
    );
    let frame = model.frame(t0).unwrap();
    assert_eq!(frame.state, PillState::Timer);
    assert_eq!(frame.notice.as_deref(), Some("Timer 20:00"));
    let colors = jarvis_pill::Colors::from_tokens();
    assert_eq!(
        jarvis_pill::paint::pill_notice_text(&frame, 1.0, &colors)
            .unwrap()
            .text,
        "Timer 20:00"
    );

    // A tick later with the same words keeps it visible past done_hold.
    model.tick(t0 + NOTICE_HOLD + ms(500));
    assert_eq!(model.state(), PillState::Timer);

    // A voice notice comes first, then the countdown returns after it.
    let t1 = t0 + Duration::from_secs(1);
    model.apply(
        PillInput::Notice {
            text: "Timer finished".into(),
        },
        t1,
    );
    assert_eq!(model.state(), PillState::Done);
    let t2 = t1 + NOTICE_HOLD;
    model.tick(t2);
    assert_eq!(model.state(), PillState::Timer);
    assert_eq!(
        model.frame(t2).unwrap().notice.as_deref(),
        Some("Timer 20:00")
    );

    // Updating the words replaces them.
    model.apply(
        PillInput::Countdown {
            text: Some("Timer 19:59".into()),
        },
        t2,
    );
    assert_eq!(
        model.frame(t2).unwrap().notice.as_deref(),
        Some("Timer 19:59")
    );

    // No timer means the pill hides.
    model.apply(PillInput::Countdown { text: None }, t2 + ms(100));
    model.tick(t2 + ms(500));
    assert_eq!(model.state(), PillState::Hidden);
}

#[test]
fn an_error_says_what_failed() {
    let t0 = Instant::now();
    let mut model = PillModel::new(PillConfig::default(), t0);
    let _ = model.apply(PillInput::Woken, t0);
    let _ = model.apply(
        PillInput::Failed {
            reason: "Can't speak right now".into(),
        },
        t0,
    );
    let frame = model.frame(t0 + ms(500)).unwrap();
    let colors = jarvis_pill::Colors::from_tokens();
    let words = jarvis_pill::paint::pill_text(&frame, 1.0, &colors).unwrap();
    assert_eq!(words.text, "Can't speak right now");
    assert!(words.rect[2] - words.rect[0] > 180);
}
