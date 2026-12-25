use syntax_highlight::{highlight, to_ansi, to_html, Language, Scope, Span};

const LANGS: [Language; 6] = [
    Language::Rust,
    Language::Json,
    Language::Toml,
    Language::Shell,
    Language::PowerShell,
    Language::Markdown,
];

/// Scope of the `nth` occurrence of `needle` (asserting the whole needle shares it).
fn scope(lang: Language, src: &str, needle: &str) -> Scope {
    let at = src
        .find(needle)
        .unwrap_or_else(|| panic!("{needle:?} not in source"));
    let spans = highlight(lang, src);
    let span = spans.iter().find(|s| s.start <= at && at < s.end).unwrap();
    assert!(
        span.end >= at + needle.len(),
        "{needle:?} split across scopes: {spans:?}"
    );
    span.scope
}

/// Scope of `needle` inside the first occurrence of `context`.
fn scope_in(lang: Language, src: &str, context: &str, needle: &str) -> Scope {
    let base = src.find(context).unwrap();
    let at = base + context.find(needle).unwrap();
    let spans = highlight(lang, src);
    let span = spans.iter().find(|s| s.start <= at && at < s.end).unwrap();
    assert!(span.end >= at + needle.len(), "{needle:?} split: {spans:?}");
    span.scope
}

fn check_cover(src: &str, spans: &[Span]) {
    let mut pos = 0;
    for (i, s) in spans.iter().enumerate() {
        assert_eq!(s.start, pos, "gap or overlap at span {i}: {spans:?}");
        assert!(s.end > s.start, "empty span {i}");
        assert!(src.is_char_boundary(s.start) && src.is_char_boundary(s.end));
        if i > 0 {
            assert_ne!(spans[i - 1].scope, s.scope, "unmerged neighbours at {i}");
        }
        pos = s.end;
    }
    assert_eq!(pos, src.len(), "spans do not reach the end");
}

const RUST: &str = r##"// line comment
/* outer /* nested */ still */
#[derive(Debug)]
pub struct Point<'a> { name: &'a str, x: i32 }
const MAX_LEN: usize = 0x1F;
fn area(p: &Point) -> f64 {
    let mut total = 1.5e-3 + 2.0;
    let c = '\'';
    let raw = r#"raw "quoted""#;
    println!("{}", p.name.len());
    total += Self::helper::<u8>(3) as f64;
    for i in 0..10 { total += i as f64; }
    if true { return total; }
    total
}
"##;

#[test]
fn rust_scopes() {
    let r = Language::Rust;
    assert_eq!(scope(r, RUST, "// line comment"), Scope::Comment);
    assert_eq!(
        scope(r, RUST, "/* outer /* nested */ still */"),
        Scope::Comment
    );
    assert_eq!(scope(r, RUST, "#[derive(Debug)]"), Scope::Macro);
    assert_eq!(scope(r, RUST, "pub"), Scope::Keyword);
    assert_eq!(scope(r, RUST, "Point"), Scope::Type);
    assert_eq!(scope(r, RUST, "'a"), Scope::Keyword);
    assert_eq!(scope(r, RUST, "MAX_LEN"), Scope::Constant);
    assert_eq!(scope(r, RUST, "0x1F"), Scope::Number);
    assert_eq!(scope(r, RUST, "area"), Scope::Function);
    assert_eq!(scope(r, RUST, "total"), Scope::Variable);
    assert_eq!(scope(r, RUST, "1.5e-3"), Scope::Number);
    assert_eq!(scope(r, RUST, "'\\''"), Scope::String);
    assert_eq!(scope(r, RUST, "r#\"raw \"quoted\"\"#"), Scope::String);
    assert_eq!(scope(r, RUST, "println!"), Scope::Macro);
    assert_eq!(scope(r, RUST, "\"{}\""), Scope::String);
    assert_eq!(scope_in(r, RUST, "p.name.len", "name"), Scope::Property);
    assert_eq!(scope_in(r, RUST, "len()", "len"), Scope::Function);
    assert_eq!(scope(r, RUST, "helper"), Scope::Function);
    assert_eq!(scope(r, RUST, "Self"), Scope::Type);
    assert_eq!(scope(r, RUST, "i32"), Scope::Type);
    assert_eq!(scope(r, "struct Wrapper(u8);", "Wrapper"), Scope::Type);
    assert_eq!(scope(r, RUST, "true"), Scope::Constant);
    assert_eq!(scope_in(r, RUST, "0..10", "0"), Scope::Number);
    let spans = highlight(r, RUST);
    let range = RUST.find("0..10").unwrap();
    let zero = spans.iter().find(|s| s.start == range).unwrap();
    assert_eq!(
        zero.end,
        range + 1,
        "range dots must not be part of the number"
    );
}

#[test]
fn json_scopes() {
    let src = r#"{ "name": "lyfeos", "n": -1.5e3, "ok": true, "nil": null } // c"#;
    let j = Language::Json;
    assert_eq!(scope(j, src, "\"name\""), Scope::Property);
    assert_eq!(scope(j, src, "\"lyfeos\""), Scope::String);
    assert_eq!(scope(j, src, "-1.5e3"), Scope::Number);
    assert_eq!(scope(j, src, "true"), Scope::Constant);
    assert_eq!(scope(j, src, "null"), Scope::Constant);
    assert_eq!(scope(j, src, "// c"), Scope::Comment);
}

#[test]
fn toml_scopes() {
    let src = "# top\n[package]\nname = \"x\" # trailing\nsite.url = 'y'\n[[bin]]\nopt = { debug = true, level = 3 }\nwhen = 1979-05-27T07:32:00Z\ntext = \"\"\"\nmulti\n\"\"\"\n";
    let t = Language::Toml;
    assert_eq!(scope(t, src, "# top"), Scope::Comment);
    assert_eq!(scope(t, src, "[package]"), Scope::Heading);
    assert_eq!(scope(t, src, "[[bin]]"), Scope::Heading);
    assert_eq!(scope(t, src, "name"), Scope::Property);
    assert_eq!(scope(t, src, "\"x\""), Scope::String);
    assert_eq!(scope(t, src, "# trailing"), Scope::Comment);
    assert_eq!(scope(t, src, "site"), Scope::Property);
    assert_eq!(scope(t, src, "url"), Scope::Property);
    assert_eq!(scope(t, src, "debug"), Scope::Property);
    assert_eq!(scope(t, src, "true"), Scope::Constant);
    assert_eq!(scope(t, src, "3"), Scope::Number);
    assert_eq!(scope(t, src, "1979-05-27T07:32:00Z"), Scope::Number);
    assert_eq!(scope(t, src, "\"\"\"\nmulti\n\"\"\""), Scope::String);
}

#[test]
fn shell_scopes() {
    let src = "#!/bin/sh\n# note\nFOO=bar cargo build --release 2>&1 | grep -v \"warn $HOME\"\nif [ -f x ]; then echo '${not}' ${HOME}; fi\nfunction greet() { echo a#b; }\n";
    let s = Language::Shell;
    assert_eq!(scope(s, src, "#!/bin/sh"), Scope::Comment);
    assert_eq!(scope(s, src, "FOO"), Scope::Variable);
    assert_eq!(scope(s, src, "cargo"), Scope::Function);
    assert_eq!(scope(s, src, "build"), Scope::Text);
    assert_eq!(scope(s, src, "--release"), Scope::Property);
    assert_eq!(scope(s, src, "grep"), Scope::Function);
    assert_eq!(scope(s, src, "\"warn $HOME\""), Scope::String);
    assert_eq!(scope(s, src, "if"), Scope::Keyword);
    assert_eq!(scope(s, src, "echo"), Scope::Function);
    assert_eq!(scope(s, src, "'${not}'"), Scope::String);
    assert_eq!(scope(s, src, "${HOME}"), Scope::Variable);
    assert_eq!(scope(s, src, "greet"), Scope::Function);
    assert_eq!(scope(s, src, "a#b"), Scope::Text);
    let quoted = "RUSTFLAGS=\"-D warnings\" cargo test";
    assert_eq!(scope(s, quoted, "\"-D warnings\""), Scope::String);
    assert_eq!(scope(s, quoted, "cargo"), Scope::Function);
}

#[test]
fn powershell_scopes() {
    let src = "<# block #>\nfunction Get-Thing {\n  param([string]$Name)\n  $items = Get-ChildItem -Path $env:TEMP | Where-Object { $_.Length -gt 10 }\n  $items.Count\n  \"a `\"b`\"\" # end\n}\n";
    let p = Language::PowerShell;
    assert_eq!(scope(p, src, "<# block #>"), Scope::Comment);
    assert_eq!(scope(p, src, "function"), Scope::Keyword);
    assert_eq!(scope(p, src, "Get-Thing"), Scope::Function);
    assert_eq!(scope(p, src, "param"), Scope::Keyword);
    assert_eq!(scope(p, src, "string"), Scope::Type);
    assert_eq!(scope(p, src, "$Name"), Scope::Variable);
    assert_eq!(scope(p, src, "Get-ChildItem"), Scope::Function);
    assert_eq!(scope(p, src, "-Path"), Scope::Property);
    assert_eq!(scope(p, src, "$env:TEMP"), Scope::Variable);
    assert_eq!(scope(p, src, "Where-Object"), Scope::Function);
    assert_eq!(scope(p, src, "-gt"), Scope::Keyword);
    assert_eq!(scope(p, src, "Count"), Scope::Property);
    assert_eq!(scope(p, src, "\"a `\"b`\"\""), Scope::String);
    assert_eq!(scope(p, src, "# end"), Scope::Comment);
    assert_eq!(scope(p, "$x = 4 / 1GB", "1GB"), Scope::Number);
}

#[test]
fn markdown_scopes() {
    let src = "# Title\n\nSome `code` and **bold** and *em* and [a link](https://x.y).\n\n- item\n12. numbered\n> quote\n<!-- hidden\nstill -->\n```rust\nfn main() {}\n```\n```\nplain\n```\n---\n";
    let m = Language::Markdown;
    assert_eq!(scope(m, src, "# Title"), Scope::Heading);
    assert_eq!(scope(m, src, "`code`"), Scope::String);
    assert_eq!(scope(m, src, "**bold**"), Scope::Keyword);
    assert_eq!(scope(m, src, "*em*"), Scope::Keyword);
    assert_eq!(scope(m, src, "[a link](https://x.y)"), Scope::Link);
    assert_eq!(scope_in(m, src, "- item", "- "), Scope::Operator);
    assert_eq!(scope(m, src, "12."), Scope::Operator);
    assert_eq!(scope(m, src, "> quote"), Scope::Comment);
    assert_eq!(scope(m, src, "<!-- hidden\nstill -->"), Scope::Comment);
    assert_eq!(scope(m, src, "```rust"), Scope::Comment);
    assert_eq!(scope(m, src, "fn"), Scope::Keyword);
    assert_eq!(scope(m, src, "main"), Scope::Function);
    assert_eq!(scope(m, src, "plain"), Scope::String);
    assert_eq!(scope(m, src, "---"), Scope::Operator);
}

#[test]
fn every_prefix_of_tricky_input_is_fully_covered() {
    let tricky = [
        RUST,
        "\"unterminated 'mixed `quotes /* never closed #[ never ] r##\"x\"#",
        "日本語 の テキスト ✓ 'é' b'\\x00' '\\u{1F600}' $ ${ $( <# ``` ** * _ [ ]( <http",
        "\r\n\t\0\x1b[31m red \x1b[0m\n",
        "",
    ];
    for lang in LANGS {
        for text in tricky {
            let ends = text.char_indices().map(|(i, _)| i).chain([text.len()]);
            for end in ends {
                let src = &text[..end];
                check_cover(src, &highlight(lang, src));
            }
        }
    }
}

#[test]
fn pathological_lines_stay_fast() {
    let start = std::time::Instant::now();
    for pattern in [
        "[", "*a", "`", "**", "_x", "\"", "/*", "#[", "${", "'", "<!-", "](", "[[", "0.",
    ] {
        let line = pattern.repeat(200_000 / pattern.len());
        for lang in LANGS {
            check_cover(&line, &highlight(lang, &line));
        }
    }
    assert!(
        start.elapsed().as_secs() < 20,
        "highlighting took {:?}",
        start.elapsed()
    );
}

#[test]
fn language_detection() {
    assert_eq!(Language::from_extension("RS"), Some(Language::Rust));
    assert_eq!(
        Language::from_path(std::path::Path::new("a/Cargo.lock")),
        Some(Language::Toml)
    );
    assert_eq!(Language::from_name("bash"), Some(Language::Shell));
    assert_eq!(Language::from_name("pwsh"), Some(Language::PowerShell));
    assert_eq!(Language::from_extension("exe"), None);
}

#[test]
fn ansi_output_is_coloured_and_escape_safe() {
    let src = "let x = \"\x1b]0;pwned\x07\"; // \u{9b}31m";
    let out = to_ansi(src, &highlight(Language::Rust, src), "dark").unwrap();
    assert!(out.contains("\x1b[38;2;"), "no colour: {out:?}");
    let stripped: String = out
        .split("\x1b[")
        .enumerate()
        .map(|(i, part)| {
            if i == 0 {
                part
            } else {
                part.split_once('m').map_or("", |p| p.1)
            }
        })
        .collect();
    assert!(
        !stripped.contains('\x1b') && !stripped.contains('\u{9b}') && !stripped.contains('\x07'),
        "{stripped:?}"
    );
    for theme in ["dark", "light", "high-contrast"] {
        to_ansi(RUST, &highlight(Language::Rust, RUST), theme).unwrap();
    }
    assert!(to_ansi("x", &highlight(Language::Rust, "x"), "nope").is_err());
}

#[test]
fn html_output_is_escaped() {
    let src = "<script>alert('x')</script> & \"q\"";
    let out = to_html(src, &highlight(Language::Markdown, src), "light").unwrap();
    assert!(!out.contains("<script>"));
    assert!(out.contains("&lt;script&gt;") && out.contains("&amp;"));
}
