//! Listens to when a game hands a picture to Windows, for the before and after
//! test. Windows itself reports that (Event Tracing, which PresentMon uses
//! too), so nothing touches the game. Only an administrator may listen.
#![allow(unsafe_code)]

use design_tokens::ui::win32::wide;
use settings_app::measure::{run_of, to_code, Miss, Run, LENGTH, PATIENCE, WARM_UP};
use std::collections::HashMap;
use std::mem::{size_of, zeroed};
use std::ptr::null;
use std::sync::Mutex;
use std::time::{Duration, Instant};
use windows_sys::core::GUID;
use windows_sys::Win32::Foundation::{ERROR_SUCCESS, INVALID_HANDLE_VALUE, RECT};
use windows_sys::Win32::Graphics::Gdi as gdi;
use windows_sys::Win32::System::Diagnostics::Debug::MessageBeep;
use windows_sys::Win32::System::Diagnostics::Etw as etw;
use windows_sys::Win32::UI::WindowsAndMessaging as ui;

const SESSION: &str = "LyfeOS frames";

/// Who reports: the event for a picture, and the keyword it comes with. The
/// numbers are in Windows' own manifests of these three. The last one hears
/// every game, also Vulkan and OpenGL, but can count a picture twice.
const DXGI: GUID = GUID::from_u128(0xca11c036_0102_4a2d_a6ad_f03cfed5d3c9);
const D3D9: GUID = GUID::from_u128(0x783aca0a_790e_4d7f_8451_aa850511c6b9);
const KERNEL: GUID = GUID::from_u128(0x802ec45a_1e99_4b83_9920_87c98277ba9d);
const REPORTERS: [(GUID, u16, u64); 3] =
    [(DXGI, 42, 0x2), (D3D9, 1, 0x2), (KERNEL, 184, 0x800_0000)];

/// The moments of each process and each of its windows. Window 0 is what the
/// kernel heard.
type Heard = Mutex<HashMap<(u32, u64), Vec<i64>>>;

/// The administrator's part of the test. What it answers is the number this
/// program ends with.
pub fn measure() -> u32 {
    to_code(listen())
}

fn same(one: &GUID, other: &GUID) -> bool {
    (one.data1, one.data2, one.data3, one.data4)
        == (other.data1, other.data2, other.data3, other.data4)
}

unsafe extern "system" fn hear(event: *mut etw::EVENT_RECORD) {
    let event = &*event;
    let header = &event.EventHeader;
    let id = header.EventDescriptor.Id;
    let known =
        |(from, event, _): &&(GUID, u16, u64)| *event == id && same(from, &header.ProviderId);
    let Some((from, _, _)) = REPORTERS.iter().find(known) else {
        return;
    };
    let mut window = 0;
    if !same(from, &KERNEL) {
        // The window's object comes first, then flags. Flag 1 of DXGI only
        // asks whether a picture could be shown.
        let short = u32::from(header.Flags) & etw::EVENT_HEADER_FLAG_32_BIT_HEADER != 0;
        let pointer = if short { 4 } else { 8 };
        if usize::from(event.UserDataLength) < pointer + 4 {
            return;
        }
        let data = std::slice::from_raw_parts(event.UserData.cast::<u8>(), pointer + 4);
        let mut bytes = [0; 8];
        bytes[..pointer].copy_from_slice(&data[..pointer]);
        window = u64::from_le_bytes(bytes);
        if same(from, &DXGI) && data[pointer] & 1 != 0 {
            return;
        }
    }
    let heard = &*event.UserContext.cast::<Heard>();
    if let Ok(mut heard) = heard.lock() {
        let moments = heard.entry((header.ProcessId, window)).or_default();
        moments.push(header.TimeStamp);
    }
}

/// What Windows needs to know about the session, with room for its name.
#[repr(C)]
struct Properties {
    all: etw::EVENT_TRACE_PROPERTIES,
    name: [u16; 64],
}

fn properties() -> Properties {
    let mut new: Properties = unsafe { zeroed() };
    new.all.Wnode.BufferSize = size_of::<Properties>() as u32;
    new.all.Wnode.Flags = etw::WNODE_FLAG_TRACED_GUID;
    new.all.Wnode.ClientContext = 1; // The precise clock.
    new.all.LogFileMode = etw::EVENT_TRACE_REAL_TIME_MODE;
    new.all.FlushTimer = 1;
    new.all.LoggerNameOffset = std::mem::offset_of!(Properties, name) as u32;
    new
}

fn stop() {
    let (none, mut about) = (etw::CONTROLTRACE_HANDLE { Value: 0 }, properties());
    let end = etw::EVENT_TRACE_CONTROL_STOP;
    unsafe { etw::ControlTraceW(none, wide(SESSION).as_ptr(), &mut about.all, end) };
}

/// Ends the session however the test ends: Windows would keep it going.
struct Session;

impl Drop for Session {
    fn drop(&mut self) {
        stop();
    }
}

fn listen() -> Result<Run, Miss> {
    // One that was cut off the last time.
    stop();
    let heard = Heard::default();
    std::thread::scope(|scope| {
        let mut session = etw::CONTROLTRACE_HANDLE { Value: 0 };
        let mut about = properties();
        let name = wide(SESSION);
        let begun = unsafe { etw::StartTraceW(&mut session, name.as_ptr(), &mut about.all) };
        if begun != ERROR_SUCCESS {
            return Err(Miss::NoPermission);
        }
        let _session = Session;
        for (from, _, keyword) in &REPORTERS {
            let on = etw::EVENT_CONTROL_CODE_ENABLE_PROVIDER;
            // Level 5 is everything that has the keyword.
            unsafe { etw::EnableTraceEx2(session, from, on, 5, *keyword, 0, 0, null()) };
        }
        let context: *const Heard = &heard;
        let mut file = etw::EVENT_TRACE_LOGFILEW {
            LoggerName: name.as_ptr().cast_mut(),
            Context: context.cast_mut().cast(),
            ..Default::default()
        };
        file.Anonymous1.ProcessTraceMode =
            etw::PROCESS_TRACE_MODE_REAL_TIME | etw::PROCESS_TRACE_MODE_EVENT_RECORD;
        file.Anonymous2.EventRecordCallback = Some(hear);
        let trace = unsafe { etw::OpenTraceW(&mut file) };
        if trace.Value == INVALID_HANDLE_VALUE as usize as u64 {
            return Err(Miss::NoPermission);
        }
        // Ends when the session does, which is before the scope does.
        scope.spawn(move || unsafe {
            etw::ProcessTrace(&trace, 1, null(), null());
            etw::CloseTrace(trace);
        });
        watch(&heard)
    })
}

fn watch(heard: &Heard) -> Result<Run, Miss> {
    let clear = || heard.lock().map(|mut heard| heard.clear()).is_ok();
    let begin = Instant::now();
    let (mut game, mut since) = (None, Instant::now());
    let game = loop {
        std::thread::sleep(Duration::from_millis(250));
        let now = whole_screen();
        if now != game || now.is_none() {
            (game, since) = (now, Instant::now());
            clear();
        }
        // The desktop fills the screen too, but shows almost nothing new.
        if since.elapsed() >= Duration::from_secs(WARM_UP) {
            if let Some(game) = game {
                if best(heard, game).len() >= 100 {
                    break game;
                }
            }
            since = Instant::now();
            clear();
        }
        if begin.elapsed() >= Duration::from_secs(PATIENCE * 60) {
            return Err(Miss::NoGame);
        }
    };
    unsafe { MessageBeep(ui::MB_OK) };
    clear();
    let begin = Instant::now();
    while begin.elapsed() < Duration::from_secs(LENGTH) {
        std::thread::sleep(Duration::from_millis(250));
        if whole_screen() != Some(game) {
            return Err(Miss::LeftGame);
        }
    }
    unsafe { MessageBeep(ui::MB_ICONASTERISK) };
    run_of(best(heard, game))
}

/// The window of this process that shows the most. The kernel's count is only
/// for games that nothing else hears.
fn best(heard: &Heard, process: u32) -> Vec<i64> {
    let Ok(heard) = heard.lock() else {
        return Vec::new();
    };
    let own = heard.iter().filter(|((from, _), _)| *from == process);
    let (kernel, windows): (Vec<_>, Vec<_>) = own.partition(|((_, window), _)| *window == 0);
    let most = windows.into_iter().map(|(_, moments)| moments);
    let most = most.max_by_key(|moments| moments.len());
    most.filter(|moments| moments.len() >= 100)
        .or(kernel.first().map(|(_, moments)| *moments))
        .cloned()
        .unwrap_or_default()
}

/// The process whose window in front covers a whole screen.
fn whole_screen() -> Option<u32> {
    unsafe {
        let window = ui::GetForegroundWindow();
        let (mut area, mut process): (RECT, u32) = (zeroed(), 0);
        let mut screen = gdi::MONITORINFO {
            cbSize: size_of::<gdi::MONITORINFO>() as u32,
            ..Default::default()
        };
        let on = gdi::MonitorFromWindow(window, gdi::MONITOR_DEFAULTTONEAREST);
        if window.is_null()
            || ui::GetWindowRect(window, &mut area) == 0
            || gdi::GetMonitorInfoW(on, &mut screen) == 0
        {
            return None;
        }
        let all = screen.rcMonitor;
        let covers = area.left <= all.left
            && area.top <= all.top
            && area.right >= all.right
            && area.bottom >= all.bottom;
        ui::GetWindowThreadProcessId(window, &mut process);
        (covers && process != 0).then_some(process)
    }
}
