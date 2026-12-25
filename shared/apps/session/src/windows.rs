#![allow(unsafe_code)]

//! The pipe has one rule that keeps it simple: a program writes one line, and
//! after that only Session writes. A blocking pipe handle cannot read and write
//! at the same time.

use crate::front::Front;
use crate::gaming::STATE;
use crate::performance;
use crate::{
    apply_mode, changed_keys, find_app, read_settings, valid_app, Ask, Dwell, Event, Gaming, Hub,
    Mode, Next, Pc, Performance, Reply, Request, Undo, MAX_LINE, PROTOCOL,
};
use design_tokens::ui::{motion, win32};
use settings::night;
use std::cell::Cell;
use std::ffi::c_void;
use std::fs::File;
use std::io::{BufRead, BufReader, Read, Write};
use std::mem::{size_of, zeroed};
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::ptr::{null, null_mut};
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, Once, PoisonError};
use std::thread;
use std::time::{Duration, Instant};
use windows_sys::core::GUID;
use windows_sys::Win32::Foundation::{
    GetLastError, LocalFree, ERROR_PIPE_BUSY, ERROR_PIPE_CONNECTED, HANDLE, HWND,
    INVALID_HANDLE_VALUE, WAIT_OBJECT_0,
};
use windows_sys::Win32::Security::Authorization::{
    ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows_sys::Win32::Security::{
    GetTokenInformation, TokenUser, SECURITY_ATTRIBUTES, TOKEN_QUERY, TOKEN_USER,
};
use windows_sys::Win32::Storage::FileSystem::{
    FindCloseChangeNotification, FindFirstChangeNotificationW, FindNextChangeNotification,
    FILE_FLAG_FIRST_PIPE_INSTANCE, FILE_NOTIFY_CHANGE_FILE_NAME, FILE_NOTIFY_CHANGE_LAST_WRITE,
    PIPE_ACCESS_DUPLEX, SECURITY_IDENTIFICATION,
};
use windows_sys::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, GetNamedPipeClientProcessId, GetNamedPipeServerSessionId,
    WaitNamedPipeW, PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_WAIT,
};
use windows_sys::Win32::System::Power::{
    GetSystemPowerStatus, PowerGetActiveScheme, PowerSetActiveScheme, SetThreadExecutionState,
    ES_CONTINUOUS, ES_SYSTEM_REQUIRED, SYSTEM_POWER_STATUS,
};
use windows_sys::Win32::System::RemoteDesktop::{
    ProcessIdToSessionId, WTSRegisterSessionNotification, WTSUnRegisterSessionNotification,
    NOTIFY_FOR_THIS_SESSION,
};
use windows_sys::Win32::System::SystemServices::GUID_MAX_POWER_SAVINGS;
use windows_sys::Win32::System::Threading::{
    GetCurrentProcess, GetExitCodeProcess, OpenProcess, OpenProcessToken, WaitForSingleObject,
    CREATE_NO_WINDOW, INFINITE, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE,
};
use windows_sys::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows_sys::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows_sys::Win32::UI::WindowsAndMessaging as ui;

const CLASS: &str = "LyfeOS.Session.Window";
/// shortcut: a program that connects and says nothing keeps its place until it
/// ends. Only the user's own programs can connect; add a timeout if that hurts.
const MOST_CONNECTIONS: u32 = 64;
/// How long an app waits before it looks for Session again.
const RETRY: (Duration, Duration) = (Duration::from_secs(2), Duration::from_secs(60));
/// The one timer: it runs once, while it is open whether a game runs.
const LOOK: usize = 1;
/// The mode changed, or Session just started.
const FOLLOW: u32 = ui::WM_APP;
/// Looks once a minute whether it turned dark, for "dark at sunset".
const EVENING: usize = 2;
/// One more look after another window came to the front, for a game that takes
/// the whole screen only then.
const LATE: Duration = Duration::from_secs(30);

thread_local! {
    /// Session's window, for the call that Windows makes without saying whose
    /// it is.
    static WINDOW: Cell<HWND> = const { Cell::new(null_mut()) };
    /// Whether it was dark at the last look. `None` before the first.
    static DARK: Cell<Option<bool>> = const { Cell::new(None) };
}

pub struct Config {
    pub pipe: String,
    pub settings_file: PathBuf,
    /// What a mode changed in Windows, kept until it is undone.
    pub undo_file: PathBuf,
    pub install_root: PathBuf,
    pub own_folder: PathBuf,
    pub dwell: Dwell,
}

impl Config {
    pub fn for_user() -> Result<Self, String> {
        let local = std::env::var_os("LOCALAPPDATA").ok_or("LOCALAPPDATA is not set")?;
        // Make the Jarvis file once: on first run this creates it and does
        // the one-time read-only LyfeOS import, the same as the settings screen.
        let settings_file = crate::jarvis_settings_path()?;
        crate::ensure_jarvis_settings(&settings_file)?;
        Ok(Self {
            pipe: default_pipe()?,
            settings_file,
            undo_file: PathBuf::from(&local).join(r"LyfeOS\Session\mode-undo.json"),
            install_root: PathBuf::from(local).join("Programs\\LyfeOS"),
            own_folder: std::env::current_exe()
                .map_err(|error| error.to_string())?
                .parent()
                .ok_or("no program folder")?
                .to_path_buf(),
            dwell: Dwell::default(),
        })
    }
}

/// One Session for each signed-in Windows session.
pub fn default_pipe() -> Result<String, String> {
    Ok(format!(r"\\.\pipe\LyfeOS.Session.{}", own_session()?))
}

fn own_session() -> Result<u32, String> {
    let mut session = 0;
    if unsafe { ProcessIdToSessionId(std::process::id(), &mut session) } == 0 {
        return Err(last_error("could not read the Windows session"));
    }
    Ok(session)
}

fn last_error(what: &str) -> String {
    format!("{what}: {}", std::io::Error::last_os_error())
}

// ---- The side of an app ----

/// Follow Session from this app and be started again after a crash. Works
/// without Session too: it is looked for in the background, once a minute.
/// `on_event` runs on its own thread, after [`crate::gaming`] knows the news.
/// An app uses this or [`listen`], once.
pub fn join(app: &'static str, on_event: impl FnMut(Event) + Send + 'static) {
    stay_connected(Some(app), on_event);
}

/// As [`join`], for an app that should stay closed after a crash. Only the
/// first call in a process does anything.
pub fn listen(on_event: impl FnMut(Event) + Send + 'static) {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| stay_connected(None, on_event));
}

/// Somebody waits for Session, so do not wait up to a minute for the next look.
static LOOK_AGAIN: (Mutex<bool>, Condvar) = (Mutex::new(false), Condvar::new());

/// Looks for Session now, after [`listen`] or [`join`]. For an app that shows
/// whether Session runs.
pub fn look_again() {
    let (asked, news) = &LOOK_AGAIN;
    *asked.lock().unwrap_or_else(PoisonError::into_inner) = true;
    news.notify_one();
}

fn stay_connected(app: Option<&'static str>, mut on_event: impl FnMut(Event) + Send + 'static) {
    let follow = move || {
        let Ok(pipe) = default_pipe() else { return };
        let mut wait = RETRY.0;
        loop {
            if let Ok(events) = watch(&pipe, app) {
                wait = RETRY.0;
                for event in events.chain([Event::Left]) {
                    STATE.heard(&event);
                    performance::STATE.heard(&event);
                    on_event(event);
                }
            }
            let (asked, news) = &LOOK_AGAIN;
            let mut asked = news
                .wait_timeout_while(
                    asked.lock().unwrap_or_else(PoisonError::into_inner),
                    wait,
                    |asked| !*asked,
                )
                .map_or_else(|bad| bad.into_inner().0, |(asked, _)| asked);
            *asked = false;
            wait = (wait * 2).min(RETRY.1);
        }
    };
    // Without a thread the app still works; it only hears nothing.
    let _ = thread::Builder::new().name("session".into()).spawn(follow);
}

/// Events until Session ends, [`Event::Joined`] first.
pub fn watch(pipe: &str, app: Option<&str>) -> Result<impl Iterator<Item = Event>, String> {
    let app = app.map(str::to_owned);
    let (mut reader, reply) = send(pipe, Ask::Watch { app })?;
    match reply {
        Reply::Done => {}
        Reply::Refused { reason } => return Err(reason),
        other => return Err(format!("unexpected answer: {other:?}")),
    }
    let rest = std::iter::from_fn(move || read_line(&mut reader).ok());
    Ok(std::iter::once(Event::Joined).chain(
        rest.filter_map(|line| serde_json::from_str(&line).ok())
            .filter(|event| *event != Event::Unknown),
    ))
}

pub fn ask(pipe: &str, ask: Ask) -> Result<Reply, String> {
    match send(pipe, ask)?.1 {
        Reply::Refused { reason } => Err(reason),
        reply => Ok(reply),
    }
}

/// Whether a game runs or Game mode is on, asked once. For a program that does
/// not follow Session. Without Session nobody knows, so `false`.
pub fn game_runs() -> bool {
    let status = default_pipe().and_then(|pipe| ask(&pipe, Ask::Status));
    matches!(status, Ok(Reply::Status { gaming: true, .. }))
}

fn send(pipe: &str, ask: Ask) -> Result<(BufReader<File>, Reply), String> {
    let mut file = connect(pipe)?;
    let request = Request {
        protocol: PROTOCOL,
        ask,
    };
    write_line(&mut file, &request).map_err(|error| error.to_string())?;
    let mut reader = BufReader::new(file);
    let line = read_line(&mut reader)?;
    let reply = serde_json::from_str(&line).map_err(|error| error.to_string())?;
    Ok((reader, reply))
}

fn connect(pipe: &str) -> Result<File, String> {
    let open = || {
        File::options()
            .read(true)
            .write(true)
            // Whoever owns the pipe may see who we are, not act as us.
            .security_qos_flags(SECURITY_IDENTIFICATION)
            .open(pipe)
    };
    let file = open()
        .or_else(|error| {
            if error.raw_os_error() != Some(ERROR_PIPE_BUSY as i32) {
                return Err(error);
            }
            unsafe { WaitNamedPipeW(win32::wide(pipe).as_ptr(), 2000) };
            open()
        })
        .map_err(|error| format!("Session is not running ({error})"))?;
    // Pipe names are shared by everyone on this PC. Another user could have
    // taken this one first.
    let mut session = 0;
    let known = unsafe { GetNamedPipeServerSessionId(file.as_raw_handle(), &mut session) } != 0;
    if !known || session != own_session()? {
        return Err("another user holds the Session pipe".into());
    }
    Ok(file)
}

fn write_line(file: &mut File, message: &impl serde::Serialize) -> std::io::Result<()> {
    let mut line = serde_json::to_vec(message)?;
    line.push(b'\n');
    file.write_all(&line)
}

fn read_line(reader: &mut impl BufRead) -> Result<String, String> {
    let mut line = String::new();
    reader
        .take(MAX_LINE)
        .read_line(&mut line)
        .map_err(|error| error.to_string())?;
    if line.ends_with('\n') {
        Ok(line)
    } else {
        Err("the connection closed".into())
    }
}

// ---- Session itself ----

struct Session {
    hub: Mutex<Hub>,
    /// Locked before the hub, never after it.
    gaming: Mutex<Gaming>,
    install_root: PathBuf,
    own_folder: PathBuf,
    settings_file: PathBuf,
    undo_file: PathBuf,
    /// The hidden window, as a number so threads can share it.
    window: isize,
}

impl Session {
    fn hub(&self) -> MutexGuard<'_, Hub> {
        self.hub.lock().expect("no panic while holding the hub")
    }

    /// One change at a time, so that the last word to the apps is the right one.
    fn change_gaming<T>(&self, change: impl FnOnce(&mut Gaming) -> T) -> T {
        let mut gaming = self.gaming.lock().expect("no panic while changing it");
        let result = change(&mut gaming);
        self.hub().set_gaming(gaming.is_on());
        result
    }

    /// What the settings say about games and about the mode. Windows itself is
    /// changed on the window's thread, as staying awake belongs to a thread.
    fn read_modes(&self, values: &crate::Values) {
        let mode = Performance::of(values);
        self.change_gaming(|gaming| {
            gaming.set_mode(Mode::of(values));
            gaming.hold(mode == Performance::Gaming);
        });
        if self.hub().set_performance(mode) {
            unsafe { ui::PostMessageW(self.window as HWND, FOLLOW, 0, 0) };
        }
    }

    /// Only on the window's thread.
    fn change_pc(&self, mode: Performance) {
        let awake = if mode == Performance::Ai {
            ES_SYSTEM_REQUIRED
        } else {
            0
        };
        unsafe { SetThreadExecutionState(ES_CONTINUOUS | awake) };
        apply_mode(
            mode,
            &mut Undo::read(&self.undo_file),
            &mut ThisPc,
            |undo| undo.write(&self.undo_file),
        );
    }

    fn look(&self, window: HWND, front_changed: bool) {
        let game = Front::now().is_game();
        let again = self
            .change_gaming(|gaming| gaming.look(game, Instant::now()))
            .or(front_changed.then_some(LATE));
        unsafe {
            match again {
                // The next millisecond, as a timer may be a little early.
                Some(wait) => ui::SetTimer(window, LOOK, wait.as_millis() as u32 + 1, None),
                None => ui::KillTimer(window, LOOK) as usize,
            };
        }
    }
}

/// Follows `appearance.dark_when`. Windows changes only when the evening or the
/// morning begins, so light or dark chosen by hand stays until then.
fn follow_evening(settings_file: &Path) {
    let read = |key: &str| read_settings(Some(settings_file))?.remove(key);
    let word = |key: &str| read(key)?["value"].as_str().map(str::to_owned);
    let number = |key: &str, default| {
        read(key)
            .and_then(|v| v["value"].as_i64())
            .unwrap_or(default)
    };
    let evening = night::Evening {
        when: word(night::DARK_WHEN).unwrap_or_default(),
        from: number(night::DARK_FROM, 20 * 60),
        until: number(night::DARK_UNTIL, 7 * 60),
    };
    let (day_of_year, minute, ahead_of_utc) = win32::wall_clock();
    let now = night::Now {
        day_of_year,
        minute,
        ahead_of_utc,
    };
    let dark = evening.is_dark(now, night::saved_city());
    if DARK.replace(dark) != dark {
        if let Some(dark) = dark.filter(|dark| *dark == win32::apps_use_light_theme()) {
            let _ = win32::set_windows_mode(!dark);
        }
    }
}

/// Run until `stop` or sign-out. Returns at once when Session already runs.
pub fn run(config: &Config) -> Result<(), String> {
    if ask(&config.pipe, Ask::Status).is_ok() {
        return Ok(());
    }
    let security = Security::only_this_user()?;
    // Fails when someone else has the name, rather than sharing it with them.
    let first = new_pipe(&config.pipe, &security, FILE_FLAG_FIRST_PIPE_INSTANCE)?;
    // Windows and monitors in the same pixels. Fails when it is set already.
    unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    // Its title is the pipe, which tells two of them apart in the tests.
    let window = Window::create(&config.pipe)?;
    let session = Arc::new(Session {
        hub: Mutex::default(),
        gaming: Mutex::new(Gaming::new(config.dwell)),
        install_root: config.install_root.clone(),
        own_folder: config.own_folder.clone(),
        settings_file: config.settings_file.clone(),
        undo_file: config.undo_file.clone(),
        window: window.0 as isize,
    });
    watch_settings(config.settings_file.clone(), Arc::clone(&session))?;
    let (name, shared) = (config.pipe.clone(), Arc::clone(&session));
    start_thread("pipe", move || accept(first, &name, &security, &shared))?;

    let hook = unsafe {
        ui::SetWindowLongPtrW(window.0, ui::GWLP_USERDATA, Arc::as_ptr(&session) as isize);
        // Fails only while Windows still starts; then there is no lock news.
        WTSRegisterSessionNotification(window.0, NOTIFY_FOR_THIS_SESSION);
        WINDOW.set(window.0);
        // "Out of context": Windows tells this thread, and puts nothing into
        // any other program.
        SetWinEventHook(
            ui::EVENT_SYSTEM_FOREGROUND,
            ui::EVENT_SYSTEM_FOREGROUND,
            null_mut(),
            Some(front_changed),
            0,
            0,
            ui::WINEVENT_OUTOFCONTEXT,
        )
    };
    // A game may run already.
    session.look(window.0, true);
    follow_evening(&session.settings_file);
    // Also undoes what a Session that crashed left behind.
    let mode = session.hub().performance();
    session.change_pc(mode);
    unsafe { ui::SetTimer(window.0, EVENING, 60_000, None) };
    let result = win32::message_loop();
    unsafe { UnhookWinEvent(hook) };
    // Without Session nobody would undo it later.
    session.change_pc(Performance::Normal);
    // Nothing that stops from here on is a crash.
    session.hub().set_ending(true);
    result
}

fn start_thread(name: &str, work: impl FnOnce() + Send + 'static) -> Result<(), String> {
    thread::Builder::new()
        .name(name.into())
        .spawn(work)
        .map(|_| ())
        .map_err(|error| error.to_string())
}

/// Lets the signed-in user in, and nobody else.
struct Security(*mut c_void);

// Only read after it is made.
unsafe impl Send for Security {}

impl Security {
    fn only_this_user() -> Result<Self, String> {
        unsafe {
            let mut token: HANDLE = null_mut();
            if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
                return Err(last_error("could not read the user"));
            }
            let token = OwnedHandle::from_raw_handle(token);
            // TOKEN_USER and the longest id after it, aligned as it needs.
            let mut user = [0_u64; 16];
            let mut length = 0;
            let mut text: *mut u16 = null_mut();
            if GetTokenInformation(
                token.as_raw_handle(),
                TokenUser,
                user.as_mut_ptr().cast(),
                size_of::<[u64; 16]>() as u32,
                &mut length,
            ) == 0
                || ConvertSidToStringSidW((*user.as_ptr().cast::<TOKEN_USER>()).User.Sid, &mut text)
                    == 0
            {
                return Err(last_error("could not read the user"));
            }
            let end = (0..)
                .find(|at| *text.add(*at) == 0)
                .expect("ends in a zero");
            let sid = String::from_utf16_lossy(std::slice::from_raw_parts(text, end));
            LocalFree(text.cast());

            let mut descriptor = null_mut();
            let rule = win32::wide(&format!("D:P(A;;GA;;;{sid})"));
            if ConvertStringSecurityDescriptorToSecurityDescriptorW(
                rule.as_ptr(),
                SDDL_REVISION_1,
                &mut descriptor,
                null_mut(),
            ) == 0
            {
                return Err(last_error("could not protect the pipe"));
            }
            Ok(Self(descriptor))
        }
    }
}

impl Drop for Security {
    fn drop(&mut self) {
        unsafe { LocalFree(self.0) };
    }
}

fn new_pipe(name: &str, security: &Security, flags: u32) -> Result<File, String> {
    let attributes = SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: security.0,
        bInheritHandle: 0,
    };
    let handle = unsafe {
        CreateNamedPipeW(
            win32::wide(name).as_ptr(),
            PIPE_ACCESS_DUPLEX | flags,
            PIPE_TYPE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
            MOST_CONNECTIONS,
            4096,
            4096,
            0,
            &attributes,
        )
    };
    if handle == INVALID_HANDLE_VALUE {
        return Err(last_error("could not open the Session pipe"));
    }
    Ok(unsafe { File::from_raw_handle(handle) })
}

fn accept(mut pipe: File, name: &str, security: &Security, session: &Arc<Session>) {
    loop {
        let connected = unsafe {
            ConnectNamedPipe(pipe.as_raw_handle(), null_mut()) != 0
                || GetLastError() == ERROR_PIPE_CONNECTED
        };
        // The next one first, so the name never disappears in between.
        let next = loop {
            match new_pipe(name, security, 0) {
                Ok(next) => break next,
                // Every place is taken.
                Err(_) => thread::sleep(Duration::from_secs(1)),
            }
        };
        let client = std::mem::replace(&mut pipe, next);
        if connected {
            let session = Arc::clone(session);
            // A failed write only means that the program has gone.
            let _ = start_thread("client", move || {
                let _ = serve(client, &session);
            });
        }
    }
}

fn serve(mut pipe: File, session: &Arc<Session>) -> Result<(), String> {
    let line = read_line(&mut BufReader::new(&pipe))?;
    let mut answer =
        |reply: Reply| write_line(&mut pipe, &reply).map_err(|error| error.to_string());
    let refuse = |reason: &str| Reply::Refused {
        reason: reason.into(),
    };
    let ask = match serde_json::from_str::<Request>(&line) {
        Ok(request) if request.protocol == PROTOCOL => request.ask,
        Ok(_) => return answer(refuse("this Session speaks another version")),
        Err(_) => return answer(refuse("not a request")),
    };
    match ask {
        Ask::Status => {
            let hub = session.hub();
            let status = Reply::Status {
                running: hub.running(),
                stopped: hub.stopped(),
                gaming: hub.is_gaming(),
                performance: hub.performance(),
            };
            drop(hub);
            answer(status)
        }
        Ask::Stop => {
            answer(Reply::Done)?;
            unsafe { ui::PostMessageW(session.window as HWND, ui::WM_CLOSE, 0, 0) };
            Ok(())
        }
        Ask::Watch { app } => {
            if app.as_deref().is_some_and(|app| !valid_app(app)) {
                return answer(refuse("not an app id"));
            }
            let mut pid = 0;
            // While the pipe is open the process is there, so its id is its own.
            let process = unsafe {
                GetNamedPipeClientProcessId(pipe.as_raw_handle(), &mut pid);
                OpenProcess(
                    PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION,
                    0,
                    pid,
                )
            };
            if process.is_null() {
                return Err(last_error("could not follow the process"));
            }
            let process = unsafe { OwnedHandle::from_raw_handle(process) };
            // Before the answer: whoever reads its state once it has that misses nothing.
            let (events, new) = session.hub().join(pid, app);
            if new {
                let session = Arc::clone(session);
                start_thread("process", move || follow(&process, pid, &session))?;
            }
            write_line(&mut pipe, &Reply::Done).map_err(|error| error.to_string())?;
            forward(pipe, &events);
            Ok(())
        }
    }
}

fn forward(mut pipe: File, events: &Receiver<String>) {
    for mut line in events {
        line.push('\n');
        if pipe.write_all(line.as_bytes()).is_err() {
            return;
        }
    }
}

/// Wait for the process to end, and start its app again if it crashed.
fn follow(process: &OwnedHandle, pid: u32, session: &Session) {
    let mut code = 0;
    unsafe {
        WaitForSingleObject(process.as_raw_handle(), INFINITE);
        GetExitCodeProcess(process.as_raw_handle(), &mut code);
    }
    let app = |hub: &Hub| hub.running().into_iter().find(|app| app.pid == pid);
    let (app, next) = {
        let mut hub = session.hub();
        (app(&hub), hub.ended(pid, code, Instant::now()))
    };
    let (Some(app), Next::StartAfter(delay)) = (app, next) else {
        return;
    };
    thread::sleep(delay);
    let signing_out = unsafe { ui::GetSystemMetrics(ui::SM_SHUTTINGDOWN) } != 0;
    if signing_out || !session.hub().wants(&app.app) {
        return;
    }
    // Looked up now: the app may have been updated or removed since.
    if let Some(exe) = find_app(&session.install_root, &session.own_folder, &app.app) {
        let folder = exe.parent().unwrap_or(&session.own_folder);
        // Gone or blocked: there is nobody to tell, and `status` shows it is not running.
        let _ = Command::new(&exe)
            .current_dir(folder)
            .creation_flags(CREATE_NO_WINDOW)
            .spawn();
    }
}

fn watch_settings(file: PathBuf, session: Arc<Session>) -> Result<(), String> {
    let folder = file.parent().ok_or("no settings folder")?.to_path_buf();
    std::fs::create_dir_all(&folder).map_err(|error| error.to_string())?;
    let mut news = Some(FolderNews::of(&folder).ok_or("could not watch the settings")?);
    let mut values = read_settings(Some(&file)).unwrap_or_default();
    session.read_modes(&values);
    start_thread("settings", move || loop {
        if !news.as_mut().is_some_and(FolderNews::wait) {
            // Somebody deleted the folder. It is not ours to bring back.
            drop(news.take());
            thread::sleep(RETRY.1);
            news = FolderNews::of(&folder);
        }
        // One save is several changes: a new file, its content, its name.
        thread::sleep(Duration::from_millis(100));
        let Some(now) = read_settings(Some(&file)) else {
            continue;
        };
        let keys = changed_keys(&values, &now);
        values = now;
        session.read_modes(&values);
        if keys.is_empty() {
            continue;
        }
        if keys.iter().any(|key| key == settings::THEME_SETTING) {
            win32::tell_apps_theme_changed();
        }
        session.hub().publish(&Event::SettingsChanged { keys });
    })
}

struct FolderNews(HANDLE);

// Used by one thread at a time.
unsafe impl Send for FolderNews {}

impl FolderNews {
    fn of(folder: &Path) -> Option<Self> {
        let news = unsafe {
            FindFirstChangeNotificationW(
                win32::wide(&folder.to_string_lossy()).as_ptr(),
                0,
                FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_LAST_WRITE,
            )
        };
        (news != INVALID_HANDLE_VALUE).then_some(Self(news))
    }

    /// `false` when nothing more will come. Listens again before it returns, so
    /// a save while the last one is read is heard too.
    fn wait(&mut self) -> bool {
        unsafe {
            WaitForSingleObject(self.0, INFINITE) == WAIT_OBJECT_0
                && FindNextChangeNotification(self.0) != 0
        }
    }
}

impl Drop for FolderNews {
    fn drop(&mut self) {
        unsafe { FindCloseChangeNotification(self.0) };
    }
}

/// Hidden, but a real top-level window: message-only windows hear nothing about
/// displays, power or signing out.
struct Window(HWND);

impl Window {
    fn create(title: &str) -> Result<Self, String> {
        let class = win32::wide(CLASS);
        unsafe {
            let window_class = ui::WNDCLASSEXW {
                cbSize: size_of::<ui::WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(window_proc),
                lpszClassName: class.as_ptr(),
                ..zeroed()
            };
            // Fails when it is registered already, which creating it then shows.
            ui::RegisterClassExW(&window_class);
            let hwnd = ui::CreateWindowExW(
                ui::WS_EX_TOOLWINDOW,
                class.as_ptr(),
                win32::wide(title).as_ptr(),
                ui::WS_POPUP,
                0,
                0,
                0,
                0,
                null_mut(),
                null_mut(),
                null_mut(),
                null(),
            );
            if hwnd.is_null() {
                return Err(last_error("could not create the Session window"));
            }
            Ok(Self(hwnd))
        }
    }
}

/// Windows' own two switches that a mode may turn. Both belong to this user.
struct ThisPc;

impl Pc for ThisPc {
    fn animations(&self) -> bool {
        !motion::reduced_motion()
    }

    /// Not saved in the user's profile, so a new sign-in has them back anyway.
    fn set_animations(&mut self, on: bool) {
        let on = usize::from(on) as *mut c_void;
        unsafe { ui::SystemParametersInfoW(ui::SPI_SETCLIENTAREAANIMATION, 0, on, 0) };
        win32::tell_settings_changed("");
    }

    fn plan(&self) -> Option<u128> {
        let mut active: *mut GUID = null_mut();
        unsafe {
            if PowerGetActiveScheme(null_mut(), &mut active) != 0 || active.is_null() {
                return None;
            }
            let plan = *active;
            LocalFree(active.cast());
            Some(number(&plan))
        }
    }

    fn set_plan(&mut self, plan: u128) {
        // Fails on a PC without this plan, such as many laptops. The mode does
        // its other work there.
        unsafe { PowerSetActiveScheme(null_mut(), &GUID::from_u128(plan)) };
    }

    fn saver_plan(&self) -> u128 {
        number(&GUID_MAX_POWER_SAVINGS)
    }
}

fn number(id: &GUID) -> u128 {
    let end = u64::from_be_bytes(id.data4);
    (u128::from(id.data1) << 96)
        | (u128::from(id.data2) << 80)
        | (u128::from(id.data3) << 64)
        | u128::from(end)
}

fn on_battery() -> bool {
    let mut power: SYSTEM_POWER_STATUS = unsafe { zeroed() };
    // 1 is mains, 255 is unknown, and a PC without a battery says 1.
    unsafe { GetSystemPowerStatus(&mut power) != 0 && power.ACLineStatus == 0 }
}

unsafe extern "system" fn front_changed(
    _: HWINEVENTHOOK,
    _: u32,
    _: HWND,
    _: i32,
    _: i32,
    _: u32,
    _: u32,
) {
    let window = WINDOW.get();
    let session = ui::GetWindowLongPtrW(window, ui::GWLP_USERDATA) as *const Session;
    if let Some(session) = session.as_ref() {
        session.look(window, true);
    }
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    message: u32,
    wparam: usize,
    lparam: isize,
) -> isize {
    let Some(session) = (ui::GetWindowLongPtrW(hwnd, ui::GWLP_USERDATA) as *const Session).as_ref()
    else {
        return ui::DefWindowProcW(hwnd, message, wparam, lparam);
    };
    let event = match message {
        // Going full screen often changes the resolution.
        ui::WM_DISPLAYCHANGE => {
            session.look(hwnd, true);
            Event::DisplayChanged
        }
        FOLLOW => {
            let mode = session.hub().performance();
            session.change_pc(mode);
            return 0;
        }
        ui::WM_TIMER if wparam == LOOK => {
            session.look(hwnd, false);
            return 0;
        }
        ui::WM_TIMER if wparam == EVENING => {
            // Every window repaints when it turns dark, so a game goes first.
            if !session.change_gaming(|gaming| gaming.is_on()) {
                follow_evening(&session.settings_file);
            }
            return 0;
        }
        ui::WM_POWERBROADCAST => match wparam as u32 {
            ui::PBT_APMSUSPEND => Event::Suspending,
            ui::PBT_APMRESUMEAUTOMATIC => Event::Resumed,
            ui::PBT_APMPOWERSTATUSCHANGE => Event::PowerChanged {
                on_battery: on_battery(),
            },
            _ => return 1,
        },
        ui::WM_WTSSESSION_CHANGE => match wparam as u32 {
            ui::WTS_SESSION_LOCK => Event::Locked,
            ui::WTS_SESSION_UNLOCK => Event::Unlocked,
            _ => return 0,
        },
        // Apps end one after the other at sign-out. None of that is a crash.
        ui::WM_QUERYENDSESSION => {
            session.hub().set_ending(true);
            return 1;
        }
        ui::WM_ENDSESSION => {
            session.hub().set_ending(wparam != 0);
            if wparam != 0 {
                session.change_pc(Performance::Normal);
            }
            return 0;
        }
        ui::WM_DESTROY => {
            WTSUnRegisterSessionNotification(hwnd);
            ui::SetWindowLongPtrW(hwnd, ui::GWLP_USERDATA, 0);
            ui::PostQuitMessage(0);
            return 0;
        }
        _ => return ui::DefWindowProcW(hwnd, message, wparam, lparam),
    };
    session.hub().publish(&event);
    isize::from(message == ui::WM_POWERBROADCAST)
}
