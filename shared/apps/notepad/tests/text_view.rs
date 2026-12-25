use notepad::text_view::{caret_after_change, display, edit, to_core, to_display};

fn units(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

/// Apply what the control says and return the new core text.
fn typed(core: &str, now: &str, enter: &str) -> String {
    let shown = display(core);
    let Some(e) = edit(core, &shown, &units(now), enter) else {
        return core.to_string();
    };
    let chars: Vec<char> = core.chars().collect();
    let mut out: String = chars[..e.start].iter().collect();
    out.push_str(&e.text);
    out.extend(&chars[e.end..]);
    out
}

#[test]
fn typing_keeps_every_other_line_ending() {
    // LF, CR and CRLF lines all look alike in the control.
    let core = "a\nb\rc\r\nd";
    assert_eq!(display(core), units("a\r\nb\r\nc\r\nd"));
    assert_eq!(typed(core, "a\r\nbX\r\nc\r\nd", "\n"), "a\nbX\rc\r\nd");
    assert_eq!(typed(core, "a\r\nb\r\n\r\nc\r\nd", "\n"), "a\nb\r\nc\r\nd");
    assert_eq!(typed(core, "a\r\nb\r\nc\r\nd\r\n", "\n"), "a\nb\rc\r\nd\n");
    // Joining lines and deleting everything.
    assert_eq!(typed(core, "ab\r\nc\r\nd", "\n"), "ab\rc\r\nd");
    assert_eq!(typed(core, "", "\n"), "");
    // Pasted Unix text uses the file's own ending.
    assert_eq!(typed("x\r\n", "x\r\none\ntwo", "\r\n"), "x\r\none\r\ntwo");
}

#[test]
fn never_splits_an_emoji() {
    // Same first half, different second half.
    assert_eq!(typed("a😀b", "a😁b", "\n"), "a😁b");
    // Same second half, different first half.
    let (a, b) = ("\u{1F600}", "\u{1FA00}");
    assert_eq!(units(a)[1], units(b)[1]);
    assert_eq!(typed(a, b, "\n"), b);
}

#[test]
fn unchanged_text_is_no_edit_and_repeats_are_fine() {
    assert!(edit("a\nb", &display("a\nb"), &units("a\r\nb"), "\n").is_none());
    assert_eq!(typed("aaaa", "aaa", "\n"), "aaa");
    assert_eq!(typed("\n\n\n", "\r\n\r\n", "\n"), "\n\n");
    assert_eq!(typed("\r\n\r\n", "\r\n\r\n\r\n", "\r\n"), "\r\n\r\n\r\n");
}

#[test]
fn positions_round_trip() {
    let core = "é\n😀\r\nz";
    for position in [0, 1, 2, 3, 5, 6] {
        assert_eq!(to_core(core, to_display(core, position)), position);
    }
    // Between CR and LF, or inside the emoji, snaps to the start.
    assert_eq!(to_core(core, 2), 1);
    assert_eq!(to_core(core, 4), 2);
    assert_eq!(caret_after_change(&units("ab"), &units("aXb")), 2);
    assert_eq!(caret_after_change(&units("aXb"), &units("ab")), 1);
}
