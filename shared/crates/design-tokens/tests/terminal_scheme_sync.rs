//! The C++ Terminal app carries a copy of the `terminal.*` schemes (it has no
//! float-capable JSON reader for this file). Keep that copy identical.

use design_tokens::{TokenSet, TERMINAL_SLOTS};

const CPP: &str = include_str!("../../../apps/terminal/src/color_scheme.cpp");

fn cpp_slots(scheme_name: &str) -> Vec<(String, String)> {
    let start = CPP
        .find(&format!("\"{scheme_name}\""))
        .expect("scheme in C++ table");
    let body = &CPP[start..];
    let end = body.find("} },").expect("end of C++ scheme");
    body[..end]
        .split("{ \"")
        .skip(1)
        .filter_map(|entry| {
            let (slot, rest) = entry.split_once("\", \"")?;
            let hex = rest.split('"').next()?;
            Some((slot.to_string(), hex.to_string()))
        })
        .collect()
}

#[test]
fn terminal_app_schemes_match_the_tokens() {
    let tokens = TokenSet::embedded();
    for (scheme, name) in [("dark", "LyfeOS Dark"), ("light", "LyfeOS Light")] {
        let cpp = cpp_slots(name);
        let names: Vec<&str> = cpp.iter().map(|(s, _)| s.as_str()).collect();
        assert_eq!(
            names, TERMINAL_SLOTS,
            "{name}: C++ slots differ from TERMINAL_SLOTS"
        );
        for (slot, hex) in &cpp {
            let token = tokens.terminal_color(scheme, slot).unwrap().to_hex();
            assert_eq!(&token, hex, "{name}.{slot}: C++ {hex} vs tokens {token}");
        }
    }
}
