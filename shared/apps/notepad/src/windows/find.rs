//! Find and Replace: Windows' own dialogs in front of the core's search.

use super::{error_box, refresh, typing, wide, Bool, Handle, UiState, HINSTANCE, HWND, LPARAM};
use crate::find::FindOptions;
use std::sync::OnceLock;

const TEXT_UNITS: usize = 1024;
const FR_WHOLEWORD: u32 = 0x2;
const FR_MATCHCASE: u32 = 0x4;
const FR_REPLACE: u32 = 0x10;
const FR_REPLACEALL: u32 = 0x20;
const FR_DIALOGTERM: u32 = 0x40;
const FR_HIDEUPDOWN: u32 = 0x4000;

#[link(name = "comdlg32")]
extern "system" {
    fn FindTextW(options: *mut FINDREPLACEW) -> HWND;
    fn ReplaceTextW(options: *mut FINDREPLACEW) -> HWND;
}

#[link(name = "user32")]
extern "system" {
    fn RegisterWindowMessageW(name: *const u16) -> u32;
}

#[repr(C)]
struct FINDREPLACEW {
    size: u32,
    owner: HWND,
    instance: HINSTANCE,
    flags: u32,
    find: *mut u16,
    replace: *mut u16,
    find_len: u16,
    replace_len: u16,
    custom_data: LPARAM,
    hook: Handle,
    template_name: *const u16,
}

/// Windows writes into these while a dialog is open, so they never move.
pub(super) struct FindPanel {
    pub(super) dialog: HWND,
    options: FINDREPLACEW,
    find: Box<[u16; TEXT_UNITS]>,
    replace: Box<[u16; TEXT_UNITS]>,
}

impl FindPanel {
    pub(super) fn new() -> Self {
        // SAFETY: a plain C struct of numbers and pointers.
        let options = unsafe { std::mem::zeroed() };
        Self {
            dialog: std::ptr::null_mut(),
            options,
            find: Box::new([0; TEXT_UNITS]),
            replace: Box::new([0; TEXT_UNITS]),
        }
    }
}

/// The message the dialogs send to the window.
pub(super) fn message() -> u32 {
    static ID: OnceLock<u32> = OnceLock::new();
    *ID.get_or_init(|| unsafe { RegisterWindowMessageW(wide("commdlg_FindReplace").as_ptr()) })
}

pub(super) unsafe fn show(hwnd: HWND, state: &mut UiState, replace: bool) {
    typing::sync(state);
    if !state.find.dialog.is_null() {
        super::DestroyWindow(state.find.dialog);
    }
    if let Some(selected) = selected_text(state) {
        let mut units: Vec<u16> = selected.encode_utf16().collect();
        units.push(0);
        if units.len() <= TEXT_UNITS {
            state.find.find[..units.len()].copy_from_slice(&units);
        }
    }
    let flags = state.find.options.flags & (FR_WHOLEWORD | FR_MATCHCASE);
    let options = &mut state.find.options;
    options.size = std::mem::size_of::<FINDREPLACEW>() as u32;
    options.owner = hwnd;
    options.flags = flags | FR_HIDEUPDOWN;
    options.find = state.find.find.as_mut_ptr();
    options.replace = state.find.replace.as_mut_ptr();
    options.find_len = (TEXT_UNITS * 2) as u16;
    options.replace_len = (TEXT_UNITS * 2) as u16;
    state.find.dialog = if replace {
        ReplaceTextW(options)
    } else {
        FindTextW(options)
    };
}

/// A button of the dialog was pressed.
pub(super) unsafe fn handle_message(hwnd: HWND, state: &mut UiState) {
    let flags = state.find.options.flags;
    if flags & FR_DIALOGTERM != 0 {
        state.find.dialog = std::ptr::null_mut();
        super::SetFocus(state.edit);
    } else if flags & FR_REPLACEALL != 0 {
        run(hwnd, state, Action::ReplaceAll);
    } else if flags & FR_REPLACE != 0 {
        run(hwnd, state, Action::Replace);
    } else {
        run(hwnd, state, Action::Next);
    }
}

/// F3: the last search again, or the dialog when there was none.
pub(super) unsafe fn next(hwnd: HWND, state: &mut UiState) {
    if state.find.find[0] == 0 {
        show(hwnd, state, false);
    } else {
        run(hwnd, state, Action::Next);
    }
}

#[derive(PartialEq)]
enum Action {
    Next,
    Replace,
    ReplaceAll,
}

unsafe fn run(hwnd: HWND, state: &mut UiState, action: Action) {
    if !typing::sync(state) {
        error_box(hwnd, "The last change could not be applied.");
        return;
    }
    let app = &mut *state.app;
    let Some(id) = app.active_tab_id() else {
        return;
    };
    if action != Action::Next && !state.shown.editable() {
        error_box(
            hwnd,
            "This file is read-only here, so nothing was replaced.",
        );
        return;
    }
    let query = text(&state.find.find[..]);
    let replacement = text(&state.find.replace[..]);
    let options = FindOptions {
        case_sensitive: state.find.options.flags & FR_MATCHCASE != 0,
        whole_word: state.find.options.flags & FR_WHOLEWORD != 0,
        regex: false,
    };
    let found = match action {
        Action::Next => app.find_next(id, &query, &options, true),
        Action::Replace => app.replace_next(id, &query, &replacement, &options),
        Action::ReplaceAll => {
            match app.replace_all(id, &query, &replacement, &options) {
                Ok(count) => app.notify(format!("{count} replaced")),
                Err(error) => error_box(hwnd, &format!("Replace failed: {error}")),
            }
            refresh(hwnd);
            return;
        }
    };
    match found {
        Ok(Some(found)) => {
            let line = app
                .tab_mut(id)
                .ok()
                .and_then(|tab| tab.buffer.line_col(found.start).ok());
            if let Some((line, _)) = line {
                app.notify(format!("found on line {line}"));
            }
        }
        Ok(None) => app.notify(format!("\"{query}\" was not found")),
        Err(error) => error_box(hwnd, &format!("Find failed: {error}")),
    }
    // The selection the core made would be replaced by the control's own.
    typing::render_active(state);
    typing::show_selection(state);
    refresh(hwnd);
}

unsafe fn selected_text(state: &UiState) -> Option<String> {
    let tab = (*state.app).active_tab_mut()?;
    let (start, end) = tab.primary().range();
    if start == end || end - start >= TEXT_UNITS {
        return None;
    }
    let selected = tab.buffer.slice(start, end).ok()?;
    (!selected.contains(['\r', '\n'])).then_some(selected)
}

fn text(units: &[u16]) -> String {
    let end = units.iter().position(|unit| *unit == 0);
    String::from_utf16_lossy(&units[..end.unwrap_or(units.len())])
}

/// Lets Tab, Enter and Escape work inside the dialog.
pub(super) unsafe fn is_dialog_message(state: &UiState, message: *const super::MSG) -> bool {
    #[link(name = "user32")]
    extern "system" {
        fn IsDialogMessageW(dialog: HWND, message: *const super::MSG) -> Bool;
    }
    !state.find.dialog.is_null() && IsDialogMessageW(state.find.dialog, message) != 0
}
