use super::{
    error_box, layout as layout_main, refresh, show_graph, show_settings, typing, wide, Handle,
    UiState, ES_AUTOHSCROLL, HINSTANCE, HWND, LPARAM, SW_HIDE, SW_SHOW, VK_DOWN, VK_ESCAPE,
    VK_RETURN, VK_UP, WM_SETFONT, WM_SETTEXT, WPARAM, WS_CHILD, WS_HSCROLL, WS_VSCROLL,
};
use crate::palette::{
    CommandId, CommandPalette, PaletteItem, PaletteItemId, PaletteMode, PaletteOutcome,
};

const QUERY_ID: usize = 0x4e01;
const LIST_ID: usize = 0x4e02;
const LABEL_ID: usize = 0x4e03;
const EN_CHANGE: u32 = 0x0300;
const LBN_SELCHANGE: u32 = 0x0001;
const LBN_DBLCLK: u32 = 0x0002;
const LB_ADDSTRING: u32 = 0x0180;
const LB_RESETCONTENT: u32 = 0x0184;
const LB_SETCURSEL: u32 = 0x0186;
const LB_GETCURSEL: u32 = 0x0188;
const WS_TABSTOP: u32 = 0x0001_0000;
const WS_BORDER: u32 = 0x0080_0000;
const WS_EX_CLIENTEDGE: u32 = 0x0000_0200;
const LBS_NOTIFY: u32 = 0x0001;
const LBS_NOINTEGRALHEIGHT: u32 = 0x0100;
const PALETTE_HEIGHT: i32 = 232;

pub(super) struct PalettePanel {
    core: CommandPalette,
    items: Vec<PaletteItem>,
    query: HWND,
    list: HWND,
    label: HWND,
    pub(super) visible: bool,
    updating: bool,
}

impl PalettePanel {
    pub(super) unsafe fn new(parent: HWND, instance: HINSTANCE) -> Self {
        let label = create_control(
            parent,
            instance,
            "Static",
            "Commands",
            WS_CHILD | WS_BORDER,
            LABEL_ID,
        );
        let query = create_control(
            parent,
            instance,
            "Edit",
            "",
            WS_CHILD | WS_TABSTOP | ES_AUTOHSCROLL,
            QUERY_ID,
        );
        let list = create_control(
            parent,
            instance,
            "ListBox",
            "",
            WS_CHILD
                | WS_TABSTOP
                | WS_VSCROLL
                | WS_HSCROLL
                | WS_BORDER
                | LBS_NOTIFY
                | LBS_NOINTEGRALHEIGHT,
            LIST_ID,
        );
        let font = super::ui_font();
        for control in [label, query, list] {
            super::SendMessageW(control, WM_SETFONT, font as WPARAM, 1);
        }
        Self {
            core: CommandPalette::new(),
            items: Vec::new(),
            query,
            list,
            label,
            visible: false,
            updating: false,
        }
    }
}

unsafe fn create_control(
    parent: HWND,
    instance: HINSTANCE,
    class: &str,
    text: &str,
    style: u32,
    id: usize,
) -> HWND {
    let class = wide(class);
    let text = wide(text);
    let ex_style = if id == QUERY_ID { WS_EX_CLIENTEDGE } else { 0 };
    super::CreateWindowExW(
        ex_style,
        class.as_ptr(),
        text.as_ptr(),
        style,
        0,
        0,
        100,
        24,
        parent,
        id as Handle,
        instance,
        std::ptr::null_mut(),
    )
}

pub(super) unsafe fn show(hwnd: HWND, state: &mut UiState, mode: PaletteMode) {
    if matches!(
        mode,
        PaletteMode::VaultNotes | PaletteMode::VaultSearch | PaletteMode::Tasks
    ) && (*state.app).vault.is_none()
    {
        if let Err(error) = (*state.app).open_default_vault() {
            error_box(hwnd, &format!("Open vault failed: {error}"));
            return;
        }
    }
    state.palette.visible = false;
    state.palette.core.set_mode(mode);
    let empty = wide("");
    super::SendMessageW(state.palette.query, WM_SETTEXT, 0, empty.as_ptr() as LPARAM);
    state.palette.visible = true;
    for control in [state.palette.label, state.palette.query, state.palette.list] {
        super::ShowWindow(control, SW_SHOW);
    }
    refresh_items(state);
    super::SetFocus(state.palette.query);
    layout_main(hwnd, state);
}

pub(super) unsafe fn hide(hwnd: HWND, state: &mut UiState) {
    state.palette.visible = false;
    for control in [state.palette.label, state.palette.query, state.palette.list] {
        super::ShowWindow(control, SW_HIDE);
    }
    super::SetFocus(state.edit);
    layout_main(hwnd, state);
    refresh(hwnd);
}

/// `height` is the room above the status bar. Tasks takes all of it.
pub(super) unsafe fn layout(state: &UiState, width: i32, height: i32) -> i32 {
    if !state.palette.visible {
        return 0;
    }
    super::MoveWindow(state.palette.label, 0, 0, width, 24, 1);
    super::MoveWindow(state.palette.query, 0, 24, width, 28, 1);
    let panel = if state.palette.core.mode() == PaletteMode::Tasks {
        height.max(PALETTE_HEIGHT)
    } else {
        PALETTE_HEIGHT
    };
    super::MoveWindow(state.palette.list, 0, 52, width, panel - 52, 1);
    panel
}

unsafe fn refresh_items(state: &mut UiState) {
    state.palette.updating = true;
    let result = state.palette.core.items(&mut *state.app);
    let mut failed = false;
    match result {
        Ok(items) => state.palette.items = items,
        Err(error) => {
            failed = true;
            state.palette.items.clear();
            let message = wide(&format!("{} — {error}", state.palette.core.mode().title()));
            super::SendMessageW(
                state.palette.label,
                WM_SETTEXT,
                0,
                message.as_ptr() as LPARAM,
            );
        }
    }
    super::SendMessageW(state.palette.list, LB_RESETCONTENT, 0, 0);
    for item in &state.palette.items {
        let text = wide(&format!("{} — {}", item.title, item.subtitle));
        super::SendMessageW(state.palette.list, LB_ADDSTRING, 0, text.as_ptr() as LPARAM);
    }
    if !state.palette.items.is_empty() {
        let selected = state
            .palette
            .core
            .selected_index()
            .min(state.palette.items.len() - 1);
        super::SendMessageW(state.palette.list, LB_SETCURSEL, selected, 0);
        let label = wide(&format!(
            "{} — {} item(s)",
            state.palette.core.mode().title(),
            state.palette.items.len()
        ));
        super::SendMessageW(state.palette.label, WM_SETTEXT, 0, label.as_ptr() as LPARAM);
    } else if !failed {
        let label = wide(&format!(
            "{} — no matches",
            state.palette.core.mode().title()
        ));
        super::SendMessageW(state.palette.label, WM_SETTEXT, 0, label.as_ptr() as LPARAM);
    }
    state.palette.updating = false;
}

pub(super) unsafe fn handle_command(
    hwnd: HWND,
    state: &mut UiState,
    wparam: WPARAM,
    lparam: LPARAM,
) -> bool {
    if !state.palette.visible || state.palette.updating {
        return false;
    }
    let id = wparam & 0xFFFF;
    let notification = (wparam >> 16) as u32;
    let control = lparam as HWND;
    if id == QUERY_ID && notification == EN_CHANGE && control == state.palette.query {
        let query = window_text(control);
        state.palette.core.set_query(&query);
        refresh_items(state);
        true
    } else if id == LIST_ID && notification == LBN_SELCHANGE && control == state.palette.list {
        select_list_row(state);
        true
    } else if id == LIST_ID && notification == LBN_DBLCLK && control == state.palette.list {
        execute(hwnd, state);
        true
    } else {
        false
    }
}

pub(super) unsafe fn handle_key(hwnd: HWND, state: &mut UiState, key: WPARAM) -> bool {
    if !state.palette.visible {
        return false;
    }
    match key {
        key if key == VK_ESCAPE as usize => {
            hide(hwnd, state);
            true
        }
        key if key == VK_UP as usize || key == VK_DOWN as usize => {
            let delta = if key == VK_UP as usize { -1 } else { 1 };
            let count = state.palette.items.len();
            state.palette.core.move_selection(delta, count);
            let selected = state.palette.core.selected_index();
            super::SendMessageW(state.palette.list, LB_SETCURSEL, selected, 0);
            true
        }
        key if key == VK_RETURN as usize => {
            execute(hwnd, state);
            true
        }
        _ => false,
    }
}

unsafe fn select_list_row(state: &mut UiState) {
    let selected = super::SendMessageW(state.palette.list, LB_GETCURSEL, 0, 0);
    if selected >= 0 {
        let current = state.palette.core.selected_index() as isize;
        state
            .palette
            .core
            .move_selection(selected as isize - current, state.palette.items.len());
    }
}

unsafe fn execute(hwnd: HWND, state: &mut UiState) {
    select_list_row(state);
    let selected = state.palette.core.selected_index();
    let Some(item) = state.palette.items.get(selected).cloned() else {
        return;
    };
    if item.id == PaletteItemId::Command(CommandId::Save) {
        typing::save(hwnd, state, false);
        hide(hwnd, state);
        return;
    }
    let outcome = state.palette.core.execute(&mut *state.app, &item);
    match outcome {
        Ok(PaletteOutcome::Close) => hide(hwnd, state),
        Ok(PaletteOutcome::ModeChanged) => {
            refresh_items(state);
            layout_main(hwnd, state);
            super::SetFocus(state.palette.query);
        }
        Ok(PaletteOutcome::Window(command)) => {
            hide(hwnd, state);
            super::run_command(hwnd, state, command);
        }
        Ok(PaletteOutcome::OpenSettings) => {
            hide(hwnd, state);
            show_settings(hwnd, state);
        }
        Ok(PaletteOutcome::OpenGraph) => {
            hide(hwnd, state);
            show_graph(hwnd, state);
        }
        Ok(PaletteOutcome::OpenCards) => {
            hide(hwnd, state);
            // Its own process, so a round goes on when Notepad closes.
            let opened = std::env::current_exe()
                .and_then(|exe| std::process::Command::new(exe).arg("cards").spawn());
            if let Err(error) = opened {
                error_box(hwnd, &format!("Flashcards could not open: {error}"));
            }
        }
        Ok(PaletteOutcome::OpenBoard) => {
            hide(hwnd, state);
            super::show_board(hwnd, state);
        }
        Err(error) => error_box(hwnd, &format!("Command failed: {error}")),
    }
}

/// Give the keyboard to the text, or to the palette's search box.
pub(super) unsafe fn focus(state: &UiState) {
    super::SetFocus(if state.palette.visible {
        state.palette.query
    } else {
        state.edit
    });
}

unsafe fn window_text(hwnd: HWND) -> String {
    let length = super::GetWindowTextLengthW(hwnd);
    let mut buffer = vec![0u16; length as usize + 1];
    let written = super::GetWindowTextW(hwnd, buffer.as_mut_ptr(), buffer.len() as i32);
    String::from_utf16_lossy(&buffer[..written as usize])
}
