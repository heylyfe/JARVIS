#![allow(unsafe_code)]
#![allow(clippy::not_unsafe_ptr_arg_deref)]

#[path = "win32_ask.rs"]
pub mod ask;
#[path = "win32_canvas.rs"]
pub mod canvas;
#[path = "win32_panel.rs"]
pub mod panel;
#[path = "win32_smooth.rs"]
pub mod smooth;

use super::art::{art_colors, Art, STEP_MS};
pub use super::IconKind;
use super::{
    card_layout, chip_colors, colorref, control_lines, empty_state_layout, fonts, kbd_colors,
    meter_fill_color, meter_label, meter_layout_dpi, palette_row_layout_dpi,
    placeholder_layout_dpi, shiori_layout, tab_layout_dpi, table_row_layout_dpi, ChipTone,
    EmptyStateLayout, Metrics, Rect as UiRect, UiTheme,
};
use crate::{Rgb, TokenSet};
use std::borrow::Cow;
use std::ffi::c_void;
use std::mem::{size_of, zeroed};
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation as foundation;
use windows_sys::Win32::Graphics::Gdi as gdi;
use windows_sys::Win32::System::LibraryLoader as loader;
use windows_sys::Win32::System::Registry as registry;
use windows_sys::Win32::System::SystemInformation as clock;
use windows_sys::Win32::UI::Accessibility as accessibility;
use windows_sys::Win32::UI::Controls as controls;
use windows_sys::Win32::UI::HiDpi as hidpi;
use windows_sys::Win32::UI::Input::KeyboardAndMouse as input;
use windows_sys::Win32::UI::Shell as shell;
use windows_sys::Win32::UI::WindowsAndMessaging as ui;

pub fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(Some(0)).collect()
}

/// Windows high contrast first, then the theme chosen in LyfeOS settings, then
/// Windows light or dark.
pub fn system_theme() -> UiTheme {
    unsafe {
        let mut contrast: accessibility::HIGHCONTRASTW = zeroed();
        contrast.cbSize = size_of::<accessibility::HIGHCONTRASTW>() as u32;
        if ui::SystemParametersInfoW(
            ui::SPI_GETHIGHCONTRAST,
            contrast.cbSize,
            &mut contrast as *mut _ as *mut c_void,
            0,
        ) != 0
            && contrast.dwFlags & accessibility::HCF_HIGHCONTRASTON != 0
        {
            return UiTheme::high_contrast();
        }
    }
    let saved = std::env::var_os("LOCALAPPDATA")
        .map(|folder| std::path::Path::new(&folder).join("LyfeOS\\Settings\\config.json"))
        .and_then(|path| std::fs::read_to_string(path).ok());
    if let Some(name) = saved.as_deref().and_then(super::saved_theme) {
        return UiTheme::named(name);
    }
    if apps_use_light_theme() {
        UiTheme::light()
    } else {
        UiTheme::dark()
    }
}

/// Where Windows keeps this user's light or dark.
const WINDOWS_MODE: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize";

/// Whether Windows shows apps in light colours.
pub fn apps_use_light_theme() -> bool {
    let key = wide(WINDOWS_MODE);
    let name = wide("AppsUseLightTheme");
    let mut value = 0_u32;
    let mut size = size_of::<u32>() as u32;
    let status = unsafe {
        registry::RegGetValueW(
            registry::HKEY_CURRENT_USER,
            key.as_ptr(),
            name.as_ptr(),
            registry::RRF_RT_REG_DWORD,
            null_mut(),
            &mut value as *mut u32 as *mut c_void,
            &mut size,
        )
    };
    status == foundation::ERROR_SUCCESS && size == size_of::<u32>() as u32 && value != 0
}

/// Turns apps and the taskbar light or dark, the two values that the Colours
/// page of Windows Settings changes, and tells every window.
pub fn set_windows_mode(light: bool) -> Result<(), String> {
    let (key, value) = (wide(WINDOWS_MODE), u32::from(light));
    for name in ["AppsUseLightTheme", "SystemUsesLightTheme"] {
        let status = unsafe {
            registry::RegSetKeyValueW(
                registry::HKEY_CURRENT_USER,
                key.as_ptr(),
                wide(name).as_ptr(),
                registry::REG_DWORD,
                (&raw const value).cast(),
                size_of::<u32>() as u32,
            )
        };
        if status != foundation::ERROR_SUCCESS {
            return Err(std::io::Error::from_raw_os_error(status as i32).to_string());
        }
    }
    tell_settings_changed("ImmersiveColorSet");
    Ok(())
}

/// Tells every window that a part of Windows' settings changed.
pub fn tell_settings_changed(part: &str) {
    let part = wide(part);
    let (flags, wait_ms) = (ui::SMTO_ABORTIFHUNG, 200);
    unsafe {
        ui::SendMessageTimeoutW(
            ui::HWND_BROADCAST,
            ui::WM_SETTINGCHANGE,
            0,
            part.as_ptr() as isize,
            flags,
            wait_ms,
            null_mut(),
        );
    }
}

/// The day of the year, the minutes since midnight, and how many minutes the
/// clock on the wall is ahead of UTC.
pub fn wall_clock() -> (u16, i64, i64) {
    let (local, utc) = unsafe {
        let (mut local, mut utc) = (zeroed(), zeroed());
        clock::GetLocalTime(&mut local);
        clock::GetSystemTime(&mut utc);
        (local, utc)
    };
    let minutes =
        |time: &foundation::SYSTEMTIME| i64::from(time.wHour) * 60 + i64::from(time.wMinute);
    let leap = local.wYear % 4 == 0 && (local.wYear % 100 != 0 || local.wYear % 400 == 0);
    let before = [0, 31, 59, 90, 120, 151, 181, 212, 243, 273, 304, 334];
    let day = before[usize::from(local.wMonth.clamp(1, 12) - 1)]
        + local.wDay
        + u16::from(leap && local.wMonth > 2);
    // Never more than half a day, so another date does not matter.
    let ahead = (minutes(&local) - minutes(&utc) + 1440 + 720).rem_euclid(1440) - 720;
    (day, minutes(&local), ahead)
}

pub struct Brushes {
    theme: UiTheme,
    background: gdi::HBRUSH,
    surface: gdi::HBRUSH,
}

impl Brushes {
    pub fn new() -> Self {
        Self::for_theme(system_theme())
    }

    pub fn for_theme(theme: UiTheme) -> Self {
        unsafe {
            Self {
                theme,
                background: gdi::CreateSolidBrush(colorref(theme.background)),
                surface: gdi::CreateSolidBrush(colorref(theme.surface_raised)),
            }
        }
    }

    pub fn refresh(&mut self) {
        *self = Self::new();
    }

    pub fn theme(&self) -> UiTheme {
        self.theme
    }

    pub fn background(&self) -> gdi::HBRUSH {
        self.background
    }

    pub fn surface(&self) -> gdi::HBRUSH {
        self.surface
    }
}

impl Default for Brushes {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for Brushes {
    fn drop(&mut self) {
        unsafe {
            gdi::DeleteObject(self.background);
            gdi::DeleteObject(self.surface);
        }
    }
}

fn create_font_face(dpi: u32, size: i32, bold: bool, family: &str) -> gdi::HFONT {
    let face = wide(family);
    unsafe {
        gdi::CreateFontW(
            -Metrics::scale(size, dpi.max(96)),
            0,
            0,
            0,
            if bold {
                gdi::FW_SEMIBOLD as i32
            } else {
                gdi::FW_NORMAL as i32
            },
            0,
            0,
            0,
            gdi::DEFAULT_CHARSET as u32,
            gdi::OUT_DEFAULT_PRECIS as u32,
            gdi::CLIP_DEFAULT_PRECIS as u32,
            gdi::CLEARTYPE_QUALITY as u32,
            (gdi::DEFAULT_PITCH | gdi::FF_DONTCARE) as u32,
            face.as_ptr(),
        )
    }
}

pub fn create_font(dpi: u32, size: i32, bold: bool) -> gdi::HFONT {
    create_font_face(dpi, size, bold, fonts::UI)
}

pub fn set_font(hwnd: foundation::HWND, font: gdi::HFONT) {
    unsafe {
        ui::SendMessageW(hwnd, ui::WM_SETFONT, font as usize, 1);
    }
}

pub fn window_text(hwnd: foundation::HWND) -> String {
    unsafe {
        let length = ui::GetWindowTextLengthW(hwnd);
        let mut buffer = vec![0u16; length as usize + 1];
        let copied = ui::GetWindowTextW(hwnd, buffer.as_mut_ptr(), buffer.len() as i32);
        buffer.truncate(copied.max(0) as usize);
        String::from_utf16_lossy(&buffer).replace("\r\n", "\n")
    }
}

/// Yu Gothic UI draws a yen sign for `\`, as Japanese fonts do. This letter
/// looks like the real one. Only for words on screen, never for a path in use.
pub(super) fn with_backslashes(text: &str) -> Cow<'_, str> {
    if text.contains('\\') {
        text.replace('\\', "\u{29f5}").into()
    } else {
        text.into()
    }
}

pub fn set_text(hwnd: foundation::HWND, value: &str) {
    let mut value = control_lines(value);
    if is_class(hwnd, "Static") {
        value = with_backslashes(&value).into();
    }
    let value = wide(&value);
    unsafe {
        ui::SetWindowTextW(hwnd, value.as_ptr());
    }
}

pub fn fill_rect(hdc: gdi::HDC, rectangle: &foundation::RECT, color: Rgb) {
    unsafe {
        let brush = gdi::CreateSolidBrush(colorref(color));
        gdi::FillRect(hdc, rectangle, brush);
        gdi::DeleteObject(brush);
    }
}

#[derive(Clone, Copy)]
enum TextAlign {
    Left,
    Center,
    Right,
}

fn raw_rect(rect: UiRect) -> foundation::RECT {
    foundation::RECT {
        left: rect.left,
        top: rect.top,
        right: rect.right,
        bottom: rect.bottom,
    }
}

fn fill_ui_rect(hdc: gdi::HDC, rect: UiRect, color: Rgb) {
    fill_rect(hdc, &raw_rect(rect), color);
}

fn rounded_rect(
    hdc: gdi::HDC,
    rect: UiRect,
    fill: Option<Rgb>,
    border: Rgb,
    border_width: i32,
    radius: i32,
) {
    if rect.right <= rect.left || rect.bottom <= rect.top {
        return;
    }
    let owned_brush = fill.is_some();
    unsafe {
        let brush = match fill {
            Some(color) => gdi::CreateSolidBrush(colorref(color)),
            None => gdi::GetStockObject(gdi::NULL_BRUSH) as gdi::HBRUSH,
        };
        let pen = gdi::CreatePen(gdi::PS_SOLID, border_width.max(1), colorref(border));
        let old_brush = gdi::SelectObject(hdc, brush);
        let old_pen = gdi::SelectObject(hdc, pen);
        gdi::RoundRect(
            hdc,
            rect.left,
            rect.top,
            rect.right - 1,
            rect.bottom - 1,
            radius.saturating_mul(2),
            radius.saturating_mul(2),
        );
        gdi::SelectObject(hdc, old_pen);
        gdi::SelectObject(hdc, old_brush);
        if owned_brush {
            gdi::DeleteObject(brush);
        }
        gdi::DeleteObject(pen);
    }
}

fn draw_focus_ring(hdc: gdi::HDC, rect: UiRect, theme: UiTheme, dpi: u32, radius: i32) {
    let width = Metrics::scale(Metrics::standard().focus_width.max(2), dpi).max(2);
    let outer = UiRect {
        left: rect.left - width,
        top: rect.top - width,
        right: rect.right + width,
        bottom: rect.bottom + width,
    };
    rounded_rect(
        hdc,
        outer,
        None,
        theme.focus_ring,
        width,
        radius.saturating_add(width),
    );
}

#[allow(clippy::too_many_arguments)]
fn draw_text(
    hdc: gdi::HDC,
    rect: UiRect,
    value: &str,
    size: i32,
    color: Rgb,
    bold: bool,
    mono: bool,
    align: TextAlign,
    dpi: u32,
) {
    let family = if mono { fonts::MONO } else { fonts::UI };
    let font = create_font_face(dpi, size, bold, family);
    if font.is_null() {
        return;
    }
    let value = wide(value);
    let mut bounds = raw_rect(rect);
    let alignment = match align {
        TextAlign::Left => gdi::DT_LEFT,
        TextAlign::Center => gdi::DT_CENTER,
        TextAlign::Right => gdi::DT_RIGHT,
    };
    unsafe {
        let old_font = gdi::SelectObject(hdc, font);
        gdi::SetBkMode(hdc, gdi::TRANSPARENT as i32);
        gdi::SetTextColor(hdc, colorref(color));
        gdi::DrawTextW(
            hdc,
            value.as_ptr(),
            value.len() as i32 - 1,
            &mut bounds,
            alignment
                | gdi::DT_SINGLELINE
                | gdi::DT_VCENTER
                | gdi::DT_END_ELLIPSIS
                | gdi::DT_NOPREFIX,
        );
        gdi::SelectObject(hdc, old_font);
        gdi::DeleteObject(font);
    }
}

fn measure_text(hdc: gdi::HDC, value: &str, size: i32, bold: bool, dpi: u32) -> (i32, i32) {
    let font = create_font_face(dpi, size, bold, fonts::UI);
    if font.is_null() {
        return (0, Metrics::scale(size, dpi));
    }
    let value = wide(value);
    let mut bounds = foundation::RECT::default();
    unsafe {
        let old_font = gdi::SelectObject(hdc, font);
        gdi::DrawTextW(
            hdc,
            value.as_ptr(),
            value.len() as i32 - 1,
            &mut bounds,
            gdi::DT_CALCRECT | gdi::DT_SINGLELINE | gdi::DT_NOPREFIX,
        );
        gdi::SelectObject(hdc, old_font);
        gdi::DeleteObject(font);
    }
    (bounds.right - bounds.left, bounds.bottom - bounds.top)
}

fn draw_shiori(hdc: gdi::HDC, ribbon: UiRect, theme: UiTheme) {
    let rose = TokenSet::embedded()
        .palette_color("rose")
        .unwrap_or(theme.accent);
    fill_ui_rect(hdc, ribbon, rose);
}

fn drawing_context(hdc: gdi::HDC) -> (UiTheme, u32) {
    let hwnd = unsafe { gdi::WindowFromDC(hdc) };
    let dpi = unsafe {
        if hwnd.is_null() {
            hidpi::GetDpiForSystem()
        } else {
            hidpi::GetDpiForWindow(hwnd)
        }
    }
    .max(96);
    (system_theme(), dpi)
}

pub fn draw_card(hdc: gdi::HDC, rect: UiRect, title: &str, value: &str, caption: &str) {
    let (theme, dpi) = drawing_context(hdc);
    draw_card_with_theme(hdc, rect, title, value, caption, theme, dpi);
}

pub fn draw_card_with_theme(
    hdc: gdi::HDC,
    rect: UiRect,
    title: &str,
    value: &str,
    caption: &str,
    theme: UiTheme,
    dpi: u32,
) {
    let metrics = Metrics::standard();
    smooth::card(hdc, raw_rect(rect), &theme, dpi);
    let layout = card_layout(rect, dpi);
    draw_text(
        hdc,
        layout.title,
        title,
        metrics.font_small,
        theme.text_muted,
        false,
        false,
        TextAlign::Left,
        dpi,
    );
    draw_text(
        hdc,
        layout.value,
        value,
        metrics.font_title,
        theme.text,
        true,
        false,
        TextAlign::Left,
        dpi,
    );
    draw_text(
        hdc,
        layout.caption,
        caption,
        metrics.font_small,
        theme.text_muted,
        false,
        false,
        TextAlign::Left,
        dpi,
    );
}

pub fn draw_meter(hdc: gdi::HDC, rect: UiRect, value: f64, max: f64, segments: usize) {
    let (theme, dpi) = drawing_context(hdc);
    draw_meter_with_theme(hdc, rect, value, max, segments, theme, dpi);
}

pub fn draw_meter_with_theme(
    hdc: gdi::HDC,
    rect: UiRect,
    value: f64,
    max: f64,
    segments: usize,
    theme: UiTheme,
    dpi: u32,
) {
    let metrics = Metrics::standard();
    let layout = meter_layout_dpi(rect, value, max, segments, dpi);
    for (index, segment) in layout.segments.iter().enumerate() {
        let fill = if index < layout.filled {
            meter_fill_color(theme, layout.warning)
        } else {
            theme.surface_raised
        };
        rounded_rect(
            hdc,
            *segment,
            Some(fill),
            theme.border,
            Metrics::scale(1, dpi).max(1),
            Metrics::scale(4, dpi),
        );
    }
    draw_text(
        hdc,
        layout.label,
        &meter_label(value, max),
        metrics.font_small,
        theme.text,
        false,
        false,
        TextAlign::Right,
        dpi,
    );
}

pub fn draw_empty_state(
    hdc: gdi::HDC,
    rect: UiRect,
    icon: IconKind,
    title: &str,
    hint: &str,
) -> EmptyStateLayout {
    let (theme, dpi) = drawing_context(hdc);
    draw_empty_state_with_theme(hdc, rect, icon, title, hint, theme, dpi)
}

pub fn draw_empty_state_with_theme(
    hdc: gdi::HDC,
    rect: UiRect,
    icon: IconKind,
    title: &str,
    hint: &str,
    theme: UiTheme,
    dpi: u32,
) -> EmptyStateLayout {
    let metrics = Metrics::standard();
    let layout = empty_state_layout(rect, dpi);
    let icon_handle = app_icon(icon, layout.icon.right - layout.icon.left);
    if !icon_handle.is_null() {
        unsafe {
            ui::DrawIconEx(
                hdc,
                layout.icon.left,
                layout.icon.top,
                icon_handle,
                layout.icon.right - layout.icon.left,
                layout.icon.bottom - layout.icon.top,
                0,
                null_mut(),
                ui::DI_NORMAL,
            );
            ui::DestroyIcon(icon_handle);
        }
    }
    draw_text(
        hdc,
        layout.title,
        title,
        metrics.font_body,
        theme.text,
        true,
        false,
        TextAlign::Center,
        dpi,
    );
    draw_text(
        hdc,
        layout.hint,
        hint,
        metrics.font_small,
        theme.text_muted,
        false,
        false,
        TextAlign::Center,
        dpi,
    );
    layout
}

/// Draws the picture centred in `area` and says where, or `None` without room.
/// Built off screen, so a moving picture does not flicker.
pub fn draw_art(
    hdc: gdi::HDC,
    area: UiRect,
    art: &Art,
    step: Option<usize>,
    theme: UiTheme,
    behind: Rgb,
    dpi: u32,
) -> Option<UiRect> {
    let at = art.layout(area, dpi)?;
    let (wide_px, high_px) = (at.rect.right - at.rect.left, at.rect.bottom - at.rect.top);
    let (ink, rose) = art_colors(theme);
    let (ink_layer, rose_layer) = art.layers(step);
    let face = wide(fonts::MONO);
    // Every letter is placed by `cells`, so the grid holds in any font.
    let cells = vec![at.cell; art.size().0 as usize];
    unsafe {
        let font = gdi::CreateFontW(
            -at.line,
            0,
            0,
            0,
            gdi::FW_NORMAL as i32,
            0,
            0,
            0,
            gdi::DEFAULT_CHARSET as u32,
            gdi::OUT_DEFAULT_PRECIS as u32,
            gdi::CLIP_DEFAULT_PRECIS as u32,
            gdi::CLEARTYPE_QUALITY as u32,
            0,
            face.as_ptr(),
        );
        let canvas = gdi::CreateCompatibleDC(hdc);
        let bitmap = gdi::CreateCompatibleBitmap(hdc, wide_px, high_px);
        let old_bitmap = gdi::SelectObject(canvas, bitmap as _);
        let old_font = gdi::SelectObject(canvas, font as _);
        let all = foundation::RECT {
            left: 0,
            top: 0,
            right: wide_px,
            bottom: high_px,
        };
        fill_rect(canvas, &all, behind);
        gdi::SetBkMode(canvas, gdi::TRANSPARENT as i32);
        for (layer, color) in [(ink_layer, ink), (rose_layer, rose)] {
            gdi::SetTextColor(canvas, colorref(color));
            for (row, text) in layer.lines().enumerate() {
                let text: Vec<u16> = text.encode_utf16().collect();
                gdi::ExtTextOutW(
                    canvas,
                    0,
                    row as i32 * at.line,
                    0,
                    null(),
                    text.as_ptr(),
                    text.len() as u32,
                    cells.as_ptr(),
                );
            }
        }
        let (left, top) = (at.rect.left, at.rect.top);
        gdi::BitBlt(hdc, left, top, wide_px, high_px, canvas, 0, 0, gdi::SRCCOPY);
        gdi::SelectObject(canvas, old_font);
        gdi::SelectObject(canvas, old_bitmap);
        gdi::DeleteDC(canvas);
        gdi::DeleteObject(bitmap as _);
        gdi::DeleteObject(font as _);
    }
    Some(at.rect)
}

/// Plays a picture once and then leaves it still. Windows' "Animation
/// effects" setting turns the movement off.
#[derive(Default)]
pub struct ArtPlayer {
    step: Option<usize>,
}

impl ArtPlayer {
    /// The `wparam` of this player's `WM_TIMER`.
    pub const TIMER: usize = 0x417274;

    /// For `draw_art`; `None` at rest.
    pub fn step(&self) -> Option<usize> {
        self.step
    }

    /// Starts the loop, unless it is already playing.
    pub fn play(&mut self, hwnd: foundation::HWND) {
        if self.step.is_none() && !super::motion::reduced_motion() {
            let timer = unsafe { ui::SetTimer(hwnd, Self::TIMER, STEP_MS, None) };
            self.step = (timer != 0).then_some(0);
        }
    }

    /// One `WM_TIMER`. The loop goes on while `hwnd` is the window in front;
    /// after that it ends its turn and rests. Without an `area` the picture is
    /// gone, so it stops at once.
    pub fn tick(
        &mut self,
        hwnd: foundation::HWND,
        area: Option<UiRect>,
        art: &Art,
        theme: UiTheme,
        behind: Rgb,
        dpi: u32,
    ) {
        let before = art.layers(self.step);
        let next = self.step.map_or(0, |step| (step + 1) % art.steps());
        let again = next > 0
            || unsafe { ui::GetForegroundWindow() } == hwnd && !super::motion::reduced_motion();
        self.step = (area.is_some() && again).then_some(next);
        unsafe {
            if self.step.is_none() {
                ui::KillTimer(hwnd, Self::TIMER);
            }
            let changed = art.layers(self.step) != before;
            if let Some(area) = area.filter(|_| changed) {
                let hdc = gdi::GetDC(hwnd);
                draw_art(hdc, area, art, self.step, theme, behind, dpi);
                gdi::ReleaseDC(hwnd, hdc);
            }
        }
    }
}

pub fn draw_kbd(hdc: gdi::HDC, rect: UiRect, label: &str) {
    let (theme, dpi) = drawing_context(hdc);
    draw_kbd_with_theme(hdc, rect, label, theme, dpi);
}

pub fn draw_kbd_with_theme(hdc: gdi::HDC, rect: UiRect, label: &str, theme: UiTheme, dpi: u32) {
    let metrics = Metrics::standard();
    let colors = kbd_colors(theme);
    rounded_rect(
        hdc,
        rect,
        Some(colors.background),
        theme.border,
        Metrics::scale(1, dpi).max(1),
        Metrics::scale(4, dpi),
    );
    draw_text(
        hdc,
        rect,
        label,
        metrics.font_small,
        colors.foreground,
        false,
        true,
        TextAlign::Center,
        dpi,
    );
}

pub fn draw_group_header(hdc: gdi::HDC, rect: UiRect, label: &str, theme: UiTheme, dpi: u32) {
    draw_text(
        hdc,
        rect,
        &label.to_uppercase(),
        Metrics::standard().font_small,
        theme.text_muted,
        false,
        false,
        TextAlign::Left,
        dpi,
    );
}

pub fn draw_palette_row(
    hdc: gdi::HDC,
    row: UiRect,
    label: &str,
    keys: &[&str],
    selected: bool,
    theme: UiTheme,
    dpi: u32,
) {
    let metrics = Metrics::standard();
    let (text_width, _) = measure_text(hdc, label, metrics.font_body, selected, dpi);
    let layout = palette_row_layout_dpi(row, text_width, keys, dpi);
    if selected {
        fill_ui_rect(hdc, row, theme.surface_raised);
        if let Some(ribbon) = layout.shiori {
            draw_shiori(hdc, ribbon, theme);
        }
    }
    draw_text(
        hdc,
        layout.text,
        label,
        metrics.font_body,
        if selected { theme.accent } else { theme.text },
        selected,
        false,
        TextAlign::Left,
        dpi,
    );
    for (label, key) in keys.iter().zip(layout.keycaps.iter()) {
        draw_kbd_with_theme(hdc, *key, label, theme, dpi);
    }
}

pub fn draw_tabs(
    hdc: gdi::HDC,
    rect: UiRect,
    labels: &[&str],
    widths: &[i32],
    active: usize,
    theme: UiTheme,
    dpi: u32,
) {
    let metrics = Metrics::standard();
    for (index, (label, tab)) in labels
        .iter()
        .zip(tab_layout_dpi(rect, labels, widths, dpi).iter())
        .enumerate()
    {
        let selected = index == active;
        if selected {
            fill_ui_rect(hdc, *tab, theme.surface);
        }
        let (text_width, text_height) = measure_text(hdc, label, metrics.font_body, selected, dpi);
        if selected {
            let selection = shiori_layout(*tab, text_width, text_height, dpi);
            if let Some(ribbon) = selection.ribbon {
                draw_shiori(hdc, ribbon, theme);
            }
            draw_text(
                hdc,
                selection.text,
                label,
                metrics.font_body,
                theme.accent,
                true,
                false,
                TextAlign::Left,
                dpi,
            );
        } else {
            draw_text(
                hdc,
                *tab,
                label,
                metrics.font_body,
                theme.text_muted,
                false,
                false,
                TextAlign::Center,
                dpi,
            );
        }
        let divider_height = Metrics::scale(1, dpi).max(1);
        fill_ui_rect(
            hdc,
            UiRect {
                left: tab.left,
                top: tab.bottom - divider_height,
                right: tab.right,
                bottom: tab.bottom,
            },
            theme.border,
        );
    }
}

#[allow(clippy::too_many_arguments)]
pub fn draw_table_row(
    hdc: gdi::HDC,
    rect: UiRect,
    index: usize,
    label: &str,
    value: &str,
    selected: bool,
    header: bool,
    theme: UiTheme,
    dpi: u32,
) {
    let metrics = Metrics::standard();
    let size = if header {
        metrics.font_small
    } else {
        metrics.font_body
    };
    let bold = selected && !header;
    let (label_width, _) = measure_text(hdc, label, size, bold, dpi);
    let (value_width, _) = measure_text(hdc, value, size, false, dpi);
    let layout = table_row_layout_dpi(rect, index, label_width, value_width, dpi);
    if selected {
        fill_ui_rect(hdc, layout.row, theme.surface_raised);
        if let Some(ribbon) = layout.shiori {
            draw_shiori(hdc, ribbon, theme);
        }
    }
    fill_ui_rect(hdc, layout.divider, theme.border);
    draw_text(
        hdc,
        layout.label,
        label,
        size,
        if header {
            theme.text_muted
        } else if selected {
            theme.accent
        } else {
            theme.text
        },
        bold,
        false,
        TextAlign::Left,
        dpi,
    );
    draw_text(
        hdc,
        layout.value,
        value,
        size,
        if header { theme.text_muted } else { theme.text },
        false,
        false,
        TextAlign::Right,
        dpi,
    );
}

pub fn draw_chip(hdc: gdi::HDC, rect: UiRect, label: &str, on: bool) {
    let (theme, dpi) = drawing_context(hdc);
    draw_chip_with_theme(hdc, rect, label, on, ChipTone::Sakura, true, theme, dpi);
}

#[allow(clippy::too_many_arguments)]
pub fn draw_chip_with_theme(
    hdc: gdi::HDC,
    rect: UiRect,
    label: &str,
    on: bool,
    tone: ChipTone,
    focused: bool,
    theme: UiTheme,
    dpi: u32,
) {
    let colors = chip_colors(theme, on, tone);
    let radius = (rect.bottom - rect.top).max(0) / 2;
    rounded_rect(
        hdc,
        rect,
        colors.fill,
        colors.border,
        Metrics::scale(1, dpi).max(1),
        radius,
    );
    draw_text(
        hdc,
        rect,
        label,
        Metrics::standard().font_small,
        colors.text,
        false,
        false,
        TextAlign::Center,
        dpi,
    );
    if focused {
        draw_focus_ring(hdc, rect, theme, dpi, radius);
    }
}

pub fn draw_placeholder_lines(hdc: gdi::HDC, rect: UiRect, lines: usize) {
    let (theme, dpi) = drawing_context(hdc);
    draw_placeholder_lines_with_theme(hdc, rect, lines, theme, dpi);
}

pub fn draw_placeholder_lines_with_theme(
    hdc: gdi::HDC,
    rect: UiRect,
    lines: usize,
    theme: UiTheme,
    dpi: u32,
) {
    for bar in placeholder_layout_dpi(rect, lines, dpi) {
        fill_ui_rect(hdc, bar, theme.text_muted);
    }
}

pub fn erase_background(hwnd: foundation::HWND, hdc: gdi::HDC, brushes: &Brushes) -> bool {
    let mut rectangle = foundation::RECT::default();
    unsafe {
        if ui::GetClientRect(hwnd, &mut rectangle) == 0 {
            return false;
        }
    }
    fill_rect(hdc, &rectangle, brushes.theme().background);
    true
}

pub fn static_colors(brushes: &Brushes, hdc: gdi::HDC, raised: bool, muted: bool) -> gdi::HBRUSH {
    let theme = brushes.theme();
    let brush = if raised {
        brushes.surface()
    } else {
        brushes.background()
    };
    unsafe {
        gdi::SetTextColor(
            hdc,
            colorref(if muted { theme.text_muted } else { theme.text }),
        );
        gdi::SetBkColor(
            hdc,
            colorref(if raised {
                theme.surface_raised
            } else {
                theme.background
            }),
        );
    }
    brush
}

pub fn draw_button(
    item: &controls::DRAWITEMSTRUCT,
    brushes: &Brushes,
    dpi: u32,
    primary: bool,
    active: bool,
) {
    let theme = brushes.theme();
    let metrics = Metrics::standard();
    let dpi = dpi.max(96);
    let scale = |value| Metrics::scale(value, dpi);
    let rectangle = item.rcItem;
    let pressed = item.itemState & controls::ODS_SELECTED != 0;
    let disabled = item.itemState & controls::ODS_DISABLED != 0;
    let focused = item.itemState & controls::ODS_FOCUS != 0;
    let primary = primary && !disabled;
    fill_rect(item.hDC, &rectangle, theme.background);
    let (face, text, edge) = if primary {
        (theme.accent_fill, theme.accent_text, theme.accent_fill)
    } else {
        (
            if pressed && !active {
                theme.surface
            } else {
                theme.surface_raised
            },
            if disabled {
                theme.text_muted
            } else if active {
                theme.accent
            } else {
                theme.text
            },
            if active { theme.accent } else { theme.border },
        )
    };
    smooth::ringed(
        item.hDC,
        rectangle,
        scale(metrics.radius),
        focused,
        face,
        edge,
        theme.background,
        theme.focus_ring,
        dpi,
    );
    unsafe {
        let mut label = [0u16; 256];
        let length = ui::GetWindowTextW(item.hwndItem, label.as_mut_ptr(), label.len() as i32);
        let mut measure = foundation::RECT::default();
        gdi::DrawTextW(
            item.hDC,
            label.as_ptr(),
            length,
            &mut measure,
            gdi::DT_SINGLELINE | gdi::DT_CALCRECT,
        );
        let mut text_rect = rectangle;
        let mut format = gdi::DT_CENTER | gdi::DT_VCENTER | gdi::DT_SINGLELINE;
        if active && !primary {
            let layout = shiori_layout(
                UiRect {
                    left: rectangle.left,
                    top: rectangle.top,
                    right: rectangle.right,
                    bottom: rectangle.bottom,
                },
                measure.right - measure.left,
                measure.bottom - measure.top,
                dpi,
            );
            if let Some(ribbon) = layout.ribbon {
                let rose = TokenSet::embedded()
                    .palette_color("rose")
                    .unwrap_or(theme.accent);
                fill_rect(
                    item.hDC,
                    &foundation::RECT {
                        left: ribbon.left,
                        top: ribbon.top,
                        right: ribbon.right,
                        bottom: ribbon.bottom,
                    },
                    rose,
                );
                text_rect = foundation::RECT {
                    left: layout.text.left,
                    top: layout.text.top,
                    right: layout.text.right,
                    bottom: layout.text.bottom,
                };
                format = gdi::DT_LEFT | gdi::DT_VCENTER | gdi::DT_SINGLELINE;
            }
        }
        if pressed {
            text_rect.top += scale(1);
            text_rect.bottom += scale(1);
        }
        gdi::SetBkMode(item.hDC, gdi::TRANSPARENT as i32);
        gdi::SetTextColor(item.hDC, colorref(text));
        gdi::DrawTextW(item.hDC, label.as_ptr(), length, &mut text_rect, format);
    }
}

pub fn button(
    parent: foundation::HWND,
    id: i32,
    text: &str,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
) -> foundation::HWND {
    control(
        parent,
        id,
        "Button",
        text,
        ui::WS_CHILD | ui::WS_VISIBLE | ui::WS_TABSTOP | ui::BS_OWNERDRAW as u32,
        x,
        y,
        width,
        height,
    )
}

pub fn static_control(
    parent: foundation::HWND,
    id: i32,
    text: &str,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
) -> foundation::HWND {
    control(
        parent,
        id,
        "Static",
        text,
        ui::WS_CHILD | ui::WS_VISIBLE | 0x0200,
        x,
        y,
        width,
        height,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn edit(
    parent: foundation::HWND,
    id: i32,
    text: &str,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    multiline: bool,
    readonly: bool,
) -> foundation::HWND {
    let mut style = ui::WS_CHILD | ui::WS_VISIBLE | ui::WS_TABSTOP;
    // Without ES_AUTOHSCROLL a multi-line box wraps long lines instead of cutting them off.
    if !multiline {
        style |= ui::ES_AUTOHSCROLL as u32;
    } else {
        // shortcut: square, since Windows places the scroll bar itself; round it with an own scroll bar.
        style |= ui::WS_BORDER
            | ui::ES_MULTILINE as u32
            | ui::ES_AUTOVSCROLL as u32
            | ui::ES_WANTRETURN as u32
            | ui::WS_VSCROLL;
    }
    if readonly {
        style |= ui::ES_READONLY as u32;
    }
    let edit = control(parent, id, "Edit", text, style, x, y, width, height);
    if !multiline && !edit.is_null() {
        unsafe {
            shell::SetWindowSubclass(edit, Some(field_proc), 0, 0);
        }
    }
    edit
}

/// A long text box without a frame, for words that are part of the page.
/// Windows draws the frame itself, so it can't be taken away afterwards.
pub fn page_text(
    parent: foundation::HWND,
    id: i32,
    text: &str,
    readonly: bool,
) -> foundation::HWND {
    let mut style = ui::ES_MULTILINE | ui::ES_AUTOVSCROLL | ui::ES_WANTRETURN;
    if readonly {
        style |= ui::ES_READONLY;
    }
    let style = ui::WS_CHILD | ui::WS_VISIBLE | ui::WS_TABSTOP | ui::WS_VSCROLL | style as u32;
    control(parent, id, "Edit", text, style, 0, 0, 1, 1)
}

/// Tells a one-line box that it sits on a card, whose colour shows at its corners.
pub fn field_on_card(edit: foundation::HWND) {
    unsafe {
        shell::SetWindowSubclass(edit, Some(field_proc), 0, ON_CARD);
    }
}

/// For a one-line box in a window that has its own theme, not the one of all apps.
pub fn field_in_theme(edit: foundation::HWND, theme: &UiTheme) {
    let theme = match theme.name {
        "light" => LIGHT,
        "high-contrast" => HIGH_CONTRAST,
        _ => DARK,
    };
    unsafe {
        shell::SetWindowSubclass(edit, Some(field_proc), 0, theme);
    }
}

/// What `field_proc` is told about its box; 0 is the page in the theme of all apps.
const ON_CARD: usize = 1;
const LIGHT: usize = 2;
const DARK: usize = 3;
const HIGH_CONTRAST: usize = 4;

/// Gives a one-line box round corners: its frame holds the padding and is painted here.
unsafe extern "system" fn field_proc(
    hwnd: foundation::HWND,
    message: u32,
    wparam: usize,
    lparam: isize,
    _: usize,
    place: usize,
) -> isize {
    let dpi = hidpi::GetDpiForWindow(hwnd).max(96);
    let scale = |value| Metrics::scale(value, dpi);
    match message {
        ui::WM_NCCALCSIZE => {
            // The first rectangle, whichever structure `lparam` points to.
            let rect = &mut *(lparam as *mut foundation::RECT);
            let font = ui::SendMessageW(hwnd, ui::WM_GETFONT, 0, 0) as gdi::HFONT;
            let mut metrics: gdi::TEXTMETRICW = zeroed();
            let hdc = gdi::GetDC(null_mut());
            let old = gdi::SelectObject(hdc, font);
            gdi::GetTextMetricsW(hdc, &mut metrics);
            gdi::SelectObject(hdc, old);
            gdi::ReleaseDC(null_mut(), hdc);
            let side = scale(10).min((rect.right - rect.left) / 2);
            let above = ((rect.bottom - rect.top - metrics.tmHeight) / 2).max(0);
            rect.left += side;
            rect.right -= side;
            rect.top += above;
            rect.bottom -= above;
            return 0;
        }
        ui::WM_NCPAINT => {
            let (mut window, mut client) = (zeroed(), zeroed());
            ui::GetWindowRect(hwnd, &mut window);
            ui::GetClientRect(hwnd, &mut client);
            gdi::MapWindowPoints(hwnd, null_mut(), &mut client as *mut _ as _, 2);
            let (x, y) = (window.left, window.top);
            let all = foundation::RECT {
                left: 0,
                top: 0,
                right: window.right - x,
                bottom: window.bottom - y,
            };
            let theme = match place {
                LIGHT => UiTheme::light(),
                DARK => UiTheme::dark(),
                HIGH_CONTRAST => UiTheme::high_contrast(),
                _ => system_theme(),
            };
            let focused = input::GetFocus() == hwnd;
            let radius = scale(Metrics::standard().radius);
            let hdc = gdi::GetWindowDC(hwnd);
            gdi::ExcludeClipRect(
                hdc,
                client.left - x,
                client.top - y,
                client.right - x,
                client.bottom - y,
            );
            let behind = if place == ON_CARD {
                theme.surface
            } else {
                theme.background
            };
            fill_rect(hdc, &all, behind);
            smooth::field(hdc, all, radius, focused, behind, &theme, dpi);
            gdi::ReleaseDC(hwnd, hdc);
            return 0;
        }
        // A click on the padding counts as a click on the text.
        ui::WM_NCHITTEST => return ui::HTCLIENT as isize,
        _ => {}
    }
    let result = shell::DefSubclassProc(hwnd, message, wparam, lparam);
    match message {
        ui::WM_SETFOCUS | ui::WM_KILLFOCUS => {
            let how = gdi::RDW_FRAME | gdi::RDW_INVALIDATE;
            gdi::RedrawWindow(hwnd, null(), null_mut(), how);
        }
        ui::WM_SETFONT => {
            let how = ui::SWP_FRAMECHANGED | ui::SWP_NOMOVE | ui::SWP_NOSIZE;
            let how = how | ui::SWP_NOZORDER | ui::SWP_NOACTIVATE;
            ui::SetWindowPos(hwnd, null_mut(), 0, 0, 0, 0, how);
        }
        _ => {}
    }
    result
}

pub fn listbox(
    parent: foundation::HWND,
    id: i32,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
) -> foundation::HWND {
    control(
        parent,
        id,
        "ListBox",
        "",
        ui::WS_CHILD
            | ui::WS_VISIBLE
            | ui::WS_TABSTOP
            | ui::WS_BORDER
            | ui::WS_VSCROLL
            | ui::LBS_NOTIFY as u32
            | ui::LBS_NOINTEGRALHEIGHT as u32,
        x,
        y,
        width,
        height,
    )
}

pub fn checkbox(
    parent: foundation::HWND,
    id: i32,
    text: &str,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
) -> foundation::HWND {
    control(
        parent,
        id,
        "Button",
        text,
        ui::WS_CHILD | ui::WS_VISIBLE | ui::WS_TABSTOP | ui::BS_AUTOCHECKBOX as u32,
        x,
        y,
        width,
        height,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn control(
    parent: foundation::HWND,
    id: i32,
    class: &str,
    text: &str,
    style: u32,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
) -> foundation::HWND {
    let class = wide(class);
    let text = wide(&control_lines(text));
    unsafe {
        ui::CreateWindowExW(
            0,
            class.as_ptr(),
            text.as_ptr(),
            style,
            x,
            y,
            width,
            height,
            parent,
            id as isize as ui::HMENU,
            instance(),
            null(),
        )
    }
}

pub struct AppClass {
    name: Vec<u16>,
    icon: ui::HICON,
    small_icon: ui::HICON,
}

impl AppClass {
    pub fn register(name: &str, icon: IconKind, wndproc: ui::WNDPROC) -> Result<Self, String> {
        let name = wide(name);
        unsafe {
            hidpi::SetProcessDpiAwarenessContext(hidpi::DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            let (icon, small_icon) = window_icons(icon);
            if icon.is_null() || small_icon.is_null() {
                ui::DestroyIcon(icon);
                ui::DestroyIcon(small_icon);
                return Err("could not create the original app icon".into());
            }
            let class = ui::WNDCLASSEXW {
                cbSize: size_of::<ui::WNDCLASSEXW>() as u32,
                style: ui::CS_DBLCLKS,
                lpfnWndProc: wndproc,
                hInstance: instance(),
                hIcon: icon,
                hCursor: ui::LoadCursorW(null_mut(), ui::IDC_ARROW),
                hbrBackground: null_mut(),
                lpszClassName: name.as_ptr(),
                hIconSm: small_icon,
                ..zeroed()
            };
            if ui::RegisterClassExW(&class) == 0 {
                ui::DestroyIcon(icon);
                ui::DestroyIcon(small_icon);
                return Err("could not register the app window class".into());
            }
            Ok(Self {
                name,
                icon,
                small_icon,
            })
        }
    }

    pub fn create(
        &self,
        title: &str,
        width: i32,
        height: i32,
        param: *const c_void,
    ) -> Result<foundation::HWND, String> {
        let title = wide(title);
        let dpi = unsafe { hidpi::GetDpiForSystem() }.max(96);
        let hwnd = unsafe {
            ui::CreateWindowExW(
                ui::WS_EX_CONTROLPARENT,
                self.name.as_ptr(),
                title.as_ptr(),
                ui::WS_OVERLAPPEDWINDOW | ui::WS_CLIPCHILDREN,
                ui::CW_USEDEFAULT,
                0,
                Metrics::scale(width, dpi),
                Metrics::scale(height, dpi),
                null_mut(),
                null_mut(),
                instance(),
                param,
            )
        };
        if hwnd.is_null() {
            return Err("could not create the app window".into());
        }
        unsafe {
            // Apps answer WM_NCCREATE themselves, so Windows never stored the title.
            ui::SetWindowTextW(hwnd, title.as_ptr());
            ui::ShowWindow(hwnd, ui::SW_SHOW);
            gdi::UpdateWindow(hwnd);
            input_focus(hwnd);
        }
        Ok(hwnd)
    }
}

impl Drop for AppClass {
    fn drop(&mut self) {
        unsafe {
            ui::UnregisterClassW(self.name.as_ptr(), instance());
            ui::DestroyIcon(self.icon);
            ui::DestroyIcon(self.small_icon);
        }
    }
}

fn input_focus(hwnd: foundation::HWND) {
    unsafe {
        input::SetFocus(hwnd);
    }
}

pub fn focus(hwnd: foundation::HWND) {
    input_focus(hwnd);
}

fn is_class(hwnd: foundation::HWND, name: &str) -> bool {
    let mut class = [0u16; 16];
    let length = unsafe { ui::GetClassNameW(hwnd, class.as_mut_ptr(), class.len() as i32) };
    String::from_utf16_lossy(&class[..length.max(0) as usize]).eq_ignore_ascii_case(name)
}

pub fn message_loop() -> Result<(), String> {
    unsafe {
        let mut message: ui::MSG = zeroed();
        loop {
            let result = ui::GetMessageW(&mut message, null_mut(), 0, 0);
            if result == -1 {
                return Err("window message loop failed".into());
            }
            if result == 0 {
                return Ok(());
            }
            let root = ui::GetAncestor(message.hwnd, ui::GA_ROOT);
            let typed = message.message == ui::WM_CHAR;
            // Ctrl+A, which Windows' own edit boxes do not know.
            if typed && message.wParam == 1 && is_class(message.hwnd, "Edit") {
                ui::SendMessageW(message.hwnd, controls::EM_SETSEL, 0, -1);
                continue;
            }
            // IsDialogMessageW throws away what is typed in the window itself
            // rather than in a control.
            let for_window = typed && message.hwnd == root;
            if root.is_null() || for_window || ui::IsDialogMessageW(root, &message) == 0 {
                ui::TranslateMessage(&message);
                ui::DispatchMessageW(&message);
            }
        }
    }
}

/// Asks our own open windows, and nobody else's, to read the theme again.
pub fn tell_apps_theme_changed() {
    unsafe extern "system" fn tell(hwnd: foundation::HWND, _: isize) -> i32 {
        let mut class = [0u16; 64];
        let length = ui::GetClassNameW(hwnd, class.as_mut_ptr(), class.len() as i32);
        if String::from_utf16_lossy(&class[..length.max(0) as usize]).starts_with("LyfeOS") {
            // Windows refuses to post this one: it can carry a pointer.
            let (flags, wait_ms) = (ui::SMTO_ABORTIFHUNG, 500);
            ui::SendMessageTimeoutW(hwnd, ui::WM_SETTINGCHANGE, 0, 0, flags, wait_ms, null_mut());
        }
        1
    }
    unsafe {
        ui::EnumWindows(Some(tell), 0);
    }
}

pub fn invalidate_tree(hwnd: foundation::HWND) {
    let how = gdi::RDW_INVALIDATE | gdi::RDW_ERASE | gdi::RDW_FRAME | gdi::RDW_ALLCHILDREN;
    unsafe {
        gdi::RedrawWindow(hwnd, null(), null_mut(), how);
    }
}

pub fn show_error(hwnd: foundation::HWND, message: &str) {
    let message = wide(message);
    let title = wide("LyfeOS");
    unsafe {
        ui::MessageBoxW(
            hwnd,
            message.as_ptr(),
            title.as_ptr(),
            ui::MB_OK | ui::MB_ICONERROR,
        );
    }
}

/// Says why `app` has no window, for the apps that draw with OpenGL.
pub fn show_no_window(app: &str, error: &str) {
    let message = if error.to_lowercase().contains("opengl") {
        format!(
            "{app} needs a graphics driver, and this PC has none yet.\n\nInstall it with Windows Update, then open {app} again."
        )
    } else {
        format!("{app} could not open: {error}")
    };
    show_error(null_mut(), &message);
}

fn instance() -> foundation::HINSTANCE {
    unsafe { loader::GetModuleHandleW(null()) }
}

/// The logo of an app as a Windows icon of `size` pixels. The caller owns it.
pub fn app_icon(kind: IconKind, size: i32) -> ui::HICON {
    icon_of(size, |size| kind.bgra(size))
}

/// The same for a drawing that is not an app's logo. See [`super::logo::draw`].
pub fn svg_icon(svg: &str, size: i32) -> ui::HICON {
    icon_of(size, |size| super::logo::draw(svg, size))
}

fn icon_of(size: i32, draw: impl Fn(u32) -> Vec<u8>) -> ui::HICON {
    let size = size.clamp(12, 256);
    let pixels = draw(size as u32);
    // One bit per pixel, rows padded to 16 bits. The colours carry the alpha.
    let mask = vec![0_u8; ((size + 15) / 16 * 2 * size) as usize];
    unsafe {
        ui::CreateIcon(
            instance(),
            size,
            size,
            1,
            32,
            mask.as_ptr(),
            pixels.as_ptr(),
        )
    }
}

/// The logo at the two sizes a window class needs: `(hIcon, hIconSm)`.
pub fn window_icons(kind: IconKind) -> (ui::HICON, ui::HICON) {
    let size =
        |index| unsafe { hidpi::GetSystemMetricsForDpi(index, hidpi::GetDpiForSystem().max(96)) };
    (
        app_icon(kind, size(ui::SM_CXICON)),
        app_icon(kind, size(ui::SM_CXSMICON)),
    )
}
