//! Changes the desktop and lock screen pictures through Windows' own calls,
//! for this user only, and puts the earlier ones back.
//! Call these on their own thread: Windows may take a while.
#![allow(unsafe_code)]

use crate::before::{print_of, Desktop, Folder, Lock, Screen};
use design_tokens::ui::win32::wide;
use std::path::{Path, PathBuf};
use windows::core::{Result as Win, HSTRING, PWSTR};
use windows::Storage::StorageFile;
use windows::Storage::Streams::DataReader;
use windows::System::UserProfile::LockScreen;
use windows::Win32::System::Com;
use windows::Win32::UI::Shell as shell;
use windows_sys::Win32::UI::WindowsAndMessaging as ui;

const ELSEWHERE: &str = "Windows Settings > Personalisation";

pub fn folder() -> Result<Folder, String> {
    let local = std::env::var_os("LOCALAPPDATA").ok_or("LOCALAPPDATA is not set")?;
    Ok(Folder(PathBuf::from(local).join(r"LyfeOS\Backgrounds")))
}

/// Lets this thread use Windows' components, until it is dropped.
pub struct Com32;

impl Com32 {
    pub fn start() -> Result<Self, String> {
        let result = unsafe { Com::CoInitializeEx(None, Com::COINIT_MULTITHREADED) };
        result.ok().map_err(words)?;
        Ok(Self)
    }
}

impl Drop for Com32 {
    fn drop(&mut self) {
        unsafe { Com::CoUninitialize() };
    }
}

fn words(error: windows::core::Error) -> String {
    let message = error.message();
    match message.trim() {
        "" => format!("error {:#010x}", error.code().0),
        message => message.to_owned(),
    }
}

struct Desk(shell::IDesktopWallpaper);

impl Desk {
    fn open() -> Win<Self> {
        let desk =
            unsafe { Com::CoCreateInstance(&shell::DesktopWallpaper, None, Com::CLSCTX_ALL) };
        desk.map(Self)
    }

    fn take(text: PWSTR) -> String {
        unsafe {
            let words = text.to_string().unwrap_or_default();
            Com::CoTaskMemFree(Some(text.0.cast()));
            words
        }
    }

    fn now(&self) -> Win<Desktop> {
        let mut screens = Vec::new();
        unsafe {
            for index in 0..self.0.GetMonitorDevicePathCount()? {
                let monitor = Self::take(self.0.GetMonitorDevicePathAt(index)?);
                let picture = Self::take(self.0.GetWallpaper(&HSTRING::from(&monitor))?);
                screens.push(Screen {
                    monitor,
                    picture,
                    copy: None,
                });
            }
            Ok(Desktop {
                screens,
                position: self.0.GetPosition()?.0,
                slideshow: self.0.GetStatus()?.contains(shell::DSS_SLIDESHOW),
            })
        }
    }
}

/// Puts `picture` on every monitor. It must be in `folder.ours()`.
pub fn use_on_desktop(folder: &Folder, picture: &Path) -> Result<String, String> {
    change_desktop(&Desk::open().map_err(words)?, folder, picture)
}

fn change_desktop(desk: &Desk, folder: &Folder, picture: &Path) -> Result<String, String> {
    let mut now = desk.now().map_err(words)?;
    let slideshow = now.slideshow;
    for screen in &mut now.screens {
        if !screen.picture.is_empty() && !folder.is_ours(&screen.picture) {
            let name = format!("desktop-{:016x}", print_of(screen.monitor.as_bytes()));
            let bytes = std::fs::read(&screen.picture).ok();
            screen.copy = bytes.and_then(|bytes| folder.keep(&name, &bytes).ok());
        }
    }
    let mut before = folder.read().map_err(|e| e.to_string())?;
    before.desktop = Some(now.remember(before.desktop.take(), |p| folder.is_ours(p)));
    // First the note, then the change: a crash in between loses nothing.
    folder.write(&before).map_err(|e| e.to_string())?;
    let result = unsafe {
        let set = desk.0.SetPosition(shell::DWPOS_FILL);
        set.and_then(|()| desk.0.SetWallpaper(None, &HSTRING::from(picture)))
    };
    result.map_err(words)?;
    Ok(if slideshow {
        "It is on your desktop. Your slideshow is off now.".into()
    } else {
        "It is on your desktop.".into()
    })
}

/// The picture on the desktop of the main screen, or `None` for a plain colour.
pub fn on_desktop() -> Option<PathBuf> {
    let mut path = [0_u16; 1024];
    let size = path.len() as u32;
    let to = path.as_mut_ptr().cast();
    unsafe { ui::SystemParametersInfoW(ui::SPI_GETDESKWALLPAPER, size, to, 0) };
    let length = path.iter().position(|unit| *unit == 0)?;
    let path = PathBuf::from(String::from_utf16_lossy(&path[..length]));
    path.is_file().then_some(path)
}

/// The lock screen's picture as a file in memory.
pub fn on_lock_screen() -> Option<Vec<u8>> {
    lock_picture().ok().filter(|bytes| !bytes.is_empty())
}

/// The lock screen's picture. Windows gives it as a stream only.
fn lock_picture() -> Win<Vec<u8>> {
    let stream = LockScreen::GetImageStream()?;
    let size = stream.Size()? as u32;
    let reader = DataReader::CreateDataReader(&stream.GetInputStreamAt(0)?)?;
    let mut bytes = vec![0; reader.LoadAsync(size)?.join()? as usize];
    reader.ReadBytes(&mut bytes)?;
    Ok(bytes)
}

fn set_lock_picture(picture: &Path) -> Win<()> {
    let file = StorageFile::GetFileFromPathAsync(&HSTRING::from(picture))?.join()?;
    LockScreen::SetImageFileAsync(&file)?.join()
}

fn lock_print() -> Option<u64> {
    on_lock_screen().map(|bytes| print_of(&bytes))
}

/// Whether the lock screen took the picture with this print. Windows can
/// report an error ("Class not registered") for a change it has made, so
/// after an error what the lock screen shows decides.
fn took(want: Option<u64>, show: impl Fn() -> Option<u64>, set: impl FnOnce() -> Win<()>) -> bool {
    let before = show();
    if want.is_some() && before == want {
        return true;
    }
    if set().is_ok() {
        return true;
    }
    let after = show();
    after.is_some() && (after == want || (before.is_some() && after != before))
}

fn print_of_file(picture: &Path) -> Option<u64> {
    std::fs::read(picture).ok().map(|bytes| print_of(&bytes))
}

/// Puts `picture` on the lock screen.
pub fn use_on_lock_screen(folder: &Folder, picture: &Path) -> Result<String, String> {
    let mut before = folder.read().map_err(|e| e.to_string())?;
    let now = lock_picture().ok().filter(|bytes| !bytes.is_empty());
    let print = now.as_deref().map(print_of);
    if !before.lock.as_ref().is_some_and(|lock| lock.shows(print)) {
        let copy = now.and_then(|bytes| folder.keep("lock", &bytes).ok());
        before.lock = Some(Lock { copy, ours: 0 });
        folder.write(&before).map_err(|e| e.to_string())?;
    }
    let want = print_of_file(picture);
    if !took(want, lock_print, || set_lock_picture(picture)) {
        return Err(format!(
            "your lock screen picture did not change. You can choose it in {ELSEWHERE}."
        ));
    }
    // Windows may store it in its own way, so the print is of what it shows.
    let lock = before.lock.as_mut().expect("set above");
    lock.ours = lock_print().unwrap_or(0);
    let kept = lock.copy.is_some();
    folder.write(&before).map_err(|e| e.to_string())?;
    Ok(if kept {
        "It is on your lock screen.".into()
    } else {
        format!("It is on your lock screen. Windows did not hand over the old picture, so change it back in {ELSEWHERE}.")
    })
}

/// Puts back what was there. A picture chosen in Windows since then stays.
/// The desktop and the lock screen are each tried, whatever the other does;
/// a part that fails is remembered, so it can be tried again.
pub fn put_back(folder: &Folder) -> Result<String, String> {
    let mut before = folder.read().map_err(|e| e.to_string())?;
    let mut parts = Vec::new();
    if let Some(desktop) = &before.desktop {
        let done = Desk::open().and_then(|desk| restore_desktop(&desk, folder, desktop));
        let part = desktop_words(done.ok(), desktop.slideshow);
        if part.is_ok() {
            before.desktop = None;
        }
        parts.push(part.map(Some));
    }
    if let Some(lock) = &before.lock {
        let part = restore_lock(lock, lock_print, set_lock_picture);
        if part.is_ok() {
            before.lock = None;
        }
        parts.push(part);
    }
    if folder.write(&before).is_err() {
        parts.push(Err(
            "What is left to put back could not be saved, so this button stays on.".into(),
        ));
    }
    Ok(report(parts))
}

/// One sentence for each part, the ones that failed included.
fn report(parts: Vec<Result<Option<String>, String>>) -> String {
    let told = parts.into_iter().filter_map(|part| match part {
        Ok(words) => words,
        Err(words) => Some(words),
    });
    let told = told.collect::<Vec<_>>().join(" ");
    if told.is_empty() {
        "Nothing to put back.".into()
    } else {
        told
    }
}

/// `lost` is `None` when Windows would not put the desktop back.
fn desktop_words(lost: Option<bool>, slideshow: bool) -> Result<String, String> {
    match lost {
        None => Err(format!(
            "Your desktop picture could not be put back. Try again, or choose it in {ELSEWHERE}."
        )),
        Some(true) => Ok(format!(
            "One desktop picture is gone. Choose another in {ELSEWHERE}."
        )),
        Some(false) if slideshow => Ok(format!(
            "Your desktop picture is back. Turn your slideshow on again in {ELSEWHERE}."
        )),
        Some(false) => Ok("Your desktop is back.".into()),
    }
}

fn restore_lock(
    lock: &Lock,
    show: impl Fn() -> Option<u64>,
    set: impl FnOnce(&Path) -> Win<()>,
) -> Result<Option<String>, String> {
    if !lock.shows(show()) {
        return Ok(None);
    }
    let Some(copy) = lock.copy.as_deref().filter(|copy| copy.exists()) else {
        return Ok(Some(format!("Choose your lock screen in {ELSEWHERE}.")));
    };
    if took(print_of_file(copy), show, || set(copy)) {
        Ok(Some("Your lock screen is back. If it changed by itself every day, choose Windows Spotlight in Settings again.".into()))
    } else {
        Err(format!(
            "Your lock screen picture could not be put back. Try again, or choose it in {ELSEWHERE}."
        ))
    }
}

/// Says whether a picture could not be put back.
fn restore_desktop(desk: &Desk, folder: &Folder, before: &Desktop) -> Win<bool> {
    let now = desk.now()?;
    let shows_ours = |monitor: &str| {
        let mut now = now.screens.iter();
        now.any(|s| s.monitor == monitor && folder.is_ours(&s.picture))
    };
    let screens = before.screens.iter().filter(|s| shows_ours(&s.monitor));
    let screens: Vec<&Screen> = screens.collect();
    if screens.is_empty() {
        return Ok(false);
    }
    let mut lost = false;
    let mut failed = Ok(());
    unsafe {
        desk.0
            .SetPosition(shell::DESKTOP_WALLPAPER_POSITION(before.position))?;
        if screens.iter().all(|screen| screen.picture.is_empty()) {
            // No picture at all: Windows shows the plain colour again.
            let none = wide("");
            ui::SystemParametersInfoW(
                ui::SPI_SETDESKWALLPAPER,
                0,
                none.as_ptr().cast_mut().cast(),
                ui::SPIF_UPDATEINIFILE | ui::SPIF_SENDCHANGE,
            );
            return Ok(false);
        }
        for screen in screens {
            let monitor = HSTRING::from(&screen.monitor);
            let picture = match screen.best() {
                Some(path) => HSTRING::from(&*path),
                None if screen.picture.is_empty() => HSTRING::new(),
                None => {
                    lost = true;
                    continue;
                }
            };
            if let Err(error) = desk.0.SetWallpaper(&monitor, &picture) {
                // A screen that is unplugged (or a virtual one that is off)
                // has no place on the desktop; there is nothing to show there.
                if desk.0.GetMonitorRECT(&monitor).is_ok() {
                    failed = Err(error);
                }
            }
        }
    }
    failed.map(|()| lost)
}

/// Whether there is something to put back.
pub fn changed() -> bool {
    let before = folder().ok().and_then(|folder| folder.read().ok());
    before.is_some_and(|b| b.desktop.is_some() || b.lock.is_some())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;
    use windows::core::{implement, Error, Ref, BOOL, PCWSTR};
    use windows::Win32::Foundation::{COLORREF, E_NOTIMPL, RECT};

    /// A desktop with two monitors that answers the way Windows documents it.
    #[implement(shell::IDesktopWallpaper)]
    struct Two(Mutex<([String; 2], i32)>);

    impl Two_Impl {
        fn index(monitor: &PCWSTR) -> usize {
            unsafe { monitor.to_string() }.unwrap().parse().unwrap()
        }
    }

    fn give(text: &str) -> PWSTR {
        let text = wide(text);
        unsafe {
            let to = Com::CoTaskMemAlloc(text.len() * 2).cast::<u16>();
            to.copy_from_nonoverlapping(text.as_ptr(), text.len());
            PWSTR(to)
        }
    }

    impl shell::IDesktopWallpaper_Impl for Two_Impl {
        fn SetWallpaper(&self, monitor: &PCWSTR, picture: &PCWSTR) -> Win<()> {
            let picture = unsafe { picture.to_string() }.unwrap();
            let shown = &mut self.0.lock().unwrap().0;
            if monitor.is_null() {
                *shown = [picture.clone(), picture];
            } else {
                shown[Self::index(monitor)] = picture;
            }
            Ok(())
        }
        fn GetWallpaper(&self, monitor: &PCWSTR) -> Win<PWSTR> {
            Ok(give(&self.0.lock().unwrap().0[Self::index(monitor)]))
        }
        fn GetMonitorDevicePathAt(&self, index: u32) -> Win<PWSTR> {
            Ok(give(&index.to_string()))
        }
        fn GetMonitorDevicePathCount(&self) -> Win<u32> {
            Ok(2)
        }
        fn SetPosition(&self, position: shell::DESKTOP_WALLPAPER_POSITION) -> Win<()> {
            self.0.lock().unwrap().1 = position.0;
            Ok(())
        }
        fn GetPosition(&self) -> Win<shell::DESKTOP_WALLPAPER_POSITION> {
            Ok(shell::DESKTOP_WALLPAPER_POSITION(self.0.lock().unwrap().1))
        }
        fn GetStatus(&self) -> Win<shell::DESKTOP_SLIDESHOW_STATE> {
            Ok(shell::DSS_ENABLED)
        }
        fn GetMonitorRECT(&self, _: &PCWSTR) -> Win<RECT> {
            Err(Error::from(E_NOTIMPL))
        }
        fn SetBackgroundColor(&self, _: COLORREF) -> Win<()> {
            Err(Error::from(E_NOTIMPL))
        }
        fn GetBackgroundColor(&self) -> Win<COLORREF> {
            Err(Error::from(E_NOTIMPL))
        }
        fn SetSlideshow(&self, _: Ref<shell::IShellItemArray>) -> Win<()> {
            Err(Error::from(E_NOTIMPL))
        }
        fn GetSlideshow(&self) -> Win<shell::IShellItemArray> {
            Err(Error::from(E_NOTIMPL))
        }
        fn SetSlideshowOptions(&self, _: shell::DESKTOP_SLIDESHOW_OPTIONS, _: u32) -> Win<()> {
            Err(Error::from(E_NOTIMPL))
        }
        fn GetSlideshowOptions(
            &self,
            _: *mut shell::DESKTOP_SLIDESHOW_OPTIONS,
            _: *mut u32,
        ) -> Win<()> {
            Err(Error::from(E_NOTIMPL))
        }
        fn AdvanceSlideshow(&self, _: &PCWSTR, _: shell::DESKTOP_SLIDESHOW_DIRECTION) -> Win<()> {
            Err(Error::from(E_NOTIMPL))
        }
        fn Enable(&self, _: BOOL) -> Win<()> {
            Err(Error::from(E_NOTIMPL))
        }
    }

    #[test]
    fn a_part_that_fails_is_named_and_the_others_are_still_told() {
        assert_eq!(report(vec![]), "Nothing to put back.");
        assert_eq!(report(vec![Ok(None)]), "Nothing to put back.");
        let told = report(vec![
            desktop_words(Some(false), false).map(Some),
            Err("Your lock screen picture could not be put back.".into()),
        ]);
        assert_eq!(
            told,
            "Your desktop is back. Your lock screen picture could not be put back."
        );
        let failed = desktop_words(None, true).unwrap_err();
        assert!(failed.starts_with("Your desktop picture could not be put back."));
    }

    #[test]
    fn an_error_for_a_change_that_was_made_is_not_a_failure() {
        use std::cell::Cell;
        let refuse = || Err(Error::from(windows::Win32::Foundation::REGDB_E_CLASSNOTREG));
        let shown = Cell::new(1);
        let show = || Some(shown.get());
        // The call fails and nothing changes.
        assert!(!took(Some(2), show, refuse));
        // The call fails, though the picture is there now (or a re-saved one).
        for now in [2, 3] {
            shown.set(1);
            assert!(took(Some(2), show, || {
                shown.set(now);
                refuse()
            }));
        }
        // It is there already, so Windows is not asked.
        shown.set(2);
        assert!(took(Some(2), show, || panic!("asked")));
        // Nothing to read back: believe the error.
        assert!(!took(Some(2), || None, refuse));
    }

    #[test]
    fn the_lock_screen_is_forgotten_only_once_it_is_back() {
        let copy = std::env::temp_dir().join(format!("backgrounds-lock-{}", std::process::id()));
        std::fs::write(&copy, b"old").unwrap();
        let lock = Lock {
            copy: Some(copy.clone()),
            ours: 0,
        };
        let refuse = |_: &Path| Err(Error::from(E_NOTIMPL));
        let other = || Some(1);
        let failed = restore_lock(&lock, other, refuse).unwrap_err();
        assert!(failed.starts_with("Your lock screen picture could not be put back."));
        // The old picture already shows, so there is nothing to ask for.
        let back = restore_lock(&lock, || Some(print_of(b"old")), refuse).unwrap();
        assert!(back.unwrap().starts_with("Your lock screen is back."));
        // A picture chosen in Windows since then stays.
        let chosen = Lock {
            copy: Some(copy.clone()),
            ours: 7,
        };
        assert_eq!(restore_lock(&chosen, other, refuse), Ok(None));
        std::fs::remove_file(copy).unwrap();
    }

    #[test]
    fn both_monitors_get_their_own_pictures_back() {
        let home = std::env::temp_dir().join(format!("backgrounds-desk-{}", std::process::id()));
        let folder = Folder(home.join("LyfeOS"));
        std::fs::create_dir_all(folder.ours()).unwrap();
        let path = |name: &str| home.join(name).display().to_string();
        for name in ["cat.jpg", "dog.jpg"] {
            std::fs::write(home.join(name), name).unwrap();
        }
        let start = ([path("cat.jpg"), path("dog.jpg")], shell::DWPOS_TILE.0);
        let desk = Desk(Two(Mutex::new(start.clone())).into());
        let shown = || {
            let now = desk.now().unwrap();
            let pictures = now.screens.iter().map(|s| s.picture.clone());
            (pictures.collect::<Vec<_>>(), now.position)
        };

        let first = folder.ours().join("Lake.jpg");
        let second = folder.ours().join("Kyoto.jpg");
        change_desktop(&desk, &folder, &first).unwrap();
        change_desktop(&desk, &folder, &second).unwrap();
        let ours = second.display().to_string();
        assert_eq!(shown(), (vec![ours.clone(), ours], shell::DWPOS_FILL.0));

        // One original is deleted meanwhile, so its copy comes back.
        std::fs::remove_file(home.join("dog.jpg")).unwrap();
        let before = folder.read().unwrap().desktop.unwrap();
        assert!(!restore_desktop(&desk, &folder, &before).unwrap());
        let (pictures, position) = shown();
        assert_eq!(pictures[0], start.0[0]);
        assert_eq!(std::fs::read_to_string(&pictures[1]).unwrap(), "dog.jpg");
        assert_eq!(position, start.1);

        // Nothing of ours is on screen now, so nothing changes.
        restore_desktop(&desk, &folder, &before).unwrap();
        assert_eq!(shown(), (pictures, position));
        std::fs::remove_dir_all(&home).unwrap();
    }
}
