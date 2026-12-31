//! KDE on Wayland, through KWin itself: a small script inside it says where
//! the windows are, `ScreenShot2` gives the picture, and `fake_input` takes
//! the mouse and the keys. KWin gives these only to the program whose
//! desktop file asks for them, so nothing asks the person each time.
//!
//! The way in is the one of skydive-linux (Apache-2.0, docs/THIRD_PARTY.md).

use std::collections::HashMap;
use std::io::Read;
use std::os::fd::AsFd;
use std::rc::Rc;
use std::sync::mpsc::Sender;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use freefall_client_core::backend::{Capture, Frame, Input};
use freefall_client_core::lines::Button;
use freefall_client_core::plan::{Held, PlannedEvent};
use freefall_client_core::privacy::{CapturePlan, TargetBinding, WindowInfo};
use freefall_client_core::protocol::{DisplayInfo, Mode};
use freefall_client_core::safety::{UserEvent, UserEventKind};
use freefall_linux::input::{ops, Op};
use freefall_linux::monitor::Signal;
use freefall_linux::pixels::Canvas;
use wayland_client::globals::{registry_queue_init, GlobalListContents};
use wayland_client::protocol::wl_registry;
use wayland_client::{Connection as Wayland, Dispatch, EventQueue, QueueHandle};
use zbus::blocking::Connection;
use zbus::zvariant::{OwnedValue, Value};

use super::desk::{stack, stamp, Desk, Pictures, Rect, Window};

mod protocol {
    #![allow(dead_code, non_camel_case_types, unused, clippy::all)]
    use wayland_client;
    use wayland_client::protocol::*;
    pub mod __interfaces {
        use wayland_client::protocol::__interfaces::*;
        wayland_scanner::generate_interfaces!("src/linux/fake-input.xml");
    }
    use self::__interfaces::*;
    wayland_scanner::generate_client_code!("src/linux/fake-input.xml");
}
use protocol::org_kde_kwin_fake_input::OrgKdeKwinFakeInput;

const KWIN: &str = "org.kde.KWin";
const SCRIPT: &str = "lyfeos-echo";
/// The script speaks at least every second.
const SILENT: Duration = Duration::from_secs(3);

#[derive(Clone, Debug, Default, serde::Deserialize)]
struct Monitor {
    name: String,
    frame: Rect,
    scale: f64,
}

#[derive(Clone, Debug, Default, serde::Deserialize)]
struct Seen {
    windows: Vec<Window>,
    screens: Vec<Monitor>,
    pointer: (f64, f64),
}

#[derive(Default)]
struct Shared {
    seen: Option<(Seen, Instant)>,
    raise: Option<String>,
    /// Where Echo itself put the mouse, and when.
    own: Vec<(f64, f64, Instant)>,
}

impl Shared {
    /// The mouse is somewhere Echo did not put it.
    fn moved_by_person(&mut self, now: (f64, f64)) -> bool {
        self.own.retain(|(_, _, when)| when.elapsed() < Duration::from_secs(3));
        let before = self.seen.as_ref().map(|(seen, _)| seen.pointer);
        let near = |a: (f64, f64), b: (f64, f64)| (a.0 - b.0).abs() <= 2.0 && (a.1 - b.1).abs() <= 2.0;
        before.is_some_and(|before| !near(before, now)) && !self.own.iter().any(|(x, y, _)| near((*x, *y), now))
    }
}

type State = Arc<(Mutex<Shared>, Condvar)>;

fn lock(state: &State) -> MutexGuard<'_, Shared> {
    state.0.lock().unwrap_or_else(|broken| broken.into_inner())
}

struct Bridge {
    state: State,
    person: Mutex<Sender<Signal>>,
    kwin: u32,
    began: Instant,
}

#[zbus::interface(name = "org.lyfeos.Echo")]
impl Bridge {
    async fn look(
        &self,
        now: String,
        #[zbus(header)] header: zbus::message::Header<'_>,
        #[zbus(connection)] bus: &zbus::Connection,
    ) -> zbus::fdo::Result<String> {
        let denied = || zbus::fdo::Error::AccessDenied("only KWin may tell what is on the screen".into());
        let sender = header.sender().ok_or_else(denied)?.to_owned();
        let asked = zbus::fdo::DBusProxy::new(bus).await?;
        if asked.get_connection_unix_process_id(sender.into()).await? != self.kwin {
            return Err(denied());
        }
        let seen: Seen = serde_json::from_str(&now).map_err(|error| zbus::fdo::Error::InvalidArgs(error.to_string()))?;
        let mut shared = lock(&self.state);
        if shared.moved_by_person(seen.pointer) {
            let event = UserEvent { kind: UserEventKind::MouseMove, tag: 0, t: self.began.elapsed().as_secs_f64() };
            let person = self.person.lock().unwrap_or_else(|broken| broken.into_inner());
            let _ = person.send(Signal::User(event));
        }
        shared.seen = Some((seen, Instant::now()));
        self.state.1.notify_all();
        Ok(shared.raise.take().unwrap_or_default())
    }
}

pub struct Kwin {
    bus: Connection,
    state: State,
}

impl Kwin {
    pub fn new(person: Sender<Signal>) -> Result<Self, String> {
        let bus = zbus::blocking::connection::Builder::session()
            .and_then(|new| new.method_timeout(Duration::from_secs(3)).build())
            .map_err(|error| format!("D-Bus: {error}"))?;
        let kwin = zbus::blocking::fdo::DBusProxy::new(&bus)
            .map_err(|error| error.to_string())?
            .get_connection_unix_process_id(KWIN.try_into().map_err(|_| "bad name")?)
            .map_err(|error| format!("KWin is not there: {error}"))?;
        let state = State::default();
        let bridge = Bridge { state: state.clone(), person: Mutex::new(person), kwin, began: Instant::now() };
        bus.object_server().at("/org/lyfeos/Echo", bridge).map_err(|error| error.to_string())?;
        let this = Self { bus, state };
        this.wake()?;
        Ok(this)
    }

    fn call<B: serde::Serialize + zbus::zvariant::DynamicType>(&self, path: &str, interface: &str, name: &str, body: &B) -> Result<zbus::Message, String> {
        self.bus.call_method(Some(KWIN), path, Some(interface), name, body).map_err(|error| format!("KWin {name}: {error}"))
    }

    /// The script runs, and has said what is on the screen.
    fn wake(&self) -> Result<(), String> {
        let fresh = |shared: &Shared| shared.seen.as_ref().is_some_and(|(_, when)| when.elapsed() < SILENT);
        if fresh(&lock(&self.state)) {
            return Ok(());
        }
        self.sleep();
        let name = self.bus.unique_name().map(|name| name.to_string()).unwrap_or_default();
        let folder = std::env::var("XDG_RUNTIME_DIR").map_err(|_| "XDG_RUNTIME_DIR is not set")?;
        let file = format!("{folder}/{SCRIPT}.js");
        std::fs::write(&file, include_str!("kwin.js").replace("@NAME@", &name)).map_err(|error| format!("{file}: {error}"))?;
        let number: i32 = self
            .call("/Scripting", "org.kde.kwin.Scripting", "loadScript", &(&file, SCRIPT))?
            .body()
            .deserialize()
            .map_err(|error| error.to_string())?;
        self.call(&format!("/Scripting/Script{number}"), "org.kde.kwin.Script", "run", &())?;
        let shared = lock(&self.state);
        let wait = self.state.1.wait_timeout_while(shared, Duration::from_secs(2), |shared| !fresh(shared));
        match wait {
            Ok((shared, _)) if fresh(&shared) => Ok(()),
            _ => Err("KWin does not say what is on the screen".into()),
        }
    }

    fn sleep(&self) {
        let _ = self.call("/Scripting", "org.kde.kwin.Scripting", "unloadScript", &(SCRIPT,));
        lock(&self.state).seen = None;
    }

    fn seen(&self) -> Seen {
        lock(&self.state).seen.as_ref().map(|(seen, _)| seen.clone()).unwrap_or_default()
    }

    fn picture(&self, screen: &str) -> Result<Canvas, String> {
        let (mut reader, writer) = std::io::pipe().map_err(|error| error.to_string())?;
        let options = HashMap::from([("include-cursor", Value::from(false)), ("native-resolution", Value::from(true))]);
        let about: HashMap<String, OwnedValue> = self
            .call(
                "/org/kde/KWin/ScreenShot2",
                "org.kde.KWin.ScreenShot2",
                "CaptureScreen",
                &(screen, options, zbus::zvariant::Fd::from(writer.as_fd())),
            )?
            .body()
            .deserialize()
            .map_err(|error| error.to_string())?;
        // Ours too must close, or the end never comes.
        drop(writer);
        let number = |name: &str| about.get(name).and_then(|v| u32::try_from(v).ok()).unwrap_or(0);
        let (width, height, stride, format) = (number("width"), number("height"), number("stride") as usize, number("format"));
        let (done, wait) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut bytes = Vec::with_capacity(stride * height as usize);
            let read = reader.read_to_end(&mut bytes).map(|_| bytes);
            let _ = done.send(read);
        });
        let bytes = wait
            .recv_timeout(Duration::from_secs(3))
            .map_err(|_| "KWin did not finish the picture")?
            .map_err(|error| error.to_string())?;
        pixels(&bytes, width, height, stride, format)
    }
}

impl Drop for Kwin {
    fn drop(&mut self) {
        self.sleep();
    }
}

/// QImage's formats: from 16 to 18 the red comes first, in the others the blue.
fn pixels(bytes: &[u8], width: u32, height: u32, stride: usize, format: u32) -> Result<Canvas, String> {
    let row = width as usize * 4;
    if row == 0 || height == 0 || stride < row || bytes.len() < stride * (height as usize - 1) + row {
        return Err("KWin gave a picture that is not whole".into());
    }
    let order = if (16..=18).contains(&format) { [0, 1, 2] } else { [2, 1, 0] };
    let mut rgb = Vec::with_capacity(row / 4 * 3 * height as usize);
    for line in bytes.chunks(stride).take(height as usize) {
        for pixel in line[..row].chunks_exact(4) {
            rgb.extend(order.map(|part| pixel[part]));
        }
    }
    Ok(Canvas { width, height, rgb })
}

impl Desk for Kwin {
    fn windows(&self) -> Vec<Window> {
        self.seen().windows
    }
    fn raise(&self, id: &str) {
        lock(&self.state).raise = Some(id.into());
    }
}

pub struct Eyes {
    pub kwin: Rc<Kwin>,
    pub pictures: Pictures,
}

impl Eyes {
    fn screen(&self, display: u32) -> Option<Monitor> {
        self.kwin.seen().screens.get(display.checked_sub(1)? as usize).cloned()
    }
}

impl Capture for Eyes {
    fn window_stamp(&self) -> Option<String> {
        stamp(self.kwin.as_ref())
    }
    fn front_rect(&self) -> Option<[f64; 4]> {
        self.kwin.front().map(|window| window.frame)
    }
    fn refresh(&mut self) {
        if let Err(error) = self.kwin.wake() {
            eprintln!("{error}");
        }
    }
    fn displays(&self) -> Vec<DisplayInfo> {
        let screens = self.kwin.seen().screens;
        let all = screens.iter().enumerate().map(|(i, screen)| DisplayInfo {
            id: i as u32 + 1,
            width_pt: screen.frame[2],
            height_pt: screen.frame[3],
            scale: screen.scale,
            origin: [screen.frame[0], screen.frame[1]],
        });
        all.collect()
    }
    fn display_bounds(&self, display: u32) -> Option<[f64; 4]> {
        self.screen(display).map(|screen| screen.frame)
    }
    fn windows(&self) -> Vec<WindowInfo> {
        stack(self.kwin.as_ref())
    }
    fn grab(&mut self, display: u32, plan: &CapturePlan) -> Result<Frame, String> {
        if plan.keep.is_some() {
            return Err("sharing one program only is not possible here".into());
        }
        let screen = self.screen(display).ok_or("unknown display")?;
        let picture = self.kwin.picture(&screen.name)?;
        self.pictures.frame(picture)
    }
    fn force_next(&mut self) {
        self.pictures.force = true;
    }
    fn pause(&mut self) {
        self.kwin.sleep();
    }
}

// ----------------------------------------------------------------- the mouse and the keys

struct Nothing;

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for Nothing {
    fn event(_: &mut Self, _: &wl_registry::WlRegistry, _: wl_registry::Event, _: &GlobalListContents, _: &Wayland, _: &QueueHandle<Self>) {}
}
wayland_client::delegate_noop!(Nothing: OrgKdeKwinFakeInput);

pub struct Hand {
    kwin: Rc<Kwin>,
    queue: EventQueue<Nothing>,
    input: OrgKdeKwinFakeInput,
    held: Held,
}

/// One notch of a wheel, as KWin counts it.
const NOTCH: f64 = 15.0;

impl Hand {
    pub fn new(kwin: Rc<Kwin>) -> Result<Self, String> {
        let wayland = Wayland::connect_to_env().map_err(|error| format!("Wayland: {error}"))?;
        let (globals, mut queue) = registry_queue_init::<Nothing>(&wayland).map_err(|error| format!("Wayland: {error}"))?;
        let input: OrgKdeKwinFakeInput = globals
            .bind(&queue.handle(), 6..=6, ())
            .map_err(|_| "KWin did not give Echo the mouse and the keys")?;
        input.authenticate("Echo".into(), "does what you ask JARVIS to do".into());
        queue.roundtrip(&mut Nothing).map_err(|error| format!("Wayland: {error}"))?;
        Ok(Self { kwin, queue, input, held: Held::default() })
    }

    fn send(&mut self, events: &[PlannedEvent]) -> Result<(), String> {
        for event in events {
            for op in ops(std::slice::from_ref(event))? {
                match op {
                    Op::Motion { x, y } => {
                        lock(&self.kwin.state).own.push((x, y, Instant::now()));
                        self.input.pointer_motion_absolute(x, y);
                    }
                    Op::Button { button, press } => {
                        // evdev: BTN_LEFT, BTN_RIGHT, BTN_MIDDLE
                        let code = match button {
                            Button::Left => 0x110,
                            Button::Right => 0x111,
                            Button::Middle => 0x112,
                        };
                        self.input.button(code, press.into());
                    }
                    Op::Scroll { x_button, count } => {
                        // X11's buttons: up, down, left, right.
                        let way = if matches!(x_button, 4 | 6) { -NOTCH } else { NOTCH };
                        for _ in 0..count {
                            self.input.axis((x_button > 5).into(), way);
                        }
                    }
                    Op::Key { keysym, press } => self.input.keyboard_keysym(keysym, press.into()),
                    Op::Sleep { ms } => {
                        self.flush()?;
                        std::thread::sleep(Duration::from_millis(ms));
                    }
                }
            }
            self.held.apply(event);
        }
        // KWin has taken all of it when it answers.
        self.queue.roundtrip(&mut Nothing).map(|_| ()).map_err(|error| format!("Wayland: {error}"))
    }

    fn flush(&self) -> Result<(), String> {
        self.queue.flush().map_err(|error| format!("Wayland: {error}"))
    }

    fn release(&mut self, events: Vec<PlannedEvent>) -> Result<Vec<String>, String> {
        let names = self.held.names();
        let sent = if names.is_empty() { Ok(()) } else { self.send(&events) };
        self.held.clear();
        sent.map(|()| names)
    }
}

impl Input for Hand {
    fn name(&self) -> &'static str {
        "kwin-fake-input"
    }
    fn post(&mut self, events: &[PlannedEvent], mode: Mode, target: Option<TargetBinding>) -> Result<&'static str, String> {
        if mode != Mode::Drive {
            return freefall_linux::input::ElementsOnly.post(events, mode, target);
        }
        if let Err(error) = self.send(events) {
            let _ = self.let_go();
            return Err(error);
        }
        Ok("hid-events")
    }
    fn held(&self) -> Vec<String> {
        self.held.names()
    }
    fn release_all(&mut self) -> Result<Vec<String>, String> {
        self.release(self.held.release_events())
    }
    fn let_go(&mut self) -> Result<Vec<String>, String> {
        self.release(self.held.let_go_events())
    }
    fn pointer(&self) -> Option<(f64, f64)> {
        lock(&self.kwin.state).seen.as_ref().map(|(seen, _)| seen.pointer)
    }
}

impl Drop for Hand {
    fn drop(&mut self) {
        let _ = self.let_go();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_person_takes_over() {
        let mut shared = Shared::default();
        assert!(!shared.moved_by_person((5.0, 5.0)), "nothing to compare with yet");
        let seen = |pointer| Some((Seen { pointer, ..Default::default() }, Instant::now()));
        shared.seen = seen((5.0, 5.0));
        assert!(!shared.moved_by_person((5.0, 5.0)));
        shared.own.push((300.4, 200.0, Instant::now()));
        assert!(!shared.moved_by_person((300.0, 200.0)));
        assert!(shared.moved_by_person((340.0, 200.0)));
    }

    #[test]
    fn a_picture_has_the_right_colours() {
        let two = [1, 2, 3, 255, 9, 9, 9, 9, 4, 5, 6, 255];
        assert_eq!(pixels(&two, 1, 2, 8, 6).unwrap().rgb, [3, 2, 1, 6, 5, 4]);
        assert_eq!(pixels(&two, 1, 2, 8, 17).unwrap().rgb, [1, 2, 3, 4, 5, 6]);
        assert!(pixels(&two, 1, 3, 8, 6).is_err());
    }
}
