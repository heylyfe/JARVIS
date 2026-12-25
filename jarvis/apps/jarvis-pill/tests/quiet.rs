use jarvis_pill::{paint, Colors, PillConfig, PillInput, PillModel};

#[test]
fn quiet_hours_dims_the_pill_without_changing_its_state() {
    let t0 = std::time::Instant::now();
    let mut m = PillModel::new(
        PillConfig {
            reduced_motion: true,
            ..PillConfig::default()
        },
        t0,
    );
    m.apply(PillInput::Woken, t0);
    let normal = m.frame(t0).unwrap();
    assert!(!normal.dimmed);
    m.set_dimmed(true);
    let dimmed = m.frame(t0).unwrap();
    assert!(dimmed.dimmed);
    assert_eq!(dimmed.state, normal.state, "the state does not change");
    assert_eq!(dimmed.shape.width, normal.shape.width);
    let colors = Colors::from_tokens();
    let normal_canvas = paint(&normal, 1.0, &colors);
    let dimmed_canvas = paint(&dimmed, 1.0, &colors);
    let alpha_sum = |canvas: &jarvis_pill::Canvas| -> u64 {
        canvas.pixels.chunks(4).map(|pixel| u64::from(pixel[3])).sum()
    };
    let normal_alpha = alpha_sum(&normal_canvas);
    let dimmed_alpha = alpha_sum(&dimmed_canvas);
    assert!(normal_alpha > 0);
    assert!(dimmed_alpha < normal_alpha, "dimmed pill is less opaque");
    assert!(dimmed_alpha * 3 < normal_alpha * 2, "dimming is clearly visible");
    m.set_dimmed(false);
    assert!(!m.frame(t0).unwrap().dimmed, "dimming turns off again");
}
