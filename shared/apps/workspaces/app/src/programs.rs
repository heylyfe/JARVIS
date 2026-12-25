//! Finds the program and window of a chat, and brings them back.
#![allow(unsafe_code)]

use crate::chats::{now, Chat, ChatStore, Program};
use crate::connect::HOOK_EXE;
use crate::parked::Parked;
use std::fs;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use windows_sys::Win32::Foundation::{CloseHandle, SetHandleInformation, FILETIME, HWND};
use windows_sys::Win32::Foundation::{HANDLE_FLAG_INHERIT, INVALID_HANDLE_VALUE, STILL_ACTIVE};
use windows_sys::Win32::System::Console;
use windows_sys::Win32::System::Diagnostics::ToolHelp;
use windows_sys::Win32::System::Threading as threads;
use windows_sys::Win32::UI::Shell::{
    SHQueryUserNotificationState, QUNS_BUSY, QUNS_PRESENTATION_MODE, QUNS_RUNNING_D3D_FULL_SCREEN,
};
use windows_sys::Win32::UI::WindowsAndMessaging as ui;

pub const CARDS_EXE: &str = "workspaces-cards.exe";
/// Between an agent and its hook there can be a few of these.
const SHELLS: [&str; 6] = [
    "cmd.exe",
    "powershell.exe",
    "pwsh.exe",
    "bash.exe",
    "sh.exe",
    "conhost.exe",
];

/// When a program started, or `None` when it is not running.
fn started(id: u32) -> Option<u64> {
    unsafe {
        let process = threads::OpenProcess(threads::PROCESS_QUERY_LIMITED_INFORMATION, 0, id);
        if process.is_null() {
            return None;
        }
        let (mut start, mut other) = (FILETIME::default(), [FILETIME::default(); 3]);
        let [end, kernel, user] = &mut other;
        let mut code = 0;
        let known = threads::GetProcessTimes(process, &mut start, end, kernel, user) != 0
            && threads::GetExitCodeProcess(process, &mut code) != 0
            && code == STILL_ACTIVE as u32;
        CloseHandle(process);
        known.then_some((u64::from(start.dwHighDateTime) << 32) | u64::from(start.dwLowDateTime))
    }
}

/// Whether the agent of this chat still runs.
pub fn runs(chat: &Chat) -> bool {
    // Without a program there is nothing to check, so believe the report.
    chat.program.id == 0 || started(chat.program.id) == Some(chat.program.started)
}

/// The programs that led to this one, the nearest first, without Explorer.
fn ancestors() -> Vec<(u32, String)> {
    let mut all = Vec::new();
    unsafe {
        let list = ToolHelp::CreateToolhelp32Snapshot(ToolHelp::TH32CS_SNAPPROCESS, 0);
        if list == INVALID_HANDLE_VALUE {
            return Vec::new();
        }
        let mut entry = ToolHelp::PROCESSENTRY32W {
            dwSize: size_of::<ToolHelp::PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut more = ToolHelp::Process32FirstW(list, &mut entry);
        while more != 0 {
            let end = entry.szExeFile.iter().position(|unit| *unit == 0);
            let name = String::from_utf16_lossy(&entry.szExeFile[..end.unwrap_or(0)]);
            all.push((
                entry.th32ProcessID,
                entry.th32ParentProcessID,
                name.to_lowercase(),
            ));
            more = ToolHelp::Process32NextW(list, &mut entry);
        }
        CloseHandle(list);
    }
    let find = |id: u32| all.iter().find(|(own, ..)| *own == id);
    let mut found = Vec::new();
    let mut child = std::process::id();
    while let Some((id, _, name)) = find(child).and_then(|(_, parent, _)| find(*parent)) {
        // A parent that is younger only got the number of the real one.
        let older = started(*id).zip(started(child)).is_none_or(|(a, b)| a <= b);
        if found.len() == 16 || *id == 0 || !older || name == "explorer.exe" {
            break;
        }
        found.push((*id, name.clone()));
        child = *id;
    }
    found
}

fn usable(window: HWND) -> bool {
    unsafe { !window.is_null() && ui::IsWindowVisible(window) != 0 }
}

/// The window that shows the console of this program. Windows Terminal owns
/// the hidden one that a console program gets there.
fn console_window(id: u32) -> Option<HWND> {
    unsafe {
        Console::FreeConsole();
        if Console::AttachConsole(id) == 0 {
            return None;
        }
        let window = ui::GetAncestor(Console::GetConsoleWindow(), ui::GA_ROOTOWNER);
        Console::FreeConsole();
        usable(window).then_some(window)
    }
}

/// The main window of the nearest of these programs that has one.
fn window_of(programs: &[(u32, String)]) -> Option<HWND> {
    unsafe extern "system" fn add(window: HWND, list: isize) -> i32 {
        let list = &mut *(list as *mut Vec<(u32, HWND)>);
        let main = ui::GetWindow(window, ui::GW_OWNER).is_null();
        if usable(window) && main && ui::GetWindowTextLengthW(window) > 0 {
            let mut id = 0;
            ui::GetWindowThreadProcessId(window, &mut id);
            list.push((id, window));
        }
        1
    }
    let mut windows: Vec<(u32, HWND)> = Vec::new();
    unsafe { ui::EnumWindows(Some(add), &raw mut windows as isize) };
    programs.iter().find_map(|(program, _)| {
        let own = windows.iter().find(|(id, _)| id == program);
        own.map(|(_, window)| *window)
    })
}

/// Who called this hook. Its console is gone afterwards.
pub fn caller() -> (Program, i64) {
    let programs = ancestors();
    let shell = |name: &str| SHELLS.contains(&name);
    let Some(first) = programs.iter().position(|(_, name)| !shell(name)) else {
        return (Program::default(), 0);
    };
    let id = programs[first].0;
    let program = started(id).map(|started| Program { id, started });
    let window = console_window(id).or_else(|| window_of(&programs[first..]));
    (
        program.unwrap_or_default(),
        window.map_or(0, |window| window as i64),
    )
}

/// The chat goes to the front, or opens again in a terminal.
pub fn go_to(chat: &Chat, open: bool) -> Result<(), String> {
    if !open {
        return resume(chat);
    }
    let window = chat.window as HWND;
    if !usable(window) {
        return Err("Its window was not found. It may be in a tab that moved.".into());
    }
    bring_forward(chat.window)
}

/// Shows a window where it was, in front.
pub fn bring_forward(window: i64) -> Result<(), String> {
    let window = window as HWND;
    unsafe {
        if ui::IsIconic(window) != 0 {
            ui::ShowWindow(window, ui::SW_RESTORE);
        }
        if ui::SetForegroundWindow(window) == 0 {
            return Err("Windows did not let its window come to the front.".into());
        }
    }
    Ok(())
}

/// The program that a window belongs to.
pub fn program_of(window: u64) -> Program {
    let mut id = 0;
    unsafe { ui::GetWindowThreadProcessId(window as HWND, &mut id) };
    let program = started(id).map(|started| Program { id, started });
    program.unwrap_or_default()
}

/// Whether this window is still set aside. Windows gives the number of a
/// closed window to a new one, so its program has to be the same too.
pub fn still_parked(parked: &Parked) -> bool {
    let window = parked.window as HWND;
    // A slow program needs a moment to minimise its window.
    let new = now().saturating_sub(parked.at) < 3000;
    let away = unsafe { ui::IsWindow(window) != 0 && (new || ui::IsIconic(window) != 0) };
    away && program_of(parked.window) == parked.program
}

/// Whether something fills the screen now, such as a game, a video or slides.
pub fn screen_is_taken() -> bool {
    let mut state = 0;
    let known = unsafe { SHQueryUserNotificationState(&mut state) } >= 0;
    known
        && [
            QUNS_BUSY,
            QUNS_RUNNING_D3D_FULL_SCREEN,
            QUNS_PRESENTATION_MODE,
        ]
        .contains(&state)
}

fn resume(chat: &Chat) -> Result<(), String> {
    let folder = Path::new(&chat.folder);
    if !folder.is_absolute() || !folder.is_dir() {
        return Err(format!("Its folder is gone: {}", chat.folder));
    }
    let windows = std::env::var_os("WINDIR").ok_or("WINDIR is not set")?;
    // An agent can be a script, which only cmd can start. All its words are
    // ours, and the chat's id has no other signs than letters, digits, - and _.
    let started = Command::new(PathBuf::from(windows).join(r"System32\cmd.exe"))
        .arg("/k")
        .args(chat.agent.resume(&chat.id))
        .current_dir(folder)
        // Or cmd would first look in the chat's folder for a program with the
        // agent's name, and start whatever a downloaded project put there.
        .env("NoDefaultCurrentDirectoryInExePath", "1")
        .creation_flags(threads::CREATE_NEW_CONSOLE)
        .spawn();
    started
        .map(|_| ())
        .map_err(|error| format!("A terminal did not open: {error}"))
}

/// Where the programs are that agents start. An update gives this app another
/// folder, and an agent must never look for a hook that is gone.
fn bin(store: &ChatStore) -> PathBuf {
    store.root().join("bin")
}

/// Puts the two programs in their own place, or newer ones in it.
pub fn place_hook(store: &ChatStore) -> Result<PathBuf, String> {
    let own = std::env::current_exe().map_err(|error| error.to_string())?;
    let bin = bin(store);
    fs::create_dir_all(&bin).map_err(|error| error.to_string())?;
    for name in [HOOK_EXE, CARDS_EXE] {
        let (from, to) = (own.with_file_name(name), bin.join(name));
        let new = fs::read(&from)
            .map_err(|_| format!("{name} is missing. Install Workspaces again with Setup"))?;
        if fs::read(&to).is_ok_and(|old| old == new) {
            continue;
        }
        fs::write(&to, new).map_err(|error| format!("{name} could not be copied: {error}"))?;
    }
    Ok(bin.join(HOOK_EXE))
}

pub fn hook_path(store: &ChatStore) -> PathBuf {
    bin(store).join(HOOK_EXE)
}

/// Starts the cards, or does nothing when they are there already.
pub fn start_cards() {
    let Ok(cards) = std::env::current_exe().map(|own| own.with_file_name(CARDS_EXE)) else {
        return;
    };
    unsafe {
        // The agent waits until everyone has let go of these.
        for which in [
            Console::STD_INPUT_HANDLE,
            Console::STD_OUTPUT_HANDLE,
            Console::STD_ERROR_HANDLE,
        ] {
            SetHandleInformation(Console::GetStdHandle(which), HANDLE_FLAG_INHERIT, 0);
        }
    }
    let quiet = |command: &mut Command, flags: u32| {
        command
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(threads::DETACHED_PROCESS | flags)
            .spawn()
    };
    // An agent can end all that its hook started, so step out of its group.
    if quiet(
        &mut Command::new(&cards),
        threads::CREATE_BREAKAWAY_FROM_JOB,
    )
    .is_ok()
    {
        return;
    }
    // Not allowed there, so ask Explorer, which starts it as its own.
    if let Some(windows) = std::env::var_os("WINDIR") {
        let explorer = PathBuf::from(windows).join("explorer.exe");
        if let Ok(mut child) = quiet(Command::new(explorer).arg(&cards), 0) {
            let _ = child.wait();
        }
    }
}
