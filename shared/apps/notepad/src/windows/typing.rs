//! The editable text control: everything typed in it becomes core edits.
//!
//! Windows' own Edit control does the typing, so IME, Narrator, selection
//! and the caret work as in any Windows app. The core stays the owner of the
//! text: [`sync`] turns what changed in the control into one core edit, and
//! [`render`] shows the core's text again when something else changed it.

use super::{error_box, wide, Bool, Handle, UiState, HINSTANCE, HWND, LPARAM, WM_SETTEXT, WPARAM};
use crate::editor::{EditorError, TabId};
use crate::text_view;
use std::path::PathBuf;
use std::time::{Duration, Instant};

const EM_GETSEL: u32 = 0x00B0;
const EM_SETSEL: u32 = 0x00B1;
const EM_SCROLLCARET: u32 = 0x00B7;
const EM_GETMODIFY: u32 = 0x00B8;
const EM_SETMODIFY: u32 = 0x00B9;
const EM_SETLIMITTEXT: u32 = 0x00C5;
const EM_SETREADONLY: u32 = 0x00CF;
const CF_UNICODETEXT: u32 = 13;
const MB_YESNO_WARNING_DEFAULT_NO: u32 = 0x4 | 0x30 | 0x100;
const IDYES: i32 = 6;
const MB_YESNOCANCEL_WARNING: u32 = 0x3 | 0x30;
const IDNO: i32 = 7;
const OPEN_FLAGS: u32 = 0x4 | 0x8 | 0x800 | 0x1000; // no read-only box, keep cwd, path and file must exist
const OFN_FLAGS: u32 = 0x2 | 0x4 | 0x8 | 0x800; // overwrite prompt, no read-only box, keep cwd, path must exist

/// Files above this stay read-only in the window.
// shortcut: Windows' Edit control slows down on multi-megabyte text, replace
// when the editor gets its own drawing surface.
const MAX_EDIT_CHARS: usize = 2 * 1024 * 1024;
const MAX_VIEW_CHARS: usize = 64 * 1024;
/// Typing becomes one undo step after a pause, or at the latest after this.
const PAUSE: Duration = Duration::from_millis(500);
const LONGEST_STEP: Duration = Duration::from_secs(5);

#[link(name = "user32")]
extern "system" {
    fn IsClipboardFormatAvailable(format: u32) -> Bool;
}

#[link(name = "comdlg32")]
extern "system" {
    fn GetSaveFileNameW(options: *mut OPENFILENAMEW) -> Bool;
    fn GetOpenFileNameW(options: *mut OPENFILENAMEW) -> Bool;
}

#[repr(C)]
struct OPENFILENAMEW {
    size: u32,
    owner: HWND,
    instance: HINSTANCE,
    filter: *const u16,
    custom_filter: *mut u16,
    max_custom_filter: u32,
    filter_index: u32,
    file: *mut u16,
    max_file: u32,
    file_title: *mut u16,
    max_file_title: u32,
    initial_dir: *const u16,
    title: *const u16,
    flags: u32,
    file_offset: u16,
    file_extension: u16,
    default_extension: *const u16,
    custom_data: LPARAM,
    hook: Handle,
    template_name: *const u16,
    reserved: Handle,
    reserved_flags: u32,
    flags_ex: u32,
}

/// What the text control currently holds.
#[derive(Default)]
pub(super) struct Shown {
    tab: Option<TabId>,
    /// Undo position and scanned length, to notice core changes cheaply.
    version: (usize, usize),
    core: String,
    units: Vec<u16>,
    editable: bool,
    first_change: Option<Instant>,
    last_change: Option<Instant>,
}

impl Shown {
    /// Forget the control's contents, for example after recreating it.
    pub(super) fn reset(&mut self) {
        *self = Self::default();
    }

    pub(super) fn editable(&self) -> bool {
        self.editable
    }

    /// The user typed something that is not in the core yet.
    pub(super) fn changed(&mut self) {
        let now = Instant::now();
        self.first_change.get_or_insert(now);
        self.last_change = Some(now);
    }

    /// True while the user is mid-word and the timer should leave the text.
    pub(super) fn typing_now(&self) -> bool {
        match (self.first_change, self.last_change) {
            (Some(first), Some(last)) => last.elapsed() < PAUSE && first.elapsed() < LONGEST_STEP,
            _ => false,
        }
    }
}

pub(super) unsafe fn prepare_control(edit: HWND) {
    super::SendMessageW(edit, EM_SETLIMITTEXT, MAX_EDIT_CHARS * 2, 0);
}

pub(super) unsafe fn select_all(edit: HWND) {
    super::SendMessageW(edit, EM_SETSEL, 0, -1);
}

pub(super) unsafe fn clipboard_has_text() -> bool {
    IsClipboardFormatAvailable(CF_UNICODETEXT) != 0
}

/// Move what was typed into the core. Must run before anything that reads or
/// changes the tab. `false` means the core refused and the control still
/// holds text the core does not have.
pub(super) unsafe fn sync(state: &mut UiState) -> bool {
    let app = &mut *state.app;
    let Some(id) = state.shown.tab.filter(|_| state.shown.editable) else {
        return true;
    };
    if app.tab(id).is_err() {
        return true;
    }
    if super::SendMessageW(state.edit, EM_GETMODIFY, 0, 0) != 0 {
        let now = control_text(state.edit);
        let enter = app.tab(id).map(|tab| tab.enter_ending.as_str());
        if let Some(edit) = text_view::edit(
            &state.shown.core,
            &state.shown.units,
            &now,
            enter.unwrap_or("\r\n"),
        ) {
            let result = app
                .set_selection(id, edit.start, edit.end)
                .and_then(|()| app.insert_text(id, &edit.text));
            let Some((core, version)) = core_text(app, id, usize::MAX) else {
                return false;
            };
            app.clear_notice();
            if let Err(error) = result {
                app.notify(format!("{error}"));
                // A failed autosave reports an error after a good edit.
                if core == state.shown.core {
                    return false;
                }
            }
            let units = text_view::display(&core);
            if units != now {
                // Pasted Unix line endings, for example: show them properly.
                let caret = selection(state.edit).1 + units.len().saturating_sub(now.len());
                set_text(state.edit, &units, (caret, caret));
            }
            state.shown.core = core;
            state.shown.units = units;
            state.shown.version = version;
        }
        super::SendMessageW(state.edit, EM_SETMODIFY, 0, 0);
    }
    state.shown.first_change = None;
    state.shown.last_change = None;
    if app.active_tab_id() == Some(id) {
        let (start, end) = selection(state.edit);
        let core = &state.shown.core;
        let _ = app.set_selection(
            id,
            text_view::to_core(core, start),
            text_view::to_core(core, end),
        );
    }
    true
}

pub(super) unsafe fn render_active(state: &mut UiState) {
    if let Some(id) = (*state.app).active_tab_id() {
        render(state, id);
    }
}

/// Show the active tab if the control does not already show it.
pub(super) unsafe fn render(state: &mut UiState, id: TabId) {
    let app = &mut *state.app;
    let Ok(tab) = app.tab(id) else {
        return;
    };
    let version = (tab.undo.current(), tab.buffer.scanned_len());
    let same_tab = state.shown.tab == Some(id);
    if same_tab && state.shown.version == version {
        return;
    }
    let editable = tab.buffer.is_fully_scanned() && tab.buffer.scanned_len() <= MAX_EDIT_CHARS;
    let limit = if editable { usize::MAX } else { MAX_VIEW_CHARS };
    let Some((core, version)) = core_text(app, id, limit) else {
        return;
    };
    let units = text_view::display(&core);
    let changed = !same_tab || units != state.shown.units;
    if changed {
        let selection = if same_tab {
            let caret = text_view::caret_after_change(&state.shown.units, &units);
            (caret, caret)
        } else {
            let primary = match app.tab(id) {
                Ok(tab) => tab.primary(),
                Err(_) => return,
            };
            (
                text_view::to_display(&core, primary.anchor),
                text_view::to_display(&core, primary.caret),
            )
        };
        set_text(state.edit, &units, selection);
    }
    // The control cuts text at a NUL character. Typing in a cut copy would
    // delete the rest of the file, so such a file stays read-only.
    let editable = editable && (!changed || control_text(state.edit) == units);
    super::SendMessageW(state.edit, EM_SETREADONLY, usize::from(!editable), 0);
    state.shown = Shown {
        tab: Some(id),
        version,
        core,
        units,
        editable,
        first_change: None,
        last_change: None,
    };
}

/// Status bar note for a tab that cannot be typed in.
pub(super) fn read_only_note(state: &UiState) -> &'static str {
    if state.shown.editable {
        ""
    } else {
        " | read-only here (still loading, over 2 million characters, or not plain text)"
    }
}

/// Save the active tab, asking for a name when it has none.
pub(super) unsafe fn save(hwnd: HWND, state: &mut UiState, choose_name: bool) {
    if !sync(state) {
        error_box(hwnd, "Not saved: the last change could not be applied.");
        return;
    }
    let app = &mut *state.app;
    let Some(id) = app.active_tab_id() else {
        return;
    };
    let Ok(tab) = app.tab(id) else {
        return;
    };
    let mut path = None;
    let result = if choose_name || tab.path.is_none() {
        let suggested = tab
            .path
            .clone()
            .unwrap_or_else(|| PathBuf::from(format!("{}.txt", tab.title)));
        let Some(chosen) = ask_path(hwnd, &suggested, GetSaveFileNameW, OFN_FLAGS) else {
            return;
        };
        path = Some(chosen.clone());
        app.save_tab_as(id, &chosen)
    } else {
        let path = tab.path.clone().unwrap_or_default();
        let known = (tab.base_len_bytes, tab.base_modified_ms);
        let changed_elsewhere = app
            .fs()
            .meta(&path)
            .is_ok_and(|meta| (meta.len_bytes, meta.modified_ms) != known);
        if changed_elsewhere
            && !confirm(
                hwnd,
                "Another program changed this file since it was opened.\n\nReplace it with your version?",
            )
        {
            return;
        }
        app.save_tab(id)
    };
    let result = match result {
        Err(EditorError::Encode(error))
            if confirm(
                hwnd,
                &format!("{error}.\n\nSave the file as UTF-8 instead? It keeps every character."),
            ) =>
        {
            app.set_encoding(id, crate::encoding::Encoding::Utf8, false)
                .and_then(|()| match path {
                    Some(path) => app.save_tab_as(id, &path),
                    None => app.save_tab(id),
                })
        }
        other => other,
    };
    if let Err(error) = result {
        error_box(hwnd, &format!("Save failed: {error}"));
    }
}

pub(super) unsafe fn open(hwnd: HWND, state: &mut UiState) {
    sync(state);
    let nothing = std::path::Path::new("");
    let Some(path) = ask_path(hwnd, nothing, GetOpenFileNameW, OPEN_FLAGS) else {
        return;
    };
    if let Err(error) = (*state.app).open_file(&path) {
        error_box(hwnd, &format!("Open failed: {error}"));
    }
}

/// Close the active tab, asking first when it has unsaved text.
pub(super) unsafe fn close_tab(hwnd: HWND, state: &mut UiState) {
    if !sync(state) {
        error_box(hwnd, "Not closed: the last change could not be applied.");
        return;
    }
    let app = &mut *state.app;
    let Some(tab) = app.active_tab() else {
        return;
    };
    let id = tab.id;
    if tab.dirty {
        let text = wide(&format!("Save the changes to {}?", tab.title));
        let caption = wide("Notepad");
        match super::MessageBoxW(
            hwnd,
            text.as_ptr(),
            caption.as_ptr(),
            MB_YESNOCANCEL_WARNING,
        ) {
            IDYES => {
                save(hwnd, state, false);
                if app.tab(id).is_ok_and(|tab| tab.dirty) {
                    return;
                }
            }
            IDNO => {}
            _ => return,
        }
    }
    let _ = app.close_tab_force(id);
    if app.tabs().is_empty() {
        app.new_tab();
    }
}

/// Select in the control what is selected in the core.
pub(super) unsafe fn show_selection(state: &UiState) {
    let Some(tab) = (*state.app).active_tab() else {
        return;
    };
    let (start, end) = tab.primary().range();
    super::SendMessageW(
        state.edit,
        EM_SETSEL,
        text_view::to_display(&state.shown.core, start),
        text_view::to_display(&state.shown.core, end) as LPARAM,
    );
    super::SendMessageW(state.edit, EM_SCROLLCARET, 0, 0);
}

/// Keep unsaved text for the next start. `false` when the user wants to stay.
pub(super) unsafe fn keep_unsaved(hwnd: HWND, state: &mut UiState, ask: bool) -> bool {
    let synced = sync(state);
    let app = &mut *state.app;
    let unsaved: Vec<TabId> = app
        .tabs()
        .iter()
        .filter(|tab| tab.dirty)
        .map(|tab| tab.id)
        .collect();
    let mut result: Result<(), EditorError> = Ok(());
    for id in unsaved {
        result = result.and(app.autosave_now(id));
    }
    let result = result.and(app.save_session_now());
    match result {
        Ok(()) if synced => true,
        _ if !ask => true,
        Ok(()) => confirm(hwnd, "The last change could not be kept.\n\nClose anyway?"),
        Err(error) => confirm(
            hwnd,
            &format!("Unsaved text could not be kept: {error}\n\nClose anyway and lose it?"),
        ),
    }
}

unsafe fn confirm(hwnd: HWND, question: &str) -> bool {
    let text = wide(question);
    let caption = wide("Notepad");
    super::MessageBoxW(
        hwnd,
        text.as_ptr(),
        caption.as_ptr(),
        MB_YESNO_WARNING_DEFAULT_NO,
    ) == IDYES
}

unsafe fn ask_path(
    hwnd: HWND,
    suggested: &std::path::Path,
    dialog: unsafe extern "system" fn(*mut OPENFILENAMEW) -> Bool,
    flags: u32,
) -> Option<PathBuf> {
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    let mut file = vec![0u16; 32 * 1024];
    for (slot, unit) in file[..32 * 1024 - 1]
        .iter_mut()
        .zip(suggested.as_os_str().encode_wide())
    {
        *slot = unit;
    }
    let filter = wide("All files (*.*)\0*.*\0Text (*.txt)\0*.txt\0Markdown (*.md)\0*.md\0");
    let extension = wide("txt");
    let mut options: OPENFILENAMEW = std::mem::zeroed();
    options.size = std::mem::size_of::<OPENFILENAMEW>() as u32;
    options.owner = hwnd;
    options.filter = filter.as_ptr();
    options.file = file.as_mut_ptr();
    options.max_file = file.len() as u32;
    options.flags = flags;
    options.default_extension = extension.as_ptr();
    if dialog(&mut options) == 0 {
        return None;
    }
    let end = file.iter().position(|unit| *unit == 0)?;
    Some(std::ffi::OsString::from_wide(&file[..end]).into())
}

type Version = (usize, usize);

fn core_text(app: &mut crate::App, id: TabId, limit: usize) -> Option<(String, Version)> {
    let tab = app.tab_mut(id).ok()?;
    let scanned = tab.buffer.scanned_len();
    let text = tab.buffer.slice(0, scanned.min(limit)).ok()?;
    Some((text, (tab.undo.current(), scanned)))
}

unsafe fn control_text(edit: HWND) -> Vec<u16> {
    let length = super::GetWindowTextLengthW(edit).max(0) as usize;
    let mut buffer = vec![0u16; length + 1];
    let written = super::GetWindowTextW(edit, buffer.as_mut_ptr(), buffer.len() as i32);
    buffer.truncate(written.max(0) as usize);
    buffer
}

unsafe fn selection(edit: HWND) -> (usize, usize) {
    let (mut start, mut end) = (0u32, 0u32);
    super::SendMessageW(
        edit,
        EM_GETSEL,
        &mut start as *mut u32 as WPARAM,
        &mut end as *mut u32 as LPARAM,
    );
    (start as usize, end as usize)
}

unsafe fn set_text(edit: HWND, units: &[u16], (start, end): (usize, usize)) {
    let mut text = units.to_vec();
    text.push(0);
    super::SendMessageW(edit, WM_SETTEXT, 0, text.as_ptr() as LPARAM);
    super::SendMessageW(edit, EM_SETSEL, start, end as LPARAM);
    super::SendMessageW(edit, EM_SCROLLCARET, 0, 0);
}
