#[cfg(windows)]
mod gallery {
    #![allow(unsafe_code)]

    use design_tokens::ui::win32::{self, AppClass, IconKind};
    use design_tokens::ui::{motion, ChipTone, Metrics, Rect, UiTheme, THEME_NAMES};
    use std::mem::zeroed;
    use std::ptr::null;
    use std::sync::Mutex;
    use std::time::Instant;
    use windows_sys::Win32::Foundation as foundation;
    use windows_sys::Win32::Graphics::Gdi as gdi;
    use windows_sys::Win32::UI::HiDpi as hidpi;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse as input;
    use windows_sys::Win32::UI::WindowsAndMessaging as ui;

    static SHAKE_START: Mutex<Option<Instant>> = Mutex::new(None);

    fn elapsed_ms() -> Option<f64> {
        SHAKE_START
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .as_ref()
            .map(|start| start.elapsed().as_secs_f64() * 1000.0)
    }

    fn shake_offset(dpi: u32) -> i32 {
        elapsed_ms()
            .map(|elapsed| motion::shake_offset_px_dpi(elapsed, dpi))
            .unwrap_or(0)
    }

    pub fn run() -> Result<(), String> {
        let class = AppClass::register(
            "LyfeOSDesignTokensGallery",
            IconKind::Notes,
            Some(window_proc),
        )?;
        class.create("Shared UI gallery", 1440, 1000, null())?;
        win32::message_loop()
    }

    unsafe extern "system" fn window_proc(
        hwnd: foundation::HWND,
        message: u32,
        wparam: usize,
        lparam: isize,
    ) -> isize {
        match message {
            ui::WM_PAINT => {
                let mut paint: gdi::PAINTSTRUCT = zeroed();
                let hdc = gdi::BeginPaint(hwnd, &mut paint);
                if !hdc.is_null() {
                    paint_gallery(hwnd, hdc);
                }
                gdi::EndPaint(hwnd, &paint);
                0
            }
            ui::WM_KEYDOWN => {
                if wparam == input::VK_SPACE as usize && lparam & (1 << 30) == 0 {
                    let mut start = SHAKE_START
                        .lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner());
                    if start.is_none() && !motion::reduced_motion() {
                        *start = Some(Instant::now());
                        if ui::SetTimer(hwnd, 1, 16, None) == 0 {
                            *start = None;
                        }
                    }
                }
                0
            }
            ui::WM_TIMER => {
                if wparam == 1 {
                    if elapsed_ms().unwrap_or(280.0) >= 280.0 {
                        *SHAKE_START
                            .lock()
                            .unwrap_or_else(|poisoned| poisoned.into_inner()) = None;
                        ui::KillTimer(hwnd, 1);
                    }
                    gdi::InvalidateRect(hwnd, null(), 1);
                }
                0
            }
            ui::WM_SETTINGCHANGE => {
                if motion::reduced_motion() {
                    *SHAKE_START
                        .lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner()) = None;
                    ui::KillTimer(hwnd, 1);
                }
                gdi::InvalidateRect(hwnd, null(), 1);
                0
            }
            ui::WM_DESTROY => {
                ui::KillTimer(hwnd, 1);
                ui::PostQuitMessage(0);
                0
            }
            _ => ui::DefWindowProcW(hwnd, message, wparam, lparam),
        }
    }

    fn paint_gallery(hwnd: foundation::HWND, hdc: gdi::HDC) {
        let mut client = foundation::RECT::default();
        unsafe {
            ui::GetClientRect(hwnd, &mut client);
        }
        let dpi = unsafe { hidpi::GetDpiForWindow(hwnd) }.max(96);
        let shake = shake_offset(dpi);
        let column_width = Metrics::scale(480, dpi);
        for (index, name) in THEME_NAMES.iter().enumerate() {
            let left = client.left + index as i32 * column_width;
            let right = if index + 1 == THEME_NAMES.len() {
                client.right
            } else {
                left + column_width
            };
            draw_column(
                hdc,
                Rect {
                    left,
                    top: client.top,
                    right,
                    bottom: client.bottom,
                },
                UiTheme::named(name),
                dpi,
                shake,
            );
        }
    }

    fn draw_column(hdc: gdi::HDC, column: Rect, theme: UiTheme, dpi: u32, shake: i32) {
        win32::fill_rect(
            hdc,
            &foundation::RECT {
                left: column.left,
                top: column.top,
                right: column.right,
                bottom: column.bottom,
            },
            theme.background,
        );
        let metrics = Metrics::standard();
        let scale = |value| Metrics::scale(value, dpi);
        let padding = scale(metrics.window_padding);
        let gap = scale(metrics.gap);
        let content = Rect {
            left: column.left + padding,
            top: column.top + padding,
            right: column.right - padding,
            bottom: column.bottom - padding,
        };
        let mut y = content.top;
        let mut next = |height: i32| {
            let rect = Rect {
                left: content.left,
                top: y,
                right: content.right,
                bottom: (y + height).min(content.bottom),
            };
            y = (rect.bottom + gap).min(content.bottom);
            rect
        };

        win32::draw_group_header(hdc, next(scale(24)), theme.name, theme, dpi);
        let card = next(scale(112));
        win32::draw_card_with_theme(
            hdc,
            Rect {
                left: card.left + shake,
                top: card.top,
                right: card.right + shake,
                bottom: card.bottom,
            },
            "Memory",
            "3.1 GiB",
            "of 4.0 GiB",
            theme,
            dpi,
        );
        win32::draw_meter_with_theme(hdc, next(scale(32)), 3.1, 4.0, 4, theme, dpi);
        win32::draw_meter_with_theme(hdc, next(scale(32)), 3.7, 4.0, 4, theme, dpi);

        let empty = win32::draw_empty_state_with_theme(
            hdc,
            next(scale(170)),
            IconKind::Notes,
            "No notes yet",
            "Create a note to get started.",
            theme,
            dpi,
        );
        let action = Rect {
            left: empty.button.left,
            top: empty.button.top + scale(4),
            right: empty.button.right,
            bottom: empty.button.top + scale(28),
        };
        win32::draw_chip_with_theme(
            hdc,
            action,
            "New note",
            true,
            ChipTone::Sky,
            true,
            theme,
            dpi,
        );

        win32::draw_group_header(hdc, next(scale(20)), "Commands", theme, dpi);
        win32::draw_palette_row(
            hdc,
            next(scale(32)),
            "Open note",
            &["Ctrl", "N"],
            true,
            theme,
            dpi,
        );
        win32::draw_palette_row(
            hdc,
            next(scale(32)),
            "Open calendar",
            &["Ctrl", "K"],
            false,
            theme,
            dpi,
        );
        win32::draw_tabs(
            hdc,
            next(scale(32)),
            &["All", "Notes", "Archive"],
            &[64, 80, 88],
            1,
            theme,
            dpi,
        );

        let table = next(scale(96));
        win32::draw_table_row(hdc, table, 0, "Name", "Size", false, true, theme, dpi);
        win32::draw_table_row(hdc, table, 1, "Notes", "12 KB", false, false, theme, dpi);
        win32::draw_table_row(hdc, table, 2, "Archive", "3.1 GiB", true, false, theme, dpi);

        win32::draw_group_header(hdc, next(scale(20)), "Filters", theme, dpi);
        let chips = next(scale(24));
        for (index, (label, tone, on)) in [
            ("Sakura", ChipTone::Sakura, true),
            ("Sky", ChipTone::Sky, false),
            ("Mint", ChipTone::Mint, true),
        ]
        .iter()
        .enumerate()
        {
            let left = chips.left + index as i32 * (scale(112) + gap);
            win32::draw_chip_with_theme(
                hdc,
                Rect {
                    left,
                    top: chips.top,
                    right: left + scale(112),
                    bottom: chips.bottom,
                },
                label,
                *on,
                *tone,
                true,
                theme,
                dpi,
            );
        }

        win32::draw_group_header(hdc, next(scale(20)), "Loading", theme, dpi);
        win32::draw_placeholder_lines_with_theme(hdc, next(scale(48)), 3, theme, dpi);
        let durations = motion::durations();
        let duration_label = format!(
            "{} / {} / {} ms",
            durations.fast, durations.normal, durations.slow
        );
        let motion_caption = if motion::reduced_motion() {
            "Reduced motion: all durations zero"
        } else {
            "Standard ease · wrong-input shake only"
        };
        win32::draw_card_with_theme(
            hdc,
            next(scale(104)),
            "Motion",
            &duration_label,
            motion_caption,
            theme,
            dpi,
        );
        win32::draw_group_header(
            hdc,
            next(scale(20)),
            "Press Space: one wrong-input shake",
            theme,
            dpi,
        );
    }
}

#[cfg(windows)]
fn main() {
    if let Err(error) = gallery::run() {
        eprintln!("{error}");
    }
}

#[cfg(not(windows))]
fn main() {}
