use design_tokens::{TokenError, TokenSet};
use serde_json::Value;

fn walk_strings<'a>(value: &'a Value, out: &mut Vec<&'a str>) {
    match value {
        Value::String(s) => out.push(s),
        Value::Array(items) => {
            for item in items {
                walk_strings(item, out);
            }
        }
        Value::Object(map) => {
            for item in map.values() {
                walk_strings(item, out);
            }
        }
        _ => {}
    }
}

fn px(value: &Value) -> u32 {
    let s = value.as_str().expect("expected a px string");
    s.strip_suffix("px")
        .expect("expected px units")
        .parse()
        .expect("expected integer px")
}

#[test]
fn embedded_version_matches_crate_version() {
    assert_eq!(
        TokenSet::embedded().version().unwrap(),
        env!("CARGO_PKG_VERSION")
    );
}

#[test]
fn all_aliases_resolve() {
    let tokens = TokenSet::embedded();
    let mut strings = Vec::new();
    walk_strings(tokens.root(), &mut strings);
    let aliases: Vec<_> = strings
        .iter()
        .filter(|s| s.starts_with('{') && s.ends_with('}'))
        .collect();
    assert!(!aliases.is_empty(), "expected alias references in tokens");
    for alias in aliases {
        tokens
            .resolve_str(alias)
            .unwrap_or_else(|e| panic!("alias {alias} failed to resolve: {e}"));
    }
}

#[test]
fn unknown_aliases_and_cycles_are_rejected() {
    let tokens = TokenSet::embedded();
    assert!(matches!(
        tokens.resolve_str("{palette.nonexistent}"),
        Err(TokenError::MissingPointer(_))
    ));
    let cyclic = r#"{"a": "{b}", "b": "{a}"}"#;
    let set = TokenSet::from_str(cyclic).unwrap();
    assert!(matches!(
        set.resolve_str("{a}"),
        Err(TokenError::ReferenceCycle(_))
    ));
}

#[test]
fn principles_sum_to_one_hundred() {
    let tokens = TokenSet::embedded();
    let p = &tokens.root()["principles"];
    let total = p["functional"].as_u64().unwrap()
        + p["artistic"].as_u64().unwrap()
        + p["whimsical"].as_u64().unwrap();
    assert_eq!(total, 100, "functional/artistic/whimsical must sum to 100");
}

#[test]
fn spacing_scale_is_ascending_on_the_base_grid() {
    let tokens = TokenSet::embedded();
    let spacing = &tokens.root()["spacing"];
    let base = px(&spacing["base"]);
    assert_eq!(base, 4, "spacing base grid changed");
    let scale = spacing["scale"].as_object().unwrap();
    let mut entries: Vec<(u32, u32)> = scale
        .iter()
        .map(|(k, v)| (k.parse().expect("spacing keys are numeric"), px(v)))
        .collect();
    entries.sort_by_key(|(k, _)| *k);
    let values: Vec<u32> = entries.into_iter().map(|(_, v)| v).collect();
    assert_eq!(values.first(), Some(&0));
    for v in &values {
        assert_eq!(v % base, 0, "spacing value {v}px is off the {base}px grid");
    }
    let mut sorted = values.clone();
    sorted.sort_unstable();
    assert_eq!(values, sorted, "spacing scale must ascend with its keys");
}

#[test]
fn radii_and_font_sizes_are_ascending() {
    let tokens = TokenSet::embedded();
    let radii = tokens.root()["radii"].as_object().unwrap();
    let ordered: Vec<u32> = ["none", "sm", "md", "lg", "xl"]
        .iter()
        .map(|k| px(&radii[*k]))
        .collect();
    let mut sorted = ordered.clone();
    sorted.sort_unstable();
    assert_eq!(
        ordered, sorted,
        "radii must ascend none < sm < md < lg < xl"
    );

    let sizes = tokens.root()["typography"]["fontSize"].as_object().unwrap();
    let ordered: Vec<u32> = ["xs", "sm", "md", "lg", "xl", "2xl"]
        .iter()
        .map(|k| px(&sizes[*k]))
        .collect();
    let mut sorted = ordered.clone();
    sorted.sort_unstable();
    assert_eq!(ordered, sorted, "font sizes must ascend");
}

#[test]
fn reduced_motion_zeroes_durations_and_disables_decoration() {
    let tokens = TokenSet::embedded();
    let motion = &tokens.root()["motion"];
    let reduced = &motion["reducedMotion"];
    for (name, value) in reduced["duration"].as_object().unwrap() {
        assert_eq!(
            value.as_str().unwrap(),
            "0ms",
            "reduced-motion duration {name}"
        );
    }
    assert_eq!(reduced["transition"].as_str().unwrap(), "none");
    assert_eq!(reduced["decorativeAnimation"].as_str().unwrap(), "disabled");
    assert!(
        reduced["rules"].as_array().unwrap().len() >= 3,
        "reduced-motion rules should be explicit"
    );
    assert!(
        motion["decorativeAnimationMaxFps"].as_u64().unwrap() <= 24,
        "decorative animation cap must stay at or below 24 FPS"
    );
}

#[test]
fn no_glass_or_blur_anywhere() {
    let tokens = TokenSet::embedded();
    let mut strings = Vec::new();
    walk_strings(tokens.root(), &mut strings);
    for s in strings {
        let lower = s.to_lowercase();
        assert!(
            !lower.contains("blur(") && !lower.contains("backdrop-filter"),
            "glass/blur effect found in tokens: {s}"
        );
    }
}
