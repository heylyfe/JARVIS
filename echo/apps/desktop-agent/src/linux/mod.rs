//! Echo's hands on Linux. `serve` is only the brain; on Windows Echo's own
//! program looks at the screen and moves the mouse for it, here this does.
//!
//! `desktop-agent echo` keeps both running while Echo is on in the settings:
//! the brain, and `desktop-agent hands`, one session with it. What happens
//! comes out as one JSON line each (`label`, `say`, `confirm`, ...), and the
//! answers go in as JSON lines, as Echo's own programs do it.

use std::io::{BufRead, BufReader, IsTerminal, Write};
use std::process::{Child, Command, ExitCode, Stdio};
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use freefall_client_core::backend::{Backends, Capture, Input};
use freefall_client_core::owner::OwnerToken;
use freefall_client_core::privacy::element_table;
use freefall_client_core::protocol::Mode;
use freefall_client_core::runner::{self, Args, RunHooks};
use freefall_client_core::safety::{ConfirmAnswer, Confirmer, PendingConfirm};
use freefall_linux::monitor::{ChannelMonitor, Signal};
use freefall_linux::x11::{start_monitor, X11Capture, XTestInput, X11};
use serde_json::{json, Value};

pub mod apps;
mod desk;
pub(crate) mod keys;
mod kwin;
mod x11;

use desk::{Desk, Hands, Pictures, Probe, Things};

const BRAIN: &str = "ws://127.0.0.1:8765/v1/session";
const TOKEN: &str = "FREEFALL_OWNER_TOKEN";
/// `linux` in front, so that Echo knows the keys and the rules of the system.
const NAME: &str = "freefall-linux/0.1";

/// The question shows on the pill, which answers through `confirm`. Nobody
/// there: when the time is up it is a no.
struct Outside;
struct Question(Instant);

impl Confirmer for Outside {
    fn ask(&mut self, _: &str, seconds: f64) -> Result<Box<dyn PendingConfirm>, String> {
        Ok(Box::new(Question(Instant::now() + Duration::from_secs_f64(seconds.clamp(1.0, 120.0)))))
    }
}

impl PendingConfirm for Question {
    fn answer(&mut self) -> Option<ConfirmAnswer> {
        (Instant::now() >= self.0).then_some(ConfirmAnswer::TimedOut)
    }
    fn close(&mut self) {}
}

/// The screen, the names on it, the mouse and the keys of this desktop.
fn backends(tell: std::sync::mpsc::Sender<Signal>) -> Result<Backends, String> {
    let (capture, input, hand, desk): (Box<dyn Capture>, Box<dyn Input>, Box<dyn Input>, Rc<dyn Desk>) = if std::env::var_os("WAYLAND_DISPLAY").is_some() {
        let kwin = Rc::new(kwin::Kwin::new(tell).map_err(|error| format!("Echo needs KDE, or a desktop on X11: {error}"))?);
        let hand = || Ok::<_, String>(Box::new(Hands { input: kwin::Hand::new(kwin.clone())?, desk: kwin.clone() }));
        let (input, second) = (hand()?, hand()?);
        let eyes = kwin::Eyes { kwin: kwin.clone(), pictures: Pictures::default() };
        (Box::new(eyes), input, second, kwin)
    } else {
        start_monitor(tell)?;
        let desk: Rc<dyn Desk> = Rc::new(x11::Screen::new()?);
        let hand = || Ok::<_, String>(Box::new(Hands { input: XTestInput::new(X11::connect()?)?, desk: desk.clone() }));
        let (input, second) = (hand()?, hand()?);
        let capture = X11Capture::new(X11::connect()?, None)?;
        let eyes = x11::Eyes { capture, desk: desk.clone(), pictures: Pictures::default() };
        (Box::new(eyes), input, second, desk)
    };
    Ok(Backends { capture, ax: Box::new(Things::new(desk.clone(), hand)?), input, probe: Box::new(Probe(desk)) })
}

/// What Echo sees in the window in front after some seconds, to find out why it misses something.
pub fn look(seconds: u64) -> Result<(), String> {
    let mut there = backends(ChannelMonitor::new().1)?;
    std::thread::sleep(Duration::from_secs(seconds));
    there.capture.refresh();
    let front = there.probe.frontmost().ok_or("no window is in front")?;
    let region = there.capture.display_bounds(1).ok_or("no screen")?;
    let size = [region[2] as u32, region[3] as u32];
    let began = Instant::now();
    let tree = there.ax.tree(front, region, size)?;
    let (table, _) = element_table(&tree, front, size);
    println!("{:?}: {} things in {:?}", there.probe.front_title(), table.len(), began.elapsed());
    for thing in table {
        println!("{} {:?} at {},{} {}x{}", thing.role, thing.title.or(thing.label), thing.x, thing.y, thing.w, thing.h);
    }
    Ok(())
}

/// One session with the brain, until it ends.
pub fn hands() -> Result<(), String> {
    let (mut person, tell) = ChannelMonitor::new();
    let backends = backends(tell)?;
    let args = Args {
        brain: BRAIN.into(),
        mode: Mode::Drive,
        serve: true,
        owner: OwnerToken::from_env(),
        ..runner::parse_args(&[])?
    };
    let hooks = RunHooks {
        user_events: Box::new(move || person.drain()),
        confirmer: Some(Box::new(Outside)),
        ..RunHooks::fake()
    };
    runner::run_with_output(NAME, &args, backends, hooks, |line| {
        println!("{line}");
        let _ = std::io::stdout().flush();
    })
}

// ------------------------------------------------------------------ keeping it running

struct Program(Child);

impl Drop for Program {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

impl Program {
    fn ended(&mut self) -> bool {
        !matches!(self.0.try_wait(), Ok(None))
    }
}

fn say(event: Value) {
    println!("{event}");
    let _ = std::io::stdout().flush();
}

/// Where the answers go: the input of the session that runs now, and the
/// question that is open.
#[derive(Default)]
struct Ear {
    session: Option<std::process::ChildStdin>,
    question: Option<Value>,
}

type Shared = Arc<Mutex<Ear>>;

fn lock(ear: &Shared) -> std::sync::MutexGuard<'_, Ear> {
    ear.lock().unwrap_or_else(|broken| broken.into_inner())
}

/// A JSON line as it is; in a terminal also `yes`, `no` and `stop`.
fn understood(line: &str, question: Option<&Value>) -> Option<Value> {
    let answer = |approved| question.map(|id| json!({"op": "confirm", "confirm_id": id, "approved": approved}));
    match line.trim().to_lowercase().as_str() {
        "y" | "yes" => answer(true),
        "n" | "no" => answer(false),
        "stop" => Some(json!({"op": "stop"})),
        _ => serde_json::from_str(line).ok().filter(Value::is_object),
    }
}

fn listen(ear: &Shared) {
    for line in std::io::stdin().lock().lines().map_while(Result::ok) {
        let mut ear = lock(ear);
        let Some(asked) = understood(&line, ear.question.as_ref()) else { continue };
        if let Some(session) = &mut ear.session {
            let _ = writeln!(session, "{asked}").and_then(|()| session.flush());
        }
    }
}

fn start(own: &std::path::Path, what: &str, token: &str) -> Result<Child, String> {
    let brain = what == "serve";
    Command::new(own)
        .arg(what)
        .env(TOKEN, token)
        .stdin(if brain { Stdio::null() } else { Stdio::piped() })
        .stdout(if brain { Stdio::null() } else { Stdio::piped() })
        .spawn()
        .map_err(|error| format!("could not start {}: {error}", own.display()))
}

/// Begins one session and passes on what it says, until it ends.
fn session(own: &std::path::Path, token: &str, ear: &Shared) -> Result<Program, String> {
    let mut child = start(own, "hands", token)?;
    lock(ear).session = child.stdin.take();
    let said = child.stdout.take().ok_or("no output")?;
    let ear = ear.clone();
    std::thread::spawn(move || {
        for line in BufReader::new(said).lines().map_while(Result::ok) {
            let Ok(event) = serde_json::from_str::<Value>(&line) else { continue };
            match event["ev"].as_str() {
                Some("confirm") => lock(&ear).question = Some(event["confirm_id"].clone()),
                Some("confirm.resolved") => lock(&ear).question = None,
                _ => {}
            }
            say(event);
        }
    });
    Ok(Program(child))
}

/// Between two tries when Echo cannot begin.
const LONGEST: Duration = Duration::from_secs(60);

/// Until whoever started it closes its input.
pub fn keep() -> ExitCode {
    let own = match std::env::current_exe() {
        Ok(own) => own,
        Err(error) => {
            eprintln!("{error}");
            return ExitCode::FAILURE;
        }
    };
    let terminal = std::io::stdin().is_terminal();
    let ear = Shared::default();
    let (closed, gone) = std::sync::mpsc::channel::<()>();
    let listening = ear.clone();
    std::thread::spawn(move || {
        listen(&listening);
        drop(closed);
    });
    let token = crate::control::new_token();
    let mut running: Option<(crate::EchoSettings, Program)> = None;
    let mut hands: Option<(Program, Instant)> = None;
    let mut wait = Duration::from_secs(1);
    let mut next = Instant::now();
    let mut told = None;
    loop {
        // Off, another model, or the brain ended: begin again from there.
        let wanted = crate::EchoSettings::load(None);
        let same = matches!((&wanted, &running), (Ok(wanted), Some((now, _))) if wanted == now);
        if !same || running.as_mut().is_some_and(|(_, brain)| brain.ended()) {
            hands = None;
            running = None;
        }
        let problem = match wanted {
            Err(why) => Some(why),
            Ok(_) if Instant::now() < next => told.clone(),
            Ok(settings) => (|| {
                if running.is_none() {
                    running = Some((settings, Program(start(&own, "serve", &token)?)));
                    // It listens within moments; a session that is too early is tried again.
                    std::thread::sleep(Duration::from_millis(500));
                }
                if let Some((session, began)) = &mut hands {
                    if !session.ended() {
                        return Ok(());
                    }
                    lock(&ear).question = None;
                    wait = if began.elapsed() > Duration::from_secs(10) { Duration::from_secs(1) } else { (wait * 2).min(LONGEST) };
                    next = Instant::now() + wait;
                    hands = None;
                    return Ok(());
                }
                hands = Some((session(&own, &token, &ear)?, Instant::now()));
                Ok(())
            })()
            .err(),
        };
        if problem != told {
            match &problem {
                Some(why) if terminal => eprintln!("{why}"),
                Some(why) => say(json!({"ev": "off", "message": why})),
                None => say(json!({"ev": "on"})),
            }
            told = problem;
        }
        let pause = Duration::from_millis(if running.is_some() { 1000 } else { 2000 });
        if gone.recv_timeout(pause) == Err(std::sync::mpsc::RecvTimeoutError::Disconnected) {
            return ExitCode::SUCCESS;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers_from_the_pill_and_from_a_terminal() {
        let id = json!("k_1");
        let yes = json!({"op": "confirm", "confirm_id": "k_1", "approved": true});
        assert_eq!(understood("yes", Some(&id)), Some(yes.clone()));
        assert_eq!(understood(&yes.to_string(), None), Some(yes));
        assert_eq!(understood("no", Some(&id)).unwrap()["approved"], false);
        assert_eq!(understood("yes", None), None, "nothing was asked");
        assert_eq!(understood("hello", Some(&id)), None);
    }

    #[test]
    fn a_question_nobody_answers_is_a_no() {
        let mut open = Outside.ask("Delete it?", 30.0).unwrap();
        assert_eq!(open.answer(), None);
        assert_eq!(Question(Instant::now()).answer(), Some(ConfirmAnswer::TimedOut));
    }
}
