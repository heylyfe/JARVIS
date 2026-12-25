use design_tokens::ui::{
    card_layout, chip_colors, colorref, empty_state_layout, fonts, kbd_colors, kbd_width,
    meter_fill_color, meter_label, meter_layout, meter_layout_dpi, motion, palette_row_layout_dpi,
    placeholder_layout_dpi, saved_theme, scale_rect, shiori_layout, tab_layout_dpi,
    table_row_layout_dpi, ChipTone, Metrics, Rect, UiTheme, THEME_NAMES,
};
use design_tokens::{Rgb, TokenSet};

#[test]
fn every_theme_resolves_without_fallback_ink() {
    for name in THEME_NAMES {
        let theme = UiTheme::named(name);
        assert_eq!(theme.name, name);
        assert_ne!(
            theme.text, theme.background,
            "{name}: text equals background"
        );
    }
}

#[test]
fn filled_buttons_are_readable_in_every_theme() {
    for name in THEME_NAMES {
        let t = UiTheme::named(name);
        let min = if name == "high-contrast" { 7.0 } else { 4.5 };
        let ratio = t.accent_text.contrast_ratio(&t.accent_fill);
        assert!(ratio >= min, "{name}: button text {ratio:.2}:1 < {min}:1");
    }
}

#[test]
fn text_is_readable_on_raised_surfaces_and_focus_is_visible() {
    for name in THEME_NAMES {
        let t = UiTheme::named(name);
        for (bg, label) in [(t.surface_raised, "raised"), (t.surface, "surface")] {
            assert!(t.text.contrast_ratio(&bg) >= 4.5, "{name}: text on {label}");
            assert!(
                t.text_muted.contrast_ratio(&bg) >= 4.5,
                "{name}: muted on {label}"
            );
            assert!(
                t.focus_ring.contrast_ratio(&bg) >= 3.0,
                "{name}: focus on {label}"
            );
            assert!(
                t.danger.contrast_ratio(&bg) >= 4.5,
                "{name}: danger on {label}"
            );
        }
    }
}

#[test]
fn unknown_theme_is_dark() {
    assert_eq!(UiTheme::named("sepia"), UiTheme::dark());
}

#[test]
fn metrics_come_from_tokens_and_sit_on_the_4px_grid() {
    let m = Metrics::standard();
    assert_eq!((m.window_padding, m.gap, m.control_height), (16, 8, 32));
    assert_eq!((m.radius, m.radius_large), (12, 20));
    for v in [
        m.window_padding,
        m.gap,
        m.control_height,
        m.radius,
        m.radius_large,
        m.icon,
    ] {
        assert_eq!(v % 4, 0, "{v} is off the 4 px grid");
    }
    assert!(m.focus_width >= 2);
    assert_eq!(Metrics::scale(16, 144), 24);
    assert_eq!(Metrics::scale(16, 0), 16);
}

#[test]
fn colorref_is_bgr() {
    assert_eq!(
        colorref(Rgb {
            r: 0x11,
            g: 0x22,
            b: 0x33
        }),
        0x0033_2211
    );
    assert!(!fonts::UI.is_empty() && !fonts::MONO.is_empty());
}

#[test]
fn shiori_never_covers_the_label() {
    use design_tokens::ui::{shiori_layout, Rect};
    for dpi in [96, 120, 144, 192] {
        for width in (24..=400).step_by(7) {
            for text_width in (0..=420).step_by(5) {
                let item = Rect {
                    left: 10,
                    top: 5,
                    right: 10 + width,
                    bottom: 5 + 32 * dpi as i32 / 96,
                };
                let text_height = 18 * dpi as i32 / 96;
                let layout = shiori_layout(item, text_width, text_height, dpi);
                let full = Rect {
                    left: layout.text.left,
                    top: layout.text.top,
                    right: layout.text.left + text_width,
                    bottom: layout.text.top + text_height,
                };
                if let Some(ribbon) = layout.ribbon {
                    assert!(
                        !ribbon.intersects(&full),
                        "dpi {dpi} width {width} text {text_width}"
                    );
                    assert!(ribbon.left >= item.left && ribbon.right <= item.right);
                }
            }
        }
    }
}

#[test]
fn shiori_is_kept_when_there_is_room() {
    use design_tokens::ui::{shiori_layout, Rect};
    let item = Rect {
        left: 0,
        top: 0,
        right: 180,
        bottom: 32,
    };
    let layout = shiori_layout(item, 70, 18, 96);
    assert!(layout.ribbon.is_some());
    assert_eq!(layout.text.left, 55, "label stays centred");
    let narrow = Rect {
        left: 0,
        top: 0,
        right: 80,
        bottom: 32,
    };
    assert!(shiori_layout(narrow, 70, 18, 96).ribbon.is_none());
}

#[test]
fn motion_durations_match_the_json_tokens() {
    let tokens = TokenSet::embedded();
    let motion_tokens = &tokens.root()["motion"];
    let read = |block: &serde_json::Value, name: &str| {
        block[name]
            .as_str()
            .unwrap()
            .strip_suffix("ms")
            .unwrap()
            .parse::<u64>()
            .unwrap()
    };
    let normal = motion::durations_for(false);
    assert_eq!(normal.fast, read(&motion_tokens["duration"], "fast"));
    assert_eq!(normal.normal, read(&motion_tokens["duration"], "normal"));
    assert_eq!(normal.slow, read(&motion_tokens["duration"], "slow"));
    assert_eq!((normal.fast, normal.normal, normal.slow), (100, 200, 300));
    assert_eq!(
        motion::durations(),
        motion::durations_for(motion::reduced_motion())
    );

    let reduced = motion::durations_for(true);
    assert_eq!(
        reduced.fast,
        read(&motion_tokens["reducedMotion"]["duration"], "fast")
    );
    assert_eq!(
        reduced.normal,
        read(&motion_tokens["reducedMotion"]["duration"], "normal")
    );
    assert_eq!(
        reduced.slow,
        read(&motion_tokens["reducedMotion"]["duration"], "slow")
    );
    assert_eq!((reduced.fast, reduced.normal, reduced.slow), (0, 0, 0));
}

#[test]
fn standard_easing_has_exact_endpoints_and_is_monotonic() {
    assert_eq!(motion::ease_standard(0.0), 0.0);
    assert_eq!(motion::ease_standard(1.0), 1.0);
    assert_eq!(motion::ease_standard(-1.0), 0.0);
    assert_eq!(motion::ease_standard(2.0), 1.0);
    let mut previous = 0.0;
    for step in 0..=1000 {
        let value = motion::ease_standard(step as f64 / 1000.0);
        assert!((0.0..=1.0).contains(&value));
        assert!(value >= previous, "easing decreased at step {step}");
        previous = value;
    }
    assert_eq!(previous, 1.0);
}

#[test]
fn reduced_motion_zeroes_durations_and_shake() {
    let durations = motion::durations_for(true);
    assert_eq!(
        (durations.fast, durations.normal, durations.slow),
        (0, 0, 0)
    );
    for dpi in [96, 144, 192] {
        for elapsed in [-1.0, 0.0, 70.0, 140.0, 279.0, 280.0, 500.0] {
            assert_eq!(motion::shake_offset_px_for(elapsed, dpi, true), 0);
        }
    }
}

#[test]
fn wrong_input_shake_is_single_finite_and_dpi_scaled() {
    for dpi in [96, 144, 192] {
        let amplitude = Metrics::scale(4, dpi);
        assert_eq!(motion::shake_offset_px_for(0.0, dpi, false), 0);
        assert_eq!(motion::shake_offset_px_for(280.0, dpi, false), 0);
        assert_eq!(motion::shake_offset_px_for(350.0, dpi, false), 0);
        assert_eq!(motion::shake_offset_px_for(70.0, dpi, false), amplitude);
        assert_eq!(motion::shake_offset_px_for(210.0, dpi, false), -amplitude);
        for elapsed in 0..280 {
            let offset = motion::shake_offset_px_for(elapsed as f64, dpi, false);
            assert!(offset.abs() <= amplitude);
        }
    }
}

#[test]
fn meter_counts_segments_and_switches_to_rose_at_ninety_percent() {
    let rect = Rect {
        left: 0,
        top: 0,
        right: 320,
        bottom: 32,
    };
    let layout = meter_layout(rect, 3.1, 4.0, 4);
    assert_eq!(layout.segments.len(), 4);
    assert_eq!(layout.filled, 3);
    assert!(!layout.warning);
    assert_eq!(meter_label(3.1, 4.0), "3.1 / 4.0 GiB");
    assert_eq!(
        meter_fill_color(UiTheme::light(), layout.warning),
        UiTheme::light().accent_fill
    );

    let warning = meter_layout(rect, 3.6, 4.0, 4);
    assert!(warning.warning);
    assert_eq!(warning.filled, 3);
    assert_eq!(
        meter_fill_color(UiTheme::light(), warning.warning),
        TokenSet::embedded().palette_color("rose").unwrap()
    );
    assert!(!meter_layout(rect, 3.59, 4.0, 4).warning);
    assert_eq!(meter_layout(rect, 4.0, 4.0, 4).filled, 4);
    assert_eq!(meter_layout(rect, 1.0, 0.0, 4).filled, 0);
    assert!(meter_layout(rect, 1.0, 4.0, 0).segments.is_empty());
}

#[test]
fn palette_shiori_never_intersects_text_or_keycaps() {
    for dpi in [96, 144, 192] {
        let row = scale_rect(
            Rect {
                left: 0,
                top: 0,
                right: 360,
                bottom: 32,
            },
            dpi,
        );
        for text_width in [24, 80, 160, 280] {
            let layout = palette_row_layout_dpi(
                row,
                Metrics::scale(text_width, dpi),
                &["Ctrl", "Shift", "N"],
                dpi,
            );
            assert_eq!(layout.keycaps.len(), 3);
            if let Some(ribbon) = layout.shiori {
                assert!(!ribbon.intersects(&layout.text), "dpi {dpi}");
                assert_eq!(ribbon.left, row.left + Metrics::scale(12, dpi));
                assert_eq!(ribbon.right - ribbon.left, Metrics::scale(4, dpi));
                assert_eq!(ribbon.bottom - ribbon.top, Metrics::scale(12, dpi));
                for key in &layout.keycaps {
                    assert!(!ribbon.intersects(key), "dpi {dpi}");
                }
            }
            for pair in layout.keycaps.windows(2) {
                assert!(pair[0].right <= pair[1].left);
            }
        }
        let selected = palette_row_layout_dpi(row, Metrics::scale(80, dpi), &["Ctrl", "N"], dpi);
        assert!(selected.shiori.is_some());
    }
}

#[test]
fn tab_shiori_never_intersects_the_active_label() {
    let labels = ["All", "Notes", "Archive"];
    let widths = [96, 110, 120];
    for dpi in [96, 144, 192] {
        let rect = scale_rect(
            Rect {
                left: 0,
                top: 0,
                right: 326,
                bottom: 32,
            },
            dpi,
        );
        let tabs = tab_layout_dpi(rect, &labels, &widths, dpi);
        assert_eq!(tabs.len(), labels.len());
        for tab in tabs {
            let text_width = Metrics::scale(48, dpi);
            let text_height = Metrics::scale(20, dpi);
            let selection = shiori_layout(tab, text_width, text_height, dpi);
            let full_text = Rect {
                left: selection.text.left,
                top: selection.text.top,
                right: selection.text.left + text_width,
                bottom: selection.text.top + text_height,
            };
            if let Some(ribbon) = selection.ribbon {
                assert!(!ribbon.intersects(&selection.text));
                assert!(!ribbon.intersects(&full_text));
                assert_eq!(ribbon.left, tab.left + Metrics::scale(12, dpi));
                assert_eq!(ribbon.right - ribbon.left, Metrics::scale(4, dpi));
                assert_eq!(ribbon.bottom - ribbon.top, Metrics::scale(12, dpi));
            }
        }
    }
}

#[test]
fn every_component_layout_scales_at_96_144_and_192_dpi() {
    for dpi in [96, 144, 192] {
        let scale = |value| Metrics::scale(value, dpi);
        let card_rect = scale_rect(
            Rect {
                left: 0,
                top: 0,
                right: 320,
                bottom: 112,
            },
            dpi,
        );
        let card = card_layout(card_rect, dpi);
        assert_eq!(card.title.left, scale(16));
        assert_eq!(card.title.top, scale(16));
        assert_eq!(card.title.bottom - card.title.top, scale(16));
        assert_eq!(card.value.bottom - card.value.top, scale(28));

        let empty = empty_state_layout(
            scale_rect(
                Rect {
                    left: 0,
                    top: 0,
                    right: 320,
                    bottom: 170,
                },
                dpi,
            ),
            dpi,
        );
        assert_eq!(empty.icon.right - empty.icon.left, scale(32));
        assert_eq!(empty.icon.bottom - empty.icon.top, scale(32));
        assert_eq!(empty.button.bottom - empty.button.top, scale(32));

        let meter_rect = scale_rect(
            Rect {
                left: 0,
                top: 0,
                right: 320,
                bottom: 32,
            },
            dpi,
        );
        let meter = meter_layout_dpi(meter_rect, 3.1, 4.0, 4, dpi);
        assert_eq!(meter.segments.len(), 4);
        assert_eq!(meter.label.bottom - meter.label.top, scale(16));
        for segment in &meter.segments {
            assert_eq!(segment.bottom - segment.top, scale(8));
        }
        assert_eq!(meter.segments.last().unwrap().right, meter_rect.right);

        let row = scale_rect(
            Rect {
                left: 0,
                top: 0,
                right: 360,
                bottom: 32,
            },
            dpi,
        );
        let palette = palette_row_layout_dpi(row, scale(80), &["Ctrl", "N"], dpi);
        assert_eq!(palette.keycaps.len(), 2);
        assert_eq!(
            palette.keycaps[0].bottom - palette.keycaps[0].top,
            scale(20)
        );
        assert_eq!(palette.keycaps.last().unwrap().right, row.right - scale(8));
        assert_eq!(kbd_width("Ctrl", dpi), scale(44));

        let tabs = tab_layout_dpi(
            scale_rect(
                Rect {
                    left: 0,
                    top: 0,
                    right: 232,
                    bottom: 32,
                },
                dpi,
            ),
            &["All", "Notes", "Archive"],
            &[64, 80, 88],
            dpi,
        );
        for (tab, width) in tabs.iter().zip([64, 80, 88]) {
            assert_eq!(tab.right - tab.left, scale(width));
            assert_eq!(tab.bottom - tab.top, scale(32));
        }

        let table_rect = scale_rect(
            Rect {
                left: 0,
                top: 0,
                right: 360,
                bottom: 96,
            },
            dpi,
        );
        let table = table_row_layout_dpi(table_rect, 1, 80, 60, dpi);
        assert_eq!(table.row.bottom - table.row.top, scale(32));
        assert_eq!(table.divider.bottom - table.divider.top, scale(1).max(1));
        assert_eq!(table.value.right, table.row.right - scale(8));

        let bars = placeholder_layout_dpi(
            scale_rect(
                Rect {
                    left: 0,
                    top: 0,
                    right: 320,
                    bottom: 48,
                },
                dpi,
            ),
            3,
            dpi,
        );
        assert_eq!(bars.len(), 3);
        for bar in &bars {
            assert_eq!(bar.bottom - bar.top, scale(8));
        }
        assert_eq!(bars[1].top - bars[0].top, scale(16));
    }
}

#[test]
fn chip_and_keycap_text_contrast_passes_in_every_theme() {
    let tokens = TokenSet::embedded();
    let ink = tokens.palette_color("ink").unwrap();
    for name in THEME_NAMES {
        let theme = UiTheme::named(name);
        let text_minimum = if name == "high-contrast" { 7.0 } else { 4.5 };
        let focus_minimum = if name == "high-contrast" { 7.0 } else { 3.0 };
        for tone in [ChipTone::Sakura, ChipTone::Sky, ChipTone::Mint] {
            let on = chip_colors(theme, true, tone);
            let fill = on.fill.expect("enabled chips have a pastel fill");
            assert_eq!(on.text, ink);
            let ratio = on.text.contrast_ratio(&fill);
            assert!(ratio >= text_minimum, "{name} chip text: {ratio:.2}:1");

            let off = chip_colors(theme, false, tone);
            assert_eq!(off.fill, None);
            for background in [theme.background, theme.surface, theme.surface_raised] {
                let ratio = off.text.contrast_ratio(&background);
                assert!(ratio >= text_minimum, "{name} off chip text: {ratio:.2}:1");
            }
        }
        let focus = theme.focus_ring.contrast_ratio(&theme.background);
        assert!(focus >= focus_minimum, "{name} chip focus: {focus:.2}:1");

        let kbd = kbd_colors(theme);
        let ratio = kbd.foreground.contrast_ratio(&kbd.background);
        assert!(ratio >= text_minimum, "{name} keycap text: {ratio:.2}:1");
    }
}

#[test]
fn saved_theme_follows_windows_unless_a_theme_was_chosen() {
    let file = |value: &str| {
        format!(
            r#"{{"version":2,"values":{{"appearance.theme":{{"type":"string","value":"{value}"}}}}}}"#
        )
    };
    assert_eq!(saved_theme(&file("light")), Some("light"));
    assert_eq!(saved_theme(&file("system")), None);
    assert_eq!(saved_theme("{}"), None);
    assert_eq!(saved_theme("not json"), None);
}

#[test]
fn ascii_art_fits_its_space_or_stays_out() {
    use design_tokens::ui::art::{art_colors, CAT, ENVELOPE, PICTURE, RECORD};
    for art in [ENVELOPE, PICTURE, RECORD, CAT] {
        let rest = art.layers(None);
        assert_eq!(art.layers(Some(art.steps() - 1)), rest);
        assert_eq!(art.layers(Some(art.steps())), art.layers(Some(0)));
        for step in 0..art.steps() {
            let (ink, rose) = art.layers(Some(step));
            assert!(ink.is_ascii() && rose.is_ascii());
            assert_eq!(ink.lines().count() as i32, art.size().1);
            assert_eq!(rose.lines().count() as i32, art.size().1);
            for (ink, rose) in ink.lines().zip(rose.lines()) {
                let both = |(a, b)| a != b' ' && b != b' ';
                assert!(!ink.bytes().zip(rose.bytes()).any(both));
            }
        }
        for dpi in [96, 120, 144, 192] {
            for (right, bottom) in [(5000, 5000), (400, 300), (900, 260), (60, 400), (400, 20)] {
                let area = Rect {
                    left: 7,
                    top: 9,
                    right,
                    bottom,
                };
                if let Some(at) = art.layout(area, dpi) {
                    assert!(at.rect.left >= area.left && at.rect.right <= area.right);
                    assert!(at.rect.top >= area.top && at.rect.bottom <= area.bottom);
                }
            }
            let tiny = Rect {
                left: 0,
                top: 0,
                right: 60,
                bottom: 400,
            };
            assert_eq!(art.layout(tiny, dpi), None);
        }
    }
    for name in design_tokens::ui::THEME_NAMES {
        let theme = UiTheme::named(name);
        let (ink, rose) = art_colors(theme);
        for behind in [theme.background, theme.surface] {
            assert!(ink.contrast_ratio(&behind) >= 3.0, "{name}");
            // The brand rose is 2.98 on paper. Fine for decoration, not for words.
            assert!(rose.contrast_ratio(&behind) >= 2.9, "{name}");
        }
    }
}
