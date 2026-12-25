//! The chosen startup on the whole screen: once, after the first sign-in.
//! It runs on the desktop, after Windows let the user in. It never touches
//! the sign-in itself, asks nothing, and any key or click ends it.
#![allow(unsafe_code)]

use crate::glyphs;
use crate::paint::Canvas;
use crate::rose::{self, Glyphs};
use design_tokens::ui::bloom::{self, Frame};
use design_tokens::ui::motion::reduced_motion;
use design_tokens::ui::startup::Startup;
use design_tokens::ui::win32::{self, wide, AppClass, IconKind};
use std::mem::{size_of, zeroed};
use std::path::Path;
use std::ptr::{null, null_mut};
use std::time::Instant;
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::Graphics::Gdi as gdi;
use windows_sys::Win32::System::Registry as reg;
use windows_sys::Win32::UI::Input::KeyboardAndMouse as input;
use windows_sys::Win32::UI::WindowsAndMessaging as ui;

const CLASS: &str = "LyfeOS.Backgrounds.Flower";
/// After the title rested, the desktop shows through.
const FADE: f32 = 0.8;
/// How long the still picture stays when animations are off in Windows.
const STILL: f32 = 4.0;
/// The most letters the startup is made for.
const MOST: (usize, usize) = (240, 64);

struct State {
    startup: Startup,
    start: Instant,
    glyphs: Glyphs,
    grid: Frame,
    canvas: Canvas,
    pixels: Vec<u32>,
    drawn: Option<u32>,
    still: bool,
}

impl State {
    fn new(startup: Startup, width: usize, height: usize) -> Self {
        let glyphs = glyphs::make((height / 60).max(width.div_ceil(MOST.0) * 2).max(8));
        let full = if startup.fills_the_screen() {
            glyphs.cover(width, height)
        } else {
            glyphs.grid(width, height)
        };
        Self {
            startup,
            start: Instant::now(),
            grid: Frame::new(full.w.min(MOST.0), full.h.min(MOST.1)),
            glyphs,
            canvas: Canvas::new(width, height),
            pixels: vec![0; width * height],
            drawn: None,
            still: reduced_motion(),
        }
    }

    /// Draws the picture for now; `false` when it is the one on screen.
    fn step(&mut self) -> bool {
        let rest = if self.still { 0.0 } else { bloom::STAY };
        let time = self.start.elapsed().as_secs_f32().min(rest);
        let number = (time * bloom::FPS as f32) as u32;
        if self.drawn == Some(number) {
            return false;
        }
        self.drawn = Some(number);
        let frame = if self.still {
            self.startup.still(&self.grid)
        } else {
            self.startup.at(&self.grid, time)
        };
        self.canvas.pixels.fill(0);
        let (x, y) = (self.canvas.width / 2, self.canvas.height / 2);
        rose::draw(
            &mut self.canvas,
            &frame,
            &self.glyphs,
            x as isize,
            y as isize,
        );
        self.canvas.copy_to(&mut self.pixels);
        true
    }

    /// How much of the picture still covers the desktop, 1 to 0.
    fn cover(&self) -> f32 {
        let time = self.start.elapsed().as_secs_f32();
        if self.still {
            return if time < STILL { 1.0 } else { 0.0 };
        }
        1.0 - ((time - bloom::STAY) / FADE).clamp(0.0, 1.0)
    }
}

/// Plays it on the main screen and returns when it is over.
pub fn play(startup: Startup) -> Result<(), String> {
    // This also tells Windows that sizes here are real pixels.
    let class = AppClass::register(CLASS, IconKind::LyfeOs, Some(window_proc))?;
    let (width, height) = main_screen();
    let mut state = State::new(startup, width, height);
    state.step();
    state.start = Instant::now();
    let state = Box::into_raw(Box::new(state));
    // Screen readers say the title, so nobody waits for a picture.
    let title = wide("Welcome to LyfeOS. Press any key to skip");
    unsafe {
        let hwnd = ui::CreateWindowExW(
            ui::WS_EX_TOPMOST | ui::WS_EX_TOOLWINDOW | ui::WS_EX_LAYERED,
            wide(CLASS).as_ptr(),
            title.as_ptr(),
            ui::WS_POPUP,
            0,
            0,
            width as i32,
            height as i32,
            null_mut(),
            null_mut(),
            null_mut(),
            null(),
        );
        if hwnd.is_null() {
            drop(Box::from_raw(state));
            return Err("could not open the startup's window".into());
        }
        ui::SetWindowTextW(hwnd, title.as_ptr());
        ui::SetLayeredWindowAttributes(hwnd, 0, 255, ui::LWA_ALPHA);
        ui::SetWindowLongPtrW(hwnd, ui::GWLP_USERDATA, state as isize);
        ui::ShowWindow(hwnd, ui::SW_SHOW);
        ui::SetForegroundWindow(hwnd);
        ui::SetTimer(hwnd, 1, 1000 / bloom::FPS / 2, None);
    }
    let result = win32::message_loop();
    drop(class);
    result
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    message: u32,
    wparam: usize,
    lparam: isize,
) -> isize {
    let state = (ui::GetWindowLongPtrW(hwnd, ui::GWLP_USERDATA) as *mut State).as_mut();
    let Some(state) = state else {
        return ui::DefWindowProcW(hwnd, message, wparam, lparam);
    };
    match message {
        ui::WM_TIMER => {
            let cover = state.cover();
            // Windows may refuse the keyboard to a window that opens by itself
            // at sign-in, so the usual keys to skip are also asked for.
            let skip = [input::VK_ESCAPE, input::VK_SPACE, input::VK_RETURN]
                .iter()
                .any(|key| input::GetAsyncKeyState(i32::from(*key)) < 0);
            if cover <= 0.0 || skip {
                ui::DestroyWindow(hwnd);
                return 0;
            }
            if cover < 1.0 {
                ui::SetLayeredWindowAttributes(hwnd, 0, (cover * 255.0) as u8, ui::LWA_ALPHA);
            }
            if state.step() {
                gdi::InvalidateRect(hwnd, null(), 0);
            }
            0
        }
        // Any key, any click, or another window that needs the user.
        ui::WM_KEYDOWN | ui::WM_SYSKEYDOWN | ui::WM_LBUTTONDOWN | ui::WM_RBUTTONDOWN => {
            ui::DestroyWindow(hwnd);
            0
        }
        ui::WM_ACTIVATE if wparam & 0xFFFF == ui::WA_INACTIVE as usize => {
            ui::PostMessageW(hwnd, ui::WM_CLOSE, 0, 0);
            0
        }
        ui::WM_SETCURSOR => {
            ui::SetCursor(null_mut());
            1
        }
        ui::WM_ERASEBKGND => 1,
        ui::WM_PAINT => {
            let mut paint = gdi::PAINTSTRUCT::default();
            let hdc = gdi::BeginPaint(hwnd, &mut paint);
            let (width, height) = (state.canvas.width as i32, state.canvas.height as i32);
            let mut info: gdi::BITMAPINFO = zeroed();
            info.bmiHeader.biSize = size_of::<gdi::BITMAPINFOHEADER>() as u32;
            info.bmiHeader.biWidth = width;
            info.bmiHeader.biHeight = -height;
            info.bmiHeader.biPlanes = 1;
            info.bmiHeader.biBitCount = 32;
            let from = state.pixels.as_ptr().cast();
            gdi::SetDIBitsToDevice(
                hdc,
                0,
                0,
                width as u32,
                height as u32,
                0,
                0,
                0,
                height as u32,
                from,
                &info,
                gdi::DIB_RGB_COLORS,
            );
            gdi::EndPaint(hwnd, &paint);
            0
        }
        ui::WM_NCDESTROY => {
            ui::SetWindowLongPtrW(hwnd, ui::GWLP_USERDATA, 0);
            drop(Box::from_raw(state as *mut State));
            ui::PostQuitMessage(0);
            0
        }
        _ => ui::DefWindowProcW(hwnd, message, wparam, lparam),
    }
}

/// Asks Windows to play the startup once. Windows itself removes the entry
/// before it runs it, so it can never play at every sign-in.
pub fn at_next_sign_in() -> Result<(), String> {
    let me = std::env::current_exe().map_err(|e| e.to_string())?;
    // Setup's launcher keeps its place when an update replaces this program.
    let launcher = |folder: &Path| Some(folder.join("launch.exe")).filter(|exe| exe.exists());
    let program = me.ancestors().skip(1).find_map(launcher).unwrap_or(me);
    let command = format!("\"{}\" --flower", program.display());
    if command.encode_utf16().count() > 260 {
        return Err("Windows allows 260 letters here, and the folder's name is too long".into());
    }
    let (key, name, command) = (
        wide(r"Software\Microsoft\Windows\CurrentVersion\RunOnce"),
        wide("LyfeOS.Flower"),
        wide(&command),
    );
    let result = unsafe {
        reg::RegSetKeyValueW(
            reg::HKEY_CURRENT_USER,
            key.as_ptr(),
            name.as_ptr(),
            reg::REG_SZ,
            command.as_ptr().cast(),
            (command.len() * 2) as u32,
        )
    };
    match result {
        0 => Ok(()),
        code => Err(std::io::Error::from_raw_os_error(code as i32).to_string()),
    }
}

/// The main screen's size in pixels.
pub fn main_screen() -> (usize, usize) {
    let size = |which| unsafe { ui::GetSystemMetrics(which) }.max(1) as usize;
    (size(ui::SM_CXSCREEN), size(ui::SM_CYSCREEN))
}
