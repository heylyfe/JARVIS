use jarvis_pill::{EchoButton, EchoConfig, EchoEvent, EchoFrame, EchoModel, EchoRenderer, SEND};
use notifications_core::{ActivityPoll, PolicyState, SystemPresence, SystemPresenceSource};
use settings::PerUserConfigBackend;
use std::fmt::Display;
use std::path::Path;
#[cfg(windows)]
use std::sync::mpsc::channel;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

#[cfg(windows)]
use jarvis_pill::windows::Overlay;
#[cfg(windows)]
use notifications_core::windows::WindowsPresence;
#[cfg(windows)]
use notifications_core::ResourceEngineActivity;
#[cfg(windows)]
use resource_engine::PolicyConfig;
#[cfg(windows)]
use resource_engine_bench::sensors::{SensorOptions, WindowsSensorSource};

/// A card counts from this long after it came.
const SETTLES: Duration = Duration::from_millis(500);

pub fn load_config(path: Option<&Path>) -> Result<EchoConfig, String> {
    if let Some(mut backend) = crate::settings::jarvis_backend_for(path)? {
        return jarvis_pill::settings::echo_config_from_backend(&mut backend)
            .map_err(|error| format!("could not read Echo indicator Settings: {error}"));
    }
    let path = match path {
        Some(path) => path.to_path_buf(),
        None => PerUserConfigBackend::default_path().map_err(|error| error.to_string())?,
    };
    let mut backend = PerUserConfigBackend::new(path);
    jarvis_pill::settings::echo_config_from_backend(&mut backend)
        .map_err(|error| format!("could not read Echo indicator Settings: {error}"))
}

pub fn run_with<R, A, P>(
    events: Receiver<EchoEvent>,
    stop: Receiver<()>,
    renderer: &mut R,
    mut activity: A,
    presence: P,
    config: EchoConfig,
    press: impl Fn(EchoButton),
) -> Result<(), String>
where
    R: EchoRenderer,
    R::Error: Display,
    A: ActivityPoll,
    P: SystemPresenceSource,
{
    let mut model = EchoModel::new(config, Instant::now());
    let mut activity_state = PolicyState::Gaming;
    let mut presence_state = SystemPresence::Available;
    let mut last_activity = None;
    let mut last_presence = None;
    let mut last_frame: Option<EchoFrame> = None;
    let mut card: Option<(u64, Instant)> = None;
    loop {
        match stop.try_recv() {
            Ok(()) | Err(TryRecvError::Disconnected) => break,
            Err(TryRecvError::Empty) => {}
        }
        let now = Instant::now();
        if last_activity
            .is_none_or(|at| now.saturating_duration_since(at) >= Duration::from_secs(1))
        {
            match activity.poll() {
                Ok(state) => activity_state = state,
                Err(error) => {
                    activity_state = PolicyState::Gaming;
                    eprintln!("Echo indicator: Resource Engine unavailable; hiding: {error}");
                }
            }
            last_activity = Some(now);
        }
        if last_presence
            .is_none_or(|at| now.saturating_duration_since(at) >= Duration::from_millis(200))
        {
            presence_state = presence.system_presence();
            last_presence = Some(now);
        }
        model.set_presence(presence_state, activity_state);
        for event in events.try_iter() {
            model.apply(event, now);
        }
        model.tick(now);
        let next_frame = model.frame(now);
        let refresh = match renderer.pump() {
            Ok(refresh) => refresh,
            Err(error) => {
                let _ = renderer.hide();
                return Err(format!("Echo indicator message pump failed: {error}"));
            }
        };
        if let Some(button) = renderer.pressed() {
            match card {
                None => {
                    if let Some(action) = last_frame
                        .as_ref()
                        .and_then(|frame| frame.state.button_action())
                    {
                        press(action);
                    }
                }
                // A click that was meant for what the card came over.
                Some((_, since)) if since.elapsed() < SETTLES => {}
                Some((card, _)) => press(EchoButton::Send {
                    card,
                    yes: button == SEND,
                }),
            }
        }
        if next_frame != last_frame || (refresh && next_frame.is_some()) {
            let result = match &next_frame {
                Some(frame) => renderer.show(frame),
                None => renderer.hide(),
            };
            if let Err(error) = result {
                let _ = renderer.hide();
                return Err(format!("Echo indicator renderer failed: {error}"));
            }
            let id = next_frame
                .as_ref()
                .and_then(|frame| Some(frame.card.as_ref()?.id));
            if id != card.map(|(id, _)| id) {
                card = id.map(|id| (id, Instant::now()));
            }
            last_frame = next_frame;
        }
        let wait = model
            .next_wakeup(now)
            .map(|next| next.saturating_duration_since(now))
            .unwrap_or(Duration::from_millis(100))
            .clamp(Duration::from_millis(16), Duration::from_millis(100));
        match events.recv_timeout(wait) {
            Ok(event) => model.apply(event, Instant::now()),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }
    renderer
        .hide()
        .map_err(|error| format!("Echo indicator hide failed: {error}"))
}

#[derive(Default)]
pub struct IndicatorHandle {
    stop: Option<Sender<()>>,
    thread: Option<JoinHandle<()>>,
}

impl Drop for IndicatorHandle {
    fn drop(&mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
        if let Some(thread) = self.thread.take() {
            if thread.join().is_err() {
                eprintln!("Echo indicator thread panicked; its windows were destroyed");
            }
        }
    }
}

#[cfg(windows)]
/// `press` runs when the person presses a button. The card with a message
/// needs this thread too, so it starts with both indicators off.
pub fn start(
    events: Receiver<EchoEvent>,
    config: EchoConfig,
    press: impl Fn(EchoButton) + Send + 'static,
) -> IndicatorHandle {
    let (stop, stopped) = channel();
    let thread = std::thread::Builder::new()
        .name("echo-indicator".to_string())
        .spawn(move || {
            if let Err(error) = run_windows(events, stopped, config, press) {
                eprintln!("Echo indicator stopped: {error}");
            }
        });
    match thread {
        Ok(thread) => IndicatorHandle {
            stop: Some(stop),
            thread: Some(thread),
        },
        Err(error) => {
            eprintln!("Echo indicator could not start: {error}");
            IndicatorHandle::default()
        }
    }
}

#[cfg(not(windows))]
pub fn start(
    _events: Receiver<EchoEvent>,
    _config: EchoConfig,
    _press: impl Fn(EchoButton) + Send + 'static,
) -> IndicatorHandle {
    // On Linux the pill of JARVIS shows it.
    if !cfg!(target_os = "linux") {
        eprintln!("Echo indicator overlay requires Windows; no overlay was started");
    }
    IndicatorHandle::default()
}

#[cfg(windows)]
fn run_windows(
    events: Receiver<EchoEvent>,
    stop: Receiver<()>,
    config: EchoConfig,
    press: impl Fn(EchoButton),
) -> Result<(), String> {
    let mut renderer = Overlay::new().map_err(|error| error.to_string())?;
    let sensors = WindowsSensorSource::new(SensorOptions::default())?;
    let activity = ResourceEngineActivity::new(PolicyConfig::default(), sensors)?;
    run_with(
        events,
        stop,
        &mut renderer,
        activity,
        WindowsPresence,
        config,
        press,
    )
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_card_knows_the_clicks_of_echo_itself() {
        let tag = freefall_client_core::safety::EVENT_TAG;
        assert_eq!(jarvis_pill::ECHO_INPUT as i64, tag);
    }
}
