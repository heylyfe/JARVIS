use crate::settings::{NotepadSettings, SettingsPanel, SettingsTab, SyntaxTheme};
use crate::theme::Theme;
use ::settings::ThemePreference;
use syntax_highlight::Scope;

const FONT_FAMILY_ID: usize = 0x4f01;
const FONT_SIZE_ID: usize = 0x4f02;
const WRAP_ENABLED_ID: usize = 0x4f03;
const WRAP_COLUMNS_ID: usize = 0x4f04;
const THEME_ID: usize = 0x4f05;
const SYNTAX_ID: usize = 0x4f06;
const PREVIEW_IDS: [usize; 3] = [0x4f07, 0x4f08, 0x4f09];
const TAB_ID: usize = 0x4f0a;
const IDOK: usize = 1;
const IDCANCEL: usize = 2;
const WM_COMMAND: u32 = 0x0111;
const WM_NOTIFY: u32 = 0x004e;
const WM_KEYDOWN: u32 = 0x0100;
const WM_CLOSE: u32 = 0x0010;
const WM_DESTROY: u32 = 0x0002;
const WM_NCDESTROY: u32 = 0x0081;
const WM_ERASEBKGND: u32 = 0x0014;
const WM_CTLCOLOREDIT: u32 = 0x0133;
const WM_CTLCOLORSTATIC: u32 = 0x0138;
const WM_CTLCOLORBTN: u32 = 0x0135;
const WM_SETTEXT: u32 = 0x000c;
const WM_SETFONT: u32 = 0x0030;
const BM_GETCHECK: u32 = 0x00f0;
const BM_SETCHECK: u32 = 0x00f1;
const BST_CHECKED: usize = 1;
const CB_ADDSTRING: u32 = 0x0143;
const CB_SETCURSEL: u32 = 0x014e;
const CB_GETCURSEL: u32 = 0x0147;
const CBN_SELCHANGE: u32 = 0x0001;
const TCM_INSERTITEMW: u32 = 0x133e;
const TCM_SETCURSEL: u32 = 0x130c;
const TCM_GETCURSEL: u32 = 0x130b;
const TCN_SELCHANGE: u32 = (-551i32) as u32;
const TCIF_TEXT: u32 = 0x0001;
const ICC_TAB_CLASSES: u32 = 0x0000_0008;
const WS_OVERLAPPED: u32 = 0x0000_0000;
const WS_CAPTION: u32 = 0x00c0_0000;
const WS_SYSMENU: u32 = 0x0008_0000;
const WS_CHILD: u32 = 0x4000_0000;
const WS_VISIBLE: u32 = 0x1000_0000;
const WS_TABSTOP: u32 = 0x0001_0000;
const WS_VSCROLL: u32 = 0x0020_0000;
const WS_BORDER: u32 = 0x0080_0000;
const WS_EX_CLIENTEDGE: u32 = 0x0000_0200;
const WS_EX_CONTROLPARENT: u32 = 0x0001_0000;
const ES_AUTOHSCROLL: u32 = 0x0080;
const SS_CENTERIMAGE: u32 = 0x0200;
const BS_AUTOCHECKBOX: u32 = 0x0000_0003;
const CBS_DROPDOWNLIST: u32 = 0x0000_0003;
const SW_HIDE: i32 = 0;
const SW_SHOW: i32 = 5;
const VK_RETURN: usize = 0x0d;
const VK_ESCAPE: usize = 0x1b;
const ERROR_CLASS_ALREADY_EXISTS: u32 = 1410;

#[repr(C)]
struct TCITEMW {
    mask: u32,
    dwState: u32,
    dwStateMask: u32,
    pszText: *mut u16,
    cchTextMax: i32,
    iImage: i32,
    lParam: isize,
}

#[repr(C)]
struct NMHDR {
    hwndFrom: super::HWND,
    idFrom: usize,
    code: u32,
}

#[repr(C)]
struct INITCOMMONCONTROLSEX {
    dwSize: u32,
    dwICC: u32,
}

#[link(name = "comctl32")]
extern "system" {
    fn InitCommonControlsEx(controls: *const INITCOMMONCONTROLSEX) -> super::Bool;
}

struct SettingsState {
    app: *mut crate::editor::App,
    owner: super::HWND,
    hwnd: super::HWND,
    instance: super::HINSTANCE,
    panel: SettingsPanel,
    tabs: super::HWND,
    font_family: super::HWND,
    font_size: super::HWND,
    wrap_enabled: super::HWND,
    wrap_columns: super::HWND,
    theme: super::HWND,
    syntax: super::HWND,
    previews: [super::HWND; 3],
    ok: super::HWND,
    cancel: super::HWND,
    pages: Vec<Vec<super::HWND>>,
    brush: super::HBRUSH,
    preview_brushes: [super::HBRUSH; 3],
}

pub(super) unsafe fn show(
    owner: super::HWND,
    instance: super::HINSTANCE,
    app: *mut crate::editor::App,
) -> Result<super::HWND, String> {
    if let Some(owner_state) = super::state_of(owner) {
        if !owner_state.settings_window.is_null()
            && super::IsWindow(owner_state.settings_window) != 0
        {
            super::SetForegroundWindow(owner_state.settings_window);
            return Ok(owner_state.settings_window);
        }
    }
    let panel = SettingsPanel::open_default().map_err(|error| error.to_string())?;
    let theme = panel.values().ui_theme(super::system_theme());
    let brush = super::CreateSolidBrush(super::colorref(theme.background()));
    let class_name = super::wide("LyfeOSNotepadSettingsWindow");
    let mut class: super::WNDCLASSW = std::mem::zeroed();
    class.lpfnWndProc = Some(window_proc);
    class.hInstance = instance;
    class.hbrBackground = std::ptr::null_mut();
    class.lpszClassName = class_name.as_ptr();
    class.hCursor = super::GetStockObject(32512);
    if super::RegisterClassW(&class) == 0 && super::GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
        return Err(format!("RegisterClassW failed: {}", super::GetLastError()));
    }
    let title = super::wide("Notepad — Settings");
    let hwnd = super::CreateWindowExW(
        WS_EX_CONTROLPARENT,
        class_name.as_ptr(),
        title.as_ptr(),
        WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU,
        0x8000_0000u32 as i32,
        0x8000_0000u32 as i32,
        580,
        430,
        owner,
        std::ptr::null_mut(),
        instance,
        std::ptr::null_mut(),
    );
    if hwnd.is_null() {
        super::DeleteObject(brush);
        return Err(format!("CreateWindowExW failed: {}", super::GetLastError()));
    }
    let state = Box::new(SettingsState {
        app,
        owner,
        hwnd,
        instance,
        panel,
        tabs: std::ptr::null_mut(),
        font_family: std::ptr::null_mut(),
        font_size: std::ptr::null_mut(),
        wrap_enabled: std::ptr::null_mut(),
        wrap_columns: std::ptr::null_mut(),
        theme: std::ptr::null_mut(),
        syntax: std::ptr::null_mut(),
        previews: [std::ptr::null_mut(); 3],
        ok: std::ptr::null_mut(),
        cancel: std::ptr::null_mut(),
        pages: vec![Vec::new(), Vec::new(), Vec::new(), Vec::new()],
        brush,
        preview_brushes: [std::ptr::null_mut(); 3],
    });
    super::SetWindowLongPtrW(hwnd, super::GWLP_USERDATA, Box::into_raw(state) as isize);
    let Some(state) = state_of(hwnd) else {
        return Err("settings state was not initialized".to_string());
    };
    initialize(state);
    super::ShowWindow(hwnd, SW_SHOW);
    super::UpdateWindow(hwnd);
    Ok(hwnd)
}

unsafe fn state_of(hwnd: super::HWND) -> Option<&'static mut SettingsState> {
    let pointer = super::GetWindowLongPtrW(hwnd, super::GWLP_USERDATA);
    if pointer == 0 {
        None
    } else {
        Some(&mut *(pointer as *mut SettingsState))
    }
}

unsafe fn initialize(state: &mut SettingsState) {
    let common = INITCOMMONCONTROLSEX {
        dwSize: std::mem::size_of::<INITCOMMONCONTROLSEX>() as u32,
        dwICC: ICC_TAB_CLASSES,
    };
    InitCommonControlsEx(&common);
    state.tabs = create_control(
        state,
        "SysTabControl32",
        "",
        WS_CHILD | WS_VISIBLE | WS_TABSTOP,
        12,
        12,
        520,
        300,
        TAB_ID,
    );
    for (index, tab) in SettingsTab::ALL.iter().enumerate() {
        let text = super::wide(tab.title());
        let mut item: TCITEMW = std::mem::zeroed();
        item.mask = TCIF_TEXT;
        item.pszText = text.as_ptr() as *mut u16;
        super::SendMessageW(
            state.tabs,
            TCM_INSERTITEMW,
            index,
            &item as *const TCITEMW as isize,
        );
    }
    super::SendMessageW(state.tabs, TCM_SETCURSEL, 0, 0);

    let family_label = create_control(state, "Static", "Family", WS_CHILD, 28, 52, 100, 24, 0);
    state.font_family = create_control(
        state,
        "Edit",
        "",
        WS_CHILD | WS_TABSTOP | ES_AUTOHSCROLL,
        140,
        48,
        360,
        28,
        FONT_FAMILY_ID,
    );
    let size_label = create_control(state, "Static", "Size (8–72)", WS_CHILD, 28, 92, 100, 24, 0);
    state.font_size = create_control(
        state,
        "Edit",
        "",
        WS_CHILD | WS_TABSTOP | ES_AUTOHSCROLL,
        140,
        88,
        120,
        28,
        FONT_SIZE_ID,
    );
    state.pages[0] = vec![family_label, state.font_family, size_label, state.font_size];

    state.wrap_enabled = create_control(
        state,
        "Button",
        "Enable word wrap",
        WS_CHILD | WS_TABSTOP | BS_AUTOCHECKBOX,
        28,
        48,
        400,
        28,
        WRAP_ENABLED_ID,
    );
    let columns_label = create_control(
        state,
        "Static",
        "Columns (20–500)",
        WS_CHILD,
        28,
        92,
        110,
        24,
        0,
    );
    state.wrap_columns = create_control(
        state,
        "Edit",
        "",
        WS_CHILD | WS_TABSTOP | ES_AUTOHSCROLL,
        150,
        88,
        120,
        28,
        WRAP_COLUMNS_ID,
    );
    state.pages[1] = vec![state.wrap_enabled, columns_label, state.wrap_columns];

    let theme_label = create_control(
        state,
        "Static",
        "Interface theme",
        WS_CHILD,
        28,
        52,
        120,
        24,
        0,
    );
    state.theme = create_control(
        state,
        "ComboBox",
        "",
        WS_CHILD | WS_TABSTOP | WS_VSCROLL | CBS_DROPDOWNLIST,
        160,
        48,
        280,
        120,
        THEME_ID,
    );
    let theme_note = create_control(
        state,
        "Static",
        "System reads the current Windows app theme. All surfaces stay solid.",
        WS_CHILD,
        28,
        94,
        480,
        48,
        0,
    );
    state.pages[2] = vec![theme_label, state.theme, theme_note];

    let syntax_label = create_control(
        state,
        "Static",
        "Syntax colours",
        WS_CHILD,
        28,
        52,
        120,
        24,
        0,
    );
    state.syntax = create_control(
        state,
        "ComboBox",
        "",
        WS_CHILD | WS_TABSTOP | WS_VSCROLL | CBS_DROPDOWNLIST,
        160,
        48,
        280,
        120,
        SYNTAX_ID,
    );
    state.pages[3] = vec![syntax_label, state.syntax];
    for (index, text) in ["keyword", "string", "comment"].into_iter().enumerate() {
        let preview = create_control(
            state,
            "Static",
            text,
            WS_CHILD | SS_CENTERIMAGE | WS_BORDER,
            28 + (index as i32) * 164,
            104,
            152,
            36,
            PREVIEW_IDS[index],
        );
        state.previews[index] = preview;
        state.pages[3].push(preview);
    }

    state.ok = create_control(
        state,
        "Button",
        "OK",
        WS_CHILD | WS_VISIBLE | WS_TABSTOP,
        356,
        348,
        88,
        30,
        IDOK,
    );
    state.cancel = create_control(
        state,
        "Button",
        "Cancel",
        WS_CHILD | WS_VISIBLE | WS_TABSTOP,
        452,
        348,
        88,
        30,
        IDCANCEL,
    );
    let font = super::ui_font();
    for page in &state.pages {
        for control in page {
            super::SendMessageW(*control, WM_SETFONT, font as usize, 1);
        }
    }
    for control in [state.tabs, state.ok, state.cancel] {
        super::SendMessageW(control, WM_SETFONT, font as usize, 1);
    }
    set_initial_values(state);
    select_tab(state, SettingsTab::Font);
}

#[allow(clippy::too_many_arguments)]
unsafe fn create_control(
    state: &mut SettingsState,
    class: &str,
    text: &str,
    style: u32,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    id: usize,
) -> super::HWND {
    let class = super::wide(class);
    let text = super::wide(text);
    let ex_style = if matches!(id, FONT_FAMILY_ID | FONT_SIZE_ID | WRAP_COLUMNS_ID)
        || PREVIEW_IDS.contains(&id)
    {
        WS_EX_CLIENTEDGE
    } else {
        0
    };
    super::CreateWindowExW(
        ex_style,
        class.as_ptr(),
        text.as_ptr(),
        style,
        x,
        y,
        width,
        height,
        state.hwnd,
        id as super::Handle,
        state.instance,
        std::ptr::null_mut(),
    )
}

unsafe fn set_initial_values(state: &mut SettingsState) {
    let values = state.panel.values().clone();
    set_text(state.font_family, &values.font_family);
    set_text(state.font_size, &values.font_size.to_string());
    set_text(state.wrap_columns, &values.wrap_columns.to_string());
    super::SendMessageW(
        state.wrap_enabled,
        BM_SETCHECK,
        if values.wrap { BST_CHECKED } else { 0 },
        0,
    );
    fill_combo(
        state.theme,
        &["System", "Light", "Dark", "High contrast"],
        theme_index(values.theme),
    );
    fill_combo(
        state.syntax,
        &["Match theme", "Dark", "Light", "High contrast"],
        SyntaxTheme::ALL
            .iter()
            .position(|theme| *theme == values.syntax)
            .unwrap_or(0),
    );
}

unsafe fn fill_combo(combo: super::HWND, labels: &[&str], selected: usize) {
    for label in labels {
        let label = super::wide(label);
        super::SendMessageW(combo, CB_ADDSTRING, 0, label.as_ptr() as isize);
    }
    super::SendMessageW(combo, CB_SETCURSEL, selected, 0);
}

fn theme_index(theme: ThemePreference) -> usize {
    match theme {
        ThemePreference::System => 0,
        ThemePreference::Light => 1,
        ThemePreference::Dark => 2,
        ThemePreference::HighContrast => 3,
    }
}

unsafe fn select_tab(state: &mut SettingsState, tab: SettingsTab) {
    state.panel.select_tab(tab);
    for page in &state.pages {
        for control in page {
            super::ShowWindow(*control, SW_HIDE);
        }
    }
    let index = SettingsTab::ALL
        .iter()
        .position(|candidate| *candidate == tab)
        .unwrap_or(0);
    for control in &state.pages[index] {
        super::ShowWindow(*control, SW_SHOW);
    }
    super::SendMessageW(state.tabs, TCM_SETCURSEL, index, 0);
}

unsafe fn save(hwnd: super::HWND, state: &mut SettingsState) {
    let candidate = match read_candidate(state) {
        Ok(candidate) => candidate,
        Err(error) => {
            super::error_box(hwnd, &error);
            return;
        }
    };
    if let Err(error) = state.panel.set_values(&mut *state.app, candidate) {
        super::error_box(hwnd, &format!("Settings were not saved: {error}"));
        return;
    }
    super::apply_settings(state.owner, state.panel.values().clone());
    super::DestroyWindow(hwnd);
}

unsafe fn read_candidate(state: &SettingsState) -> Result<NotepadSettings, String> {
    let font_size = window_text(state.font_size)
        .trim()
        .parse::<i64>()
        .map_err(|_| "Font size must be a whole number from 8 to 72.".to_string())?;
    let wrap_columns = window_text(state.wrap_columns)
        .trim()
        .parse::<usize>()
        .map_err(|_| "Wrap columns must be a whole number from 20 to 500.".to_string())?;
    let theme = match combo_selection(state.theme)? {
        0 => ThemePreference::System,
        1 => ThemePreference::Light,
        2 => ThemePreference::Dark,
        3 => ThemePreference::HighContrast,
        _ => return Err("Choose a valid interface theme.".to_string()),
    };
    let syntax = SyntaxTheme::ALL
        .get(combo_selection(state.syntax)?)
        .copied()
        .ok_or_else(|| "Choose a valid syntax colour theme.".to_string())?;
    Ok(NotepadSettings {
        font_family: window_text(state.font_family),
        font_size,
        wrap: super::SendMessageW(state.wrap_enabled, BM_GETCHECK, 0, 0) == BST_CHECKED as isize,
        wrap_columns,
        theme,
        syntax,
    })
}

unsafe fn combo_selection(combo: super::HWND) -> Result<usize, String> {
    let selected = super::SendMessageW(combo, CB_GETCURSEL, 0, 0);
    if selected < 0 {
        Err("Choose a value from the list.".to_string())
    } else {
        Ok(selected as usize)
    }
}

unsafe fn set_text(hwnd: super::HWND, text: &str) {
    let text = super::wide(text);
    super::SendMessageW(hwnd, WM_SETTEXT, 0, text.as_ptr() as isize);
}

unsafe fn window_text(hwnd: super::HWND) -> String {
    let length = super::GetWindowTextLengthW(hwnd);
    let mut buffer = vec![0u16; length as usize + 1];
    let written = super::GetWindowTextW(hwnd, buffer.as_mut_ptr(), buffer.len() as i32);
    String::from_utf16_lossy(&buffer[..written as usize])
}

unsafe fn selected_syntax(state: &SettingsState) -> SyntaxTheme {
    combo_selection(state.syntax)
        .ok()
        .and_then(|index| SyntaxTheme::ALL.get(index).copied())
        .unwrap_or(state.panel.values().syntax)
}

unsafe fn selected_theme(state: &SettingsState) -> ThemePreference {
    match combo_selection(state.theme) {
        Ok(0) => ThemePreference::System,
        Ok(1) => ThemePreference::Light,
        Ok(2) => ThemePreference::Dark,
        Ok(3) => ThemePreference::HighContrast,
        _ => state.panel.values().theme,
    }
}

unsafe extern "system" fn window_proc(
    hwnd: super::HWND,
    msg: u32,
    wparam: super::WPARAM,
    lparam: super::LPARAM,
) -> super::LRESULT {
    match msg {
        WM_COMMAND => {
            let Some(state) = state_of(hwnd) else {
                return 0;
            };
            let id = wparam & 0xFFFF;
            let notification = (wparam >> 16) as u32;
            if id == IDOK {
                save(hwnd, state);
            } else if id == IDCANCEL {
                super::DestroyWindow(hwnd);
            } else if matches!(id, SYNTAX_ID | THEME_ID) && notification == CBN_SELCHANGE {
                for preview in state.previews {
                    super::InvalidateRect(preview, std::ptr::null(), 1);
                }
            }
            0
        }
        WM_NOTIFY => {
            let header = lparam as *const NMHDR;
            if !header.is_null()
                && (*header).code == TCN_SELCHANGE
                && (*header).hwndFrom
                    == state_of(hwnd)
                        .map(|state| state.tabs)
                        .unwrap_or(std::ptr::null_mut())
            {
                if let Some(state) = state_of(hwnd) {
                    let selected = super::SendMessageW(state.tabs, TCM_GETCURSEL, 0, 0);
                    if let Some(tab) = SettingsTab::ALL.get(selected.max(0) as usize).copied() {
                        select_tab(state, tab);
                    }
                }
            }
            0
        }
        WM_KEYDOWN if wparam == VK_ESCAPE => {
            super::DestroyWindow(hwnd);
            0
        }
        WM_KEYDOWN if wparam == VK_RETURN => {
            if let Some(state) = state_of(hwnd) {
                save(hwnd, state);
            }
            0
        }
        WM_ERASEBKGND => {
            if let Some(state) = state_of(hwnd) {
                let mut rect: super::RECT = std::mem::zeroed();
                super::GetClientRect(hwnd, &mut rect);
                super::FillRect(wparam as super::HDC, &rect, state.brush);
            }
            1
        }
        WM_CTLCOLOREDIT | WM_CTLCOLORSTATIC | WM_CTLCOLORBTN => {
            let Some(state) = state_of(hwnd) else {
                return 0;
            };
            let control = lparam as super::HWND;
            if let Some(index) = state
                .previews
                .iter()
                .position(|preview| *preview == control)
            {
                color_preview(state, wparam, index)
            } else {
                color_control(state, wparam)
            }
        }
        WM_CLOSE => {
            super::DestroyWindow(hwnd);
            0
        }
        WM_DESTROY => 0,
        WM_NCDESTROY => {
            let pointer = super::GetWindowLongPtrW(hwnd, super::GWLP_USERDATA);
            if pointer != 0 {
                super::SetWindowLongPtrW(hwnd, super::GWLP_USERDATA, 0);
                let state = Box::from_raw(pointer as *mut SettingsState);
                super::DeleteObject(state.brush);
                for brush in state.preview_brushes {
                    if !brush.is_null() {
                        super::DeleteObject(brush);
                    }
                }
            }
            super::DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        _ => super::DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

unsafe fn color_preview(state: &mut SettingsState, wparam: super::WPARAM, index: usize) -> isize {
    let resolved = selected_syntax(state).resolve(selected_theme(state), super::system_theme());
    let theme = Theme::by_name(resolved.as_str());
    let scope = [Scope::Keyword, Scope::String, Scope::Comment][index];
    super::SetTextColor(wparam as super::HDC, super::colorref(theme.syntax(scope)));
    super::SetBkColor(wparam as super::HDC, super::colorref(theme.background()));
    let brush = super::CreateSolidBrush(super::colorref(theme.background()));
    let old = std::mem::replace(&mut state.preview_brushes[index], brush);
    if !old.is_null() {
        super::DeleteObject(old);
    }
    brush as isize
}

unsafe fn color_control(state: &SettingsState, wparam: super::WPARAM) -> isize {
    let theme = state.panel.values().ui_theme(super::system_theme());
    super::SetTextColor(wparam as super::HDC, super::colorref(theme.foreground()));
    super::SetBkColor(wparam as super::HDC, super::colorref(theme.background()));
    state.brush as isize
}
