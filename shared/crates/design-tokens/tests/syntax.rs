use design_tokens::{TokenSet, SYNTAX_SCOPES, TERMINAL_SLOTS};
use serde_json::Value;

const THEMES: [(&str, &[&str], f64); 3] = [
    ("light", &["background", "surface"], 4.5),
    ("dark", &["background", "surface", "surfaceRaised"], 4.5),
    ("high-contrast", &["background", "surface"], 7.0),
];

#[test]
fn every_syntax_scope_is_readable_on_every_surface() {
    let tokens = TokenSet::embedded();
    for (theme, surfaces, min) in THEMES {
        for scope in SYNTAX_SCOPES {
            let fg = tokens
                .syntax_color(theme, scope)
                .unwrap_or_else(|e| panic!("{theme} syntax.{scope}: {e}"));
            for surface in surfaces {
                let bg = tokens.theme_color(theme, surface).unwrap();
                let ratio = fg.contrast_ratio(&bg);
                assert!(
                    ratio >= min,
                    "{theme} syntax.{scope} {} on {surface} {} = {ratio:.2}:1, needs {min}:1",
                    fg.to_hex(),
                    bg.to_hex()
                );
            }
        }
    }
}

#[test]
fn syntax_scopes_are_exactly_the_documented_set() {
    let tokens = TokenSet::embedded();
    for (theme, _, _) in THEMES {
        let Some(Value::Object(syntax)) = tokens.root().pointer(&format!("/themes/{theme}/syntax"))
        else {
            panic!("{theme} has no syntax block");
        };
        let mut keys: Vec<&str> = syntax.keys().map(String::as_str).collect();
        keys.sort_unstable();
        let mut expected = SYNTAX_SCOPES.to_vec();
        expected.sort_unstable();
        assert_eq!(keys, expected, "{theme} syntax scopes");
    }
}

#[test]
fn main_code_scopes_have_distinct_colours() {
    let tokens = TokenSet::embedded();
    let distinct = [
        "comment", "keyword", "function", "type", "string", "number", "constant", "macro",
        "property",
    ];
    for (theme, _, _) in THEMES {
        let mut seen: Vec<(String, &str)> = Vec::new();
        for scope in distinct {
            let hex = tokens.syntax_color(theme, scope).unwrap().to_hex();
            if let Some((_, other)) = seen.iter().find(|(h, _)| *h == hex) {
                panic!("{theme}: {scope} and {other} share {hex}");
            }
            seen.push((hex, scope));
        }
    }
}

#[test]
fn terminal_schemes_define_every_slot_with_readable_colours() {
    let tokens = TokenSet::embedded();
    for scheme in ["dark", "light"] {
        let low: Vec<&str> = tokens
            .root()
            .pointer(&format!("/terminal/lowContrastSlots/{scheme}"))
            .and_then(Value::as_array)
            .expect("lowContrastSlots")
            .iter()
            .filter_map(Value::as_str)
            .collect();
        let bg = tokens.terminal_color(scheme, "background").unwrap();
        for slot in TERMINAL_SLOTS {
            let fg = tokens
                .terminal_color(scheme, slot)
                .unwrap_or_else(|e| panic!("terminal.{scheme}.{slot}: {e}"));
            if matches!(slot, "background" | "selectionBackground") || low.contains(&slot) {
                continue;
            }
            let ratio = fg.contrast_ratio(&bg);
            assert!(
                ratio >= 4.5,
                "terminal.{scheme}.{slot} {} = {ratio:.2}:1",
                fg.to_hex()
            );
        }
        let selection = tokens
            .terminal_color(scheme, "selectionBackground")
            .unwrap();
        let text = tokens.terminal_color(scheme, "foreground").unwrap();
        assert!(
            text.contrast_ratio(&selection) >= 4.5,
            "{scheme} selected text"
        );
    }
}
