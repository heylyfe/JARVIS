use design_tokens::TokenSet;
use jarvis_pill::paint::{
    echo_button, hit_rects, hit_rects_at, paint_echo, paint_echo_outline, pill_hit_rects,
    visible_rects, visible_rects_at, Canvas, ECHO_PILL_HEIGHT, TOP_MARGIN,
};
use jarvis_pill::{
    paint_send_card, ButtonPresses, Colors, EchoButton, EchoConfig, EchoEvent, EchoFrame, EchoMode,
    EchoModel, EchoOutline, EchoRenderer, EchoState, SendCard, OUTLINE_THICKNESS_PX,
};
use notifications_core::{PolicyState, SystemPresence};
use settings::{
    SettingValue, ECHO_SHOW_OUTLINE, ECHO_SHOW_PILL, JARVIS_PILL_REDUCED_MOTION,
    REDUCED_MOTION_SETTING,
};
use std::collections::BTreeMap;
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;
use std::time::{Duration, Instant};

fn ms(value: u64) -> Duration {
    Duration::from_millis(value)
}

#[derive(Default)]
struct FakeRenderer {
    frames: Vec<EchoFrame>,
    hides: usize,
}

impl EchoRenderer for FakeRenderer {
    type Error = String;

    fn show(&mut self, frame: &EchoFrame) -> Result<(), Self::Error> {
        self.frames.push(frame.clone());
        Ok(())
    }

    fn hide(&mut self) -> Result<(), Self::Error> {
        self.hides += 1;
        Ok(())
    }
}

fn render(model: &mut EchoModel, renderer: &mut FakeRenderer, now: Instant) {
    model.tick(now);
    match model.frame(now) {
        Some(frame) => renderer.show(&frame).unwrap(),
        None => renderer.hide().unwrap(),
    }
}

fn apply(model: &mut EchoModel, events: &Receiver<EchoEvent>, now: Instant) {
    model.apply(events.recv().unwrap(), now);
}

#[test]
fn fake_session_covers_every_state_and_drive_outline() {
    let (session, events) = channel();
    let start = Instant::now();
    let mut model = EchoModel::new(EchoConfig::default(), start);
    let mut renderer = FakeRenderer::default();

    session
        .send(EchoEvent::Connected {
            mode: EchoMode::Drive,
        })
        .unwrap();
    apply(&mut model, &events, start);
    session.send(EchoEvent::Acting).unwrap();
    apply(&mut model, &events, start + ms(10));
    render(&mut model, &mut renderer, start + ms(310));
    let acting = renderer.frames.last().unwrap();
    assert_eq!(acting.state, EchoState::Acting);
    assert_eq!(acting.label, "Echo · acting");
    assert_eq!(acting.detail, Some("Esc Esc to stop"));
    assert_eq!(acting.outline.unwrap().thickness_px, OUTLINE_THICKNESS_PX);
    assert_eq!(acting.outline.unwrap().opacity, 1.0);

    session.send(EchoEvent::Pointing).unwrap();
    apply(&mut model, &events, start + ms(320));
    render(&mut model, &mut renderer, start + ms(320));
    let pointing = renderer.frames.last().unwrap();
    assert_eq!(pointing.label, "Echo · pointing");
    assert_eq!(pointing.detail, Some("Esc Esc to stop"));
    assert!(pointing.outline.is_none());

    session.send(EchoEvent::WaitingForYou).unwrap();
    apply(&mut model, &events, start + ms(330));
    render(&mut model, &mut renderer, start + ms(330));
    let waiting = renderer.frames.last().unwrap();
    assert_eq!(waiting.label, "Echo · waiting for you");
    assert_eq!(waiting.detail, Some("Esc Esc to stop"));
    assert!(waiting.outline.is_none());

    session.send(EchoEvent::Done).unwrap();
    apply(&mut model, &events, start + ms(340));
    render(&mut model, &mut renderer, start + ms(340));
    let done = renderer.frames.last().unwrap();
    assert_eq!(done.label, "Echo · done");
    assert!(done.outline.is_none());
    render(&mut model, &mut renderer, start + ms(540));
    assert_eq!(model.state(), EchoState::Hidden);

    session.send(EchoEvent::Acting).unwrap();
    apply(&mut model, &events, start + ms(550));
    session.send(EchoEvent::Stopped).unwrap();
    apply(&mut model, &events, start + ms(560));
    render(&mut model, &mut renderer, start + ms(560));
    let stopped = renderer.frames.last().unwrap();
    assert_eq!(stopped.label, "Echo · stopped");
    assert!(stopped.outline.is_none());
    render(&mut model, &mut renderer, start + ms(760));
    assert_eq!(model.state(), EchoState::Hidden);
    assert!(renderer.hides >= 2);
}

#[test]
fn guide_never_gets_an_outline_and_disconnect_hides_immediately() {
    let start = Instant::now();
    let mut model = EchoModel::new(EchoConfig::default(), start);
    model.apply(
        EchoEvent::Connected {
            mode: EchoMode::Guide,
        },
        start,
    );
    model.apply(EchoEvent::Acting, start);
    let frame = model.frame(start + ms(300)).unwrap();
    assert!(frame.outline.is_none());

    model.apply(
        EchoEvent::Connected {
            mode: EchoMode::Drive,
        },
        start + ms(310),
    );
    model.apply(EchoEvent::Acting, start + ms(310));
    assert!(model.frame(start + ms(600)).unwrap().outline.is_some());
    model.apply(EchoEvent::Disconnected, start + ms(610));
    assert_eq!(model.state(), EchoState::Hidden);
    assert!(model.frame(start + ms(610)).is_none());
}

#[test]
fn crash_watchdog_hides_pill_and_outline_without_more_events() {
    let start = Instant::now();
    let config = EchoConfig {
        watchdog_timeout: ms(500),
        ..EchoConfig::default()
    };
    let mut model = EchoModel::new(config, start);
    let mut renderer = FakeRenderer::default();
    model.apply(
        EchoEvent::Connected {
            mode: EchoMode::Drive,
        },
        start,
    );
    model.apply(EchoEvent::Acting, start);
    render(&mut model, &mut renderer, start + ms(300));
    assert!(renderer.frames.last().unwrap().outline.is_some());
    assert_eq!(model.next_wakeup(start + ms(300)), Some(start + ms(500)));

    render(&mut model, &mut renderer, start + ms(500));
    assert_eq!(model.state(), EchoState::Hidden);
    assert!(model.frame(start + ms(500)).is_none());
    assert_eq!(renderer.hides, 1);
    model.apply(EchoEvent::Acting, start + ms(600));
    assert_eq!(model.state(), EchoState::Hidden, "late events stay hidden");
}

#[test]
fn reduced_motion_is_instant_including_terminal_states() {
    let start = Instant::now();
    let config = EchoConfig {
        reduced_motion: true,
        ..EchoConfig::default()
    };
    let mut model = EchoModel::new(config, start);
    model.apply(
        EchoEvent::Connected {
            mode: EchoMode::Drive,
        },
        start,
    );
    model.apply(EchoEvent::Acting, start);
    let frame = model.frame(start).unwrap();
    assert_eq!(frame.opacity, 1.0);
    assert_eq!(frame.outline.unwrap().opacity, 1.0);

    model.apply(EchoEvent::Done, start + ms(1));
    assert_eq!(model.state(), EchoState::Hidden);
    assert!(model.frame(start + ms(1)).is_none());
}

#[test]
fn fullscreen_and_games_hide_both_unless_explicitly_allowed() {
    let start = Instant::now();
    let config = EchoConfig {
        reduced_motion: true,
        ..EchoConfig::default()
    };
    let mut model = EchoModel::new(config.clone(), start);
    model.apply(
        EchoEvent::Connected {
            mode: EchoMode::Drive,
        },
        start,
    );
    model.apply(EchoEvent::Acting, start);
    let mut renderer = FakeRenderer::default();
    model.set_presence(SystemPresence::Busy, PolicyState::Normal);
    render(&mut model, &mut renderer, start);
    assert!(model.frame(start).is_none());
    model.set_presence(SystemPresence::Available, PolicyState::Gaming);
    render(&mut model, &mut renderer, start);
    assert!(model.frame(start).is_none());
    assert_eq!(renderer.hides, 2);

    let mut allowed = EchoModel::new(
        EchoConfig {
            show_over_fullscreen: true,
            ..config
        },
        start,
    );
    allowed.apply(
        EchoEvent::Connected {
            mode: EchoMode::Drive,
        },
        start,
    );
    allowed.apply(EchoEvent::Acting, start);
    allowed.set_presence(SystemPresence::Busy, PolicyState::Normal);
    assert!(allowed.frame(start).is_some());
    allowed.set_presence(SystemPresence::Away, PolicyState::Normal);
    assert!(allowed.frame(start).is_none());
}

#[test]
fn echo_painters_use_solid_rose_edges_and_a_clear_center() {
    let colors = Colors::from_tokens();
    assert_eq!(
        colors.mark,
        TokenSet::embedded().palette_color("rose").unwrap()
    );
    let frame = EchoFrame {
        state: EchoState::Acting,
        label: "Echo · acting",
        detail: Some("Esc Esc to stop"),
        opacity: 1.0,
        show_pill: true,
        card: None,
        outline: Some(EchoOutline {
            opacity: 1.0,
            thickness_px: OUTLINE_THICKNESS_PX,
        }),
    };
    let outline = paint_echo_outline(&frame, 20, 10, &colors);
    let pixel = |x: u32, y: u32| {
        let index = ((y * outline.width + x) * 4) as usize;
        &outline.pixels[index..index + 4]
    };
    assert_eq!(
        pixel(0, 0),
        [colors.mark.b, colors.mark.g, colors.mark.r, 255]
    );
    assert_eq!(
        pixel(2, 5),
        [colors.mark.b, colors.mark.g, colors.mark.r, 255]
    );
    assert_eq!(pixel(3, 5), [0, 0, 0, 0]);
    assert_eq!(pixel(10, 5), [0, 0, 0, 0]);

    let pill = paint_echo(&frame, 1.0, &colors);
    assert_eq!(pill.pixels[3], 0, "outside the pill stays transparent");
    let center = ((pill.height / 2 * pill.width + pill.width / 2) * 4 + 3) as usize;
    assert_eq!(pill.pixels[center], 255, "the pill surface is solid");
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
fn settings_defaults_on_and_pill_and_outline_are_independent() {
    let empty = BTreeMap::new();
    assert_eq!(
        jarvis_pill::settings::echo_config_from_values(&empty).unwrap(),
        EchoConfig::default()
    );
    let values = BTreeMap::from([
        (ECHO_SHOW_PILL.to_string(), SettingValue::Bool(false)),
        (ECHO_SHOW_OUTLINE.to_string(), SettingValue::Bool(true)),
        (REDUCED_MOTION_SETTING.to_string(), SettingValue::Bool(true)),
        (
            JARVIS_PILL_REDUCED_MOTION.to_string(),
            SettingValue::Bool(false),
        ),
    ]);
    let config = jarvis_pill::settings::echo_config_from_values(&values).unwrap();
    assert!(!config.show_pill);
    assert!(config.show_outline);
    assert!(config.reduced_motion);
    let mut backend = FakeSettingsBackend {
        values: values.clone(),
    };
    assert_eq!(
        jarvis_pill::settings::echo_config_from_backend(&mut backend).unwrap(),
        config
    );

    let start = Instant::now();
    let mut model = EchoModel::new(config, start);
    model.apply(
        EchoEvent::Connected {
            mode: EchoMode::Drive,
        },
        start,
    );
    model.apply(EchoEvent::Acting, start);
    let frame = model.frame(start).unwrap();
    assert!(!frame.show_pill);
    assert!(frame.outline.is_some());

    let mut no_outline = EchoModel::new(
        EchoConfig {
            show_outline: false,
            reduced_motion: true,
            ..EchoConfig::default()
        },
        start,
    );
    no_outline.apply(
        EchoEvent::Connected {
            mode: EchoMode::Drive,
        },
        start,
    );
    no_outline.apply(EchoEvent::Acting, start);
    assert!(no_outline.frame(start).unwrap().outline.is_none());

    let mut disabled = EchoModel::new(
        EchoConfig {
            show_pill: false,
            show_outline: false,
            ..EchoConfig::default()
        },
        start,
    );
    disabled.apply(
        EchoEvent::Connected {
            mode: EchoMode::Drive,
        },
        start,
    );
    disabled.apply(EchoEvent::Acting, start);
    assert!(disabled.frame(start).is_none());
}

#[test]
fn the_question_after_taking_the_mouse_has_a_button_and_stays() {
    let start = Instant::now();
    let mut model = EchoModel::new(EchoConfig::default(), start);
    let mode = EchoMode::Drive;
    model.apply(EchoEvent::Connected { mode }, start);
    model.apply(EchoEvent::Acting, start);
    model.apply(EchoEvent::Paused, start + ms(100));
    for second in 1..10 {
        model.apply(EchoEvent::Heartbeat, start + ms(second * 1000));
        model.tick(start + ms(second * 1000));
    }
    let frame = model.frame(start + ms(9000)).unwrap();
    assert_eq!(frame.label, "Want me to continue?");
    assert_eq!(frame.state.button(), Some("Continue"));
    assert!(frame.outline.is_none());

    let colors = Colors::from_tokens();
    for scale in [1.0, 1.5, 2.0] {
        let canvas = paint_echo(&frame, scale, &colors);
        let [left, top, right, bottom] = echo_button(scale);
        let at = |x: i32, y: i32| {
            let i = ((y as u32 * canvas.width + x as u32) * 4) as usize;
            [canvas.pixels[i + 2], canvas.pixels[i + 1], canvas.pixels[i]]
        };
        let (mark, surface) = (colors.mark, colors.surface);
        let middle = (top + bottom) / 2;
        assert_eq!(at((left + right) / 2, middle), [mark.r, mark.g, mark.b]);
        assert_eq!(at(left - 4, middle), [surface.r, surface.g, surface.b]);
    }
    let luminance = |c: design_tokens::Rgb| {
        let part = |v: u8| {
            let v = f32::from(v) / 255.0;
            if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * part(c.r) + 0.7152 * part(c.g) + 0.0722 * part(c.b)
    };
    let ratio = (luminance(colors.mark) + 0.05) / (luminance(colors.surface) + 0.05);
    assert!(ratio >= 4.5, "the button's words are hard to read: {ratio}");
}

#[test]
fn freeze_shows_stopped_and_actions_frozen_until_resumed() {
    let start = Instant::now();
    let mut model = EchoModel::new(EchoConfig::default(), start);
    model.apply(
        EchoEvent::Connected {
            mode: EchoMode::Drive,
        },
        start,
    );
    model.apply(EchoEvent::Acting, start + ms(10));
    let acting = model.frame(start + ms(20)).unwrap();
    assert_eq!(acting.state.button(), Some("Freeze"));
    assert_eq!(acting.state.button_action(), Some(EchoButton::Freeze));

    model.apply(EchoEvent::Frozen, start + ms(30));
    // Heartbeats keep the frozen pill up past the watchdog timeout.
    for second in 1..=5 {
        let at = start + ms(30 + second * 500);
        model.apply(EchoEvent::Heartbeat, at);
        model.tick(at);
        let frame = model.frame(at).expect("frozen pill stays up");
        assert_eq!(frame.state, EchoState::Frozen);
        assert_eq!(frame.label, "Echo · stopped");
        assert!(
            frame.detail.unwrap().contains("Actions frozen"),
            "frozen note is shown"
        );
        assert_eq!(frame.state.button(), Some("Resume"));
        assert_eq!(frame.state.button_action(), Some(EchoButton::Resume));
    }

    model.apply(EchoEvent::Resumed, start + ms(3_500));
    assert_eq!(model.state(), EchoState::Hidden);
    model.apply(EchoEvent::Acting, start + ms(3_530));
    assert_eq!(model.state(), EchoState::Acting);
    assert_eq!(model.state().button(), Some("Freeze"));
}


fn covered(rects: &[[i32; 4]], x: i32, y: i32) -> bool {
    rects.iter().any(|[left, top, right, bottom]| {
        (*left..*right).contains(&x) && (*top..*bottom).contains(&y)
    })
}

/// Every rectangle must be inside the canvas and the rectangles must cover
/// exactly the pixels with alpha above zero.
fn check_rects_exact(canvas: &Canvas, rects: &[[i32; 4]], label: &str) {
    let width = canvas.width as i32;
    let height = canvas.height as i32;
    for &[left, top, right, bottom] in rects {
        assert!(
            left >= 0 && top >= 0 && left < right && top < bottom && right <= width && bottom <= height,
            "{label}: bad rect {left},{top},{right},{bottom} in {width}x{height}"
        );
    }
    for y in 0..height {
        for x in 0..width {
            let index = ((y as u32 * canvas.width + x as u32) * 4 + 3) as usize;
            let visible = canvas.pixels[index] != 0;
            assert_eq!(
                covered(rects, x, y),
                visible,
                "{label}: pixel {x},{y} alpha {} disagrees with rects",
                canvas.pixels[index]
            );
        }
    }
}

#[test]
fn echo_hit_rects_keep_the_transparent_margin_click_through() {
    let start = Instant::now();
    let mut model = EchoModel::new(EchoConfig::default(), start);
    let mode = EchoMode::Drive;
    model.apply(EchoEvent::Connected { mode }, start);
    model.apply(EchoEvent::Acting, start);
    model.apply(EchoEvent::Paused, start + ms(100));
    for second in 1..10 {
        model.apply(EchoEvent::Heartbeat, start + ms(second * 1000));
        model.tick(start + ms(second * 1000));
    }
    let frame = model.frame(start + ms(9000)).expect("paused frame");
    assert_eq!(frame.state.button(), Some("Continue"));
    let colors = Colors::from_tokens();

    for scale in [1.0, 1.5, 2.0] {
        let canvas = paint_echo(&frame, scale, &colors);
        let button = echo_button(scale);
        let rects = hit_rects(&canvas, &[button]);
        let label = format!("echo pill at {scale}x");
        check_rects_exact(&canvas, &rects, &label);

        let width = canvas.width as i32;
        let height = canvas.height as i32;
        for (x, y) in [(0, 0), (width - 1, 0), (0, height - 1), (width - 1, height - 1)] {
            assert!(!covered(&rects, x, y), "{label}: margin pixel {x},{y} catches clicks");
        }
        let middle_y = ((TOP_MARGIN + ECHO_PILL_HEIGHT / 2.0) * scale).round() as i32;
        assert!(covered(&rects, width / 2, middle_y), "{label}: pill surface is not clickable");
        for (x, y) in [
            (button[0], button[1]),
            (button[2] - 1, button[1]),
            (button[0], button[3] - 1),
            (button[2] - 1, button[3] - 1),
            ((button[0] + button[2]) / 2, (button[1] + button[3]) / 2),
        ] {
            assert!(covered(&rects, x, y), "{label}: button pixel {x},{y} is not clickable");
        }
        assert!(rects.len() <= 400, "{label}: {} rects is too many", rects.len());
    }

    // A faint frame is still visible and clickable; an invisible one is not.
    let mut dim = frame.clone();
    dim.opacity = 0.05;
    let canvas = paint_echo(&dim, 1.0, &colors);
    let rects = visible_rects(&canvas);
    assert!(!rects.is_empty(), "dim pill has no visible pixels");
    assert!(covered(&rects, canvas.width as i32 / 2, 36));
    dim.opacity = 0.0;
    let canvas = paint_echo(&dim, 1.0, &colors);
    assert!(visible_rects(&canvas).is_empty(), "invisible pill catches clicks");
}

#[test]
fn send_card_hit_rects_cover_the_card_and_buttons_but_not_the_margin() {
    let colors = Colors::from_tokens();
    let card = SendCard {
        id: 1,
        rows: vec![("To", "@bob".into()), ("In", "Discord".into())],
        text: "Hello there, this is a short message.".into(),
        notes: vec!["Check the window."],
    };
    for scale in [1.0, 1.5, 2.0] {
        let measure = |text: &str, height: f32, width: i32| {
            let letters = (width as f32 / (7.0 * scale)).max(1.0) as usize;
            let lines: usize = text
                .split('\n')
                .map(|line| line.chars().count().div_ceil(letters).max(1))
                .sum();
            (lines as f32 * height * 1.4 * scale).ceil() as i32
        };
        let layout = card.layout(scale, 1000, &colors, measure);
        let canvas = paint_send_card(&layout, scale, &colors);
        let rects = hit_rects(&canvas, &layout.buttons);
        let label = format!("send card at {scale}x");
        check_rects_exact(&canvas, &rects, &label);

        let width = canvas.width as i32;
        let height = canvas.height as i32;
        for (x, y) in [(0, 0), (width - 1, 0), (0, height - 1), (width - 1, height - 1)] {
            assert!(!covered(&rects, x, y), "{label}: margin pixel {x},{y} catches clicks");
        }
        let sheet = layout.sheet;
        assert!(covered(&rects, (sheet[0] + sheet[2]) / 2, (sheet[1] + sheet[3]) / 2));
        for button in layout.buttons {
            for (x, y) in [
                (button[0], button[1]),
                (button[2] - 1, button[1]),
                (button[0], button[3] - 1),
                (button[2] - 1, button[3] - 1),
                ((button[0] + button[2]) / 2, (button[1] + button[3]) / 2),
            ] {
                assert!(covered(&rects, x, y), "{label}: button pixel {x},{y} is not clickable");
            }
        }
    }
}

#[test]
fn visible_rects_merge_adjacent_rows_and_skip_gaps() {
    let mut pixels = vec![0u8; 6 * 4 * 4];
    let mut set = |x: usize, y: usize| {
        pixels[(y * 6 + x) * 4 + 3] = 255;
    };
    for x in 1..3 {
        set(x, 1);
        set(x, 2);
    }
    for x in 2..6 {
        set(x, 3);
    }
    let canvas = Canvas { width: 6, height: 4, pixels };
    assert_eq!(visible_rects(&canvas), vec![[1, 1, 3, 3], [2, 3, 6, 4]]);
    let hit = hit_rects(&canvas, &[[4, 0, 6, 2]]);
    assert!(hit.contains(&[4, 0, 6, 2]));
    assert_eq!(hit.len(), 3);

    let mut pixels = vec![0u8; 7 * 2 * 4];
    for y in 0..2 {
        for x in [1usize, 4, 5] {
            pixels[(y * 7 + x) * 4 + 3] = 128;
        }
    }
    let canvas = Canvas { width: 7, height: 2, pixels };
    assert_eq!(
        visible_rects(&canvas),
        vec![[1, 0, 2, 2], [4, 0, 6, 2]]
    );
}

#[test]
fn empty_hidden_or_faint_pills_catch_no_clicks_through_buttons() {
    let button = [[4, 0, 6, 2]];
    let empty = Canvas {
        width: 0,
        height: 0,
        pixels: Vec::new(),
    };
    assert!(hit_rects(&empty, &button).is_empty());
    assert!(hit_rects_at(&empty, &button, 1.0).is_empty());
    let clear = Canvas {
        width: 6,
        height: 4,
        pixels: vec![0; 6 * 4 * 4],
    };
    assert!(hit_rects(&clear, &button).is_empty(), "empty canvas with button rects");

    let mut pixels = vec![0u8; 6 * 4 * 4];
    for x in 1..3 {
        pixels[(1 * 6 + x) * 4 + 3] = 255;
    }
    let canvas = Canvas {
        width: 6,
        height: 4,
        pixels,
    };
    assert!(
        pill_hit_rects(false, &canvas, &button, 1.0).is_empty(),
        "a hidden pill catches no clicks"
    );
    let clipped = pill_hit_rects(true, &canvas, &[[-4, -4, 2, 2], [4, 0, 9, 9]], 1.0);
    assert!(clipped.contains(&[0, 0, 2, 2]));
    assert!(clipped.contains(&[4, 0, 6, 4]));
    assert!(
        clipped
            .iter()
            .all(|[left, top, right, bottom]| *left >= 0
                && *top >= 0
                && *right <= 6
                && *bottom <= 4
                && left < right
                && top < bottom),
        "button rects stay inside the canvas: {clipped:?}"
    );
    assert_eq!(
        hit_rects_at(&canvas, &[[6, 0, 9, 2]], 1.0),
        visible_rects(&canvas),
        "a button outside the canvas is dropped"
    );

    // Alpha 255 times 0.001 rounds to 0, as finish_echo_pixels does; 0.003
    // keeps one alpha step, so it is still visible and clickable.
    assert!(visible_rects_at(&canvas, 0.001).is_empty());
    assert!(hit_rects_at(&canvas, &[[4, 0, 6, 2]], 0.001).is_empty());
    assert!(!visible_rects_at(&canvas, 0.003).is_empty());
    assert!(hit_rects_at(&canvas, &[[4, 0, 6, 2]], 0.003).contains(&[4, 0, 6, 2]));
}

#[test]
fn a_button_press_needs_the_same_button_from_mouse_down_to_mouse_up() {
    let rect = [100, 20, 192, 52];
    let keys = |key: &str| vec![key.to_string()];
    let mut clicks = ButtonPresses::default();

    // A redraw with the same buttons keeps a press that is under way.
    clicks.set_buttons(&[rect], &keys("Paused:GoOn"));
    clicks.mouse_down(120, 30, false);
    clicks.set_buttons(&[rect], &keys("Paused:GoOn"));
    clicks.mouse_up(120, 30, false);
    assert_eq!(clicks.take_pressed(), Some(0));
    assert_eq!(clicks.take_pressed(), None);

    // A different button at the same place cancels the held press.
    clicks.mouse_down(120, 30, false);
    clicks.set_buttons(&[rect], &keys("Frozen:Resume"));
    clicks.mouse_up(120, 30, false);
    assert_eq!(clicks.take_pressed(), None, "stale press fired the new button");
    clicks.mouse_down(120, 30, false);
    clicks.mouse_up(120, 30, false);
    assert_eq!(clicks.take_pressed(), Some(0), "the new button works normally");

    // A button that leaves mid-click cannot fire when it comes back.
    clicks.mouse_down(120, 30, false);
    clicks.set_buttons(&[], &[]);
    clicks.mouse_up(120, 30, false);
    clicks.set_buttons(&[rect], &keys("Paused:GoOn"));
    clicks.mouse_up(120, 30, false);
    assert_eq!(clicks.take_pressed(), None);

    // Presses outside the button, or carried by Echo's own input, do not count.
    clicks.mouse_down(10, 10, false);
    clicks.mouse_up(120, 30, false);
    assert_eq!(clicks.take_pressed(), None);
    clicks.mouse_down(120, 30, true);
    clicks.mouse_up(120, 30, false);
    assert_eq!(clicks.take_pressed(), None);
    clicks.mouse_down(120, 30, false);
    clicks.mouse_up(120, 30, true);
    assert_eq!(clicks.take_pressed(), None);

    // A change after the release clears a press that was not read yet, and
    // clear() drops a held press as well.
    clicks.mouse_down(120, 30, false);
    clicks.mouse_up(120, 30, false);
    clicks.set_buttons(&[rect], &keys("Frozen:Resume"));
    assert_eq!(clicks.take_pressed(), None);
    clicks.mouse_down(120, 30, false);
    clicks.clear();
    clicks.set_buttons(&[rect], &keys("Frozen:Resume"));
    clicks.mouse_up(120, 30, false);
    assert_eq!(clicks.take_pressed(), None);
}

#[test]
fn button_names_change_with_the_button_even_at_the_same_rectangle() {
    let frame = |state| EchoFrame {
        state,
        label: state.label(),
        detail: None,
        opacity: 1.0,
        show_pill: true,
        card: None,
        outline: None,
    };
    assert_eq!(frame(EchoState::Paused).button_keys(), vec!["Paused:GoOn"]);
    assert_eq!(frame(EchoState::Frozen).button_keys(), vec!["Frozen:Resume"]);
    assert!(frame(EchoState::Done).button_keys().is_empty());

    let card = |id| SendCard {
        id,
        ..SendCard::default()
    };
    let mut with_card = frame(EchoState::Sending);
    with_card.card = Some(Arc::new(card(7)));
    assert_eq!(
        with_card.button_keys(),
        vec!["send:7:0", "send:7:1"],
        "the card id and button order name each button"
    );
    with_card.card = Some(Arc::new(card(8)));
    assert_eq!(with_card.button_keys(), vec!["send:8:0", "send:8:1"]);
}
