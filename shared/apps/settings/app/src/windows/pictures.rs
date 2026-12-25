//! The photos, what is on the desktop and the lock screen now, and the picture
//! that is being tried.

use super::paint::KEPT;
use backgrounds_core::{draw, photo, pictures, wallpaper, Picture, Source};
use std::path::PathBuf;
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::UI::WindowsAndMessaging as ui;

/// `wparam` of `WM_PICTURE` for what Windows shows now.
pub const NOW_DESKTOP: usize = 10_000;
pub const NOW_LOCK: usize = 10_001;

pub struct Shown {
    pub picture: Picture,
    pub pixels: Option<Vec<u32>>,
}

#[derive(Default)]
pub struct Pictures {
    pub all: Vec<Shown>,
    /// The one being tried.
    pub chosen: Option<usize>,
    pub desktop: Option<Vec<u32>>,
    pub lock: Option<Vec<u32>>,
    asked: bool,
}

impl Pictures {
    /// Reads them beside the window, once, so it opens at once.
    pub fn load(&mut self, window: HWND) {
        if std::mem::replace(&mut self.asked, true) {
            return;
        }
        let me = std::env::current_exe().unwrap_or_default();
        let list = pictures(&me.with_file_name("pictures"));
        let sources: Vec<_> = list.iter().map(|picture| picture.source.clone()).collect();
        self.all = list
            .into_iter()
            .map(|picture| Shown {
                picture,
                pixels: None,
            })
            .collect();
        let window = window as isize;
        std::thread::spawn(move || {
            let Ok(_com) = wallpaper::Com32::start() else {
                return;
            };
            read_now(window);
            for (index, source) in sources.into_iter().enumerate() {
                if !read_one(window, index, source) {
                    return;
                }
            }
        });
    }

    /// After a change: what do the desktop and the lock screen show now?
    pub fn look_again(&self, window: HWND) {
        let window = window as isize;
        std::thread::spawn(move || {
            if let Ok(_com) = wallpaper::Com32::start() {
                read_now(window);
            }
        });
    }

    /// Adds a picture of the person's own and tries it.
    pub fn add(&mut self, window: HWND, file: PathBuf) {
        let name = file.file_stem().unwrap_or_default().to_string_lossy();
        let picture = Picture {
            name: name.into_owned(),
            by: None,
            source: Source::File(file.clone()),
        };
        self.all.push(Shown {
            picture,
            pixels: None,
        });
        let index = self.all.len() - 1;
        self.chosen = Some(index);
        let window = window as isize;
        std::thread::spawn(move || {
            if let Ok(_com) = wallpaper::Com32::start() {
                read_one(window, index, Source::File(file));
            }
        });
    }

    pub fn put(&mut self, number: usize, pixels: Option<Vec<u32>>) {
        match number {
            NOW_DESKTOP => self.desktop = pixels,
            NOW_LOCK => self.lock = pixels,
            index => self.all[index].pixels = pixels,
        }
    }

    fn tried(&self) -> Option<&Shown> {
        self.chosen.and_then(|index| self.all.get(index))
    }

    /// The picture on a preview: the one being tried, or what is there now.
    pub fn shown(&self, lock: bool) -> Option<&[u32]> {
        let now = if lock { &self.lock } else { &self.desktop };
        match self.tried() {
            Some(shown) => shown.pixels.as_deref(),
            None => now.as_deref(),
        }
    }

    pub fn caption(&self, lock: bool) -> String {
        match self.tried() {
            Some(Shown { picture, .. }) => match &picture.by {
                Some(by) => format!("Trying {}, photo by {by}", picture.name),
                None => format!("Trying {}", picture.name),
            },
            None if lock && self.lock.is_none() => "Windows keeps this picture to itself".into(),
            None => "As it is now".into(),
        }
    }
}

fn read_now(window: isize) {
    let (width, height) = (KEPT.0 as u32, KEPT.1 as u32);
    let desktop = wallpaper::on_desktop();
    let desktop = desktop.and_then(|file| photo::read(&file, width, height).ok());
    post(window, super::WM_PICTURE, NOW_DESKTOP, desktop);
    let lock = wallpaper::on_lock_screen();
    let lock = lock.and_then(|bytes| photo::read_bytes(&bytes, width, height).ok());
    post(window, super::WM_PICTURE, NOW_LOCK, lock);
}

/// `false` when the window is gone.
fn read_one(window: isize, index: usize, source: Source) -> bool {
    let (width, height) = (KEPT.0 as usize, KEPT.1 as usize);
    let pixels = match source {
        Source::File(file) => photo::read(&file, width as u32, height as u32).ok(),
        Source::Startup(one) => {
            let mut pixels = vec![0; width * height];
            draw(one, width, height).copy_to(&mut pixels);
            Some(pixels)
        }
    };
    post(window, super::WM_PICTURE, index, pixels)
}

/// Hands `value` to the window. `false` when the window is gone.
pub fn post<T>(window: isize, message: u32, number: usize, value: T) -> bool {
    let value = Box::into_raw(Box::new(value));
    unsafe {
        let sent = ui::PostMessageW(window as HWND, message, number, value as isize) != 0;
        if !sent {
            drop(Box::from_raw(value));
        }
        sent
    }
}
