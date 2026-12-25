//! Keeps a plain Windows text control and a core tab in step.
//!
//! The control only knows CRLF lines and UTF-16 offsets; the core keeps the
//! file's own line endings and counts characters. This module translates
//! between the two and turns "the control now says this" into one core edit,
//! so undo, autosave and encodings keep working on the core's text.

/// One replacement in core character positions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextEdit {
    pub start: usize,
    pub end: usize,
    pub text: String,
}

/// The core text as the control shows it: every line ending is CRLF.
pub fn display(core: &str) -> Vec<u16> {
    let mut units = Vec::with_capacity(core.len());
    walk(core, |shown, _| units.extend_from_slice(shown));
    units
}

/// Control offset for a core character position.
pub fn to_display(core: &str, position: usize) -> usize {
    let (mut chars, mut units) = (0, 0);
    walk(core, |shown, consumed| {
        if chars + consumed <= position {
            units += shown.len();
        }
        chars += consumed;
    });
    units
}

/// Core character position for a control offset. An offset inside a line
/// ending or surrogate pair moves to its start.
pub fn to_core(core: &str, offset: usize) -> usize {
    let (mut chars, mut units) = (0, 0);
    let mut result = 0;
    walk(core, |shown, consumed| {
        units += shown.len();
        chars += consumed;
        if units <= offset {
            result = chars;
        }
    });
    result
}

/// The single edit that turns `shown` (`display(core)`) into `now`, or `None`
/// when nothing changed. New line breaks use `enter`.
pub fn edit(core: &str, shown: &[u16], now: &[u16], enter: &str) -> Option<TextEdit> {
    if shown == now {
        return None;
    }
    let mut prefix = shown.iter().zip(now).take_while(|(a, b)| a == b).count();
    if prefix > 0 && splits_after(shown[prefix - 1]) {
        prefix -= 1;
    }
    let room = shown.len().min(now.len()) - prefix;
    let mut suffix = shown
        .iter()
        .rev()
        .zip(now.iter().rev())
        .take(room)
        .take_while(|(a, b)| a == b)
        .count();
    if suffix > 0 && splits_before(shown[shown.len() - suffix]) {
        suffix -= 1;
    }
    let inserted = String::from_utf16_lossy(&now[prefix..now.len() - suffix]);
    Some(TextEdit {
        start: to_core(core, prefix),
        end: to_core(core, shown.len() - suffix),
        text: inserted
            .replace("\r\n", "\n")
            .replace('\r', "\n")
            .replace('\n', enter),
    })
}

/// Where the caret belongs after the text changed from `before` to `after`
/// without the user typing (undo, redo): the end of the changed part.
pub fn caret_after_change(before: &[u16], after: &[u16]) -> usize {
    let prefix = before.iter().zip(after).take_while(|(a, b)| a == b).count();
    let room = before.len().min(after.len()) - prefix;
    let suffix = before
        .iter()
        .rev()
        .zip(after.iter().rev())
        .take(room)
        .take_while(|(a, b)| a == b)
        .count();
    after.len() - suffix
}

fn splits_after(unit: u16) -> bool {
    unit == b'\r' as u16 || (0xD800..0xDC00).contains(&unit)
}

fn splits_before(unit: u16) -> bool {
    unit == b'\n' as u16 || (0xDC00..0xE000).contains(&unit)
}

/// Visit each displayed step with its UTF-16 units and the number of core
/// characters it stands for.
fn walk(core: &str, mut visit: impl FnMut(&[u16], usize)) {
    const CRLF: [u16; 2] = [b'\r' as u16, b'\n' as u16];
    let mut chars = core.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '\r' if chars.peek() == Some(&'\n') => {
                chars.next();
                visit(&CRLF, 2);
            }
            '\r' | '\n' => visit(&CRLF, 1),
            _ => visit(ch.encode_utf16(&mut [0; 2]), 1),
        }
    }
}
