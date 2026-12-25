use design_tokens::TokenSet;

const APPROVED_PALETTE: [(&str, &str); 13] = [
    ("cobalt", "#1845F5"),
    ("sky", "#A6C9F5"),
    ("paper", "#F5F5F2"),
    ("lilac", "#C4B5ED"),
    ("ink", "#17171B"),
    ("sakura", "#F2C4D8"),
    ("lavender", "#DCD0F2"),
    ("mint", "#C4E8D2"),
    ("peach", "#F6D8C0"),
    ("butter", "#F2E8B8"),
    ("periwinkle", "#C2CDF2"),
    ("slate", "#565D6D"),
    ("rose", "#D96C8A"),
];

#[test]
fn palette_contains_exactly_the_approved_colors() {
    let tokens = TokenSet::embedded();
    let mut names = tokens.palette_names();
    names.sort_unstable();
    let mut expected: Vec<&str> = APPROVED_PALETTE.iter().map(|(n, _)| *n).collect();
    expected.sort_unstable();
    assert_eq!(names, expected);
}

#[test]
fn palette_hex_values_match_the_specification() {
    let tokens = TokenSet::embedded();
    for (name, hex) in APPROVED_PALETTE {
        let actual = tokens
            .palette_color(name)
            .unwrap_or_else(|e| panic!("palette color {name}: {e}"))
            .to_hex();
        assert_eq!(actual, hex, "palette color {name} drifted");
    }
}

#[test]
fn every_theme_defines_the_required_semantic_roles() {
    let tokens = TokenSet::embedded();
    for theme in ["light", "dark", "high-contrast"] {
        assert!(
            tokens.theme_names().contains(&theme),
            "missing theme {theme}"
        );
        for role in [
            "background",
            "surface",
            "text",
            "textMuted",
            "accent",
            "focusRing",
        ] {
            tokens
                .theme_color(theme, role)
                .unwrap_or_else(|e| panic!("theme {theme} role {role}: {e}"));
        }
    }
}
