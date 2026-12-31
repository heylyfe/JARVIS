//! XFCE and every other X11 desktop. The picture, the mouse, the keys and
//! the watch on the person's own input are Echo's; the windows are new.

use std::rc::Rc;

use freefall_client_core::backend::{Capture, Frame};
use freefall_client_core::privacy::{CapturePlan, WindowInfo};
use freefall_client_core::protocol::DisplayInfo;
use freefall_linux::x11::X11Capture;
use x11rb::connection::Connection;
use x11rb::protocol::xproto::{AtomEnum, ClientMessageEvent, ConnectionExt, EventMask, MapState, Window as Id};
use x11rb::rust_connection::RustConnection;

use super::desk::{stack, stamp, Desk, Pictures, Window};

pub struct Screen {
    x: RustConnection,
    root: Id,
}

impl Screen {
    pub fn new() -> Result<Self, String> {
        let (x, screen) = RustConnection::connect(None).map_err(|error| format!("X11: {error}"))?;
        let root = x.setup().roots[screen].root;
        Ok(Self { x, root })
    }

    fn atom(&self, name: &str) -> Option<u32> {
        Some(self.x.intern_atom(false, name.as_bytes()).ok()?.reply().ok()?.atom)
    }

    fn property(&self, window: Id, name: &str) -> Option<x11rb::protocol::xproto::GetPropertyReply> {
        let name = self.atom(name)?;
        self.x.get_property(false, window, name, AtomEnum::ANY, 0, 4096).ok()?.reply().ok()
    }

    fn numbers(&self, window: Id, name: &str) -> Vec<u32> {
        self.property(window, name).and_then(|found| Some(found.value32()?.collect())).unwrap_or_default()
    }

    fn words(&self, window: Id, name: &str) -> String {
        self.property(window, name).map(|found| String::from_utf8_lossy(&found.value).into_owned()).unwrap_or_default()
    }

    fn window(&self, id: Id, front: bool) -> Option<Window> {
        if self.x.get_window_attributes(id).ok()?.reply().ok()?.map_state != MapState::VIEWABLE {
            return None;
        }
        let size = self.x.get_geometry(id).ok()?.reply().ok()?;
        let at = self.x.translate_coordinates(id, self.root, 0, 0).ok()?.reply().ok()?;
        // left, right, top, bottom
        let edge = self.numbers(id, "_NET_FRAME_EXTENTS");
        let edge = |side: usize| edge.get(side).copied().map_or(0.0, f64::from);
        let kinds = self.numbers(id, "_NET_WM_WINDOW_TYPE");
        let is = |kind: &str| self.atom(kind).is_some_and(|kind| kinds.contains(&kind));
        let title = Some(self.words(id, "_NET_WM_NAME")).filter(|title| !title.is_empty());
        Some(Window {
            id: id.to_string(),
            pid: *self.numbers(id, "_NET_WM_PID").first()?,
            title: title.unwrap_or_else(|| self.words(id, "WM_NAME")),
            // `instance\0Class\0`
            app: self.words(id, "WM_CLASS").split('\0').nth(1).unwrap_or_default().into(),
            frame: [
                f64::from(at.dst_x) - edge(0),
                f64::from(at.dst_y) - edge(2),
                f64::from(size.width) + edge(0) + edge(1),
                f64::from(size.height) + edge(2) + edge(3),
            ],
            inside: None,
            front,
            shell: is("_NET_WM_WINDOW_TYPE_DESKTOP") || is("_NET_WM_WINDOW_TYPE_DOCK"),
        })
    }
}

impl Desk for Screen {
    fn windows(&self) -> Vec<Window> {
        let front = self.numbers(self.root, "_NET_ACTIVE_WINDOW").first().copied();
        let all = self.numbers(self.root, "_NET_CLIENT_LIST_STACKING");
        all.into_iter().rev().filter_map(|id| self.window(id, Some(id) == front)).collect()
    }

    fn raise(&self, id: &str) {
        let (Ok(id), Some(message)) = (id.parse::<Id>(), self.atom("_NET_ACTIVE_WINDOW")) else { return };
        // 2: a pager asks, so the window manager does not only blink it.
        let event = ClientMessageEvent::new(32, id, message, [2u32, 0, 0, 0, 0]);
        let mask = EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY;
        let _ = self.x.send_event(false, self.root, mask, event);
        let _ = self.x.flush();
    }
}

pub struct Eyes {
    pub capture: X11Capture,
    pub desk: Rc<dyn Desk>,
    pub pictures: Pictures,
}

impl Capture for Eyes {
    fn window_stamp(&self) -> Option<String> {
        stamp(self.desk.as_ref())
    }
    fn front_rect(&self) -> Option<[f64; 4]> {
        self.desk.front().map(|window| window.frame)
    }
    fn refresh(&mut self) {
        self.capture.refresh();
    }
    fn displays(&self) -> Vec<DisplayInfo> {
        self.capture.displays()
    }
    fn display_bounds(&self, display: u32) -> Option<[f64; 4]> {
        self.capture.display_bounds(display)
    }
    fn windows(&self) -> Vec<WindowInfo> {
        stack(self.desk.as_ref())
    }
    fn grab(&mut self, display: u32, plan: &CapturePlan) -> Result<Frame, String> {
        let (canvas, owner) = self.capture.grab_canvas(display, plan)?;
        Ok(Frame { owner, ..self.pictures.frame(canvas)? })
    }
    fn force_next(&mut self) {
        self.pictures.force = true;
    }
}
