use design_tokens::{Rgb, TokenSet};

#[test]
fn black_and_white_have_maximum_contrast() {
    let black = Rgb::from_hex("#000000").unwrap();
    let white = Rgb::from_hex("#FFFFFF").unwrap();
    assert!((black.contrast_ratio(&white) - 21.0).abs() < 1e-9);
    assert!((white.contrast_ratio(&white) - 1.0).abs() < 1e-9);
}

#[test]
fn known_palette_pair_matches_wcag_formula() {
    let cobalt = Rgb::from_hex("#1845F5").unwrap();
    let paper = Rgb::from_hex("#F5F5F2").unwrap();
    let ratio = cobalt.contrast_ratio(&paper);
    assert!((ratio - 5.99).abs() < 0.01, "unexpected ratio {ratio}");
}

#[test]
fn every_declared_pair_meets_its_wcag_minimum() {
    let tokens = TokenSet::embedded();
    let pairs = tokens.contrast_pairs().expect("all pairs resolve");
    assert!(pairs.len() >= 30, "expected broad pair coverage");
    for pair in &pairs {
        let ratio = pair.foreground.contrast_ratio(&pair.background);
        assert!(
            ratio >= pair.min_ratio,
            "{} / {}: {:.2}:1 is below required {:.2}:1 ({})",
            pair.foreground.to_hex(),
            pair.background.to_hex(),
            ratio,
            pair.min_ratio,
            pair.usage
        );
    }
}

#[test]
fn body_text_pairs_meet_wcag_aa_normal_text() {
    let tokens = TokenSet::embedded();
    for pair in tokens.contrast_pairs().unwrap() {
        if pair.min_ratio >= 4.5 {
            let ratio = pair.foreground.contrast_ratio(&pair.background);
            assert!(
                ratio >= 4.5,
                "AA normal-text failure: {} on {} = {:.2}:1 ({})",
                pair.foreground.to_hex(),
                pair.background.to_hex(),
                ratio,
                pair.usage
            );
        }
    }
}

#[test]
fn high_contrast_theme_meets_wcag_aaa() {
    let tokens = TokenSet::embedded();
    let pairs: Vec<_> = tokens
        .contrast_pairs()
        .unwrap()
        .into_iter()
        .filter(|p| p.theme.as_deref() == Some("high-contrast"))
        .collect();
    assert!(!pairs.is_empty(), "high-contrast theme declares no pairs");
    for pair in &pairs {
        assert!(
            pair.min_ratio >= 7.0,
            "high-contrast pair below AAA: {}",
            pair.usage
        );
        let ratio = pair.foreground.contrast_ratio(&pair.background);
        assert!(
            ratio >= 7.0,
            "AAA failure: {} on {} = {:.2}:1 ({})",
            pair.foreground.to_hex(),
            pair.background.to_hex(),
            ratio,
            pair.usage
        );
    }
}

#[test]
fn focus_indicators_meet_wcag_non_text_contrast() {
    let tokens = TokenSet::embedded();
    for theme in tokens.theme_names() {
        let ring = tokens.theme_color(theme, "focusRing").unwrap();
        let background = tokens.theme_color(theme, "background").unwrap();
        let ratio = ring.contrast_ratio(&background);
        assert!(
            ratio >= 3.0,
            "focus ring on {theme} background is {:.2}:1, below 3:1",
            ratio
        );
    }
}
