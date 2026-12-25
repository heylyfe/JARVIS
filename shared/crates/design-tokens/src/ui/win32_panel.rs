//! One small tool window for apps that only need fields, a list, a row of
//! buttons and a status line (Archive, Recovery, Settings, Packages).

use super::canvas::{self, button_face, Canvas, Look, CENTER, LEFT, RIGHT};
use super::*;
use crate::pets::Pet;
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::sync::Arc;
use windows_sys::Win32::System::Com::{CoInitializeEx, CoTaskMemFree, COINIT_APARTMENTTHREADED};
use windows_sys::Win32::UI::Controls::Dialogs as dialogs;
use windows_sys::Win32::UI::Shell as shell;

// Label styles, from winuser.h.
const SS_NOPREFIX: u32 = 0x80;
const SS_CENTERIMAGE: u32 = 0x200;
const SS_EDITCONTROL: u32 = 0x2000;
const SS_ENDELLIPSIS: u32 = 0x4000;
const IDC_LIST: i32 = 100;
const IDC_FIELD: i32 = 200;
const IDC_BUTTON: i32 = 300;
const WM_WAKE: u32 = ui::WM_APP + 1;
const EDGE: i32 = 20;
const LABEL_WIDTH: i32 = 88;
const FIELD: i32 = 40;
const ROW: i32 = 60;
/// Where a row's switch can be pressed, from the right.
const SWITCH_ZONE: i32 = 72;

pub struct Field {
    pub label: &'static str,
    /// Shows dots instead of the text.
    pub secret: bool,
}

pub struct Spec {
    pub class: &'static str,
    pub title: &'static str,
    pub icon: IconKind,
    /// Also the smallest size, in 96-DPI pixels.
    pub size: (i32, i32),
    /// Shown at the top while there is nothing else to say.
    pub intro: &'static str,
    pub fields: &'static [Field],
    /// Read out as the list's name.
    pub list: &'static str,
    /// The first one is the primary button.
    pub buttons: &'static [&'static str],
    /// Starting the app again shows the open window instead of a second one.
    pub single: bool,
}

/// What is drawn on a row's round badge.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Mark {
    /// Up to four letters.
    Text(String),
    Folder,
    Check,
    Plus,
    /// A pixel pet, without a badge behind it.
    Pet(Arc<Pet>),
    /// The app's logo, right of the title instead of on a badge.
    Logo(IconKind),
    /// Another program's own icon, without a badge behind it.
    Icon(Arc<AppIcon>),
}

/// An icon that is freed when nothing shows it any more.
#[derive(Debug, PartialEq, Eq)]
pub struct AppIcon(isize);

impl AppIcon {
    /// Number `index` of the icons in a program or `.ico` file, `side` pixels large.
    pub fn from_file(file: &str, index: i32, side: i32) -> Option<Self> {
        // Windows takes at most 260 letters here.
        let name = wide(file);
        let mut path = [0; 260];
        path.get_mut(..name.len())?.copy_from_slice(&name);
        let (mut icon, path) = (null_mut(), path.as_ptr());
        unsafe {
            ui::PrivateExtractIconsW(path, index, side, side, &mut icon, null_mut(), 1, 0);
        }
        (!icon.is_null()).then_some(Self(icon as isize))
    }

    /// A square of `0xAARRGGBB`, colours multiplied by A.
    pub fn from_pixels(pixels: &[u32], side: u32) -> Option<Self> {
        let straight = |pixel: &u32| {
            let [b, g, r, a] = pixel.to_le_bytes();
            let full = |c: u8| (u32::from(c) * 255 / u32::from(a.max(1))).min(255) as u8;
            [full(b), full(g), full(r), a]
        };
        let icon = icon_of(side as i32, |_| pixels.iter().flat_map(straight).collect());
        (!icon.is_null()).then_some(Self(icon as isize))
    }

    pub(super) fn handle(&self) -> ui::HICON {
        self.0 as ui::HICON
    }
}

impl Drop for AppIcon {
    fn drop(&mut self) {
        unsafe { ui::DestroyIcon(self.handle()) };
    }
}

/// What stands at the right of a row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum End {
    Text(String),
    /// Words on a pastel pill.
    Chip(String, &'static str),
    /// Pressing it, or Space, sends [`Event::Open`].
    Switch(bool),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    pub title: String,
    /// A muted line below the title; may be empty.
    pub detail: String,
    /// A pastel from the palette, and what is on it.
    pub badge: Option<(&'static str, Mark)>,
    pub end: End,
}

impl Item {
    /// What a screen reader says.
    fn spoken(&self) -> String {
        let end = match &self.end {
            End::Text(text) | End::Chip(text, _) => text,
            End::Switch(true) => "On",
            End::Switch(false) => "Off",
        };
        let parts = [&self.title, end, &self.detail];
        let parts: Vec<_> = parts.into_iter().filter(|part| !part.is_empty()).collect();
        parts.join(", ")
    }
}

/// What an empty list shows instead.
#[derive(Clone, Debug, Default)]
struct Empty {
    title: String,
    hint: String,
    /// A dashed frame that says files can be dropped here.
    drop: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// The window is ready.
    Start,
    Button(usize),
    /// The person typed in a field.
    Typed(usize),
    /// Enter in a field.
    Submit(usize),
    Selected,
    /// Double click or Enter on a row.
    Open(usize),
    /// Files or folders dropped on the window.
    Files(Vec<PathBuf>),
    /// A [`Waker`] was used, at least once since the last one.
    Wake,
}

pub trait Panel {
    fn event(&mut self, view: &View, event: Event);

    /// Return `false` to keep the window open, for example to stop work first.
    fn closing(&mut self, _view: &View) -> bool {
        true
    }
}

/// Tells the window from any thread that there is something to read.
#[derive(Clone, Copy)]
pub struct Waker(isize);

impl Waker {
    pub fn wake(self) {
        unsafe {
            ui::PostMessageW(self.0 as foundation::HWND, WM_WAKE, 0, 0);
        }
    }
}

pub struct View {
    hwnd: foundation::HWND,
    intro: &'static str,
    headline: foundation::HWND,
    status: foundation::HWND,
    fields: Vec<(foundation::HWND, foundation::HWND)>,
    list_label: foundation::HWND,
    list: foundation::HWND,
    buttons: Vec<foundation::HWND>,
    items: RefCell<Vec<Item>>,
    empty: RefCell<Empty>,
    primary: Cell<usize>,
    form: Cell<Option<(usize, usize)>>,
}

impl View {
    pub fn waker(&self) -> Waker {
        Waker(self.hwnd as isize)
    }

    pub fn close(&self) {
        unsafe {
            ui::PostMessageW(self.hwnd, ui::WM_CLOSE, 0, 0);
        }
    }

    pub fn field(&self, index: usize) -> String {
        window_text(self.fields[index].1)
    }

    pub fn set_field(&self, index: usize, value: &str) {
        set_text(self.fields[index].1, value);
    }

    /// Selects the text too, so typing replaces it.
    pub fn focus_field(&self, index: usize) {
        let edit = self.fields[index].1;
        focus(edit);
        unsafe {
            ui::SendMessageW(edit, controls::EM_SETSEL, 0, -1);
        }
    }

    /// What is going on, or the window's introduction when it is empty.
    pub fn say(&self, text: &str) {
        set_text(self.status, if text.is_empty() { self.intro } else { text });
        self.arrange();
    }

    /// The big line at the top. An empty one takes no room.
    pub fn headline(&self, text: &str) {
        set_text(self.headline, text);
        self.arrange();
    }

    pub fn set_label(&self, field: usize, text: &str) {
        set_text(self.fields[field].0, text);
    }

    pub fn show_field(&self, index: usize, visible: bool) {
        let (label, edit) = self.fields[index];
        self.show(label, visible);
        self.show(edit, visible);
        self.arrange();
    }

    pub fn show_button(&self, index: usize, visible: bool) {
        self.show(self.buttons[index], visible);
        self.arrange();
    }

    fn show(&self, child: foundation::HWND, visible: bool) {
        unsafe {
            // A hidden control must not keep the keyboard.
            if !visible && input::GetFocus() == child {
                focus(self.list);
            }
            ui::ShowWindow(child, if visible { ui::SW_SHOWNA } else { ui::SW_HIDE });
        }
    }

    /// The one button that stands out.
    pub fn set_primary(&self, button: usize) {
        if self.primary.replace(button) != button {
            invalidate_tree(self.hwnd);
        }
    }

    /// Puts a field and its button on a card under the list. While the field
    /// is hidden there is no card, and the button is one of the others.
    pub fn set_form(&self, field: usize, button: usize) {
        field_on_card(self.fields[field].1);
        self.form.set(Some((field, button)));
        self.arrange();
    }

    /// Words for when the list is empty.
    pub fn set_empty(&self, title: &str, hint: &str, drop: bool) {
        self.empty.replace(Empty {
            title: title.into(),
            hint: hint.into(),
            drop,
        });
        unsafe {
            gdi::InvalidateRect(self.hwnd, null(), 0);
        }
    }

    fn arrange(&self) {
        unsafe {
            ui::SendMessageW(self.hwnd, ui::WM_SIZE, 0, 0);
        }
    }

    pub fn enable(&self, button: usize, enabled: bool) {
        unsafe {
            // A disabled control keeps the keyboard focus and swallows keys.
            if !enabled && input::GetFocus() == self.buttons[button] {
                focus(self.list);
            }
            input::EnableWindow(self.buttons[button], i32::from(enabled));
        }
    }

    pub fn set_button(&self, button: usize, text: &str) {
        set_text(self.buttons[button], text);
    }

    /// Replaces the list. Each row has a label and a value on the right.
    pub fn set_rows<'a>(&self, rows: impl IntoIterator<Item = (&'a str, &'a str)>) {
        self.set_items(rows.into_iter().map(|(label, value)| Item {
            title: label.into(),
            detail: String::new(),
            badge: None,
            end: End::Text(value.into()),
        }));
    }

    /// Replaces the list, and stays at the same place in it.
    pub fn set_items(&self, items: impl IntoIterator<Item = Item>) {
        let items: Vec<Item> = items.into_iter().collect();
        let texts: Vec<_> = items.iter().map(|item| wide(&item.spoken())).collect();
        self.items.replace(items);
        unsafe {
            let ask = |what, wparam, lparam| ui::SendMessageW(self.list, what, wparam, lparam);
            let top = ask(ui::LB_GETTOPINDEX, 0, 0).max(0) as usize;
            ask(ui::WM_SETREDRAW, 0, 0);
            ask(ui::LB_RESETCONTENT, 0, 0);
            for text in &texts {
                ask(ui::LB_ADDSTRING, 0, text.as_ptr() as isize);
            }
            ask(ui::LB_SETTOPINDEX, top, 0);
            ask(ui::WM_SETREDRAW, 1, 0);
            gdi::InvalidateRect(self.list, null(), 1);
        }
        self.arrange();
    }

    /// The same rows with other marks. Nothing moves or flickers.
    pub fn set_marks(&self, items: Vec<Item>) {
        self.items.replace(items);
        unsafe { gdi::InvalidateRect(self.list, null(), 0) };
    }

    /// `value` in pixels of this window's screen.
    pub fn px(&self, value: i32) -> i32 {
        let dpi = unsafe { hidpi::GetDpiForWindow(self.hwnd) }.max(96);
        Metrics::scale(value, dpi)
    }

    pub fn selected(&self) -> Option<usize> {
        usize::try_from(unsafe { ui::SendMessageW(self.list, ui::LB_GETCURSEL, 0, 0) }).ok()
    }

    pub fn select(&self, row: usize) {
        unsafe {
            ui::SendMessageW(self.list, ui::LB_SETCURSEL, row, 0);
        }
    }

    /// A yes/no question. No is the safe default.
    pub fn confirm(&self, question: &str) -> bool {
        self.ask(question, ui::MB_YESNO | ui::MB_DEFBUTTON2) == ui::IDYES
    }

    /// Yes, no, or `None` to stop altogether.
    pub fn confirm_or_cancel(&self, question: &str) -> Option<bool> {
        match self.ask(question, ui::MB_YESNOCANCEL | ui::MB_DEFBUTTON2) {
            ui::IDYES => Some(true),
            ui::IDNO => Some(false),
            _ => None,
        }
    }

    fn ask(&self, question: &str, buttons: u32) -> i32 {
        let question = wide(question);
        let title = wide(&window_text(self.hwnd));
        unsafe {
            ui::MessageBoxW(
                self.hwnd,
                question.as_ptr(),
                title.as_ptr(),
                buttons | ui::MB_ICONQUESTION,
            )
        }
    }

    /// `filter` is pairs of a name and its patterns: `[("Zip", "*.zip")]`.
    pub fn open_files(&self, title: &str, filter: &[(&str, &str)], many: bool) -> Vec<PathBuf> {
        let flags = dialogs::OFN_FILEMUSTEXIST
            | if many {
                dialogs::OFN_ALLOWMULTISELECT
            } else {
                0
            };
        self.file_dialog(title, filter, "", flags, false)
    }

    /// Asks where to save. Windows asks before an existing file is chosen.
    pub fn save_file(&self, title: &str, filter: &[(&str, &str)], name: &str) -> Option<PathBuf> {
        let flags = dialogs::OFN_OVERWRITEPROMPT;
        self.file_dialog(title, filter, name, flags, true).pop()
    }

    fn file_dialog(
        &self,
        title: &str,
        filter: &[(&str, &str)],
        name: &str,
        flags: u32,
        save: bool,
    ) -> Vec<PathBuf> {
        file_dialog(self.hwnd, title, filter, name, flags, save).unwrap_or_else(|error| {
            self.say(error);
            Vec::new()
        })
    }

    pub fn choose_folder(&self, title: &str) -> Option<PathBuf> {
        ask_folder(self.hwnd, title).unwrap_or_else(|error| {
            self.say(error);
            None
        })
    }
}

/// Asks for a folder.
pub fn ask_folder(owner: foundation::HWND, title: &str) -> Result<Option<PathBuf>, &'static str> {
    let title = wide(title);
    let info = shell::BROWSEINFOW {
        hwndOwner: owner,
        lpszTitle: title.as_ptr(),
        ulFlags: shell::BIF_RETURNONLYFSDIRS | shell::BIF_NEWDIALOGSTYLE,
        ..Default::default()
    };
    let mut path = [0u16; 260];
    unsafe {
        let item = shell::SHBrowseForFolderW(&info);
        if item.is_null() {
            return Ok(None);
        }
        let found = shell::SHGetPathFromIDListW(item, path.as_mut_ptr());
        CoTaskMemFree(item as *const c_void);
        if found == 0 {
            return Err("That folder has no path that can be used here.");
        }
    }
    Ok(path.split(|unit| *unit == 0).next().map(path_from_wide))
}

/// Asks for one file to open.
pub fn ask_open(
    owner: foundation::HWND,
    title: &str,
    filter: &[(&str, &str)],
) -> Result<Option<PathBuf>, &'static str> {
    let flags = dialogs::OFN_FILEMUSTEXIST;
    file_dialog(owner, title, filter, "", flags, false).map(|mut files| files.pop())
}

/// Asks where to save. Windows asks before an existing file is chosen.
pub fn ask_save(
    owner: foundation::HWND,
    title: &str,
    filter: &[(&str, &str)],
    name: &str,
) -> Result<Option<PathBuf>, &'static str> {
    let flags = dialogs::OFN_OVERWRITEPROMPT;
    file_dialog(owner, title, filter, name, flags, true).map(|mut files| files.pop())
}

fn file_dialog(
    owner: foundation::HWND,
    title: &str,
    filter: &[(&str, &str)],
    name: &str,
    flags: u32,
    save: bool,
) -> Result<Vec<PathBuf>, &'static str> {
    let title = wide(title);
    let mut patterns: Vec<u16> = Vec::new();
    for (name, pattern) in filter {
        patterns.extend(wide(name));
        patterns.extend(wide(pattern));
    }
    patterns.push(0);
    let extension = filter
        .first()
        .and_then(|(_, pattern)| pattern.strip_prefix("*."))
        .unwrap_or_default();
    let extension = wide(extension);
    let mut file = wide(name);
    file.resize(65_536, 0);
    let mut dialog = dialogs::OPENFILENAMEW {
        lStructSize: size_of::<dialogs::OPENFILENAMEW>() as u32,
        hwndOwner: owner,
        lpstrFilter: patterns.as_ptr(),
        lpstrFile: file.as_mut_ptr(),
        nMaxFile: file.len() as u32,
        lpstrTitle: title.as_ptr(),
        lpstrDefExt: extension.as_ptr(),
        Flags: flags
            | dialogs::OFN_EXPLORER
            | dialogs::OFN_PATHMUSTEXIST
            | dialogs::OFN_NOCHANGEDIR
            | dialogs::OFN_HIDEREADONLY,
        ..Default::default()
    };
    let accepted = unsafe {
        if save {
            dialogs::GetSaveFileNameW(&mut dialog)
        } else {
            dialogs::GetOpenFileNameW(&mut dialog)
        }
    };
    if accepted == 0 {
        return if unsafe { dialogs::CommDlgExtendedError() } != 0 {
            Err("Windows could not use that choice. Pick fewer files at once.")
        } else {
            Ok(Vec::new())
        };
    }
    // One path, or a folder followed by the names chosen in it.
    let mut parts = file.split(|unit| *unit == 0).map(path_from_wide);
    let first = parts.next().unwrap_or_default();
    let names: Vec<PathBuf> = parts
        .take_while(|part| !part.as_os_str().is_empty())
        .collect();
    Ok(if names.is_empty() {
        vec![first]
    } else {
        names.iter().map(|name| first.join(name)).collect()
    })
}

fn path_from_wide(value: &[u16]) -> PathBuf {
    use std::os::windows::ffi::OsStringExt;
    std::ffi::OsString::from_wide(value).into()
}

struct State {
    view: View,
    panel: RefCell<Box<dyn Panel>>,
    /// Dialogs keep handling messages while an event is still being handled;
    /// a wake that arrives then is kept for afterwards.
    missed_wake: Cell<bool>,
    size: (i32, i32),
    brushes: RefCell<Brushes>,
    fonts: RefCell<Fonts>,
}

struct Fonts {
    title: gdi::HFONT,
    strong: gdi::HFONT,
    body: gdi::HFONT,
    small: gdi::HFONT,
    tiny: gdi::HFONT,
}

impl Fonts {
    fn new(dpi: u32) -> Self {
        let metrics = Metrics::standard();
        Self {
            title: create_font(dpi, 26, true),
            strong: create_font(dpi, metrics.font_body, true),
            body: create_font(dpi, metrics.font_body, false),
            small: create_font(dpi, metrics.font_small, false),
            tiny: create_font(dpi, 10, true),
        }
    }
}

impl Drop for Fonts {
    fn drop(&mut self) {
        for font in [self.title, self.strong, self.body, self.small, self.tiny] {
            unsafe {
                gdi::DeleteObject(font);
            }
        }
    }
}

struct Create {
    spec: &'static Spec,
    panel: Option<Box<dyn Panel>>,
}

/// Opens the window and runs it until it is closed.
pub fn run(spec: &'static Spec, panel: Box<dyn Panel>) -> Result<(), String> {
    if spec.single {
        let class = wide(spec.class);
        let existing = unsafe { ui::FindWindowW(class.as_ptr(), null()) };
        if !existing.is_null() {
            unsafe {
                ui::ShowWindow(existing, ui::SW_RESTORE);
                ui::SetForegroundWindow(existing);
            }
            return Ok(());
        }
    }
    // The folder picker needs COM; it lives as long as the process.
    unsafe {
        CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32);
    }
    let class = AppClass::register(spec.class, spec.icon, Some(window_proc))?;
    let mut create = Create {
        spec,
        panel: Some(panel),
    };
    let hwnd = class.create(
        spec.title,
        spec.size.0,
        spec.size.1,
        &mut create as *mut Create as *const c_void,
    )?;
    unsafe {
        shell::DragAcceptFiles(hwnd, 1);
        if let Some(state) = state_of(hwnd) {
            state.refresh_theme();
            state.send(Event::Start);
        }
        // The first thing to type in or press.
        input::SetFocus(ui::GetNextDlgTabItem(hwnd, null_mut(), 0));
    }
    message_loop()
}

unsafe fn state_of<'a>(hwnd: foundation::HWND) -> Option<&'a State> {
    (ui::GetWindowLongPtrW(hwnd, ui::GWLP_USERDATA) as *const State).as_ref()
}

impl State {
    fn new(hwnd: foundation::HWND, spec: &Spec, panel: Box<dyn Panel>) -> Self {
        let label = |text: &str| static_control(hwnd, 0, text, 0, 0, 1, 1);
        let (headline, status) = (label(""), label(spec.intro));
        // The labels show one line, in the middle. The status may take more,
        // and break inside a long path.
        restyle(headline, 0, SS_NOPREFIX | SS_ENDELLIPSIS);
        restyle(status, SS_CENTERIMAGE, SS_NOPREFIX | SS_EDITCONTROL);
        let view = View {
            hwnd,
            intro: spec.intro,
            headline,
            status,
            items: RefCell::default(),
            empty: RefCell::default(),
            primary: Cell::new(0),
            form: Cell::new(None),
            fields: (IDC_FIELD..)
                .zip(spec.fields)
                .map(|(id, field)| {
                    // The label comes just before its box, so Narrator reads it.
                    let label = label(field.label);
                    let edit = edit(hwnd, id, "", 0, 0, 1, 1, false, false);
                    if field.secret {
                        unsafe {
                            ui::SendMessageW(edit, controls::EM_SETPASSWORDCHAR, 0x25CF, 0);
                        }
                    }
                    (label, edit)
                })
                .collect(),
            list_label: label(spec.list),
            list: control(
                hwnd,
                IDC_LIST,
                "ListBox",
                "",
                ui::WS_CHILD
                    | ui::WS_VISIBLE
                    | ui::WS_TABSTOP
                    | ui::WS_VSCROLL
                    | (ui::LBS_NOTIFY
                        | ui::LBS_NOINTEGRALHEIGHT
                        | ui::LBS_OWNERDRAWFIXED
                        | ui::LBS_HASSTRINGS) as u32,
                0,
                0,
                1,
                1,
            ),
            buttons: (IDC_BUTTON..)
                .zip(spec.buttons)
                .map(|(id, text)| {
                    let button = button(hwnd, id, text, 0, 0, 1, 1);
                    canvas::watch_mouse(button);
                    button
                })
                .collect(),
        };
        let state = Self {
            view,
            panel: RefCell::new(panel),
            missed_wake: Cell::new(false),
            size: spec.size,
            brushes: RefCell::new(Brushes::new()),
            fonts: RefCell::new(Fonts::new(96)),
        };
        unsafe {
            shell::SetWindowSubclass(state.view.list, Some(list_proc), 0, 0);
            // Read out, never seen: the headline says what the list is.
            ui::ShowWindow(state.view.list_label, ui::SW_HIDE);
        }
        state.set_font();
        state
    }

    fn send(&self, event: Event) {
        let Ok(mut panel) = self.panel.try_borrow_mut() else {
            // The panel is changing its own controls, or a dialog is open.
            if event == Event::Wake {
                self.missed_wake.set(true);
            }
            return;
        };
        panel.event(&self.view, event);
        while self.missed_wake.replace(false) {
            panel.event(&self.view, Event::Wake);
        }
    }

    fn dpi(&self) -> u32 {
        unsafe { hidpi::GetDpiForWindow(self.view.hwnd) }.max(96)
    }

    fn px(&self, value: i32) -> i32 {
        Metrics::scale(value, self.dpi())
    }

    fn set_font(&self) {
        let fonts = Fonts::new(self.dpi());
        unsafe extern "system" fn child(hwnd: foundation::HWND, font: isize) -> i32 {
            set_font(hwnd, font as gdi::HFONT);
            1
        }
        unsafe {
            ui::EnumChildWindows(self.view.hwnd, Some(child), fonts.body as isize);
            set_font(self.view.headline, fonts.title);
            let row = self.px(ROW);
            ui::SendMessageW(self.view.list, ui::LB_SETITEMHEIGHT, 0, row as isize);
        }
        // The controls have the new ones, so the old ones can go.
        self.fonts.replace(fonts);
    }

    fn refresh_theme(&self) {
        self.brushes.borrow_mut().refresh();
        let theme = self.brushes.borrow().theme();
        canvas::blend_title_bar(self.view.hwnd, &theme);
        canvas::theme_scroll_bars(self.view.list, &theme);
        invalidate_tree(self.view.hwnd);
    }

    /// Lines of `text` take this much room.
    fn text_size(&self, text: &str, font: gdi::HFONT, width: i32) -> (i32, i32) {
        let text = wide(text);
        let mut rect = foundation::RECT {
            right: width,
            ..Default::default()
        };
        unsafe {
            let hdc = gdi::GetDC(self.view.hwnd);
            let old = gdi::SelectObject(hdc, font);
            let breaks = gdi::DT_WORDBREAK | gdi::DT_EDITCONTROL;
            let how = gdi::DT_CALCRECT | breaks | gdi::DT_NOPREFIX;
            gdi::DrawTextW(hdc, text.as_ptr(), -1, &mut rect, how);
            gdi::SelectObject(hdc, old);
            gdi::ReleaseDC(self.view.hwnd, hdc);
        }
        (rect.right, rect.bottom)
    }

    fn client(&self) -> foundation::RECT {
        let mut client = foundation::RECT::default();
        unsafe {
            ui::GetClientRect(self.view.hwnd, &mut client);
        }
        client
    }

    /// The form's field and button, while they show.
    fn open_form(&self) -> Option<(usize, usize)> {
        let (field, button) = self.view.form.get()?;
        shown(self.view.fields[field].1).then_some((field, button))
    }

    /// The buttons in the bottom row.
    fn button_row(&self) -> Vec<foundation::HWND> {
        let form = self.open_form().map(|(_, button)| button);
        let buttons = self.view.buttons.iter().enumerate();
        buttons
            .filter(|(index, button)| Some(*index) != form && shown(**button))
            .map(|(_, button)| *button)
            .collect()
    }

    fn form_card(&self) -> foundation::RECT {
        let client = self.client();
        let edge = self.px(EDGE);
        let row = if self.button_row().is_empty() {
            0
        } else {
            self.px(FIELD + 16)
        };
        let bottom = client.bottom - edge - row;
        foundation::RECT {
            left: edge,
            top: bottom - self.px(FIELD + 24),
            right: client.right - edge,
            bottom,
        }
    }

    /// Where the list is, or the words that stand in for it.
    fn list_area(&self) -> foundation::RECT {
        let client = self.client();
        let edge = self.px(EDGE);
        let view = &self.view;
        let width = client.right - 2 * edge;
        let mut top = self.px(12);
        if !window_text(view.headline).is_empty() {
            top += self.px(36);
        }
        let (_, status) =
            self.text_size(&window_text(view.status), self.fonts.borrow().body, width);
        top += status + self.px(16);
        let form = self.view.form.get().map(|(field, _)| field);
        for (index, (_, edit)) in view.fields.iter().enumerate() {
            if Some(index) != form && shown(*edit) {
                top += self.px(FIELD + 12);
            }
        }
        let card = self.form_card();
        let bottom = if self.open_form().is_some() {
            card.top
        } else {
            card.bottom
        };
        foundation::RECT {
            left: edge,
            top,
            right: client.right - edge,
            bottom: bottom - self.px(12),
        }
    }

    fn layout(&self) {
        let (client, edge) = (self.client(), self.px(EDGE));
        let scale = |value| self.px(value);
        let width = client.right - 2 * edge;
        let place = |hwnd, x: i32, y: i32, width: i32, height: i32| unsafe {
            ui::MoveWindow(hwnd, x, y, width.max(1), height.max(1), 1);
        };
        let view = &self.view;
        let body = self.fonts.borrow().body;
        let mut y = scale(12);
        if !window_text(view.headline).is_empty() {
            place(view.headline, edge, y, width, scale(36));
            y += scale(36);
        } else {
            place(view.headline, edge, y, 1, 1);
        }
        let (_, status) = self.text_size(&window_text(view.status), body, width);
        place(view.status, edge, y, width, status);
        y += status + scale(16);
        let line = scale(FIELD);
        // Centres a label on its box.
        let (_, text) = self.text_size("A", body, width);
        let down = (line - text) / 2;
        let form = view.form.get();
        for (index, (label, edit)) in view.fields.iter().enumerate() {
            if form.map(|(field, _)| field) == Some(index) || !shown(*edit) {
                continue;
            }
            let label_width = scale(LABEL_WIDTH);
            place(*label, edge, y + down, label_width, text);
            place(*edit, edge + label_width, y, width - label_width, line);
            y += line + scale(12);
        }
        let list = self.list_area();
        let empty = view.items.borrow().is_empty();
        place(
            view.list,
            list.left,
            list.top,
            list.right - list.left,
            list.bottom - list.top,
        );
        unsafe {
            let how = if empty { ui::SW_HIDE } else { ui::SW_SHOWNA };
            if empty && input::GetFocus() == view.list {
                input::SetFocus(ui::GetNextDlgTabItem(view.hwnd, view.list, 0));
            }
            ui::ShowWindow(view.list, how);
        }
        let button_width = |button| {
            let (words, _) = self.text_size(&window_text(button), body, width);
            words + scale(36)
        };
        if let Some((field, button)) = self.open_form() {
            let card = self.form_card();
            let (label, edit) = view.fields[field];
            let (left, right) = (card.left + scale(16), card.right - scale(12));
            let top = card.top + scale(12);
            let (words, _) = self.text_size(&window_text(label), body, width);
            let words = words.min((right - left) / 2);
            let side = button_width(view.buttons[button]);
            place(label, left, top + down, words, text);
            let left = left + words + scale(12);
            place(edit, left, top, right - side - scale(8) - left, line);
            place(view.buttons[button], right - side, top, side, line);
        }
        let row = self.button_row();
        let gap = scale(8);
        let mut widths: Vec<i32> = row.iter().map(|button| button_width(*button)).collect();
        let count = widths.len().max(1) as i32;
        let spare = width - (count - 1) * gap;
        let wanted = widths.iter().sum::<i32>();
        if wanted > spare {
            // Each gives up some of the room around its words.
            for width in &mut widths {
                *width = *width * spare / wanted;
            }
        }
        let mut x = edge;
        for (button, width) in row.iter().zip(widths) {
            place(*button, x, client.bottom - edge - line, width, line);
            x += width + gap;
        }
        invalidate_tree(view.hwnd);
    }

    fn paint(&self, canvas: &mut Canvas) {
        let theme = canvas.theme;
        canvas.fill(canvas.all, theme.background);
        if self.open_form().is_some() {
            let (radius, line) = (canvas.px(20), canvas.px(1));
            canvas.boxed(self.form_card(), radius, line, theme.surface, theme.border);
        }
        if !self.view.items.borrow().is_empty() {
            return;
        }
        let empty = self.view.empty.borrow();
        let fonts = self.fonts.borrow();
        let area = self.list_area();
        if empty.drop {
            canvas.dashed(area, 20, theme.text_muted);
        }
        let words = (empty.title.as_str(), empty.hint.as_str());
        canvas.empty_state(area, words, fonts.title, fonts.body);
    }

    fn draw_button(&self, item: &controls::DRAWITEMSTRUCT) {
        let theme = self.brushes.borrow().theme();
        let index = (item.CtlID as i32 - IDC_BUTTON) as usize;
        let form = self.open_form().map(|(_, button)| button);
        let look = if index == self.view.primary.get() || Some(index) == form {
            Look::Primary
        } else {
            Look::Soft
        };
        let behind = if Some(index) == form {
            theme.surface
        } else {
            theme.background
        };
        let face = button_face(item, look, 20, behind, theme, self.dpi());
        let Some((mut canvas, color)) = face else {
            return;
        };
        let text = window_text(item.hwndItem);
        canvas.text(&text, canvas.all, self.fonts.borrow().body, color, CENTER);
        canvas.present(item.hDC, item.rcItem.left, item.rcItem.top);
    }

    fn draw_row(&self, item: &controls::DRAWITEMSTRUCT) {
        let items = self.view.items.borrow();
        let Some(row) = items.get(item.itemID as usize) else {
            return;
        };
        let (rect, theme) = (item.rcItem, self.brushes.borrow().theme());
        let (width, height) = (rect.right - rect.left, rect.bottom - rect.top);
        let Some(mut canvas) = Canvas::new(width, height, theme, self.dpi()) else {
            return;
        };
        let px = |value| self.px(value);
        let fonts = self.fonts.borrow();
        canvas.fill(canvas.all, theme.background);
        let mut face = canvas.all;
        face.bottom -= px(4);
        let is = |state| item.itemState & state != 0;
        if is(controls::ODS_FOCUS) && !is(controls::ODS_NOFOCUSRECT) {
            canvas.boxed(face, px(16), px(2), theme.surface_raised, theme.focus_ring);
        } else if is(controls::ODS_SELECTED) {
            canvas.boxed(face, px(16), px(1), theme.surface_raised, theme.border);
        }
        let middle = face.bottom / 2;
        let mut left = px(16);
        let logo = match &row.badge {
            Some((_, Mark::Logo(kind))) => Some(*kind),
            _ => None,
        };
        if let Some((color, mark)) = row.badge.as_ref().filter(|_| logo.is_none()) {
            // One letter stands for an icon.
            let letter = matches!(mark, Mark::Text(text) if text.chars().count() == 1);
            let font = if letter { fonts.body } else { fonts.tiny };
            canvas.badge((left + px(18), middle), color, mark, font);
            left += px(50);
        }
        let mut right = width - px(16);
        match &row.end {
            End::Text(text) => {
                let words = canvas.text_width(text, fonts.body).min(width / 2);
                let place = foundation::RECT {
                    left: right - words,
                    right,
                    ..face
                };
                canvas.text(text, place, fonts.body, theme.text_muted, RIGHT);
                right -= words;
            }
            End::Chip(text, color) => {
                let words = canvas.text_width(text, fonts.small) + px(20);
                let place = foundation::RECT {
                    left: right - words,
                    top: middle - px(12),
                    right,
                    bottom: middle + px(12),
                };
                let ink = canvas.pastel(place, 12, color);
                canvas.text(text, place, fonts.small, ink, CENTER);
                right -= words;
            }
            End::Switch(on) => {
                canvas.switch((right - px(20), middle), *on);
                right -= px(40);
            }
        }
        let words = |top, bottom| foundation::RECT {
            left,
            top,
            right: right - px(12),
            bottom,
        };
        let line = if row.detail.is_empty() {
            words(0, face.bottom)
        } else {
            let place = words(middle, middle + px(18));
            canvas.text(&row.detail, place, fonts.small, theme.text_muted, LEFT);
            words(middle - px(20), middle)
        };
        canvas.text(&row.title, line, fonts.strong, theme.text, LEFT);
        if let Some(kind) = logo {
            let size = px(24);
            let words = canvas.text_width(&row.title, fonts.strong);
            let left = (line.left + words + px(8)).min(line.right - size);
            let top = (line.top + line.bottom - size) / 2;
            let place = foundation::RECT {
                left,
                top,
                right: left + size,
                bottom: top + size,
            };
            let icon = app_icon(kind, size);
            canvas.icon(icon, place);
            unsafe {
                ui::DestroyIcon(icon);
            }
        }
        canvas.present(item.hDC, rect.left, rect.top);
    }

    /// Whether this row has a switch, and `x` is on it.
    fn on_switch(&self, row: usize, x: Option<i32>) -> bool {
        let items = self.view.items.borrow();
        let mut client = foundation::RECT::default();
        unsafe {
            ui::GetClientRect(self.view.list, &mut client);
        }
        matches!(items.get(row), Some(item) if matches!(item.end, End::Switch(_)))
            && x.is_none_or(|x| x > client.right - self.px(SWITCH_ZONE))
    }

    fn command(&self, id: i32, notification: u32) {
        let view = &self.view;
        match id {
            // Enter, from IsDialogMessageW.
            1 => {
                let focus = unsafe { input::GetFocus() };
                let button = view.buttons.iter().position(|button| *button == focus);
                let field = view.fields.iter().position(|(_, edit)| *edit == focus);
                if let Some(index) = button {
                    self.send(Event::Button(index));
                } else if let Some(index) = field {
                    self.send(Event::Submit(index));
                } else if let Some(row) = view.selected().filter(|_| focus == view.list) {
                    self.send(Event::Open(row));
                }
            }
            IDC_LIST if notification == ui::LBN_SELCHANGE => self.send(Event::Selected),
            IDC_LIST if notification == ui::LBN_DBLCLK => {
                if let Some(row) = view.selected() {
                    self.send(Event::Open(row));
                }
            }
            _ => {
                let index = |base: i32, count: usize| {
                    usize::try_from(id - base)
                        .ok()
                        .filter(|index| *index < count)
                };
                if let Some(index) = index(IDC_BUTTON, view.buttons.len()) {
                    if notification == ui::BN_CLICKED {
                        self.send(Event::Button(index));
                    }
                } else if let Some(index) = index(IDC_FIELD, view.fields.len()) {
                    if notification == ui::EN_CHANGE {
                        self.send(Event::Typed(index));
                    }
                }
            }
        }
    }

    fn draw(&self, item: &controls::DRAWITEMSTRUCT) {
        if item.CtlID as i32 == IDC_LIST {
            self.draw_row(item);
        } else {
            self.draw_button(item);
        }
    }

    fn drop_files(&self, drop: shell::HDROP) {
        let mut files = Vec::new();
        unsafe {
            for index in 0..shell::DragQueryFileW(drop, u32::MAX, null_mut(), 0) {
                let length = shell::DragQueryFileW(drop, index, null_mut(), 0);
                let mut path = vec![0u16; length as usize + 1];
                shell::DragQueryFileW(drop, index, path.as_mut_ptr(), path.len() as u32);
                files.push(path_from_wide(&path[..length as usize]));
            }
            shell::DragFinish(drop);
        }
        self.send(Event::Files(files));
    }
}

fn restyle(hwnd: foundation::HWND, without: u32, with: u32) {
    unsafe {
        let style = ui::GetWindowLongPtrW(hwnd, ui::GWL_STYLE) as u32;
        ui::SetWindowLongPtrW(hwnd, ui::GWL_STYLE, (style & !without | with) as isize);
    }
}

fn shown(hwnd: foundation::HWND) -> bool {
    // Not IsWindowVisible: the window itself may still be hidden.
    unsafe { ui::GetWindowLongPtrW(hwnd, ui::GWL_STYLE) as u32 & ui::WS_VISIBLE != 0 }
}

/// Makes a row's switch answer to one press, and to Space.
unsafe extern "system" fn list_proc(
    hwnd: foundation::HWND,
    message: u32,
    wparam: usize,
    lparam: isize,
    _: usize,
    _: usize,
) -> isize {
    let Some(state) = state_of(ui::GetParent(hwnd)) else {
        return shell::DefSubclassProc(hwnd, message, wparam, lparam);
    };
    let row_at = || {
        let at = ui::SendMessageW(hwnd, ui::LB_ITEMFROMPOINT, 0, lparam);
        let x = i32::from((lparam & 0xffff) as i16);
        // The high part says that the click was below the last row.
        (at >> 16 == 0 && state.on_switch(at as usize, Some(x))).then_some(at as usize)
    };
    match message {
        ui::WM_LBUTTONUP => {
            let row = row_at();
            let result = shell::DefSubclassProc(hwnd, message, wparam, lparam);
            if let Some(row) = row.filter(|row| state.view.selected() == Some(*row)) {
                state.send(Event::Open(row));
            }
            return result;
        }
        // Two quick presses are two presses.
        ui::WM_LBUTTONDBLCLK if row_at().is_some() => {
            return shell::DefSubclassProc(hwnd, ui::WM_LBUTTONDOWN, wparam, lparam);
        }
        ui::WM_KEYDOWN if wparam == usize::from(input::VK_SPACE) => {
            if let Some(row) = state.view.selected() {
                if state.on_switch(row, None) {
                    state.send(Event::Open(row));
                    return 0;
                }
            }
        }
        _ => {}
    }
    shell::DefSubclassProc(hwnd, message, wparam, lparam)
}

unsafe extern "system" fn window_proc(
    hwnd: foundation::HWND,
    message: u32,
    wparam: usize,
    lparam: isize,
) -> isize {
    if message == ui::WM_CREATE {
        let create = &*(lparam as *const ui::CREATESTRUCTW);
        let create = &mut *(create.lpCreateParams as *mut Create);
        let Some(panel) = create.panel.take() else {
            return -1;
        };
        let state = Box::new(State::new(hwnd, create.spec, panel));
        ui::SetWindowLongPtrW(hwnd, ui::GWLP_USERDATA, Box::into_raw(state) as isize);
        return 0;
    }
    let Some(state) = state_of(hwnd) else {
        return ui::DefWindowProcW(hwnd, message, wparam, lparam);
    };
    match message {
        ui::WM_SIZE => state.layout(),
        ui::WM_GETMINMAXINFO => {
            let info = &mut *(lparam as *mut ui::MINMAXINFO);
            info.ptMinTrackSize.x = Metrics::scale(state.size.0, state.dpi());
            info.ptMinTrackSize.y = Metrics::scale(state.size.1, state.dpi());
        }
        ui::WM_DPICHANGED => {
            let suggested = &*(lparam as *const foundation::RECT);
            state.set_font();
            ui::SetWindowPos(
                hwnd,
                null_mut(),
                suggested.left,
                suggested.top,
                suggested.right - suggested.left,
                suggested.bottom - suggested.top,
                ui::SWP_NOZORDER | ui::SWP_NOACTIVATE,
            );
            state.layout();
        }
        ui::WM_COMMAND => state.command((wparam & 0xFFFF) as i32, (wparam >> 16) as u32),
        ui::WM_DROPFILES => state.drop_files(wparam as shell::HDROP),
        WM_WAKE => state.send(Event::Wake),
        ui::WM_DRAWITEM => {
            state.draw(&*(lparam as *const controls::DRAWITEMSTRUCT));
            return 1;
        }
        ui::WM_CTLCOLOREDIT => {
            return static_colors(&state.brushes.borrow(), wparam as gdi::HDC, true, false) as isize
        }
        ui::WM_CTLCOLORSTATIC | ui::WM_CTLCOLORLISTBOX => {
            let (hdc, child) = (wparam as gdi::HDC, lparam as foundation::HWND);
            let brushes = state.brushes.borrow();
            let muted = child == state.view.status;
            let brush = static_colors(&brushes, hdc, false, muted);
            let form = state.view.form.get().map(|(field, _)| field);
            if form.is_some_and(|field| state.view.fields[field].0 == child) {
                let card = colorref(brushes.theme().surface);
                gdi::SetBkColor(hdc, card);
                gdi::SetDCBrushColor(hdc, card);
                return gdi::GetStockObject(gdi::DC_BRUSH) as isize;
            }
            return brush as isize;
        }
        ui::WM_PAINT => {
            let mut paint = zeroed();
            let hdc = gdi::BeginPaint(hwnd, &mut paint);
            let client = state.client();
            let theme = state.brushes.borrow().theme();
            let canvas = Canvas::new(client.right, client.bottom, theme, state.dpi());
            if let Some(mut canvas) = canvas {
                state.paint(&mut canvas);
                canvas.present(hdc, 0, 0);
            }
            gdi::EndPaint(hwnd, &paint);
        }
        ui::WM_ERASEBKGND => return 1,
        ui::WM_SETTINGCHANGE | ui::WM_THEMECHANGED => state.refresh_theme(),
        ui::WM_CLOSE => {
            // An open dialog keeps the window alive.
            let close = match state.panel.try_borrow_mut() {
                Ok(mut panel) => panel.closing(&state.view),
                Err(_) => false,
            };
            if close {
                ui::DestroyWindow(hwnd);
            }
        }
        ui::WM_DESTROY => ui::PostQuitMessage(0),
        ui::WM_NCDESTROY => {
            let state = ui::SetWindowLongPtrW(hwnd, ui::GWLP_USERDATA, 0);
            drop(Box::from_raw(state as *mut State));
            return ui::DefWindowProcW(hwnd, message, wparam, lparam);
        }
        _ => return ui::DefWindowProcW(hwnd, message, wparam, lparam),
    }
    0
}
