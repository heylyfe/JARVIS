use desktop_agent::indicator::run_with;
use jarvis_pill::{EchoButton, EchoConfig, EchoEvent, EchoFrame, EchoMode, EchoRenderer, SendCard};
use notifications_core::{FixedActivity, FixedPresence, PolicyState, SystemPresence};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

#[derive(Clone, Debug, PartialEq)]
enum RenderLog {
    Show(EchoFrame),
    Hide,
}

#[derive(Clone, Default)]
struct FakeRenderer {
    log: Arc<Mutex<Vec<RenderLog>>>,
    refresh: Arc<AtomicBool>,
    pressed: Arc<Mutex<Option<usize>>>,
}

impl EchoRenderer for FakeRenderer {
    type Error = String;

    fn show(&mut self, frame: &EchoFrame) -> Result<(), Self::Error> {
        self.log
            .lock()
            .unwrap()
            .push(RenderLog::Show(frame.clone()));
        Ok(())
    }

    fn hide(&mut self) -> Result<(), Self::Error> {
        self.log.lock().unwrap().push(RenderLog::Hide);
        Ok(())
    }

    fn pump(&mut self) -> Result<bool, Self::Error> {
        Ok(self.refresh.swap(false, Ordering::SeqCst))
    }

    fn pressed(&mut self) -> Option<usize> {
        self.pressed.lock().unwrap().take()
    }
}

struct Harness {
    events: Sender<EchoEvent>,
    stop: Sender<()>,
    renderer: FakeRenderer,
    presses: Receiver<EchoButton>,
    thread: Option<JoinHandle<()>>,
}

impl Harness {
    fn start(config: EchoConfig) -> Self {
        let (events, event_receiver) = channel();
        let (stop, stop_receiver) = channel();
        let renderer = FakeRenderer::default();
        let mut thread_renderer = renderer.clone();
        let (pressed, presses) = channel();
        let thread = std::thread::spawn(move || {
            run_with(
                event_receiver,
                stop_receiver,
                &mut thread_renderer,
                FixedActivity::new(PolicyState::Normal),
                FixedPresence(SystemPresence::Available),
                config,
                move |button| {
                    let _ = pressed.send(button);
                },
            )
            .unwrap();
        });
        Self {
            events,
            stop,
            renderer,
            presses,
            thread: Some(thread),
        }
    }

    fn wait_for(&self, predicate: impl Fn(&[RenderLog]) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < deadline {
            if predicate(&self.renderer.log.lock().unwrap()) {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!(
            "renderer log did not match: {:?}",
            self.renderer.log.lock().unwrap()
        );
    }

    fn finish(&mut self) {
        let _ = self.stop.send(());
        if let Some(thread) = self.thread.take() {
            thread.join().unwrap();
        }
    }

    fn disconnect(&mut self) {
        let (replacement, receiver) = channel();
        drop(receiver);
        self.events = replacement;
        if let Some(thread) = self.thread.take() {
            thread.join().unwrap();
        }
    }
}

impl Drop for Harness {
    fn drop(&mut self) {
        let _ = self.stop.send(());
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[test]
fn fake_session_renders_and_stop_hides() {
    let mut harness = Harness::start(EchoConfig {
        reduced_motion: true,
        ..EchoConfig::default()
    });
    harness
        .events
        .send(EchoEvent::Connected {
            mode: EchoMode::Guide,
        })
        .unwrap();
    harness.events.send(EchoEvent::Pointing).unwrap();
    harness.wait_for(|log| {
        log.iter().any(
            |entry| matches!(entry, RenderLog::Show(frame) if frame.label == "Echo · pointing"),
        )
    });
    harness.finish();
    assert!(matches!(
        harness.renderer.log.lock().unwrap().last(),
        Some(RenderLog::Hide)
    ));
}

#[test]
fn session_channel_disconnect_hides() {
    let mut harness = Harness::start(EchoConfig {
        reduced_motion: true,
        ..EchoConfig::default()
    });
    harness
        .events
        .send(EchoEvent::Connected {
            mode: EchoMode::Drive,
        })
        .unwrap();
    harness.events.send(EchoEvent::Acting).unwrap();
    harness.wait_for(|log| {
        log.iter()
            .any(|entry| matches!(entry, RenderLog::Show(frame) if frame.outline.is_some()))
    });
    harness.disconnect();
    assert!(matches!(
        harness.renderer.log.lock().unwrap().last(),
        Some(RenderLog::Hide)
    ));
}

#[test]
fn silent_session_hits_the_watchdog_and_hides() {
    let mut harness = Harness::start(EchoConfig {
        reduced_motion: true,
        watchdog_timeout: Duration::from_millis(80),
        ..EchoConfig::default()
    });
    harness
        .events
        .send(EchoEvent::Connected {
            mode: EchoMode::Drive,
        })
        .unwrap();
    harness.events.send(EchoEvent::Acting).unwrap();
    harness.wait_for(|log| {
        log.iter()
            .any(|entry| matches!(entry, RenderLog::Show(frame) if frame.outline.is_some()))
    });
    harness.wait_for(|log| {
        log.iter()
            .filter(|entry| matches!(entry, RenderLog::Hide))
            .count()
            >= 1
    });
    assert!(harness.events.send(EchoEvent::Heartbeat).is_ok());
    harness.finish();
    assert!(matches!(
        harness.renderer.log.lock().unwrap().last(),
        Some(RenderLog::Hide)
    ));
}

#[test]
fn renderer_refresh_replays_an_unchanged_frame() {
    let mut harness = Harness::start(EchoConfig {
        reduced_motion: true,
        ..EchoConfig::default()
    });
    harness
        .events
        .send(EchoEvent::Connected {
            mode: EchoMode::Guide,
        })
        .unwrap();
    harness.events.send(EchoEvent::Pointing).unwrap();
    harness.wait_for(|log| {
        log.iter()
            .filter(|entry| matches!(entry, RenderLog::Show(_)))
            .count()
            == 1
    });
    let first = harness
        .renderer
        .log
        .lock()
        .unwrap()
        .iter()
        .find_map(|entry| match entry {
            RenderLog::Show(frame) => Some(frame.clone()),
            RenderLog::Hide => None,
        })
        .unwrap();
    harness.renderer.refresh.store(true, Ordering::SeqCst);
    harness.wait_for(|log| {
        log.iter()
            .filter(|entry| matches!(entry, RenderLog::Show(_)))
            .count()
            >= 2
    });
    let log = harness.renderer.log.lock().unwrap();
    let frames = log
        .iter()
        .filter_map(|entry| match entry {
            RenderLog::Show(frame) => Some(frame.clone()),
            RenderLog::Hide => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(frames, vec![first.clone(), first]);
    drop(log);
    harness.finish();
}

#[test]
fn taking_the_mouse_offers_a_button_and_pressing_it_goes_on() {
    let mut harness = Harness::start(EchoConfig::default());
    for event in [
        EchoEvent::Connected {
            mode: EchoMode::Drive,
        },
        EchoEvent::Acting,
        EchoEvent::Paused,
    ] {
        harness.events.send(event).unwrap();
    }
    harness.wait_for(|log| {
        log.iter().any(|entry| {
            matches!(entry, RenderLog::Show(frame)
                if frame.label == "Want me to continue?" && frame.state.button() == Some("Continue"))
        })
    });
    assert!(harness.presses.try_recv().is_err());
    *harness.renderer.pressed.lock().unwrap() = Some(0);
    let pressed = harness.presses.recv_timeout(Duration::from_secs(2));
    assert_eq!(pressed, Ok(EchoButton::GoOn));
    harness.finish();
}

#[test]
fn a_message_card_shows_with_the_pill_off_and_a_quick_click_does_not_count() {
    let mut harness = Harness::start(EchoConfig {
        show_pill: false,
        show_outline: false,
        ..EchoConfig::default()
    });
    let card = SendCard {
        id: 7,
        text: "See you at 5".into(),
        ..SendCard::default()
    };
    for event in [
        EchoEvent::Connected {
            mode: EchoMode::Drive,
        },
        EchoEvent::Acting,
        EchoEvent::Sending(Arc::new(card)),
    ] {
        harness.events.send(event).unwrap();
    }
    let has_card =
        |entry: &RenderLog| matches!(entry, RenderLog::Show(frame) if frame.card.is_some());
    harness.wait_for(|log| log.iter().any(has_card));
    let press = |index| *harness.renderer.pressed.lock().unwrap() = Some(index);
    press(0);
    let quick = harness.presses.recv_timeout(Duration::from_millis(600));
    assert!(quick.is_err(), "{quick:?}");
    for (index, yes) in [(1, false), (0, true)] {
        press(index);
        let pressed = harness.presses.recv_timeout(Duration::from_secs(2));
        assert_eq!(pressed, Ok(EchoButton::Send { card: 7, yes }));
    }
    harness.finish();
}

#[test]
fn freeze_and_resume_pill_buttons_send_their_actions() {
    let mut harness = Harness::start(EchoConfig::default());
    harness
        .events
        .send(EchoEvent::Connected {
            mode: EchoMode::Drive,
        })
        .unwrap();
    harness.events.send(EchoEvent::Acting).unwrap();
    harness.wait_for(|log| {
        log.iter().any(|entry| {
            matches!(entry, RenderLog::Show(frame) if frame.state.button() == Some("Freeze"))
        })
    });
    *harness.renderer.pressed.lock().unwrap() = Some(0);
    assert_eq!(
        harness.presses.recv_timeout(Duration::from_secs(2)),
        Ok(EchoButton::Freeze)
    );
    harness.events.send(EchoEvent::Frozen).unwrap();
    harness.wait_for(|log| {
        log.iter().any(|entry| {
            matches!(entry, RenderLog::Show(frame) if frame.state.button() == Some("Resume"))
        })
    });
    *harness.renderer.pressed.lock().unwrap() = Some(0);
    assert_eq!(
        harness.presses.recv_timeout(Duration::from_secs(2)),
        Ok(EchoButton::Resume)
    );
    harness.finish();
}
