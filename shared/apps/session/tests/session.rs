//! The real pipe, window, settings file and processes. Needs Windows (or Wine);
//! uses its own pipe, so it never touches a Session that is in use.
#![cfg(windows)]
#![allow(unsafe_code)]

use design_tokens::ui::win32::wide;
use session_core::{
    ask, run, watch, Ask, Config, Dwell, Event, Performance, Reply, Running, Stopped,
};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use std::sync::mpsc::{channel, Receiver};
use std::thread::{sleep, spawn, JoinHandle};
use std::time::{Duration, Instant};
use windows_sys::Win32::UI::Accessibility::NotifyWinEvent;
use windows_sys::Win32::UI::WindowsAndMessaging as ui;

struct Test {
    /// Stays behind: Session still watches it, and Wine then never deletes it.
    folder: PathBuf,
    pipe: String,
    session: Option<JoinHandle<Result<(), String>>>,
}

impl Test {
    fn start(name: &str) -> Self {
        // Not from the fake game of the test beside this one.
        let never = Duration::from_secs(3600);
        let (enter, leave) = (never, never);
        Self::start_with(name, Dwell { enter, leave })
    }

    fn start_with(name: &str, dwell: Dwell) -> Self {
        let folder = tempfile::tempdir().unwrap().keep();
        let pipe = format!(
            r"\\.\pipe\LyfeOS.Session.test.{name}.{}",
            std::process::id()
        );
        let config = Config {
            dwell,
            ..config(&folder, &pipe)
        };
        let session = Some(spawn(move || run(&config)));
        let mut test = Self {
            folder,
            pipe,
            session,
        };
        until("Session answers", || {
            let ended = test.session.as_ref().unwrap().is_finished();
            ended || ask(&test.pipe, Ask::Status).is_ok()
        });
        if test.session.as_ref().unwrap().is_finished() {
            panic!("{:?}", test.session.take().unwrap().join());
        }
        test
    }

    fn events(&self) -> Receiver<Event> {
        let events = watch(&self.pipe, None).unwrap();
        let (sender, receiver) = channel();
        spawn(move || events.for_each(|event| drop(sender.send(event))));
        assert_eq!(next(&receiver), Event::Joined);
        receiver
    }

    fn window(&self) -> *mut std::ffi::c_void {
        let (class, title) = (wide("LyfeOS.Session.Window"), wide(&self.pipe));
        let window = unsafe { ui::FindWindowW(class.as_ptr(), title.as_ptr()) };
        assert!(!window.is_null());
        window
    }

    /// The next event, while Session hears again and again that another window
    /// came to the front. Wine 9 does not say so by itself, Windows does.
    fn news(&self, events: &Receiver<Event>) -> Event {
        let (window, start) = (self.window(), Instant::now());
        while start.elapsed() < Duration::from_secs(20) {
            unsafe { NotifyWinEvent(ui::EVENT_SYSTEM_FOREGROUND, window, ui::OBJID_WINDOW, 0) };
            if let Ok(event) = events.recv_timeout(Duration::from_millis(100)) {
                return event;
            }
        }
        panic!("no news");
    }

    fn save(&self, values: &str) {
        // Session reads the Jarvis settings file, where the values Echo,
        // Session and the other shared apps still read live in `legacy_lyfeos`.
        // It writes a new file that then takes the old one's name.
        let path = self.folder.join("Settings/config.json");
        let new = path.with_extension("new");
        let text = format!(r#"{{"version":1,"legacy_lyfeos":{values}}}"#);
        std::fs::write(&new, text).unwrap();
        std::fs::rename(new, path).unwrap();
    }

    fn stop(mut self) {
        assert_eq!(ask(&self.pipe, Ask::Stop).unwrap(), Reply::Done);
        self.session.take().unwrap().join().unwrap().unwrap();
    }
}

fn config(folder: &Path, pipe: &str) -> Config {
    Config {
        pipe: pipe.into(),
        settings_file: folder.join("Settings/config.json"),
        undo_file: folder.join("Session/mode-undo.json"),
        install_root: folder.join("Programs"),
        own_folder: folder.to_path_buf(),
        dwell: Dwell::default(),
    }
}

fn example(name: &str) -> PathBuf {
    let test = std::env::current_exe().unwrap();
    // How deep Cargo puts a test depends on its version.
    let found = test
        .ancestors()
        .map(|folder| folder.join(format!("examples/{name}.exe")))
        .find(|file| file.exists());
    found.expect("built with the tests")
}

fn next(events: &Receiver<Event>) -> Event {
    events.recv_timeout(Duration::from_secs(20)).unwrap()
}

fn until(what: &str, done: impl Fn() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(start.elapsed() < Duration::from_secs(20), "{what}");
        sleep(Duration::from_millis(20));
    }
}

#[test]
fn a_saved_setting_reaches_every_listener() {
    let test = Test::start("settings");
    let (first, second) = (test.events(), test.events());
    let changed = |keys: &[&str]| Event::SettingsChanged {
        keys: keys.iter().map(|key| key.to_string()).collect(),
    };

    test.save(r#"{"clipboard.hotkey":"Ctrl+Alt+B"}"#);
    assert_eq!(next(&first), changed(&["clipboard.hotkey"]));
    assert_eq!(next(&second), changed(&["clipboard.hotkey"]));

    // Saved without a change, then with one: only the second is news.
    test.save(r#"{"clipboard.hotkey":"Ctrl+Alt+B"}"#);
    sleep(Duration::from_millis(400));
    test.save(r#"{"clipboard.hotkey":"Ctrl+Alt+B","other.app":1}"#);
    assert_eq!(next(&first), changed(&["other.app"]));
    test.stop();
}

#[test]
fn a_new_theme_makes_open_lyfeos_windows_repaint() {
    let test = Test::start("theme");
    let events = test.events();
    unsafe extern "system" fn proc(
        hwnd: *mut std::ffi::c_void,
        message: u32,
        wparam: usize,
        lparam: isize,
    ) -> isize {
        if message == ui::WM_SETTINGCHANGE {
            ui::PostQuitMessage(0);
        }
        ui::DefWindowProcW(hwnd, message, wparam, lparam)
    }
    let class = wide("LyfeOS.Test.Window");
    unsafe {
        let window_class = ui::WNDCLASSW {
            lpfnWndProc: Some(proc),
            lpszClassName: class.as_ptr(),
            ..std::mem::zeroed()
        };
        assert_ne!(ui::RegisterClassW(&window_class), 0);
        let window = ui::CreateWindowExW(
            0,
            class.as_ptr(),
            class.as_ptr(),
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
        assert!(!window.is_null());
        // Ends the wait below when nothing comes.
        ui::SetTimer(window, 1, 20_000, None);
        test.save(r#"{"appearance.theme":"dark"}"#);
        let mut message = std::mem::zeroed();
        while ui::GetMessageW(&mut message, null_mut(), 0, 0) > 0 {
            assert_ne!(message.message, ui::WM_TIMER, "the window was not told");
            ui::DispatchMessageW(&message);
        }
    }
    let keys = vec!["appearance.theme".to_owned()];
    assert_eq!(next(&events), Event::SettingsChanged { keys });
    test.stop();
}

#[test]
fn a_crashed_app_comes_back_and_one_that_exits_does_not() {
    let test = Test::start("crash");
    let events = test.events();
    let folder = &test.folder;
    let probe = folder.join("probe.exe");
    std::fs::copy(example("probe"), &probe).unwrap();
    std::fs::write(folder.join("pipe.txt"), &test.pipe).unwrap();

    let mut first = std::process::Command::new(&probe).spawn().unwrap();
    let started = |event| match event {
        Event::AppStarted(Running { app, pid }) if app == "probe" => pid,
        other => panic!("{other:?}"),
    };
    let stopped = |code, restarting| {
        Event::AppStopped(Stopped {
            app: "probe".into(),
            code,
            restarting,
        })
    };
    assert_eq!(started(next(&events)), first.id());
    assert_eq!(next(&events), stopped(7, true));
    first.wait().unwrap();
    let second = started(next(&events));
    assert_ne!(second, first.id());
    match ask(&test.pipe, Ask::Status).unwrap() {
        Reply::Status {
            running, stopped, ..
        } => {
            assert_eq!(running.len(), 1);
            assert_eq!(running[0].pid, second);
            assert_eq!(stopped.len(), 1);
        }
        other => panic!("{other:?}"),
    }

    std::fs::write(folder.join("leave"), "").unwrap();
    assert_eq!(next(&events), stopped(0, false));
    sleep(Duration::from_millis(1500));
    let runs = std::fs::read_to_string(folder.join("runs.txt")).unwrap();
    assert_eq!(runs.lines().count(), 2);
    std::fs::remove_file(probe).unwrap();
    test.stop();
}

#[test]
fn what_windows_says_becomes_an_event() {
    let test = Test::start("windows");
    let events = test.events();
    let window = test.window();
    let send = |message, wparam| unsafe { ui::SendMessageW(window, message, wparam, 0) };
    send(ui::WM_DISPLAYCHANGE, 32);
    send(ui::WM_POWERBROADCAST, ui::PBT_APMSUSPEND as usize);
    send(ui::WM_POWERBROADCAST, ui::PBT_APMRESUMEAUTOMATIC as usize);
    send(ui::WM_WTSSESSION_CHANGE, ui::WTS_SESSION_LOCK as usize);
    send(ui::WM_WTSSESSION_CHANGE, ui::WTS_SESSION_UNLOCK as usize);
    send(ui::WM_POWERBROADCAST, ui::PBT_APMPOWERSTATUSCHANGE as usize);
    for event in [
        Event::DisplayChanged,
        Event::Suspending,
        Event::Resumed,
        Event::Locked,
        Event::Unlocked,
    ] {
        assert_eq!(next(&events), event);
    }
    assert!(matches!(next(&events), Event::PowerChanged { .. }));
    test.stop();
}

#[test]
fn a_second_session_leaves_and_bad_requests_are_refused() {
    let test = Test::start("single");
    run(&config(&test.folder, &test.pipe)).unwrap();

    for (line, reason) in [
        ("hello\n", "not a request"),
        ("{\"protocol\":99,\"ask\":\"stop\"}\n", "another version"),
        (
            "{\"protocol\":1,\"ask\":\"watch\",\"app\":\"..\\\\evil\"}\n",
            "not an app id",
        ),
    ] {
        let mut pipe = std::fs::File::options()
            .read(true)
            .write(true)
            .open(&test.pipe)
            .unwrap();
        pipe.write_all(line.as_bytes()).unwrap();
        let mut answer = String::new();
        // Ends in an error, not in nothing, when the other side has closed.
        let _ = pipe.read_to_string(&mut answer);
        assert!(answer.contains(reason), "{line}: {answer}");
    }
    // Still there after all that.
    assert!(ask(&test.pipe, Ask::Status).is_ok());
    test.stop();
}

#[test]
fn a_full_screen_game_and_the_switch_reach_every_app() {
    let (enter, leave) = (Duration::from_millis(300), Duration::from_millis(600));
    let test = Test::start_with("gaming", Dwell { enter, leave });
    let events = test.events();
    let folder = test.folder.join("steamapps/common/fake");
    std::fs::create_dir_all(&folder).unwrap();
    let game = folder.join("game.exe");
    std::fs::copy(example("fake_game"), &game).unwrap();
    let mut running = std::process::Command::new(&game).spawn().unwrap();
    assert_eq!(test.news(&events), Event::Gaming { on: true });
    // Said to an app that starts during the game, and in the status.
    let late = test.events();
    assert_eq!(next(&late), Event::Gaming { on: true });
    let status = ask(&test.pipe, Ask::Status).unwrap();
    assert!(matches!(status, Reply::Status { gaming: true, .. }));

    std::fs::write(folder.join("leave"), "").unwrap();
    running.wait().unwrap();
    assert_eq!(test.news(&events), Event::Gaming { on: false });

    test.save(r#"{"gaming.mode":"on"}"#);
    let gaming = std::iter::repeat_with(|| next(&events))
        .find(|event| matches!(event, Event::Gaming { .. }));
    assert_eq!(gaming, Some(Event::Gaming { on: true }));
    test.stop();
}

/// "AI" and "Gaming" leave Windows' own settings alone, so this is safe on a
/// PC that is in use.
#[test]
fn a_performance_mode_reaches_every_app() {
    let test = Test::start("performance");
    let events = test.events();
    let hears = |wanted: Event| {
        let mut news = std::iter::repeat_with(|| next(&events));
        assert!(news.any(|event| event == wanted));
    };
    let ai = Event::Performance {
        mode: Performance::Ai,
    };
    test.save(r#"{"performance.mode":"ai"}"#);
    hears(ai.clone());
    assert_eq!(next(&test.events()), ai);
    let status = ask(&test.pipe, Ask::Status).unwrap();
    let mode = Performance::Ai;
    assert!(matches!(status, Reply::Status { performance, .. } if performance == mode));

    test.save(r#"{"performance.mode":"gaming"}"#);
    hears(Event::Gaming { on: true });
    test.save("{}");
    hears(Event::Gaming { on: false });
    test.stop();
}
