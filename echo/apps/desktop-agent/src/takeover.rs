//! "Take the mouse and it stops", for a whole Drive task.
//!
//! Echo's own client only notices the mouse while it runs a command. This also
//! covers the time in between, while the model thinks. It listens to the mouse
//! only during a Drive task, passes every event on, and keeps nothing.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

/// The mouse has to travel this far, so a bumped desk does not stop a task.
#[cfg_attr(not(windows), allow(dead_code))]
const TRAVEL: i32 = 40;
/// A pause this long starts the measuring again.
#[cfg_attr(not(windows), allow(dead_code))]
const PAUSE_MS: u32 = 500;

pub type StartWatch = Box<dyn Fn() -> Result<Watch, String> + Send>;

/// Listens until it is dropped.
pub struct Watch {
    taken: Arc<AtomicBool>,
    #[cfg(windows)]
    _hook: Option<windows_hook::Hook>,
}

impl Watch {
    /// The mouse the person uses. Echo's own movements do not count.
    pub fn start() -> Result<Self, String> {
        let taken = Arc::new(AtomicBool::new(false));
        Ok(Self {
            #[cfg(windows)]
            _hook: Some(windows_hook::Hook::start(taken.clone())?),
            taken,
        })
    }

    /// For tests: `taken` stands for the mouse.
    pub fn pretend(taken: Arc<AtomicBool>) -> Self {
        Self {
            taken,
            #[cfg(windows)]
            _hook: None,
        }
    }

    /// Whether the person used the mouse since the last call.
    pub(crate) fn taken(&self) -> bool {
        self.taken.swap(false, Ordering::SeqCst)
    }
}

/// Tells a hand on the mouse from a bump.
#[cfg_attr(not(windows), allow(dead_code))]
#[derive(Default)]
struct Travel {
    from: Option<(i32, i32)>,
    last_ms: u32,
}

#[cfg_attr(not(windows), allow(dead_code))]
impl Travel {
    fn moved(&mut self, at: (i32, i32), ms: u32) -> bool {
        if ms.wrapping_sub(self.last_ms) > PAUSE_MS {
            self.from = None;
        }
        self.last_ms = ms;
        let from = *self.from.get_or_insert(at);
        (at.0 - from.0).abs().max((at.1 - from.1).abs()) >= TRAVEL
    }

    /// Echo moved the pointer: measure from the new place.
    fn restart(&mut self) {
        self.from = None;
    }
}

#[cfg(windows)]
mod windows_hook {
    use super::Travel;
    use freefall_client_core::safety::EVENT_TAG;
    use std::cell::RefCell;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::mpsc::channel;
    use std::sync::Arc;
    use std::thread::JoinHandle;
    use windows::Win32::Foundation::{HINSTANCE, LPARAM, LRESULT, WPARAM};
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::System::Threading::GetCurrentThreadId;
    use windows::Win32::UI::WindowsAndMessaging::{
        CallNextHookEx, GetMessageW, PeekMessageW, PostThreadMessageW, SetWindowsHookExW,
        UnhookWindowsHookEx, HC_ACTION, MSG, MSLLHOOKSTRUCT, PM_NOREMOVE, WH_MOUSE_LL,
        WM_LBUTTONUP, WM_MBUTTONUP, WM_MOUSEMOVE, WM_QUIT, WM_RBUTTONUP, WM_XBUTTONUP,
    };

    thread_local! {
        static HAND: RefCell<Option<(Arc<AtomicBool>, Travel)>> = const { RefCell::new(None) };
    }

    unsafe extern "system" fn mouse(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        if code == HC_ACTION as i32 {
            // SAFETY: for HC_ACTION, lparam points to an MSLLHOOKSTRUCT.
            let event = unsafe { &*(lparam.0 as *const MSLLHOOKSTRUCT) };
            HAND.with_borrow_mut(|hand| {
                let Some((taken, travel)) = hand else { return };
                if event.dwExtraInfo as i64 == EVENT_TAG {
                    return travel.restart();
                }
                let used = match wparam.0 as u32 {
                    WM_MOUSEMOVE => travel.moved((event.pt.x, event.pt.y), event.time),
                    WM_LBUTTONUP | WM_RBUTTONUP | WM_MBUTTONUP | WM_XBUTTONUP => false,
                    _ => true,
                };
                if used {
                    taken.store(true, Ordering::SeqCst);
                }
            });
        }
        // SAFETY: every event is passed on.
        unsafe { CallNextHookEx(None, code, wparam, lparam) }
    }

    /// Windows calls the hook on the thread that set it.
    pub(super) struct Hook {
        thread: u32,
        join: Option<JoinHandle<()>>,
    }

    impl Hook {
        pub(super) fn start(taken: Arc<AtomicBool>) -> Result<Self, String> {
            let (ready, answer) = channel();
            let join = std::thread::Builder::new()
                .name("mouse-takeover".into())
                .spawn(move || {
                    HAND.set(Some((taken.clone(), Travel::default())));
                    // SAFETY: the hook is set, served and removed on this thread.
                    unsafe {
                        let module = GetModuleHandleW(None).ok().map(|m| HINSTANCE(m.0));
                        let mut message = MSG::default();
                        // Makes the queue that the end is posted to.
                        let _ = PeekMessageW(&mut message, None, 0, 0, PM_NOREMOVE);
                        let hook = match SetWindowsHookExW(WH_MOUSE_LL, Some(mouse), module, 0) {
                            Ok(hook) => hook,
                            Err(error) => {
                                let _ = ready.send(Err(error.to_string()));
                                return;
                            }
                        };
                        let _ = ready.send(Ok(GetCurrentThreadId()));
                        let mut got = 1;
                        while got > 0 {
                            got = GetMessageW(&mut message, None, 0, 0).0;
                        }
                        if got < 0 {
                            // It can no longer see the mouse, so the task stops.
                            taken.store(true, Ordering::SeqCst);
                        }
                        let _ = UnhookWindowsHookEx(hook);
                    }
                })
                .map_err(|error| error.to_string())?;
            let thread = answer
                .recv()
                .map_err(|_| "the mouse thread stopped".to_string())??;
            Ok(Self {
                thread,
                join: Some(join),
            })
        }
    }

    impl Drop for Hook {
        fn drop(&mut self) {
            // SAFETY: ends the message loop of our own thread.
            unsafe {
                let _ = PostThreadMessageW(self.thread, WM_QUIT, WPARAM(0), LPARAM(0));
            }
            if let Some(join) = self.join.take() {
                let _ = join.join();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hand_on_the_mouse_counts_and_a_bump_does_not() {
        let mut travel = Travel::default();
        assert!(!travel.moved((100, 100), 1000));
        assert!(!travel.moved((110, 95), 1050));
        assert!(!travel.moved((139, 100), 1100));
        assert!(travel.moved((140, 100), 1150));

        // Small bumps far apart never add up.
        let mut travel = Travel::default();
        for step in 0..20 {
            assert!(!travel.moved((step * 30, 0), step as u32 * 1000));
        }

        // Echo moved the pointer across the screen in between.
        let mut travel = Travel::default();
        assert!(!travel.moved((0, 0), 10));
        travel.restart();
        assert!(!travel.moved((900, 600), 20));
    }
}
