//! The choices of `settings_app::prefs`, in Windows itself. Only calls that
//! Microsoft documents and numbers under this user's own registry key. The
//! policies of `settings_app::tracking` need an administrator, and so a second
//! copy of this program that lives for one change.
#![allow(unsafe_code)]

use design_tokens::ui::win32::{self, tell_settings_changed, wide};
use settings_app::checkup::{self, Finding, Stick, Trouble, CRASH_DAYS, TROUBLES};
use settings_app::clock;
use settings_app::extras::{Extra, EXTRAS};
use settings_app::prefs::{windowed_in, with_windowed, Call, Where, Windows};
use settings_app::startup::{self, From, Startup, EVERYWHERE};
use settings_app::tracking::{Root, Sender, SENDERS};
use settings_app::whole_pc::Whole;
use std::ffi::c_void;
use std::mem::{size_of, zeroed};
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use windows::Management::Deployment::PackageManager;
use windows_sys::core::GUID;
use windows_sys::Wdk::Graphics::Direct3D as d3d;
use windows_sys::Win32::Foundation::{
    CloseHandle, GetLastError, GlobalFree, ERROR_CANCELLED, ERROR_FILE_NOT_FOUND,
    ERROR_INSUFFICIENT_BUFFER, ERROR_SERVICE_DOES_NOT_EXIST, ERROR_SUCCESS, HWND,
};
use windows_sys::Win32::Graphics::Gdi as gdi;
use windows_sys::Win32::Storage::Packaging::Appx as appx;
use windows_sys::Win32::System::DataExchange as clipboard;
use windows_sys::Win32::System::EventLog as log;
use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows_sys::Win32::System::Memory as memory;
use windows_sys::Win32::System::Ole::CF_UNICODETEXT;
use windows_sys::Win32::System::Power as power;
use windows_sys::Win32::System::Registry as reg;
use windows_sys::Win32::System::Services as svc;
use windows_sys::Win32::System::SystemInformation::{GetSystemFirmwareTable, RSMB};
use windows_sys::Win32::System::SystemServices as services;
use windows_sys::Win32::System::Threading::{GetExitCodeProcess, WaitForSingleObject, INFINITE};
use windows_sys::Win32::UI::Accessibility as access;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetDoubleClickTime;
use windows_sys::Win32::UI::Shell as shell;
use windows_sys::Win32::UI::WindowsAndMessaging as ui;

pub struct ThisPc;

fn error(code: u32) -> String {
    std::io::Error::from_raw_os_error(code as i32).to_string()
}

fn check(done: bool) -> Result<(), String> {
    if done {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error().to_string())
    }
}

impl Windows for ThisPc {
    fn get(&self, at: Where) -> Result<Option<u32>, String> {
        match at {
            Where::User(folder, names) => read(folder, names[0]),
            Where::Call(call) => ask(call).map(Some),
        }
    }

    fn set(&mut self, at: Where, number: u32) -> Result<(), String> {
        match at {
            Where::User(folder, names) => {
                for name in names {
                    write(folder, name, number)?;
                }
                // Taskbar, Explorer and Start read their part again.
                let look = folder.ends_with("Personalize");
                tell_settings_changed(if look {
                    "ImmersiveColorSet"
                } else {
                    "TraySettings"
                });
                Ok(())
            }
            Where::Call(call) => tell(call, number),
        }
    }
}

fn read(folder: &str, name: &str) -> Result<Option<u32>, String> {
    read_in(reg::HKEY_CURRENT_USER, folder, name)
}

fn read_in(root: reg::HKEY, folder: &str, name: &str) -> Result<Option<u32>, String> {
    let (mut number, mut size) = (0_u32, size_of::<u32>() as u32);
    let code = unsafe {
        reg::RegGetValueW(
            root,
            wide(folder).as_ptr(),
            wide(name).as_ptr(),
            reg::RRF_RT_REG_DWORD,
            null_mut(),
            (&raw mut number).cast(),
            &mut size,
        )
    };
    match code {
        ERROR_SUCCESS => Ok(Some(number)),
        ERROR_FILE_NOT_FOUND => Ok(None),
        code => Err(error(code)),
    }
}

fn write(folder: &str, name: &str, number: u32) -> Result<(), String> {
    write_in(reg::HKEY_CURRENT_USER, folder, name, number)
}

fn write_in(root: reg::HKEY, folder: &str, name: &str, number: u32) -> Result<(), String> {
    let code = unsafe {
        reg::RegSetKeyValueW(
            root,
            wide(folder).as_ptr(),
            wide(name).as_ptr(),
            reg::REG_DWORD,
            (&raw const number).cast(),
            size_of::<u32>() as u32,
        )
    };
    match code {
        ERROR_SUCCESS => Ok(()),
        code => Err(error(code)),
    }
}

/// Saved for the next sign-in, and every window is told.
const KEEP: u32 = ui::SPIF_UPDATEINIFILE | ui::SPIF_SENDCHANGE;

/// One number from `SystemParametersInfo`.
fn info(what: u32) -> Result<u32, String> {
    let mut number = 0_u32;
    let to: *mut c_void = (&raw mut number).cast();
    check(unsafe { ui::SystemParametersInfoW(what, 0, to, 0) } != 0)?;
    Ok(number)
}

/// Sets a number that Windows wants beside the question.
fn set_here(what: u32, number: u32) -> Result<(), String> {
    check(unsafe { ui::SystemParametersInfoW(what, number, null_mut(), KEEP) } != 0)
}

/// Sets a number that Windows wants in place of a pointer.
fn set_there(what: u32, number: u32) -> Result<(), String> {
    let number = number as usize as *mut c_void;
    check(unsafe { ui::SystemParametersInfoW(what, 0, number, KEEP) } != 0)
}

fn ask(call: Call) -> Result<u32, String> {
    match call {
        Call::PointerSpeed => info(ui::SPI_GETMOUSESPEED),
        Call::PointerPrecision => Ok(u32::from(pointer()?[2] != 0)),
        Call::WheelLines => info(ui::SPI_GETWHEELSCROLLLINES),
        Call::ScrollUnderPointer => info(ui::SPI_GETMOUSEWHEELROUTING),
        Call::MainButton => Ok(unsafe { ui::GetSystemMetrics(ui::SM_SWAPBUTTON) } as u32),
        Call::DoubleClickTime => Ok(unsafe { GetDoubleClickTime() }),
        Call::FindPointer => info(ui::SPI_GETMOUSESONAR),
        Call::KeyboardDelay => info(ui::SPI_GETKEYBOARDDELAY),
        Call::KeyboardSpeed => info(ui::SPI_GETKEYBOARDSPEED),
        Call::StickyShortcut => Ok(u32::from(sticky()?.dwFlags & access::SKF_HOTKEYACTIVE != 0)),
        Call::NotificationTime => info(ui::SPI_GETMESSAGEDURATION),
        Call::Animations => info(ui::SPI_GETCLIENTAREAANIMATION),
        Call::CaretWidth => info(ui::SPI_GETCARETWIDTH),
        Call::Snap => info(ui::SPI_GETWINARRANGING),
        Call::FileEndings => Ok(files(shell::SSF_SHOWEXTENSIONS, SHOW_ENDINGS, None)),
        Call::HiddenFiles => Ok(files(shell::SSF_SHOWALLOBJECTS, SHOW_HIDDEN, None)),
        Call::HideDesktopIcons => Ok(files(shell::SSF_HIDEICONS, HIDE_ICONS, None)),
        Call::HideTaskbar => {
            let state = unsafe { shell::SHAppBarMessage(shell::ABM_GETSTATE, &mut bar()) };
            Ok(u32::from(state as u32 & shell::ABS_AUTOHIDE != 0))
        }
        Call::LightOrDark => Ok(u32::from(win32::apps_use_light_theme())),
        // Half a minute still counts as one, since 0 means never.
        Call::ScreenOff => plan(SCREEN, None).map(|seconds| seconds.div_ceil(60)),
        Call::Sleep => plan(SLEEP, None).map(|seconds| seconds.div_ceil(60)),
        Call::HybridSleep => plan(HYBRID, None),
        Call::UsbSleep => plan(USB, None),
        Call::LinkSleep => plan(LINK, None),
        Call::PowerMode => power_mode(None),
        Call::WindowedGames => Ok(windowed_in(&graphics_choices())),
    }
}

fn tell(call: Call, number: u32) -> Result<(), String> {
    match call {
        Call::PointerSpeed => set_there(ui::SPI_SETMOUSESPEED, number),
        Call::PointerPrecision => {
            // The two distances are the ones Windows' own switch writes.
            let mut values = if number == 0 { [0, 0, 0] } else { [6, 10, 1] };
            let from: *mut c_void = (&raw mut values).cast();
            check(unsafe { ui::SystemParametersInfoW(ui::SPI_SETMOUSE, 0, from, KEEP) } != 0)
        }
        Call::WheelLines => set_here(ui::SPI_SETWHEELSCROLLLINES, number),
        Call::ScrollUnderPointer => set_there(ui::SPI_SETMOUSEWHEELROUTING, number),
        Call::MainButton => set_here(ui::SPI_SETMOUSEBUTTONSWAP, number),
        Call::DoubleClickTime => set_here(ui::SPI_SETDOUBLECLICKTIME, number),
        Call::FindPointer => set_there(ui::SPI_SETMOUSESONAR, number),
        Call::KeyboardDelay => set_here(ui::SPI_SETKEYBOARDDELAY, number),
        Call::KeyboardSpeed => set_here(ui::SPI_SETKEYBOARDSPEED, number),
        Call::StickyShortcut => {
            let mut keys = sticky()?;
            if number == 0 {
                keys.dwFlags &= !access::SKF_HOTKEYACTIVE;
            } else {
                keys.dwFlags |= access::SKF_HOTKEYACTIVE;
            }
            let (size, from) = (keys.cbSize, (&raw mut keys).cast());
            let done =
                unsafe { ui::SystemParametersInfoW(ui::SPI_SETSTICKYKEYS, size, from, KEEP) };
            check(done != 0)
        }
        Call::NotificationTime => set_there(ui::SPI_SETMESSAGEDURATION, number),
        Call::Animations => set_there(ui::SPI_SETCLIENTAREAANIMATION, number),
        Call::CaretWidth => set_there(ui::SPI_SETCARETWIDTH, number),
        Call::Snap => set_here(ui::SPI_SETWINARRANGING, number),
        Call::FileEndings => {
            files(shell::SSF_SHOWEXTENSIONS, SHOW_ENDINGS, Some(number));
            Ok(())
        }
        Call::HiddenFiles => {
            files(shell::SSF_SHOWALLOBJECTS, SHOW_HIDDEN, Some(number));
            Ok(())
        }
        Call::HideDesktopIcons => {
            files(shell::SSF_HIDEICONS, HIDE_ICONS, Some(number));
            Ok(())
        }
        Call::HideTaskbar => {
            let mut bar = bar();
            // The other bit is "always on top", which Windows ignores since 7.
            bar.lParam = if number == 0 {
                0
            } else {
                shell::ABS_AUTOHIDE as isize
            };
            unsafe { shell::SHAppBarMessage(shell::ABM_SETSTATE, &mut bar) };
            Ok(())
        }
        Call::LightOrDark => win32::set_windows_mode(number != 0),
        Call::ScreenOff => plan(SCREEN, Some(number * 60)).map(|_| ()),
        Call::Sleep => plan(SLEEP, Some(number * 60)).map(|_| ()),
        Call::HybridSleep => plan(HYBRID, Some(number)).map(|_| ()),
        Call::UsbSleep => plan(USB, Some(number)).map(|_| ()),
        Call::LinkSleep => plan(LINK, Some(number)).map(|_| ()),
        Call::PowerMode => power_mode(Some(number)).map(|_| ()),
        Call::WindowedGames => {
            let text = with_windowed(&graphics_choices(), number);
            write_text(reg::HKEY_CURRENT_USER, GRAPHICS, GRAPHICS_ALL, &text)
        }
    }
}

/// Two distances and whether fast moves go further.
fn pointer() -> Result<[i32; 3], String> {
    let mut values = [0_i32; 3];
    let to: *mut c_void = (&raw mut values).cast();
    check(unsafe { ui::SystemParametersInfoW(ui::SPI_GETMOUSE, 0, to, 0) } != 0)?;
    Ok(values)
}

fn sticky() -> Result<access::STICKYKEYS, String> {
    let mut keys = access::STICKYKEYS {
        cbSize: size_of::<access::STICKYKEYS>() as u32,
        dwFlags: 0,
    };
    let (size, to) = (keys.cbSize, (&raw mut keys).cast());
    check(unsafe { ui::SystemParametersInfoW(ui::SPI_GETSTICKYKEYS, size, to, 0) } != 0)?;
    Ok(keys)
}

fn bar() -> shell::APPBARDATA {
    shell::APPBARDATA {
        cbSize: size_of::<shell::APPBARDATA>() as u32,
        ..unsafe { zeroed() }
    }
}

/// Bits of `SHELLSTATE`, counted in shlobj_core.h.
const SHOW_HIDDEN: i32 = 1 << 0;
const SHOW_ENDINGS: i32 = 1 << 1;
const HIDE_ICONS: i32 = 1 << 12;

/// Asks Explorer for one of its switches, or sets it. Explorer updates itself.
fn files(which: u32, bit: i32, set: Option<u32>) -> u32 {
    unsafe {
        let mut state: shell::SHELLSTATEA = zeroed();
        if let Some(number) = set {
            state._bitfield1 = if number == 0 { 0 } else { bit };
        }
        shell::SHGetSetSettings(&mut state, which, i32::from(set.is_some()));
        u32::from(state._bitfield1 & bit != 0)
    }
}

/// Choices of the power plan in use, each with its group.
type Choice = (GUID, GUID);
const SCREEN: Choice = (
    services::GUID_VIDEO_SUBGROUP,
    services::GUID_VIDEO_POWERDOWN_TIMEOUT,
);
const SLEEP: Choice = (
    services::GUID_SLEEP_SUBGROUP,
    services::GUID_STANDBY_TIMEOUT,
);
const HYBRID: Choice = (
    services::GUID_SLEEP_SUBGROUP,
    GUID::from_u128(0x94ac6d29_73ce_41a6_809f_6363ba21b47e),
);
/// "USB selective suspend" in Windows' own list.
const USB: Choice = (
    GUID::from_u128(0x2a737441_1930_4402_8d77_b2bebba308a3),
    GUID::from_u128(0x48e6b7a6_50f5_4782_a5d4_53bb8f07e226),
);
const LINK: Choice = (
    services::GUID_PCIEXPRESS_SETTINGS_SUBGROUP,
    services::GUID_PCIEXPRESS_ASPM_POLICY,
);

/// One number of the power plan in use, on mains power.
fn plan((group, which): Choice, set: Option<u32>) -> Result<u32, String> {
    let ok = |code: u32| {
        if code == ERROR_SUCCESS {
            Ok(())
        } else {
            Err(error(code))
        }
    };
    let none = null_mut();
    unsafe {
        let mut active: *mut GUID = null_mut();
        ok(power::PowerGetActiveScheme(none, &mut active))?;
        let scheme = *active;
        windows_sys::Win32::Foundation::LocalFree(active.cast());
        if let Some(number) = set {
            ok(power::PowerWriteACValueIndex(
                none, &scheme, &group, &which, number,
            ))?;
            ok(power::PowerSetActiveScheme(none, &scheme))?;
        }
        let mut number = 0;
        ok(power::PowerReadACValueIndex(
            none,
            &scheme,
            &group,
            &which,
            &mut number,
        ))?;
        Ok(number)
    }
}

/// Balanced, saving and fast, as `powrprof.h` names them.
const POWER_MODES: [u128; 3] = [
    0,
    0x961cc777_2547_4f9d_8174_7d86181b8a7a,
    0xded574b5_45a0_4f42_8737_46345c09c238,
];

/// The "Power mode" of Windows Settings. Asked for by name: Windows 10 does not
/// have the calls, and this program must open there too.
fn power_mode(set: Option<u32>) -> Result<u32, String> {
    let call = |name: &std::ffi::CStr| unsafe {
        let library = LoadLibraryW(wide("powrprof.dll").as_ptr());
        let found = GetProcAddress(library, name.as_ptr().cast());
        // Both take one GUID and answer with an error code.
        found.map(|found| {
            std::mem::transmute::<
                unsafe extern "system" fn() -> isize,
                unsafe extern "system" fn(*mut GUID) -> u32,
            >(found)
        })
    };
    let (Some(get), Some(put)) = (
        call(c"PowerGetUserConfiguredACPowerMode"),
        call(c"PowerSetUserConfiguredACPowerMode"),
    ) else {
        return Err("This Windows has no power modes".into());
    };
    let mut mode = GUID::from_u128(0);
    if let Some(wanted) = set.and_then(|number| POWER_MODES.get(number as usize)) {
        mode = GUID::from_u128(*wanted);
        match unsafe { put(&mut mode) } {
            ERROR_SUCCESS => {}
            code => return Err(error(code)),
        }
    }
    match unsafe { get(&mut mode) } {
        ERROR_SUCCESS => {}
        code => return Err(error(code)),
    }
    let number = POWER_MODES.iter().position(|known| {
        let known = GUID::from_u128(*known);
        (known.data1, known.data2) == (mode.data1, mode.data2)
    });
    number
        .map(|number| number as u32)
        .ok_or_else(|| "Windows has a power mode of its own".into())
}

/// Where Windows' own Graphics page keeps its choices for all games.
const GRAPHICS: &str = r"Software\Microsoft\DirectX\UserGpuPreferences";
const GRAPHICS_ALL: &str = "DirectXUserGlobalSettings";

fn graphics_choices() -> String {
    text_in(reg::HKEY_CURRENT_USER, GRAPHICS, GRAPHICS_ALL).unwrap_or_default()
}

fn text_in(root: reg::HKEY, folder: &str, name: &str) -> Option<String> {
    let mut text = [0_u16; 1024];
    let mut size = size_of_val(&text) as u32;
    let code = unsafe {
        reg::RegGetValueW(
            root,
            wide(folder).as_ptr(),
            wide(name).as_ptr(),
            reg::RRF_RT_REG_SZ,
            null_mut(),
            text.as_mut_ptr().cast(),
            &mut size,
        )
    };
    let end = text.iter().position(|letter| *letter == 0)?;
    (code == ERROR_SUCCESS).then(|| String::from_utf16_lossy(&text[..end]))
}

fn write_text(root: reg::HKEY, folder: &str, name: &str, text: &str) -> Result<(), String> {
    let text = wide(text);
    let code = unsafe {
        reg::RegSetKeyValueW(
            root,
            wide(folder).as_ptr(),
            wide(name).as_ptr(),
            reg::REG_SZ,
            text.as_ptr().cast(),
            size_of_val(&text[..]) as u32,
        )
    };
    match code {
        ERROR_SUCCESS => Ok(()),
        code => Err(error(code)),
    }
}

const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const RUN_32: &str = r"SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Run";
/// Where Task Manager and Windows Settings keep their switch for each one.
const APPROVED: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved";
/// The same for Store apps: a folder for each app, and in it one for each of
/// its tasks, with a `StartupTaskState` in `State`.
const STORE_APPS: &str = r"Software\Classes\Local Settings\Software\Microsoft\Windows\CurrentVersion\AppModel\SystemAppData";

/// The names of the values in a registry folder, or of the folders in it.
fn names_in(root: reg::HKEY, folder: &str, folders: bool) -> Vec<String> {
    let mut found = Vec::new();
    unsafe {
        let mut key = null_mut();
        if reg::RegOpenKeyExW(root, wide(folder).as_ptr(), 0, reg::KEY_READ, &mut key)
            != ERROR_SUCCESS
        {
            return found;
        }
        for index in 0.. {
            let mut name = [0_u16; 512];
            let mut length = name.len() as u32;
            let (text, size) = (name.as_mut_ptr(), &mut length);
            let (no, none) = (null(), null_mut());
            let code = if folders {
                reg::RegEnumKeyExW(key, index, text, size, no, none, none.cast(), none.cast())
            } else {
                reg::RegEnumValueW(
                    key,
                    index,
                    text,
                    size,
                    no,
                    none.cast(),
                    none.cast(),
                    none.cast(),
                )
            };
            if code != ERROR_SUCCESS {
                break;
            }
            let name = String::from_utf16_lossy(&name[..length as usize]);
            if !name.is_empty() {
                found.push(name);
            }
        }
        reg::RegCloseKey(key);
    }
    found
}

fn root_of(from: From) -> reg::HKEY {
    if from.needs_administrator() {
        reg::HKEY_LOCAL_MACHINE
    } else {
        reg::HKEY_CURRENT_USER
    }
}

/// Everything that opens at sign-in, by name.
pub fn startup_apps() -> Vec<Startup> {
    let mut found: Vec<_> = EVERYWHERE.into_iter().flat_map(startup_in).collect();
    found.sort_by_key(|app| app.name.to_lowercase());
    found
}

fn startup_in(from: From) -> Vec<Startup> {
    let keys = match from {
        From::Mine => names_in(root_of(from), RUN, false),
        From::Everyone => names_in(root_of(from), RUN, false),
        From::Everyone32 => names_in(root_of(from), RUN_32, false),
        From::MyFolder => files_in("APPDATA"),
        From::EveryonesFolder => files_in("ProgramData"),
        From::Store => return store_startup(),
    };
    let approved = format!(r"{APPROVED}\{}", from.approved());
    let app = |key: String| {
        let name = match from {
            // Only the icon beside the clock; Defender itself is a service.
            From::Everyone if key == "SecurityHealth" => "Windows Security icon",
            From::MyFolder | From::EveryonesFolder => key.rsplit_once('.').map_or(&*key, |n| n.0),
            _ => &key,
        };
        Startup {
            from,
            name: name.to_owned(),
            on: is_approved(root_of(from), &approved, &key),
            key,
        }
    };
    keys.into_iter().map(app).collect()
}

/// The files in a Startup folder of the Start menu.
fn files_in(base: &str) -> Vec<String> {
    let Some(base) = std::env::var_os(base) else {
        return Vec::new();
    };
    let folder = std::path::Path::new(&base).join(r"Microsoft\Windows\Start Menu\Programs\Startup");
    let files = std::fs::read_dir(folder).into_iter().flatten().flatten();
    let names = files.map(|file| file.file_name().to_string_lossy().into_owned());
    names
        .filter(|name| !name.eq_ignore_ascii_case("desktop.ini"))
        .collect()
}

fn store_startup() -> Vec<Startup> {
    let mut found = Vec::new();
    for family in names_in(reg::HKEY_CURRENT_USER, STORE_APPS, true) {
        let folder = format!(r"{STORE_APPS}\{family}");
        let tasks = names_in(reg::HKEY_CURRENT_USER, &folder, true);
        let mut name = None;
        for task in tasks {
            let state = read(&format!(r"{folder}\{task}"), "State").ok().flatten();
            // 0 and 1 are off, 2 is on. What an organisation decided is not ours.
            let Some(state @ 0..=2) = state else {
                continue;
            };
            // Windows keeps the folder of an app that is gone.
            if name.is_none() && !has_app(&family) {
                break;
            }
            let name = name.get_or_insert_with(|| app_name(&family)).clone();
            found.push(Startup {
                from: From::Store,
                key: format!(r"{family}\{task}"),
                name,
                on: state == 2,
            });
        }
    }
    found
}

/// What a Store app calls itself.
fn app_name(family: &str) -> String {
    let name = || {
        let manager = PackageManager::new()?;
        let nobody_else = Default::default();
        let packages =
            manager.FindPackagesByUserSecurityIdPackageFamilyName(&nobody_else, &family.into())?;
        packages.First()?.Current()?.DisplayName()
    };
    match name() {
        Ok(name) if !name.is_empty() => name.to_string_lossy(),
        _ => family.split('_').next().unwrap_or(family).to_owned(),
    }
}

/// Twelve bytes; an odd first one is off. Nothing at all is on.
fn is_approved(root: reg::HKEY, folder: &str, name: &str) -> bool {
    let (mut bytes, mut size) = ([0_u8; 64], 64_u32);
    let code = unsafe {
        reg::RegGetValueW(
            root,
            wide(folder).as_ptr(),
            wide(name).as_ptr(),
            reg::RRF_RT_REG_BINARY,
            null_mut(),
            bytes.as_mut_ptr().cast(),
            &mut size,
        )
    };
    code != ERROR_SUCCESS || bytes[0] & 1 == 0
}

/// The app stays installed and in the list, as with Task Manager's switch.
/// `Ok(false)` when the person did not give permission.
pub fn let_start(window: HWND, app: &Startup, on: bool) -> Result<bool, String> {
    if let Some(words) = startup::words(app, on) {
        if !as_administrator(window, &format!("--startup {words}"))? {
            return Ok(false);
        }
    } else if app.from == From::Store {
        write(
            &format!(r"{STORE_APPS}\{}", app.key),
            "State",
            1 + u32::from(on),
        )?;
    } else {
        approve(app.from, &app.key, on)?;
    }
    let now = startup_in(app.from).into_iter().find(|a| a.key == app.key);
    match now {
        Some(now) if now.on == on => Ok(true),
        _ => Err("Windows kept it as it was".into()),
    }
}

/// The administrator's part of [`let_start`], for apps that are in the list.
pub fn apply_startup(from: From, key: &str, on: bool) -> Result<(), String> {
    if !startup_in(from).iter().any(|app| app.key == key) {
        return Err("no such app opens at sign-in".into());
    }
    approve(from, key, on)
}

fn approve(from: From, key: &str, on: bool) -> Result<(), String> {
    let mut bytes = [0_u8; 12];
    bytes[0] = if on { 2 } else { 3 };
    let code = unsafe {
        reg::RegSetKeyValueW(
            root_of(from),
            wide(&format!(r"{APPROVED}\{}", from.approved())).as_ptr(),
            wide(key).as_ptr(),
            reg::REG_BINARY,
            bytes.as_ptr().cast(),
            bytes.len() as u32,
        )
    };
    match code {
        ERROR_SUCCESS => Ok(()),
        code => Err(error(code)),
    }
}

/// Whether Edge is here, and whether any other browser is.
pub fn browsers() -> (bool, bool) {
    const LIST: &str = r"SOFTWARE\Clients\StartMenuInternet";
    let mut all = names_in(reg::HKEY_LOCAL_MACHINE, LIST, true);
    all.extend(names_in(reg::HKEY_CURRENT_USER, LIST, true));
    // Internet Explorer stays in the list of a Windows 11 that cannot open it.
    all.retain(|name| !name.eq_ignore_ascii_case("IEXPLORE.EXE"));
    let edge = |name: &String| name.starts_with("Microsoft Edge");
    (all.iter().any(edge), !all.iter().all(edge))
}

/// Microsoft's uninstaller obeys only Windows' own list of apps, so this opens
/// that list. In Europe it has an Uninstall button for Edge.
pub fn remove_edge() -> Result<(), String> {
    match browsers() {
        (false, _) => Ok(()),
        (true, false) => Err("Edge is the only browser here. Install another one first.".into()),
        (true, true) => open_address("ms-settings:appsfeatures").map_err(|e| e.to_string()),
    }
}

/// Opens a page of Windows Settings, of the Store, or of the web.
pub fn open_address(address: &str) -> std::io::Result<()> {
    let opened = std::process::Command::new("explorer.exe")
        .arg(address)
        .spawn();
    opened.map(drop)
}

pub fn clock_opens_calendar() -> bool {
    matches!(read(clock::FOLDER, clock::SWITCH), Ok(Some(on)) if on != 0)
}

pub fn let_clock_open_calendar(on: bool) -> Result<(), String> {
    let folder = std::env::var_os("LOCALAPPDATA").unwrap_or_default();
    if on && !Path::new(&folder).join(clock::CALENDAR).is_file() {
        return Err("Calendar is not installed. Add it with LyfeOS Setup first.".into());
    }
    write(clock::FOLDER, clock::SWITCH, on.into())
}

pub fn windhawk() -> Option<PathBuf> {
    let folder = std::env::var_os("ProgramFiles")?;
    let program = Path::new(&folder).join(r"Windhawk\windhawk.exe");
    program.is_file().then_some(program)
}

pub fn open_windhawk() -> Result<(), String> {
    let program = windhawk().ok_or("it is not on this PC")?;
    open_address(&program.to_string_lossy()).map_err(|error| error.to_string())
}

/// `install` or `uninstall` for Windhawk, in WinGet's own window.
pub fn winget(what: &str) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    const CREATE_NEW_CONSOLE: u32 = 0x10;
    let done = std::process::Command::new("winget")
        .args([what, "--exact", "--id", clock::WINDHAWK])
        .creation_flags(CREATE_NEW_CONSOLE)
        .status();
    done.map_err(|error| format!("WinGet could not start: {error}"))?;
    // What is on this PC says more than WinGet's number.
    if windhawk().is_some() == (what == "install") {
        Ok(())
    } else {
        Err(format!("WinGet did not {what} Windhawk"))
    }
}

pub fn copy_text(window: HWND, text: &str) -> Result<(), String> {
    // Git may have given the lines either ending.
    let text = wide(&text.replace("\r\n", "\n").replace('\n', "\r\n"));
    unsafe {
        let handle = memory::GlobalAlloc(memory::GMEM_MOVEABLE, text.len() * 2);
        let place = memory::GlobalLock(handle).cast::<u16>();
        if place.is_null() {
            GlobalFree(handle);
            return Err("There is not enough memory to copy that.".into());
        }
        place.copy_from_nonoverlapping(text.as_ptr(), text.len());
        memory::GlobalUnlock(handle);
        if clipboard::OpenClipboard(window) == 0 {
            GlobalFree(handle);
            return Err("Another app is using the clipboard. Try again.".into());
        }
        clipboard::EmptyClipboard();
        // From here on Windows owns the memory, unless it refuses.
        let taken = clipboard::SetClipboardData(u32::from(CF_UNICODETEXT), handle);
        clipboard::CloseClipboard();
        if taken.is_null() {
            GlobalFree(handle);
            return Err("Windows did not take the text. Try again.".into());
        }
    }
    Ok(())
}

fn key_of(root: Root) -> reg::HKEY {
    match root {
        Root::Pc => reg::HKEY_LOCAL_MACHINE,
        Root::Person => reg::HKEY_CURRENT_USER,
    }
}

/// What still sends something.
pub fn senders_on() -> Vec<&'static Sender> {
    let read = |root, folder: &str, name: &str| read_in(key_of(root), folder, name).ok().flatten();
    SENDERS
        .iter()
        .filter(|s| !s.is_off(read, can_run))
        .collect()
}

/// Runs this program once more with `words`, after Windows has asked. `Ok(false)`
/// when the person said no.
fn as_administrator(window: HWND, words: &str) -> Result<bool, String> {
    match ask_administrator(window, words)? {
        None => Ok(false),
        Some(0) => Ok(true),
        Some(_) => Err("Windows refused the change".into()),
    }
}

/// The same, with the number that the other copy ended with.
pub fn ask_administrator(window: HWND, words: &str) -> Result<Option<u32>, String> {
    let program = std::env::current_exe().map_err(|error| error.to_string())?;
    let (verb, program) = (wide("runas"), wide(&program.to_string_lossy()));
    let words = wide(words);
    let mut info = shell::SHELLEXECUTEINFOW {
        cbSize: size_of::<shell::SHELLEXECUTEINFOW>() as u32,
        fMask: shell::SEE_MASK_NOCLOSEPROCESS,
        hwnd: window,
        lpVerb: verb.as_ptr(),
        lpFile: program.as_ptr(),
        lpParameters: words.as_ptr(),
        nShow: ui::SW_HIDE,
        ..Default::default()
    };
    unsafe {
        if shell::ShellExecuteExW(&mut info) == 0 {
            return match GetLastError() {
                ERROR_CANCELLED => Ok(None),
                code => Err(error(code)),
            };
        }
        // Most only write a few numbers, so the window can wait.
        let mut code = 1;
        WaitForSingleObject(info.hProcess, INFINITE);
        GetExitCodeProcess(info.hProcess, &mut code);
        CloseHandle(info.hProcess);
        Ok(Some(code))
    }
}

const POWER: &str = r"SYSTEM\CurrentControlSet\Control\Session Manager\Power";
/// A numbered folder for each network card, and each graphics card.
const NETWORK_CARDS: &str =
    r"SYSTEM\CurrentControlSet\Control\Class\{4d36e972-e325-11ce-bfc1-08002be10318}";
const GRAPHICS_CARDS: &str =
    r"SYSTEM\CurrentControlSet\Control\Class\{4d36e968-e325-11ce-bfc1-08002be10318}";
/// Microsoft's name for Energy Efficient Ethernet, the same for every maker.
/// Wireless cards do not have it.
const CABLE_SLEEP: &str = "*EEE";

fn cards_in(class: &str) -> Vec<String> {
    let names = names_in(reg::HKEY_LOCAL_MACHINE, class, true).into_iter();
    names
        .filter(|name| name.bytes().all(|letter| letter.is_ascii_digit()))
        .map(|name| format!(r"{class}\{name}"))
        .collect()
}

/// Each network card that has the switch, and what it says.
fn cable_cards() -> Vec<(String, String)> {
    let cards = cards_in(NETWORK_CARDS).into_iter();
    cards
        .filter_map(|card| {
            let now = text_in(reg::HKEY_LOCAL_MACHINE, &card, CABLE_SLEEP)?;
            Some((card, now))
        })
        .collect()
}

/// `None` when this PC does not have it.
pub fn whole_is_on(whole: Whole) -> Option<bool> {
    match whole {
        Whole::FastStart => {
            let mut can: power::SYSTEM_POWER_CAPABILITIES = unsafe { zeroed() };
            let known = unsafe { power::GetPwrCapabilities(&mut can) };
            let now = read_in(reg::HKEY_LOCAL_MACHINE, POWER, "HiberbootEnabled");
            (known && can.HiberFilePresent).then(|| now != Ok(Some(0)))
        }
        Whole::CableSleep => {
            let cards = cable_cards();
            (!cards.is_empty()).then(|| cards.iter().any(|(_, now)| now != "0"))
        }
    }
}

/// `Ok(false)` when the person said no.
pub fn change_whole(window: HWND, whole: Whole, on: bool) -> Result<bool, String> {
    let sign = if on { '+' } else { '-' };
    if !as_administrator(window, &format!("--whole-pc {sign}{}", whole.id()))? {
        return Ok(false);
    }
    if whole_is_on(whole) == Some(on) {
        Ok(true)
    } else {
        Err("Windows kept it as it was".into())
    }
}

/// The administrator's part of [`change_whole`].
pub fn apply_whole(whole: Whole, on: bool) -> Result<(), String> {
    let pc = reg::HKEY_LOCAL_MACHINE;
    match whole {
        Whole::FastStart => write_in(pc, POWER, "HiberbootEnabled", u32::from(on)),
        Whole::CableSleep => {
            let mut result = Ok(());
            for (card, now) in cable_cards() {
                if (now != "0") == on {
                    continue;
                }
                // On again is what the card's maker chose, unless that is off.
                let maker = text_in(pc, &format!(r"{card}\Ndi\Params\{CABLE_SLEEP}"), "default");
                let maker = maker.filter(|value| value != "0");
                let value = if on {
                    maker.unwrap_or("1".into())
                } else {
                    "0".into()
                };
                result = result.and(write_text(pc, &card, CABLE_SLEEP, &value));
            }
            result
        }
    }
}

/// Where the before and after test keeps its two answers.
pub fn runs_file() -> Option<PathBuf> {
    let config = settings::PerUserConfigBackend::default_path().ok()?;
    Some(config.with_file_name("measure.json"))
}

/// Days since 1970.
pub fn today() -> i64 {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    now.map_or(0, |now| (now.as_secs() / 86_400) as i64)
}

/// The Radeon driver of this PC, from what its installer wrote down.
pub fn radeon() -> Option<Finding> {
    let pc = reg::HKEY_LOCAL_MACHINE;
    cards_in(GRAPHICS_CARDS).iter().find_map(|card| {
        let maker = text_in(pc, card, "ProviderName")?;
        if !maker.starts_with("Advanced Micro Devices") {
            return None;
        }
        let version = text_in(pc, card, "RadeonSoftwareVersion").unwrap_or_default();
        let date = text_in(pc, card, "DriverDate").unwrap_or_default();
        Some(checkup::radeon(&version, &date, today()))
    })
}

/// Whether the graphics card plans its own work (Windows calls it
/// hardware-accelerated GPU scheduling). `None` when it cannot.
pub fn plans_itself() -> Option<bool> {
    let mut card = gdi::DISPLAY_DEVICEW {
        cb: size_of::<gdi::DISPLAY_DEVICEW>() as u32,
        ..Default::default()
    };
    let main =
        |card: &gdi::DISPLAY_DEVICEW| card.StateFlags & gdi::DISPLAY_DEVICE_PRIMARY_DEVICE != 0;
    let mut all = 0..;
    while !main(&card) {
        if unsafe { gdi::EnumDisplayDevicesW(null(), all.next()?, &mut card, 0) } == 0 {
            return None;
        }
    }
    let mut open = d3d::D3DKMT_OPENADAPTERFROMGDIDISPLAYNAME {
        DeviceName: card.DeviceName,
        ..Default::default()
    };
    let mut answer = 0_u32;
    unsafe {
        if d3d::D3DKMTOpenAdapterFromGdiDisplayName(&mut open) != 0 {
            return None;
        }
        let mut ask = d3d::D3DKMT_QUERYADAPTERINFO {
            hAdapter: open.hAdapter,
            Type: d3d::KMTQAITYPE_WDDM_2_7_CAPS,
            pPrivateDriverData: (&raw mut answer).cast(),
            PrivateDriverDataSize: size_of::<u32>() as u32,
        };
        let known = d3d::D3DKMTQueryAdapterInfo(&mut ask) == 0;
        d3d::D3DKMTCloseAdapter(&d3d::D3DKMT_CLOSEADAPTER {
            hAdapter: open.hAdapter,
        });
        // The first bit says that the driver can, the second that it does.
        (known && answer & 1 != 0).then_some(answer & 2 != 0)
    }
}

/// What the System log says about each of [`TROUBLES`] lately. `None` when it
/// cannot be read.
pub fn troubles() -> Option<[Trouble; 3]> {
    let mut found = <[Trouble; 3]>::default();
    for (which, trouble) in TROUBLES.iter().zip(&mut found) {
        let time = CRASH_DAYS * 86_400_000;
        let ask = format!("*[System[({which}) and TimeCreated[timediff(@SystemTime) <= {time}]]]");
        let how = log::EvtQueryChannelPath | log::EvtQueryReverseDirection;
        unsafe {
            let all = log::EvtQuery(0, wide("System").as_ptr(), wide(&ask).as_ptr(), how);
            if all == 0 {
                return None;
            }
            let (mut events, mut got) = ([0_isize; 64], 0);
            // Newest first. A broken part can write thousands.
            while trouble.times < 1000
                && log::EvtNext(all, 64, events.as_mut_ptr(), 1000, 0, &mut got) != 0
            {
                if trouble.times == 0 {
                    trouble.newest = event_text(events[0]);
                }
                trouble.times += got as usize;
                for event in &events[..got as usize] {
                    log::EvtClose(*event);
                }
            }
            log::EvtClose(all);
        }
    }
    Some(found)
}

fn event_text(event: log::EVT_HANDLE) -> String {
    // The most one of these holds is a few KB. One that does not fit has no date.
    let (mut text, mut used, mut count) = (vec![0_u16; 32 * 1024], 0, 0);
    let size = (text.len() * 2) as u32;
    let to = text.as_mut_ptr().cast();
    let how = log::EvtRenderEventXml;
    let done = unsafe { log::EvtRender(0, event, how, size, to, &mut used, &mut count) };
    if done == 0 {
        return String::new();
    }
    String::from_utf16_lossy(&text[..used as usize / 2])
}

/// Lets each send (`true`) or stops it. Windows asks first; `Ok(false)` when
/// the person said no.
pub fn change_senders(window: HWND, change: &[(&Sender, bool)]) -> Result<bool, String> {
    let words: Vec<String> = change
        .iter()
        .map(|(sender, on)| format!("{}{}", if *on { '+' } else { '-' }, sender.id))
        .collect();
    if !as_administrator(window, &format!("--tracking {}", words.join(" ")))? {
        return Ok(false);
    }
    // shortcut: with another person's administrator password, their web results
    // change instead of this person's. Worth a fix once LyfeOS has several users.
    let on = senders_on();
    let held = |(sender, wanted): &(&Sender, bool)| {
        on.iter().any(|known| known.id == sender.id) == *wanted
    };
    if change.iter().all(held) {
        Ok(true)
    } else {
        Err("Windows kept some of it as it was".into())
    }
}

/// The administrator's part of [`change_senders`].
pub fn apply_senders(change: &[(&Sender, bool)]) -> Result<(), String> {
    let mut result = Ok(());
    for (sender, on) in change {
        for (root, folder, name, off) in sender.values {
            let done = if *on {
                forget(key_of(*root), folder, name)
            } else {
                write_in(key_of(*root), folder, name, *off)
            };
            result = result.and(done);
        }
        if let Some(service) = sender.service {
            result = result.and(let_run(service, *on));
        }
    }
    result
}

/// Without a number, Windows does what it came with.
fn forget(root: reg::HKEY, folder: &str, name: &str) -> Result<(), String> {
    let (folder, name) = (wide(folder), wide(name));
    match unsafe { reg::RegDeleteKeyValueW(root, folder.as_ptr(), name.as_ptr()) } {
        ERROR_SUCCESS | ERROR_FILE_NOT_FOUND => Ok(()),
        code => Err(error(code)),
    }
}

/// Whether Windows may start this service, by itself or when asked.
fn can_run(name: &str) -> bool {
    unsafe {
        let manager = svc::OpenSCManagerW(null(), null(), svc::SC_MANAGER_CONNECT);
        let service = svc::OpenServiceW(manager, wide(name).as_ptr(), svc::SERVICE_QUERY_CONFIG);
        // The most it may answer is 8 KB, and it holds pointers.
        let (mut answer, mut needed) = ([0_u64; 1024], 0);
        let config: *mut svc::QUERY_SERVICE_CONFIGW = answer.as_mut_ptr().cast();
        let size = size_of_val(&answer) as u32;
        let known = svc::QueryServiceConfigW(service, config, size, &mut needed) != 0;
        let runs = known && (*config).dwStartType != svc::SERVICE_DISABLED;
        if !service.is_null() {
            svc::CloseServiceHandle(service);
        }
        if !manager.is_null() {
            svc::CloseServiceHandle(manager);
        }
        runs
    }
}

/// Starts a service now and with Windows, or stops it for good.
fn let_run(name: &str, on: bool) -> Result<(), String> {
    unsafe {
        let manager = svc::OpenSCManagerW(null(), null(), svc::SC_MANAGER_CONNECT);
        check(!manager.is_null())?;
        let rights = svc::SERVICE_CHANGE_CONFIG | svc::SERVICE_START | svc::SERVICE_STOP;
        let service = svc::OpenServiceW(manager, wide(name).as_ptr(), rights);
        let result = if service.is_null() {
            match GetLastError() {
                // Some Windows come without it.
                ERROR_SERVICE_DOES_NOT_EXIST => Ok(()),
                code => Err(error(code)),
            }
        } else {
            let how = if on {
                svc::SERVICE_AUTO_START
            } else {
                svc::SERVICE_DISABLED
            };
            let same = svc::SERVICE_NO_CHANGE;
            let none = null();
            let changed = check(
                svc::ChangeServiceConfigW(
                    service,
                    same,
                    how,
                    same,
                    none,
                    none,
                    null_mut(),
                    none,
                    none,
                    none,
                    none,
                ) != 0,
            );
            // It may already be as asked. If it will not stop now, it does not
            // come back after a restart.
            if changed.is_ok() && on {
                svc::StartServiceW(service, 0, null());
            } else if changed.is_ok() {
                let mut status = zeroed();
                svc::ControlService(service, svc::SERVICE_CONTROL_STOP, &mut status);
            }
            svc::CloseServiceHandle(service);
            changed
        };
        svc::CloseServiceHandle(manager);
        result
    }
}

/// The full names of an app's packages that this person has.
fn packages(family: &str) -> Vec<String> {
    let family = wide(family);
    let (mut count, mut length) = (0, 0);
    unsafe {
        let code = appx::GetPackagesByPackageFamily(
            family.as_ptr(),
            &mut count,
            null_mut(),
            &mut length,
            null_mut(),
        );
        if code != ERROR_INSUFFICIENT_BUFFER {
            return Vec::new();
        }
        let mut names = vec![null_mut(); count as usize];
        let mut buffer = vec![0_u16; length as usize];
        let code = appx::GetPackagesByPackageFamily(
            family.as_ptr(),
            &mut count,
            names.as_mut_ptr(),
            &mut length,
            buffer.as_mut_ptr(),
        );
        if code != ERROR_SUCCESS {
            return Vec::new();
        }
        // One name after another, each with a zero at its end.
        buffer[..length as usize]
            .split(|unit| *unit == 0)
            .filter(|name| !name.is_empty())
            .map(String::from_utf16_lossy)
            .collect()
    }
}

pub fn has_app(family: &str) -> bool {
    !packages(family).is_empty()
}

/// The extras on this PC that go unless someone wants them.
pub fn extras_here() -> Vec<&'static Extra> {
    let going = EXTRAS.iter().filter(|extra| !extra.optional);
    going.filter(|extra| has_app(extra.family)).collect()
}

/// One that will not go does not keep the others.
pub fn remove_apps(extras: &[&Extra]) -> Result<(), String> {
    let kept: Vec<String> = extras
        .iter()
        .filter_map(|extra| {
            let error = remove_app(extra.family).err()?;
            Some(format!("{} stayed ({error})", extra.name))
        })
        .collect();
    if kept.is_empty() {
        Ok(())
    } else {
        Err(kept.join(", "))
    }
}

/// Removes a Store app for this person only, as Windows Settings does.
fn remove_app(family: &str) -> Result<(), String> {
    let manager = PackageManager::new().map_err(|error| error.message())?;
    for package in packages(family) {
        let result = manager
            .RemovePackageAsync(&package.into())
            .and_then(|removing| removing.join())
            .map_err(|error| error.message())?;
        // Windows also answers without an error when it could not.
        let code = result
            .ExtendedErrorCode()
            .map_err(|error| error.message())?;
        if code.is_err() {
            return Err(code.message());
        }
    }
    Ok(())
}

/// What the BIOS says about the memory.
pub fn memory_sticks() -> Vec<Stick> {
    let mut tables = Vec::<u8>::new();
    unsafe {
        let size = GetSystemFirmwareTable(RSMB, 0, null_mut(), 0);
        tables.resize(size as usize, 0);
        let got = GetSystemFirmwareTable(RSMB, 0, tables.as_mut_ptr(), size);
        tables.truncate(got.min(size) as usize);
    }
    // Eight bytes about the tables come first.
    checkup::sticks(tables.get(8..).unwrap_or_default())
}

/// Each screen that is on: its name, how often it shows a picture each second,
/// and the most it can at the size it has now.
pub fn screens() -> Vec<(String, u32, u32)> {
    let mut found = Vec::new();
    for index in 0.. {
        let mut card = gdi::DISPLAY_DEVICEW {
            cb: size_of::<gdi::DISPLAY_DEVICEW>() as u32,
            ..Default::default()
        };
        if unsafe { gdi::EnumDisplayDevicesW(null(), index, &mut card, 0) } == 0 {
            break;
        }
        if card.StateFlags & gdi::DISPLAY_DEVICE_ATTACHED_TO_DESKTOP == 0 {
            continue;
        }
        let mode = |which: u32| {
            let mut mode = gdi::DEVMODEW {
                dmSize: size_of::<gdi::DEVMODEW>() as u16,
                ..Default::default()
            };
            let known =
                unsafe { gdi::EnumDisplaySettingsW(card.DeviceName.as_ptr(), which, &mut mode) };
            (known != 0).then_some(mode)
        };
        let Some(now) = mode(gdi::ENUM_CURRENT_SETTINGS) else {
            continue;
        };
        let size = |mode: &gdi::DEVMODEW| (mode.dmPelsWidth, mode.dmPelsHeight);
        let best = (0..).map_while(mode).filter(|one| size(one) == size(&now));
        let best = best.map(|one| one.dmDisplayFrequency).max().unwrap_or(0);
        // 0 and 1 mean that the driver chooses.
        if now.dmDisplayFrequency > 1 {
            found.push((now.dmDisplayFrequency, best));
        }
    }
    let name = |index: usize| match found.len() {
        1 => "The screen".to_string(),
        _ => format!("Screen {}", index + 1),
    };
    let named = found.iter().enumerate();
    named
        .map(|(index, (now, best))| (name(index), *now, *best))
        .collect()
}
