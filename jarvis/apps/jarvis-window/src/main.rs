#![cfg_attr(windows, windows_subsystem = "windows")]
//! Native window for the Jarvis settings page, with a Windows tray icon.
//!
//! The window is a tao window with a wry webview (WebView2 on Windows,
//! WebKitGTK on Linux) that loads the existing page from the loopback server.
//! The server is bound before the webview loads, so the page never races the
//! server. Missing page script files are shown by the page's own fallback.
//!
//! On Windows the tray icon has Open settings, Start engine, Stop engine,
//! Unload model and Quit, and shows the chosen pixel pet (or the Jarvis logo
//! when the pet is off). Closing the window hides it to the tray; Quit stops
//! any running engine before the process exits. Linux has no tray here, so
//! closing the window stops running engines and exits; pet settings are still
//! saved for the wake pill host on Linux.

use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;
#[cfg(windows)]
use std::time::Instant;

use jarvis_settings::app::{self, Args};
use jarvis_settings::server::{self, AppState};
use jarvis_settings::settings::PetConfig;
use tao::dpi::LogicalSize;
use tao::event::{Event, StartCause, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder};
#[cfg(windows)]
use tao::event_loop::EventLoopProxy;
use tao::window::{Icon as WindowIcon, Window, WindowBuilder};
use wry::{NewWindowResponse, WebView, WebViewBuilder};

const MENU_OPEN_SETTINGS: &str = "open-settings";
const MENU_START_ENGINE: &str = "start-engine";
const MENU_STOP_ENGINE: &str = "stop-engine";
const MENU_UNLOAD_MODEL: &str = "unload-model";
const MENU_QUIT: &str = "quit";
/// Idle time before the tray pet sleeps (eyes closed), matching the pill.
#[cfg_attr(not(windows), allow(dead_code))]
const TRAY_SLEEP_AFTER: Duration = Duration::from_secs(15);

#[cfg_attr(not(windows), allow(dead_code))]
const MENU_ITEMS: [(&str, &str); 5] = [
    (MENU_OPEN_SETTINGS, "Open settings"),
    (MENU_START_ENGINE, "Start engine"),
    (MENU_STOP_ENGINE, "Stop engine"),
    (MENU_UNLOAD_MODEL, "Unload model"),
    (MENU_QUIT, "Quit"),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TrayAction {
    OpenSettings,
    StartEngine,
    StopEngine,
    UnloadModel,
    Quit,
}

fn tray_action(id: &str) -> Option<TrayAction> {
    match id {
        MENU_OPEN_SETTINGS => Some(TrayAction::OpenSettings),
        MENU_START_ENGINE => Some(TrayAction::StartEngine),
        MENU_STOP_ENGINE => Some(TrayAction::StopEngine),
        MENU_UNLOAD_MODEL => Some(TrayAction::UnloadModel),
        MENU_QUIT => Some(TrayAction::Quit),
        _ => None,
    }
}

#[derive(Debug)]
enum UserEvent {
    Focus,
    /// Saved settings changed; the tray icon follows the chosen pet.
    SettingsChanged,
    #[cfg_attr(not(windows), allow(dead_code))]
    TrayMenu(String),
    TrayActionDone(Result<String, String>),
    /// Periodic check: the tray pet sleeps after a while with no activity.
    SleepCheck,
}

fn main() -> ExitCode {
    let args = match app::parse_args(std::env::args()) {
        Ok(args) => args,
        Err(error) => {
            eprintln!("jarvis-settings-window: {error}");
            return ExitCode::from(2);
        }
    };
    match run(args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("jarvis-settings-window: {error}");
            app::show_startup_error_page(&error);
            ExitCode::from(1)
        }
    }
}

fn run(args: Args) -> Result<(), String> {
    if args.open_browser {
        let paths = app::paths_for(&args)?;
        let state = AppState::new(paths)?;
        return app::serve_in_browser(state, &args.host, args.port, true);
    }
    if let Some(existing) = app::find_existing(&args.host, args.port) {
        if !existing.window_focused {
            #[cfg(target_os = "linux")]
            return attach_window(&existing.base_url);
            #[cfg(not(target_os = "linux"))]
            {
                app::open_browser(&existing.base_url);
                std::thread::sleep(Duration::from_millis(150));
            }
        }
        return Ok(());
    }

    let event_loop = EventLoopBuilder::<UserEvent>::with_user_event().build();
    let proxy = event_loop.create_proxy();

    let paths = app::paths_for(&args)?;
    // AppState::new loads the settings file once before the address is used, so
    // first-run setup is offered and a broken/read-only file has its real state.
    let state = AppState::new(paths)?;
    let focus_proxy = proxy.clone();
    state.set_focus_handler(Some(Box::new(move || {
        let _ = focus_proxy.send_event(UserEvent::Focus);
    })));
    let settings_proxy = proxy.clone();
    state.set_settings_changed_handler(Some(Box::new(move || {
        let _ = settings_proxy.send_event(UserEvent::SettingsChanged);
    })));
    let (_base, addr) = match server::start_server(Arc::clone(&state), &args.host, args.port) {
        Ok(started) => started,
        Err(error) => {
            // Another launch can win the port between find_existing and bind.
            let busy = error.to_ascii_lowercase();
            if busy.contains("in use") || busy.contains("os error 98") || busy.contains("os error 10048") {
                if let Some(existing) = app::wait_for_existing(&args.host, args.port, 30) {
                    if !existing.window_focused {
                        app::open_browser(&existing.base_url);
                        std::thread::sleep(Duration::from_millis(150));
                    }
                    return Ok(());
                }
            }
            return Err(error);
        }
    };
    let url = format!("http://{}:{}/", app::client_host(&args.host), addr.port());
    #[cfg(unix)]
    {
        let state = Arc::clone(&state);
        app::stop_on_signal(move || state.stop_for_quit());
    }

    let window = match window_builder().build(&event_loop) {
        Ok(window) => window,
        Err(error) => {
            log_problem(
                &state,
                &format!(
                    "could not create the window ({error}); opening the settings page in your browser instead."
                ),
            );
            return fallback_to_browser(&url, &state);
        }
    };

    let webview = build_webview(&url, &window);
    let webview = match webview {
        Ok(webview) => webview,
        Err(error) => {
            log_problem(
                &state,
                &format!(
                    "the webview could not start ({error}); opening the settings page in your browser instead."
                ),
            );
            window.set_visible(false);
            drop(window);
            return fallback_to_browser(&url, &state);
        }
    };

    let host = args.host.clone();
    let port = addr.port();
    #[cfg(windows)]
    let mut tray: Option<TrayHandle> = None;
    #[cfg(windows)]
    let mut tray_available = false;
    #[cfg(windows)]
    let mut quitting = false;
    #[cfg(windows)]
    let mut tray_awake_at = Instant::now();
    #[cfg(windows)]
    let mut tray_sleeping = false;
    #[cfg(windows)]
    {
        let sleep_proxy = proxy.clone();
        std::thread::spawn(move || loop {
            std::thread::sleep(Duration::from_secs(2));
            if sleep_proxy.send_event(UserEvent::SleepCheck).is_err() {
                break;
            }
        });
    }

    event_loop.run(move |event, _, control_flow| {
        *control_flow = ControlFlow::Wait;
        match event {
            Event::NewEvents(StartCause::Init) => {
                window.set_visible(true);
                window.set_focus();
                #[cfg(windows)]
                {
                    match create_tray(proxy.clone(), &state.pet_settings(), false) {
                        Ok(handle) => {
                            tray = Some(handle);
                            tray_available = true;
                        }
                        Err(error) => {
                            log_problem(&state, &format!("tray icon unavailable: {error}"));
                        }
                    }
                }
                #[cfg(not(windows))]
                {
                    let _ = &proxy;
                }
            }
            Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                ..
            } => {
                let hide_to_tray = {
                    #[cfg(windows)]
                    {
                        tray_available && !quitting
                    }
                    #[cfg(not(windows))]
                    {
                        false
                    }
                };
                if hide_to_tray {
                    // Keep the server and tray alive; Open settings brings the
                    // window back. Quit from the tray exits and stops engines.
                    window.set_visible(false);
                } else {
                    state.stop_for_quit();
                    #[cfg(windows)]
                    {
                        tray = None;
                    }
                    *control_flow = ControlFlow::Exit;
                }
            }
            Event::UserEvent(UserEvent::Focus) => focus_window(&window),
            Event::UserEvent(UserEvent::SettingsChanged) => {
                #[cfg(windows)]
                {
                    tray_awake_at = Instant::now();
                    tray_sleeping = false;
                    if let Some(handle) = tray.as_ref() {
                        refresh_tray_icon(handle, &state.pet_settings(), false);
                    }
                }
                #[cfg(not(windows))]
                {
                    let _ = &state;
                }
            }
            Event::UserEvent(UserEvent::SleepCheck) => {
                #[cfg(windows)]
                {
                    let pet = state.pet_settings();
                    let asleep = pet.enabled
                        && pet.reactions
                        && pet.pet != "none"
                        && tray_awake_at.elapsed() >= TRAY_SLEEP_AFTER;
                    if asleep != tray_sleeping {
                        tray_sleeping = asleep;
                        if let Some(handle) = tray.as_ref() {
                            refresh_tray_icon(handle, &pet, asleep);
                        }
                    }
                }
                #[cfg(not(windows))]
                {
                    let _ = &state;
                }
            }
            Event::UserEvent(UserEvent::TrayMenu(id)) => match tray_action(&id) {
                Some(TrayAction::OpenSettings) => {
                    focus_window(&window);
                    #[cfg(windows)]
                    {
                        tray_awake_at = Instant::now();
                        if tray_sleeping {
                            tray_sleeping = false;
                            if let Some(handle) = tray.as_ref() {
                                refresh_tray_icon(handle, &state.pet_settings(), false);
                            }
                        }
                    }
                }
                Some(TrayAction::Quit) => {
                    // Stop Echo's screen task and every running managed engine
                    // before exiting, so nothing keeps going after Jarvis.
                    state.stop_for_quit();
                    #[cfg(windows)]
                    {
                        quitting = true;
                        tray = None;
                    }
                    *control_flow = ControlFlow::Exit;
                }
                Some(action @ (TrayAction::StartEngine
                | TrayAction::StopEngine
                | TrayAction::UnloadModel)) => {
                    let host = host.clone();
                    let proxy = proxy.clone();
                    std::thread::spawn(move || {
                        let result = run_tray_action(&host, port, action);
                        let _ = proxy.send_event(UserEvent::TrayActionDone(result));
                    });
                }
                _ => {}
            },
            Event::UserEvent(UserEvent::TrayActionDone(result)) => match result {
                Ok(message) => {
                    #[cfg(windows)]
                    {
                        tray_awake_at = Instant::now();
                        if tray_sleeping {
                            tray_sleeping = false;
                            if let Some(handle) = tray.as_ref() {
                                refresh_tray_icon(handle, &state.pet_settings(), false);
                            }
                        }
                    }
                    let script = format!(
                        "window.jarvisShowBanner && window.jarvisShowBanner({}, false);",
                        serde_json::to_string(&message).unwrap_or_else(|_| "\"\"".to_string())
                    );
                    let _ = webview.evaluate_script(&script);
                }
                Err(error) => {
                    focus_window(&window);
                    let script = format!(
                        "window.jarvisShowBanner && window.jarvisShowBanner({}, true);",
                        serde_json::to_string(&error).unwrap_or_else(|_| "\"\"".to_string())
                    );
                    let _ = webview.evaluate_script(&script);
                }
            },
            _ => {}
        }
    });
}

fn window_builder() -> WindowBuilder {
    WindowBuilder::new()
        .with_title("Jarvis Settings")
        .with_inner_size(LogicalSize::new(1180.0, 820.0))
        .with_min_inner_size(LogicalSize::new(880.0, 560.0))
        .with_window_icon(logo_icon())
        // Stay hidden until the webview exists, so a WebView2 failure never
        // leaves a blank window over the browser fallback.
        .with_visible(false)
}

/// A window on a server that runs without one (`--background` or `--open`).
/// That server owns the engine, so closing this window stops nothing.
#[cfg(target_os = "linux")]
fn attach_window(url: &str) -> Result<(), String> {
    let event_loop = EventLoopBuilder::<UserEvent>::with_user_event().build();
    let shown = window_builder()
        .build(&event_loop)
        .map_err(|error| error.to_string())
        .and_then(|window| build_webview(url, &window).map(|webview| (window, webview)));
    let (window, webview) = match shown {
        Ok(shown) => shown,
        Err(error) => {
            eprintln!("jarvis-settings-window: {error}; opening the settings page in your browser instead.");
            app::open_browser(url);
            std::thread::sleep(Duration::from_millis(150));
            return Ok(());
        }
    };
    event_loop.run(move |event, _, control_flow| {
        let _ = &webview;
        *control_flow = ControlFlow::Wait;
        match event {
            Event::NewEvents(StartCause::Init) => focus_window(&window),
            Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                ..
            } => *control_flow = ControlFlow::Exit,
            _ => {}
        }
    });
}

fn focus_window(window: &Window) {
    window.set_visible(true);
    window.set_minimized(false);
    window.set_focus();
}

fn fallback_to_browser(url: &str, state: &AppState) -> Result<(), String> {
    // No native window is alive. Clear focus handling so the next launch opens
    // the browser again instead of thinking a hidden window took the request.
    state.set_focus_handler(None);
    app::open_browser(url);
    // The loopback server thread from start_server keeps serving the page.
    loop {
        std::thread::park();
    }
}

/// The window helper has no console, so also keep failures in a small log
/// beside the settings file.
fn log_problem(state: &AppState, message: &str) {
    use std::io::Write as _;
    let path = state.paths.config_file.with_file_name("jarvis-window.log");
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
    {
        let _ = writeln!(file, "jarvis-window: {message}");
    }
    eprintln!("jarvis-settings-window: {message}");
}

fn build_webview(url: &str, window: &Window) -> Result<WebView, String> {
    let base = url.to_string();
    let nav_base = base.clone();
    let new_window_base = base.clone();
    let builder = WebViewBuilder::new()
        .with_url(&base)
        .with_background_color((245, 245, 242, 255))
        .with_navigation_handler(move |target| {
            if target.starts_with(&nav_base) {
                true
            } else {
                // Links to GitHub releases open in the default browser, not in
                // the settings window.
                app::open_browser(&target);
                false
            }
        })
        .with_new_window_req_handler(move |target, _features| {
            if !target.starts_with(&new_window_base) {
                app::open_browser(&target);
            }
            NewWindowResponse::Deny
        });
    #[cfg(target_os = "linux")]
    {
        use tao::platform::unix::WindowExtUnix;
        use wry::WebViewBuilderExtUnix;
        // tao fills the GTK window with its own box and a GTK window holds only
        // one child, so the page goes in that box; anywhere else it stays blank.
        let vbox = window
            .default_vbox()
            .ok_or_else(|| "the window has no place for the page".to_string())?;
        builder.build_gtk(vbox).map_err(|error| error.to_string())
    }
    #[cfg(not(target_os = "linux"))]
    {
        builder.build(window).map_err(|error| error.to_string())
    }
}

fn run_tray_action(host: &str, port: u16, action: TrayAction) -> Result<String, String> {
    let path = match action {
        TrayAction::StartEngine => "/api/engine/start",
        TrayAction::StopEngine => "/api/engine/stop",
        TrayAction::UnloadModel => "/api/monitor/unload",
        _ => return Ok(String::new()),
    };
    let Some((status, body)) = app::http_request(host, port, "POST", path, &[]) else {
        return Err("Jarvis settings did not answer.".to_string());
    };
    let value: serde_json::Value = serde_json::from_str(&body).unwrap_or(serde_json::Value::Null);
    if status != 200 {
        let message = value
            .get("error")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("The engine action failed.");
        return Err(message.to_string());
    }
    let message = match action {
        TrayAction::StartEngine => {
            let state = value
                .pointer("/engine/state")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("running");
            format!("Engine started ({state}).")
        }
        TrayAction::StopEngine => "Engine stopped.".to_string(),
        TrayAction::UnloadModel => value
            .get("message")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("Model unloaded.")
            .to_string(),
        _ => String::new(),
    };
    Ok(message)
}

/// A small 32x32 LyfeOS-style mark for the window and tray: cobalt rounded
/// square with a paper-coloured J.
fn logo_rgba() -> (Vec<u8>, u32, u32) {
    const SIZE: i32 = 32;
    let mut pixels = vec![0u8; (SIZE * SIZE * 4) as usize];
    for y in 0..SIZE {
        for x in 0..SIZE {
            let index = ((y * SIZE + x) * 4) as usize;
            // Rounded corners (radius 7).
            let dx = if x < 7 { 7 - x } else if x > SIZE - 8 { x - (SIZE - 8) } else { 0 };
            let dy = if y < 7 { 7 - y } else if y > SIZE - 8 { y - (SIZE - 8) } else { 0 };
            if dx * dx + dy * dy > 49 {
                continue;
            }
            let paper = (x >= 10 && x <= 21 && y >= 7 && y <= 25)
                && (x >= 17 && y <= 21
                    || (y >= 22 && y <= 25 && x >= 11 && x <= 20)
                    || (x <= 13 && y >= 18 && y <= 25));
            let color = if paper {
                [245, 245, 242, 255]
            } else {
                [24, 69, 245, 255]
            };
            pixels[index..index + 4].copy_from_slice(&color);
        }
    }
    (pixels, SIZE as u32, SIZE as u32)
}

fn logo_icon() -> Option<WindowIcon> {
    let (rgba, width, height) = logo_rgba();
    WindowIcon::from_rgba(rgba, width, height).ok()
}

/// The RGBA image for the tray: the chosen pixel pet, or the Jarvis logo when
/// the pet is off, missing or unknown.
fn tray_rgba_for(pet: &PetConfig) -> (Vec<u8>, u32, u32) {
    jarvis_settings::pet::tray_rgba(pet).unwrap_or_else(logo_rgba)
}

fn tray_rgba_for_pose(pet: &PetConfig, sleeping: bool) -> (Vec<u8>, u32, u32) {
    if sleeping {
        jarvis_settings::pet::tray_rgba_sleeping(pet).unwrap_or_else(logo_rgba)
    } else {
        tray_rgba_for(pet)
    }
}

#[cfg(windows)]
struct TrayHandle {
    icon: tray_icon::TrayIcon,
    _menu: tray_icon::menu::Menu,
    _items: Vec<tray_icon::menu::MenuItem>,
}

#[cfg(windows)]
impl TrayHandle {
    fn update_icon(&self, pet: &PetConfig, sleeping: bool) {
        use tray_icon::Icon;
        let (rgba, width, height) = tray_rgba_for_pose(pet, sleeping);
        match Icon::from_rgba(rgba, width, height) {
            Ok(icon) => {
                if let Err(error) = self.icon.set_icon(Some(icon)) {
                    eprintln!("jarvis-settings-window: could not update the tray icon: {error}");
                }
            }
            Err(error) => eprintln!("jarvis-settings-window: invalid tray icon: {error}"),
        }
    }
}

#[cfg(windows)]
fn refresh_tray_icon(handle: &TrayHandle, pet: &PetConfig, sleeping: bool) {
    handle.update_icon(pet, sleeping);
}

#[cfg(windows)]
fn create_tray(
    proxy: EventLoopProxy<UserEvent>,
    pet: &PetConfig,
    sleeping: bool,
) -> Result<TrayHandle, String> {
    use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
    use tray_icon::{Icon, TrayIconBuilder};

    let menu = Menu::new();
    let mut items = Vec::new();
    for (id, label) in MENU_ITEMS {
        items.push(MenuItem::with_id(id, label, true, None));
    }
    menu.append_items(&[
        &items[0],
        &PredefinedMenuItem::separator(),
        &items[1],
        &items[2],
        &items[3],
        &PredefinedMenuItem::separator(),
        &items[4],
    ])
    .map_err(|error| error.to_string())?;

    let menu_proxy = proxy;
    MenuEvent::set_event_handler(Some(move |event: MenuEvent| {
        let _ = menu_proxy.send_event(UserEvent::TrayMenu(event.id.0));
    }));

    let (rgba, width, height) = tray_rgba_for_pose(pet, sleeping);
    let icon = Icon::from_rgba(rgba, width, height).map_err(|error| error.to_string())?;
    let tray = TrayIconBuilder::new()
        .with_menu(Box::new(menu.clone()))
        .with_tooltip("Jarvis")
        .with_icon(icon)
        .with_menu_on_left_click(false)
        .build()
        .map_err(|error| error.to_string())?;
    Ok(TrayHandle {
        icon: tray,
        _menu: menu,
        _items: items,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tray_menu_has_the_five_requested_actions() {
        let labels: Vec<&str> = MENU_ITEMS.iter().map(|(_, label)| *label).collect();
        assert_eq!(
            labels,
            vec!["Open settings", "Start engine", "Stop engine", "Unload model", "Quit"]
        );
        assert_eq!(tray_action("open-settings"), Some(TrayAction::OpenSettings));
        assert_eq!(tray_action("start-engine"), Some(TrayAction::StartEngine));
        assert_eq!(tray_action("stop-engine"), Some(TrayAction::StopEngine));
        assert_eq!(tray_action("unload-model"), Some(TrayAction::UnloadModel));
        assert_eq!(tray_action("quit"), Some(TrayAction::Quit));
        assert_eq!(tray_action("anything-else"), None);
    }

    #[test]
    fn logo_icon_is_a_valid_rgba_image() {
        let (rgba, width, height) = logo_rgba();
        assert_eq!(width, 32);
        assert_eq!(height, 32);
        assert_eq!(rgba.len(), 32 * 32 * 4);
        assert!(logo_icon().is_some());
        // Corners are transparent, center is the cobalt accent fill.
        assert_eq!(&rgba[0..4], &[0, 0, 0, 0]);
        let center = ((16 * 32 + 16) * 4) as usize;
        assert_eq!(&rgba[center..center + 4], &[24, 69, 245, 255]);
    }

    #[test]
    fn tray_icon_uses_the_chosen_pet_or_falls_back_to_the_logo() {
        let pet = PetConfig {
            enabled: true,
            pet: "cat".to_string(),
            size: 2,
            reactions: true,
        };
        let (rgba, width, height) = tray_rgba_for(&pet);
        assert_eq!((width, height), (32, 32));
        assert_eq!(rgba.len(), 32 * 32 * 4);
        assert_eq!(&rgba[0..4], &[0, 0, 0, 0], "corner stays transparent");
        assert!(rgba.chunks(4).any(|px| px[3] == 255), "the pet draws pixels");
        let (logo, _, _) = logo_rgba();
        assert_ne!(rgba, logo, "the tray icon is the pet, not the logo");
        for off in [
            PetConfig { enabled: false, ..pet.clone() },
            PetConfig { pet: "none".to_string(), ..pet.clone() },
            PetConfig { pet: "dinosaur".to_string(), ..pet.clone() },
        ] {
            assert_eq!(tray_rgba_for(&off).0, logo);
        }
        assert_ne!(tray_rgba_for_pose(&pet, true).0, tray_rgba_for(&pet).0);
        let steady = PetConfig { reactions: false, ..pet };
        assert_eq!(tray_rgba_for_pose(&steady, true).0, tray_rgba_for(&steady).0);
    }

    #[test]
    fn tray_actions_report_missing_server_clearly() {
        // A port with nothing listening must not panic and gives one message.
        let error = run_tray_action("127.0.0.1", 9, TrayAction::StartEngine).unwrap_err();
        assert!(!error.is_empty());
    }
}
