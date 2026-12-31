use crate::guide::{self, Guide, Kind};
use crate::outgoing::Outgoing;
use crate::phrases::{correction, CHANGED};
use crate::planner::DEFAULT_MAX_ACTIONS;
use crate::risk::LineGate;
use crate::settings::EchoSettings;
use crate::speed::{FinishedTask, LocalState, RecordedStep};
use crate::takeover::{StartWatch, Watch};
use crate::talk::DONE;
use crate::uia::{normalize, ElementExpectation, ScreenFingerprint, UiaCache};
use crate::vision::{NamedClickResolver, VisionResolver};
use crate::waits::{self, Waits};
use crate::{
    check_parsed, Checked, PlanContext, PlanDirective, Planner, PlannerCancellation, PlannerConfig,
};
use freefall_client_core::media::{self, MediaKind};
use freefall_client_core::owner::{self, OwnerToken, Role};
use freefall_client_core::protocol::brain::{self, ClientEvent, Incoming as ClientIncoming};
use freefall_client_core::protocol::{self, ev, Mode as ClientMode, NackScope};
use freefall_client_core::transport::{Incoming, Transport};
use freefall_gate::Rules;
use freefall_lines::elements::{ElementStore, ElementTable};
use freefall_lines::{parse_line, Command, LineParser, Parsed};
use jarvis_pill::{EchoButton, EchoEvent, EchoMode, SendCard};
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::hash_map::DefaultHasher;
use std::collections::{BTreeMap, VecDeque};
use std::hash::{Hash, Hasher};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{
    channel, sync_channel, Receiver, RecvTimeoutError, Sender, SyncSender, TryRecvError,
};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use tungstenite::protocol::frame::coding::CloseCode;
use tungstenite::protocol::{CloseFrame, Role as WsRole};
use tungstenite::{Message, WebSocket};

pub const DEFAULT_SESSION_PORT: u16 = 8765;
/// A task stops after this many looks at the screen, or this much time.
pub const MAX_TURNS: usize = 30;
const MAX_TASK_TIME: Duration = Duration::from_secs(10 * 60);
/// The client marks the frame on which the screen came to rest after a
/// command, at the latest after 0.85 s. Without such a frame, this counts.
const REST: Duration = Duration::from_secs(1);
/// The same lines this many times in a row, with nothing changing on screen.
const MAX_REPEATS: usize = 3;
/// Actions in a row with the same screen or focused window stop the task.
const NO_PROGRESS_LIMIT: usize = 3;
/// Plain key presses that may repeat in a row (moving through a list).
const MAX_KEY_REPEATS: usize = 3;
const MAX_FRAME_BYTES: usize = 8 * 1024 * 1024;
const MAX_TEXT_BYTES: usize = 1024 * 1024;
/// How long an Echo session socket may sit idle or block a write.
const SESSION_SOCKET_TIMEOUT: Duration = Duration::from_secs(60);
const SESSION_TIMEOUT_REASON: &str =
    "The Echo connection timed out because the other side stopped answering.";
const POLL_INTERVAL: Duration = Duration::from_millis(20);
const PLANNER_RECLAIM_TIMEOUT: Duration = Duration::from_millis(100);
/// Why a task waits during the panic stop.
const FROZEN_WHY: &str = "actions frozen";
/// How long a plan waits for the person to let go of the talk key.
const EARLY: Duration = Duration::from_secs(10);
/// How long a task whose first step already ran waits for the rest.
const AHEAD: Duration = Duration::from_secs(30);
/// How long a message waits for a yes, and more for each letter to read.
const SEND_WAITS: Duration = Duration::from_secs(30);
const READ_LETTER: Duration = Duration::from_millis(80);
/// How long a task waits for something to show on the screen.
const WAITS: Duration = Duration::from_secs(60 * 60);
const HEARTBEAT_INTERVAL: Duration = Duration::from_millis(500);
static NEXT_SESSION_ID: AtomicU64 = AtomicU64::new(1);

#[derive(Clone, Default)]
pub struct SessionHandle {
    inner: Arc<Mutex<Hub>>,
    local: Option<LocalState>,
}

#[derive(Default)]
struct Hub {
    sender: Option<Sender<ControlTask>>,
    tasks: BTreeMap<u64, Value>,
    events: Vec<SyncSender<EchoEvent>>,
}

enum Ask {
    Run,
    /// Plan this now; the person may still be talking.
    Prepare,
    Stop,
    /// The person pressed Continue after taking the mouse.
    GoOn,
    /// Stop every mouse and keyboard action at once.
    Freeze,
    /// Go on again after a freeze.
    Resume,
    /// Take back the last action of the job with this id.
    UndoJob { id: u64 },
    /// They pressed a button on the card that shows a message.
    Send {
        card: u64,
        yes: bool,
    },
    /// The person started to talk while it works.
    Hold,
    /// What they said changes the request, or is "continue" when empty.
    Change,
    /// Another AI program asks; its own lines, if it wrote any.
    Agent {
        name: String,
        lines: Option<String>,
    },
}

struct ControlTask {
    text: String,
    mode: crate::Mode,
    ask: Ask,
    reply: Sender<Result<Value, String>>,
    cancelled: Arc<AtomicBool>,
}

impl SessionHandle {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_local_state(local: LocalState) -> Self {
        Self {
            inner: Arc::new(Mutex::new(Hub::default())),
            local: Some(local),
        }
    }

    fn wrap_planner(&self, planner: Box<dyn Planner>) -> Box<dyn Planner> {
        match &self.local {
            Some(local) => Box::new(crate::SpeedPlanner::new(planner, local.clone())),
            None => planner,
        }
    }

    fn local(&self) -> Result<LocalState, String> {
        self.local
            .clone()
            .ok_or_else(|| "local Echo history is not enabled for this session".to_string())
    }

    pub fn save_macro(&self, id: u64, name: &str) -> Result<Value, String> {
        let macro_value = self.local()?.save_macro(id, name)?;
        Ok(json!({
            "name": macro_value.name,
            "task": macro_value.task,
            "steps": macro_value.steps.len(),
        }))
    }

    pub fn history(&self) -> Result<Value, String> {
        Ok(crate::speed::history_value(&self.local()?.history()?))
    }

    pub fn forget_history(&self) -> Result<Value, String> {
        self.local()?.forget_history()?;
        if let Ok(mut hub) = self.inner.lock() {
            hub.tasks.clear();
        }
        Ok(json!({ "forgotten": true }))
    }

    pub fn run_task(&self, text: &str, mode: crate::Mode) -> Result<Value, String> {
        self.ask(text, mode, Ask::Run)
    }

    fn ask(&self, text: &str, mode: crate::Mode, ask: Ask) -> Result<Value, String> {
        let sender = self
            .inner
            .lock()
            .map_err(|_| "Echo session lock failed".to_string())?
            .sender
            .clone()
            .ok_or_else(|| "Echo is not connected to a session".to_string())?;
        let (reply, response) = channel();
        let cancelled = Arc::new(AtomicBool::new(false));
        sender
            .send(ControlTask {
                text: text.to_string(),
                mode,
                ask,
                reply,
                cancelled: Arc::clone(&cancelled),
            })
            .map_err(|_| "Echo session is no longer connected".to_string())?;
        match response.recv_timeout(Duration::from_secs(5)) {
            Ok(result) => result,
            Err(_) => {
                cancelled.store(true, Ordering::Release);
                Err("Echo did not answer in time".to_string())
            }
        }
    }

    /// A button on the pill or on the card with a message. Only those call
    /// this, never the control port.
    pub fn press(&self, button: EchoButton) {
        let ask = match button {
            EchoButton::GoOn => Ask::GoOn,
            EchoButton::Freeze => Ask::Freeze,
            EchoButton::Resume => Ask::Resume,
            EchoButton::Send { card, yes } => Ask::Send { card, yes },
        };
        let sender = self.inner.lock().ok().and_then(|hub| hub.sender.clone());
        if let Some(sender) = sender {
            let _ = sender.send(ControlTask {
                text: String::new(),
                mode: crate::Mode::Drive,
                ask,
                reply: channel().0,
                cancelled: Arc::new(AtomicBool::new(false)),
            });
        }
    }

    /// Makes the plan for a task that is probably about to come. It only runs
    /// if `run_task` then gets the same words on the same screen. When the words
    /// begin with opening something and go on, that opens now.
    pub fn prepare(&self, text: &str) -> Result<Value, String> {
        self.ask(text, crate::Mode::Drive, Ask::Prepare)
    }

    /// Waits with the task while the person talks. Null when nothing waits.
    pub fn hold(&self) -> Result<Value, String> {
        self.ask("", crate::Mode::Drive, Ask::Hold)
    }

    /// Changes the task that waits or just ended, or goes on when `said` is
    /// empty. Null when there is nothing to change.
    pub fn change(&self, said: &str) -> Result<Value, String> {
        self.ask(said, crate::Mode::Drive, Ask::Change)
    }

    /// A task from another AI program. The person is asked on screen first.
    pub fn agent_task(
        &self,
        name: &str,
        text: &str,
        lines: Option<String>,
    ) -> Result<Value, String> {
        let name = name.to_string();
        self.ask(text, crate::Mode::Drive, Ask::Agent { name, lines })
    }

    pub fn stop(&self) -> Result<Value, String> {
        self.ask("", crate::Mode::Guide, Ask::Stop)
    }

    /// Freezes every mouse and keyboard action Echo is doing.
    pub fn freeze(&self) -> Result<Value, String> {
        self.ask("", crate::Mode::Guide, Ask::Freeze)
    }

    /// Lets Echo go on after a freeze.
    pub fn resume(&self) -> Result<Value, String> {
        self.ask("", crate::Mode::Guide, Ask::Resume)
    }

    /// Takes back the last action of a finished job.
    pub fn undo_job(&self, id: u64) -> Result<Value, String> {
        self.ask("", crate::Mode::Guide, Ask::UndoJob { id })
    }

    pub fn task_status(&self, id: u64) -> Option<Value> {
        self.inner.lock().ok()?.tasks.get(&id).cloned()
    }

    pub fn tasks(&self) -> Vec<Value> {
        self.inner
            .lock()
            .map(|hub| hub.tasks.values().cloned().collect())
            .unwrap_or_default()
    }

    pub fn subscribe(&self) -> Result<Receiver<EchoEvent>, String> {
        let (sender, receiver) = sync_channel(256);
        self.inner
            .lock()
            .map_err(|_| "Echo session lock failed".to_string())?
            .events
            .push(sender);
        Ok(receiver)
    }

    /// False when nobody can show it.
    fn publish(&self, event: EchoEvent) -> bool {
        self.inner.lock().is_ok_and(|mut hub| {
            hub.events
                .retain(|sender| sender.try_send(event.clone()).is_ok());
            !hub.events.is_empty()
        })
    }

    fn register(&self, sender: Sender<ControlTask>) -> Result<(), String> {
        let mut hub = self
            .inner
            .lock()
            .map_err(|_| "Echo session lock failed".to_string())?;
        if hub.sender.is_some() {
            return Err("another Echo session is already connected".into());
        }
        hub.tasks.clear();
        hub.sender = Some(sender);
        Ok(())
    }

    fn clear(&self) {
        if let Ok(mut hub) = self.inner.lock() {
            hub.sender = None;
        }
    }

    fn update(&self, value: Value) {
        if let Ok(mut hub) = self.inner.lock() {
            if let Some(id) = value.get("task_id").and_then(Value::as_u64) {
                hub.tasks.insert(id, value);
                while hub.tasks.len() > 20 {
                    hub.tasks.pop_first();
                }
            }
        }
    }
}

struct ControlChannel {
    handle: SessionHandle,
    sender: Sender<ControlTask>,
    receiver: Receiver<ControlTask>,
    registered: bool,
}

pub fn bind(port: u16) -> Result<TcpListener, String> {
    TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, port)).map_err(|error| {
        format!("could not bind Echo session listener on 127.0.0.1:{port}: {error}")
    })
}

pub fn serve(
    listener: TcpListener,
    config: PlannerConfig,
    settings_path: Option<PathBuf>,
) -> Result<(), String> {
    serve_inner(listener, config, settings_path, None)
}

pub fn serve_with_handle(
    listener: TcpListener,
    config: PlannerConfig,
    settings_path: Option<PathBuf>,
    handle: SessionHandle,
) -> Result<(), String> {
    serve_inner(listener, config, settings_path, Some(handle))
}

fn serve_inner(
    listener: TcpListener,
    config: PlannerConfig,
    settings_path: Option<PathBuf>,
    handle: Option<SessionHandle>,
) -> Result<(), String> {
    let owner_token = OwnerToken::from_env();
    for stream in listener.incoming() {
        let stream = stream.map_err(|error| error.to_string())?;
        let config = config.clone();
        let owner_token = owner_token.clone();
        let handle = handle.clone();
        let settings_path = settings_path.clone();
        std::thread::spawn(move || {
            // Read again for every session, so turning Drive off in Settings works
            // without a restart. Unreadable settings mean Drive is off.
            let settings = EchoSettings::load(settings_path.as_deref()).unwrap_or_else(|error| {
                eprintln!("{error}; Drive stays off");
                EchoSettings::default()
            });
            // Read again too, so picking another model only needs a new session.
            let result = config
                .with_settings(settings_path.as_deref())
                .and_then(|config| serve_connection(stream, config, settings, owner_token, handle));
            if let Err(error) = result {
                eprintln!("Echo session ended: {error}");
            }
        });
    }
    Ok(())
}

fn serve_connection(
    stream: TcpStream,
    config: PlannerConfig,
    settings: EchoSettings,
    owner_token: Option<OwnerToken>,
    handle: Option<SessionHandle>,
) -> Result<(), String> {
    let max_actions = config.max_actions;
    let planner = config.build()?;
    let vision = crate::vision::build(&config)?;
    let recipient = Some(config.recipient());
    serve_one_inner(
        stream,
        planner,
        vision,
        settings,
        owner_token,
        handle,
        Setup {
            max_actions,
            recipient,
        },
    )
}

pub fn serve_one(
    stream: TcpStream,
    planner: Box<dyn Planner>,
    settings: EchoSettings,
    owner_token: Option<OwnerToken>,
) -> Result<(), String> {
    serve_one_inner(
        stream,
        planner,
        None,
        settings,
        owner_token,
        None,
        Setup::default(),
    )
}

pub fn serve_one_with_handle(
    stream: TcpStream,
    planner: Box<dyn Planner>,
    settings: EchoSettings,
    owner_token: Option<OwnerToken>,
    handle: SessionHandle,
) -> Result<(), String> {
    serve_one_inner(
        stream,
        planner,
        None,
        settings,
        owner_token,
        Some(handle),
        Setup::default(),
    )
}

struct Setup {
    max_actions: usize,
    recipient: Option<String>,
}

impl Default for Setup {
    fn default() -> Self {
        Self {
            max_actions: DEFAULT_MAX_ACTIONS,
            recipient: None,
        }
    }
}

fn serve_one_inner(
    stream: TcpStream,
    planner: Box<dyn Planner>,
    vision: Option<Box<dyn VisionResolver>>,
    settings: EchoSettings,
    owner_token: Option<OwnerToken>,
    handle: Option<SessionHandle>,
    setup: Setup,
) -> Result<(), String> {
    let transport = ServerTransport::accept(stream)?;
    let mut session = match handle {
        Some(handle) => Session::with_handle_and_vision(
            transport,
            planner,
            vision,
            settings,
            owner_token,
            handle,
        ),
        None => Session::with_vision(transport, planner, vision, settings, owner_token),
    };
    session.recipient = setup.recipient;
    session.with_max_actions(setup.max_actions).run()
}

pub struct Session<T: Transport> {
    transport: T,
    planner: Option<Box<dyn Planner>>,
    vision: Option<Box<dyn VisionResolver>>,
    uia_cache: UiaCache,
    planner_rx: Option<Receiver<PlannerEvent>>,
    planner_job: Option<JoinHandle<()>>,
    planner_cancel: Option<PlannerCancellation>,
    planner_stream: Option<PlannerStream>,
    early: Option<Early>,
    settings: EchoSettings,
    /// Maximum screen actions in one task.
    max_actions: usize,
    /// How to listen for the person's mouse during a Drive task.
    start_watch: StartWatch,
    owner_token: Option<OwnerToken>,
    /// Who the configured planner sends to; None for a planner handed in.
    recipient: Option<String>,
    session_id: Option<String>,
    mode: ClientMode,
    started: Instant,
    last_heartbeat: Instant,
    event_id: u64,
    command_id: u64,
    task_id: u64,
    task: Option<Task>,
    frame: Option<Frame>,
    /// A screenshot whose size has not arrived yet.
    incoming_jpeg: Option<(u32, Vec<u8>)>,
    elements: ElementStore,
    gate: LineGate,
    /// The title of the window in front, when the whole screen is shared.
    front: Option<String>,
    /// The last requests, newest last, to change or undo them.
    past: Vec<Past>,
    /// Every mouse and keyboard action is stopped until the person resumes.
    frozen: bool,
    control: Option<ControlChannel>,
}

/// A plan that is being made. Its answers wait in the channel.
struct Planning {
    rx: Receiver<PlannerEvent>,
    job: JoinHandle<()>,
    cancel: PlannerCancellation,
    stream: PlannerStream,
}

/// A plan for words that were heard before the person let go of the key.
struct Early {
    id: u64,
    text: String,
    context: PlanContext,
    planning: Planning,
    at: Instant,
}

/// A request that ended.
struct Past {
    id: u64,
    /// Empty when it cannot be changed: a macro, or from another program.
    text: String,
    done: Vec<Command>,
    /// The window it left in front.
    window: Option<String>,
    at: Instant,
}

/// The lines of a task that only looks: the names come with its end.
pub(crate) const LOOK: &str = "done \"Looked.\"";
/// How many requests "undo that" can take back, one after the other.
const PAST: usize = 10;
/// How long "no wait, make that four" still means the request before it.
const CHANGE_WITHIN: Duration = Duration::from_secs(60);

struct PlannerOutcome {
    task_id: u64,
    /// Lines the planner knew without a model. Streamed lines came as chunks.
    result: Result<Vec<PlannedChunk>, String>,
    planner: Box<dyn Planner>,
    vision: Option<Box<dyn VisionResolver>>,
    uia_cache: UiaCache,
}

/// One planner line, ready for the parser.
#[derive(Default)]
struct PlannedChunk {
    text: String,
    /// The line before its name was looked up on screen, as a macro stores it.
    source: Option<String>,
    force_confirm: bool,
    defer_turn: bool,
}

impl PlannedChunk {
    fn from_directive(directive: &PlanDirective, resolved: &str) -> Vec<Self> {
        let sources = directive
            .source_lines
            .as_deref()
            .unwrap_or(&directive.lines)
            .split('\n')
            .collect::<Vec<_>>();
        let aligned = sources.len() == resolved.split('\n').count();
        resolved
            .split('\n')
            .enumerate()
            .map(|(index, line)| Self {
                text: format!("{line}\n"),
                source: aligned.then(|| sources[index].to_string()),
                force_confirm: directive.force_confirm,
                defer_turn: directive.defer_turn,
            })
            .collect()
    }
}

enum PlannerEvent {
    Chunk { task_id: u64, chunk: PlannedChunk },
    Outcome(PlannerOutcome),
}

struct PlannerStream {
    task_id: u64,
    parser: LineParser,
    rules: Rules,
    saw_line: bool,
}

impl PlannerStream {
    fn new(task_id: u64, context: &PlanContext) -> Result<Self, String> {
        let (width, height) = (
            context.frame_width.map(i64::from),
            context.frame_height.map(i64::from),
        );
        Ok(Self {
            task_id,
            parser: LineParser::new(
                width,
                height,
                "pixels",
                crate::context_elements(Some(context)),
                true,
            )?,
            rules: Rules::new(freefall_gate::Platform::host()),
            saw_line: false,
        })
    }
}

#[allow(clippy::too_many_arguments)]
fn plan_turn(
    id: u64,
    text: &str,
    fixed: Option<String>,
    context: &PlanContext,
    planner: &mut dyn Planner,
    vision: Option<&mut (dyn VisionResolver + 'static)>,
    uia_cache: &mut UiaCache,
    cancel: &PlannerCancellation,
    sender: &Sender<PlannerEvent>,
) -> Result<Vec<PlannedChunk>, String> {
    let directive = match fixed {
        Some(lines) => Some(PlanDirective::new(lines)),
        None => planner.local_directive(text, context)?,
    };
    if let Some(directive) = directive {
        let vision = vision.filter(|_| directive.allow_vision);
        let lines = crate::vision::resolve_named_clicks_with_cache(
            &directive.lines,
            context,
            vision,
            uia_cache,
        )?;
        return Ok(PlannedChunk::from_directive(&directive, &lines));
    }
    let mut pending = String::new();
    let mut resolver = NamedClickResolver::new(context, vision, uia_cache);
    planner.plan_stream_with_context(text, context, cancel, &mut |chunk| {
        stream_resolved_chunk(
            id,
            &mut pending,
            chunk,
            false,
            &mut resolver,
            cancel,
            sender,
        )
    })?;
    stream_resolved_chunk(id, &mut pending, "", true, &mut resolver, cancel, sender)?;
    Ok(Vec::new())
}

fn stream_resolved_chunk(
    task_id: u64,
    pending: &mut String,
    chunk: &str,
    flush: bool,
    resolver: &mut NamedClickResolver<'_, '_, '_>,
    cancel: &PlannerCancellation,
    sender: &Sender<PlannerEvent>,
) -> Result<(), String> {
    cancel.check()?;
    pending.push_str(chunk);
    while let Some(index) = pending.find('\n') {
        let line = pending[..index].to_string();
        pending.drain(..=index);
        let resolved = resolver.resolve_line(&line)?;
        cancel.check()?;
        sender
            .send(PlannerEvent::Chunk {
                task_id,
                chunk: PlannedChunk {
                    text: format!("{resolved}\n"),
                    source: Some(line),
                    ..PlannedChunk::default()
                },
            })
            .map_err(|_| "planner event receiver stopped".to_string())?;
    }
    if flush && !pending.is_empty() {
        let line = std::mem::take(pending);
        let resolved = resolver.resolve_line(&line)?;
        cancel.check()?;
        sender
            .send(PlannerEvent::Chunk {
                task_id,
                chunk: PlannedChunk {
                    text: format!("{resolved}\n"),
                    source: Some(line),
                    ..PlannedChunk::default()
                },
            })
            .map_err(|_| "planner event receiver stopped".to_string())?;
    }
    Ok(())
}

/// The note of a task that waits for the person's own hands: a step to do or
/// a message to read.
pub const WAITS_FOR_YOU: &str = "waiting for you";
const TOOK_MOUSE: &str = "you took the mouse";
const TALKING: &str = "you are talking";
/// Time to take the hand off the mouse after answering a question.
const AFTER_ANSWER: Duration = Duration::from_secs(1);
/// The person talks, and JARVIS works out the words.
const LISTENING: Duration = Duration::from_secs(8);
/// How long "Want me to continue?" stays.
const OFFER: Duration = Duration::from_secs(20);

struct Task {
    id: u64,
    /// Its first step runs while the person still says the rest.
    ahead: Option<Ahead>,
    /// What it waits for before it starts, and leaves the mouse alone.
    waits: Option<Waits>,
    /// It points at each step and the person does it.
    guide: Option<Guide>,
    /// Only in Drive, where Echo uses the person's own mouse.
    watch: Option<Watch>,
    /// Clicking Yes moves the mouse too: until then it does not count.
    watch_from: Instant,
    paused: Option<Pause>,
    text: String,
    /// Lines that are known already, so no planner is asked.
    fixed: Option<String>,
    /// The other AI program that asked for this.
    agent: Option<String>,
    /// What runs now, and what ran, to undo it.
    running: Option<Command>,
    done: Vec<Command>,
    /// A command cut off by a stop or a takeover still waits for its result:
    /// a click may already have landed. A late success is kept for undo; it
    /// never runs more lines.
    cut_off: Option<(String, Command)>,
    title: String,
    turn: usize,
    queue: VecDeque<PlannedLine>,
    awaiting: Option<String>,
    confirm: Option<PendingConfirm>,
    waiting_frame: bool,
    planning_frame: Option<u32>,
    started: Instant,
    /// When the whole job began; Continue does not reset it.
    job_started: Instant,
    /// When to look at the screen even if it did not come to rest.
    look_by: Instant,
    /// The model said `wait`: look as soon as something changes.
    until_change: bool,
    /// The screen came to rest after the last command.
    rested: bool,
    /// Something changed on screen since the model last looked.
    changed: bool,
    /// What the model wrote this turn and the turn before.
    lines: Vec<String>,
    last_lines: Vec<String>,
    repeats: usize,
    history: Vec<String>,
    notes: Vec<String>,
    saw_command: bool,
    needs_input: bool,
    records: Vec<RecordedStep>,
    macroable: bool,
    /// Actions sent in this task, for detecting loops.
    actions: Vec<SentAction>,
    /// A blocked action waiting to see whether another candidate runs.
    guard_stop: Option<GuardStop>,
    /// Screen or focused window before the pending action(s).
    progress_before: Option<ProgressMark>,
    progress_actions: usize,
    progress_tried: Vec<String>,
    progress_meta_changed: bool,
    no_progress_actions: usize,
    end_reason: Option<&'static str>,
}

#[derive(Clone)]
struct SentAction {
    key: String,
    label: String,
    plain_press: bool,
}

#[derive(Clone, Debug)]
enum GuardStop {
    Repeated { action: String },
    SlowLoop { action: String, previous: String },
    MaxActions,
}

impl GuardStop {
    fn end_reason(&self) -> &'static str {
        match self {
            Self::Repeated { .. } => "repeated_action",
            Self::SlowLoop { .. } => "slow_loop",
            Self::MaxActions => "max_actions",
        }
    }

    fn message(&self, max_actions: usize) -> String {
        match self {
            Self::Repeated { action } => format!(
                "I could not find a working way to do that. I was about to {action} again, so I stopped."
            ),
            Self::SlowLoop { action, previous } => format!(
                "I could not find a working way to do that. I kept switching between {previous} and {action}, so I stopped."
            ),
            Self::MaxActions => {
                let action = if max_actions == 1 { "action" } else { "actions" };
                format!(
                    "I reached the limit of {max_actions} {action} for one task, so I stopped. I could not find a working way to do that."
                )
            }
        }
    }
}

/// What the screen and the focused window show, without a frame counter.
#[derive(Clone, Debug, PartialEq, Eq)]
struct ProgressMark {
    window: Option<String>,
    display: Option<u32>,
    width: Option<u32>,
    height: Option<u32>,
    jpeg: Option<u64>,
    elements: Option<u64>,
}

impl ProgressMark {
    fn capture(context: &PlanContext) -> Self {
        let hash_bytes = |bytes: &[u8]| {
            let mut hasher = DefaultHasher::new();
            bytes.len().hash(&mut hasher);
            bytes.hash(&mut hasher);
            hasher.finish()
        };
        let jpeg = context.frame_jpeg.as_deref().map(hash_bytes);
        let elements = context.elements.as_ref().map(|table| {
            let mut hasher = DefaultHasher::new();
            table.width.hash(&mut hasher);
            table.height.hash(&mut hasher);
            table.truncated.hash(&mut hasher);
            table.elements.len().hash(&mut hasher);
            for (number, element) in &table.elements {
                number.hash(&mut hasher);
                Value::Object(element.clone()).to_string().hash(&mut hasher);
            }
            hasher.finish()
        });
        Self {
            window: context.frame_window.clone(),
            display: context.frame_display,
            width: context.frame_width,
            height: context.frame_height,
            jpeg,
            elements,
        }
    }
}

impl Task {
    /// The task stops right away while one command is in flight. Typing may
    /// stand half done and is kept for undo at once. Any other command waits
    /// for its result: a click can land after the stop. `cut_off` remembers it
    /// so a late success is recorded for undo, and the queue is cleared so
    /// nothing else runs.
    fn cut_off_in_flight(&mut self, note: &str) {
        let awaiting = self.awaiting.take();
        if let Some(cut) = self.running.take() {
            if cut.verb.ends_with("type") {
                self.done.push(cut);
            } else if let Some(id) = &awaiting {
                self.cut_off = Some((id.clone(), cut));
            }
        }
        if awaiting.is_some() {
            self.history.push(note.to_string());
        }
    }

    /// A step is on the screen and the person has not done it yet.
    fn points(&self) -> bool {
        self.guide
            .as_ref()
            .is_some_and(|guide| guide.step.is_some())
    }
}

struct Ahead {
    /// The line for that step.
    line: String,
    heard: Instant,
}

/// The person took the mouse or talks. The task waits for the Continue button
/// or what they say.
struct Pause {
    why: &'static str,
    /// When the button comes. JARVIS's own pill is there while they talk.
    offer: Option<Instant>,
    until: Instant,
    go_on: bool,
}

#[derive(Clone)]
struct PlannedLine {
    checked: Checked,
    command: Option<Command>,
    approved: bool,
    prepared: Option<protocol::WireCommand>,
    source_line: String,
    recordable: bool,
    force_confirm: bool,
    defer_turn: bool,
}

struct PendingConfirm {
    id: String,
    /// None asks for the whole task of another AI program.
    line: Option<PlannedLine>,
    /// The message on our own card.
    message: Option<ToSend>,
}

struct ToSend {
    card: u64,
    what: Outgoing,
    window: Option<String>,
    until: Instant,
}

#[derive(Clone, Default)]
struct Frame {
    seq: u32,
    width: Option<u32>,
    height: Option<u32>,
    display: Option<u32>,
    window: Option<String>,
    jpeg: Option<Vec<u8>>,
}

/// What a task may start with besides its text.
#[derive(Default)]
struct Extra {
    history: Vec<String>,
    fixed: Option<String>,
    agent: Option<String>,
    /// The line of a first step to run before the rest is said.
    ahead: Option<String>,
}

impl<T: Transport> Session<T> {
    pub fn new(
        transport: T,
        planner: Box<dyn Planner>,
        settings: EchoSettings,
        owner_token: Option<OwnerToken>,
    ) -> Self {
        Self::new_inner(transport, planner, None, settings, owner_token, None)
    }

    pub fn with_vision(
        transport: T,
        planner: Box<dyn Planner>,
        vision: Option<Box<dyn VisionResolver>>,
        settings: EchoSettings,
        owner_token: Option<OwnerToken>,
    ) -> Self {
        Self::new_inner(transport, planner, vision, settings, owner_token, None)
    }

    pub fn with_handle(
        transport: T,
        planner: Box<dyn Planner>,
        settings: EchoSettings,
        owner_token: Option<OwnerToken>,
        handle: SessionHandle,
    ) -> Self {
        let planner = handle.wrap_planner(planner);
        Self::new_inner(
            transport,
            planner,
            None,
            settings,
            owner_token,
            Some(handle),
        )
    }

    /// Listen to another mouse than the real one, for tests.
    pub fn with_mouse(mut self, start: StartWatch) -> Self {
        self.start_watch = start;
        self
    }

    /// Cap the screen actions sent for one task (default 40).
    pub fn with_max_actions(mut self, max_actions: usize) -> Self {
        self.max_actions = max_actions.max(1);
        self
    }

    fn with_handle_and_vision(
        transport: T,
        planner: Box<dyn Planner>,
        vision: Option<Box<dyn VisionResolver>>,
        settings: EchoSettings,
        owner_token: Option<OwnerToken>,
        handle: SessionHandle,
    ) -> Self {
        let planner = handle.wrap_planner(planner);
        Self::new_inner(
            transport,
            planner,
            vision,
            settings,
            owner_token,
            Some(handle),
        )
    }

    fn new_inner(
        transport: T,
        planner: Box<dyn Planner>,
        vision: Option<Box<dyn VisionResolver>>,
        settings: EchoSettings,
        owner_token: Option<OwnerToken>,
        handle: Option<SessionHandle>,
    ) -> Self {
        let control = handle.map(|handle| {
            let (sender, receiver) = channel();
            ControlChannel {
                handle,
                sender,
                receiver,
                registered: false,
            }
        });
        Self {
            transport,
            planner: Some(planner),
            vision,
            uia_cache: UiaCache::default(),
            planner_rx: None,
            planner_job: None,
            planner_cancel: None,
            planner_stream: None,
            early: None,
            settings,
            max_actions: DEFAULT_MAX_ACTIONS,
            start_watch: Box::new(Watch::start),
            owner_token,
            recipient: None,
            session_id: None,
            mode: ClientMode::Guide,
            started: Instant::now(),
            last_heartbeat: Instant::now(),
            event_id: 0,
            command_id: 0,
            task_id: 0,
            task: None,
            frame: None,
            incoming_jpeg: None,
            elements: ElementStore::default(),
            gate: LineGate::default(),
            front: None,
            past: Vec::new(),
            frozen: false,
            control,
        }
    }

    pub fn run(mut self) -> Result<(), String> {
        let result = self.run_inner();
        if self.task.is_some() {
            let _ = self.finish_task("stopped", Some("session closed".into()));
        }
        result
    }

    fn run_inner(&mut self) -> Result<(), String> {
        loop {
            if self.session_id.is_some() && self.last_heartbeat.elapsed() >= HEARTBEAT_INTERVAL {
                self.publish(EchoEvent::Heartbeat);
            }
            self.poll_control()?;
            self.poll_mouse()?;
            self.poll_planner()?;
            self.poll_pause()?;
            self.poll_guide()?;
            if self.early.as_ref().is_some_and(|e| e.at.elapsed() > EARLY) {
                let _ = self.drop_early();
            }
            let ahead = self.task.as_ref().and_then(|task| task.ahead.as_ref());
            if ahead.is_some_and(|ahead| ahead.heard.elapsed() > AHEAD) {
                self.finish_task("done", None)?;
            }
            let waits = self.task.as_ref().and_then(|task| task.waits.as_ref());
            if waits.is_some_and(|waits| waits.since.elapsed() > WAITS) {
                let late =
                    "I waited an hour and it did not happen. Ask again if you still want it.";
                self.say(late)?;
                self.finish_needs_input(late.into())?;
            }
            let message = self.message().map(|message| message.until);
            if message.is_some_and(|until| Instant::now() > until) {
                self.not_sent("Nobody pressed Send, so I did not send it.")?;
            }
            match self.transport.recv(POLL_INTERVAL) {
                Ok(Some(Incoming::Text(text))) => {
                    if text.len() > MAX_TEXT_BYTES {
                        self.send_error("bad_request", "client event is too large")?;
                        continue;
                    }
                    let incoming = match parse_event(&text) {
                        Ok((incoming, front)) => {
                            self.front = front.or(self.front.take());
                            incoming
                        }
                        Err(error) => {
                            self.send_error("bad_request", &error)?;
                            continue;
                        }
                    };
                    if !self.handle(incoming)? {
                        return Ok(());
                    }
                }
                Ok(Some(Incoming::Binary(bytes))) => self.handle_binary(&bytes)?,
                Ok(Some(Incoming::Closed)) => return Ok(()),
                Ok(None) => {}
                Err(error) => return Err(error),
            }
        }
    }

    fn handle(&mut self, incoming: ClientIncoming) -> Result<bool, String> {
        if self.session_id.is_none() {
            let ClientEvent::SessionCreate(create) = incoming.event else {
                self.send_error("bad_request", "session.create must be first")?;
                return Ok(false);
            };
            return self.create_session(create).map(|_| true);
        }
        match incoming.event {
            ClientEvent::SessionCreate(_) => {
                self.send_error("bad_request", "session.create was already received")?;
                Ok(false)
            }
            ClientEvent::InputTextAppend(input) => {
                self.start_task(&input.text)?;
                Ok(true)
            }
            ClientEvent::FrameMeta(meta) => {
                self.handle_frame_meta(meta)?;
                Ok(true)
            }
            ClientEvent::AxElements(elements) => {
                self.handle_elements(elements)?;
                Ok(true)
            }
            ClientEvent::CommandResults(results) => {
                self.handle_results(results.results)?;
                Ok(true)
            }
            ClientEvent::InputNack(nack) if nack.scope == NackScope::UserInput => {
                self.pause(TOOK_MOUSE)?;
                Ok(true)
            }
            ClientEvent::InputNack(_) => {
                self.finish_task("stopped", Some("stopped by the client".into()))?;
                Ok(true)
            }
            ClientEvent::TaskDismiss(action) => {
                if self.task_matches(&action.task_id) {
                    self.finish_task("stopped", Some("dismissed by the user".into()))?;
                }
                Ok(true)
            }
            ClientEvent::TaskFinish(action) => {
                if self.task_matches(&action.task_id) {
                    self.finish_task("done", Some("finished by the client".into()))?;
                }
                Ok(true)
            }
            ClientEvent::ConfirmReply(reply) => {
                self.handle_confirm_reply(reply)?;
                Ok(true)
            }
            ClientEvent::ClientState(state) => {
                // While a command runs, this can still be from before it.
                let running = self.task.as_ref().is_some_and(|t| t.awaiting.is_some());
                self.gate.app_focus = state.ax_focus.map(|f| f.role).filter(|_| !running);
                Ok(true)
            }
            ClientEvent::TaskActivate(_) => Ok(true),
            ClientEvent::LiveStart(_)
            | ClientEvent::LiveStop
            | ClientEvent::LiveText(_)
            | ClientEvent::LiveCancelTurn
            | ClientEvent::LiveUndo(_)
            | ClientEvent::InputAudioEnd => {
                self.send_error(
                    "unsupported",
                    "Echo live voice is unsupported; use the JARVIS host for phase 5 voice",
                )?;
                Ok(true)
            }
            ClientEvent::CropResult(_)
            | ClientEvent::AxResult(_)
            | ClientEvent::MemorySet(_)
            | ClientEvent::RoutinesSet(_)
            | ClientEvent::AnswerInsert(_)
            | ClientEvent::DrawEvent(_) => Ok(true),
        }
    }

    fn create_session(&mut self, create: brain::SessionCreate) -> Result<(), String> {
        if create.mode == ClientMode::Drive
            && (!self.settings.drive_enabled || create.drive_consent != Some(true))
        {
            self.send_error(
                "drive_consent",
                "Drive requires echo.drive_enabled in Settings and explicit session consent",
            )?;
            return Err("Drive consent refused".into());
        }
        if create.mode == ClientMode::Background && create.target_app.is_none() {
            self.send_error("bad_request", "Background requires a bound target app")?;
            return Err("Background target refused".into());
        }
        let owner_proof = match (&self.owner_token, create.owner_nonce, create.owner_proof) {
            (Some(token), Some(nonce), Some(proof)) => {
                let expected = owner::proof(token.secret(), Role::App, &nonce);
                if !owner::matches(&proof, &expected) {
                    self.send_error("unauthorized", "owner proof did not match")?;
                    return Err("owner proof refused".into());
                }
                Some(owner::proof(token.secret(), Role::Brain, &nonce))
            }
            (None, None, None) => None,
            _ => {
                self.send_error("unauthorized", "owner proof is required for this brain")?;
                return Err("owner proof refused".into());
            }
        };
        self.mode = create.mode;
        let id = NEXT_SESSION_ID.fetch_add(1, Ordering::Relaxed);
        self.session_id = Some(format!("s_{}_{}", std::process::id(), id));
        self.send(
            ev::SESSION_CREATED,
            &protocol::SessionCreated {
                session: self.session_id.clone().unwrap_or_default(),
                brain: "desktop-agent/0.3".into(),
                // So the client can say who receives the screen: the safety
                // gate is local rules, and no audio comes through here.
                provider: self.recipient.clone(),
                decider: self.recipient.as_ref().map(|_| "local".into()),
                stt: self.recipient.as_ref().map(|_| "off".into()),
                voice_local: self.recipient.as_ref().map(|_| true),
                owner_proof,
            },
        )?;
        self.set_label("Listening", Some("Esc twice to stop"))?;
        if let Some(control) = &mut self.control {
            if let Err(error) = control.handle.register(control.sender.clone()) {
                self.send_error("busy", &error)?;
                return Err(error);
            }
            control.registered = true;
        }
        self.publish(EchoEvent::Connected {
            mode: echo_mode(self.mode),
        });
        Ok(())
    }

    fn start_task(&mut self, text: &str) -> Result<(), String> {
        match self.begin_task(text) {
            Ok(_) => Ok(()),
            Err(error) => self.send_error("bad_request", &error),
        }
    }

    /// Only Drive uses the person's own mouse.
    fn watch_mouse(&self) -> Result<Option<Watch>, String> {
        if self.mode != ClientMode::Drive {
            return Ok(None);
        }
        (self.start_watch)().map(Some).map_err(|error| {
            format!("Echo cannot see if you take the mouse, so it does not start: {error}")
        })
    }

    /// Takes back only the last action of a finished job. Where that action
    /// cannot be taken back, it says so and touches nothing.
    fn undo_job(&mut self, id: u64) -> Result<Value, String> {
        if self.frozen {
            return Err("Echo is stopped: actions are frozen. Resume first.".into());
        }
        if self.task.is_some() {
            return Err("cannot undo this one: Echo is still working on a task.".into());
        }
        let Some(index) = self.past.iter().rposition(|past| past.id == id) else {
            return Err("cannot undo this one: the last action is no longer available.".into());
        };
        let now_window = self.frame.as_ref().and_then(|frame| frame.window.clone());
        if let Some(why) = undo_window_error(self.past[index].window.as_ref(), now_window.as_ref()) {
            return Err(format!("cannot undo this one: {why}"));
        }
        let (line, message, position) = match crate::undo::last_action(&self.past[index].done) {
            crate::undo::LastAction::Undoable { lines, message, position } => {
                (lines.join("\n"), message, position)
            }
            crate::undo::LastAction::Cannot { why } => {
                return Err(format!("cannot undo this one: {why}."));
            }
            crate::undo::LastAction::Nothing => {
                return Err("cannot undo this one: nothing changed.".into());
            }
        };
        // One action can only be taken back once. Earlier ones stay for another
        // "undo that" request.
        if let Some(past) = self.past.get_mut(index) {
            past.done.remove(position);
            if past.done.is_empty() {
                self.past.remove(index);
            }
        }
        let fixed = format!("{line}\ndone {}", freefall_lines::commands::quote("Undone."));
        self.begin_task_with(
            "undo that",
            Extra {
                fixed: Some(fixed),
                ..Extra::default()
            },
        )
        .map(|_| json!({ "undo": "sent", "message": message }))
    }

    fn begin_task(&mut self, text: &str) -> Result<Value, String> {
        self.begin_task_with(text, Extra::default())
    }

    fn begin_task_with(&mut self, text: &str, extra: Extra) -> Result<Value, String> {
        if self.frozen {
            return Err("Echo is stopped: actions are frozen. Resume first.".into());
        }
        let text = text.trim();
        if text.is_empty() || text.len() > 64 * 1024 {
            return Err("task text must be non-empty and at most 64 KiB".into());
        }
        if self.task.as_ref().is_some_and(|task| {
            task.paused.is_some() || task.waits.is_some() || task.guide.is_some()
        }) {
            self.finish_task("stopped", Some("a new task came".into()))?;
        }
        if self.task.as_ref().is_some_and(|task| task.ahead.is_some()) {
            if self.say_rest(text)? {
                return Ok(self.describe_task());
            }
            self.finish_task("done", None)?;
        }
        if self.task.is_some() {
            return Err("Echo is already running a task".into());
        }
        let plain = extra.agent.is_none() && extra.fixed.is_none() && extra.history.is_empty();
        let shown = guide::request(text).filter(|_| plain);
        if shown.is_some() && !matches!(self.mode, ClientMode::Drive | ClientMode::Guide) {
            return Err(guide::CANNOT.into());
        }
        let awaited = waits::request(text).filter(|_| plain && shown.is_none());
        let waits = match &awaited {
            Some((what, _)) => Some(Waits::new(what).ok_or(waits::CANNOT)?),
            None => None,
        };
        let screen = self.make_context(1, &[]);
        let early = self.early.as_ref().filter(|early| {
            plain && shown.is_none() && early.text == text && same_screen(&early.context, &screen)
        });
        let early = early.map(|early| early.id);
        if early.is_none() {
            self.drop_early()?;
            if self.planner.is_none() {
                self.reclaim_planner()?;
            }
            if self.planner.is_none() {
                return Err("Echo is already running a task".into());
            }
        }
        let fixed = match extra.fixed {
            None if crate::undo::is_request(text) => self.undo_lines(),
            fixed => fixed,
        };
        let fixed = match &awaited {
            Some((what, then)) if then.is_empty() => Some(happened(what)),
            _ => fixed,
        };
        let watch = match waits.is_some() || shown.is_some() {
            true => None,
            false => self.watch_mouse()?,
        };
        if early.is_none() {
            self.task_id += 1;
        }
        // Another program's words are not the person's.
        let own = if extra.agent.is_some() { "" } else { text };
        self.gate = LineGate::for_task(own, self.gate.app_focus.take());
        let id = early.unwrap_or(self.task_id);
        let title = title(text);
        self.task = Some(Task {
            id,
            ahead: extra.ahead.clone().map(|line| Ahead {
                line,
                heard: Instant::now(),
            }),
            watch,
            watch_from: Instant::now(),
            paused: None,
            text: match (&shown, awaited) {
                (Some(shown), _) => shown.task(),
                (_, Some((_, then))) => then,
                _ => text.to_string(),
            },
            guide: shown.map(Guide::new),
            fixed,
            waits,
            agent: extra.agent.clone(),
            running: None,
            done: Vec::new(),
            cut_off: None,
            title,
            turn: 1,
            queue: VecDeque::new(),
            awaiting: None,
            confirm: None,
            waiting_frame: false,
            planning_frame: None,
            started: Instant::now(),
            job_started: Instant::now(),
            look_by: Instant::now(),
            until_change: false,
            rested: false,
            changed: true,
            lines: Vec::new(),
            last_lines: Vec::new(),
            repeats: 0,
            history: extra.history,
            notes: Vec::new(),
            saw_command: false,
            needs_input: false,
            records: Vec::new(),
            macroable: true,
            actions: Vec::new(),
            guard_stop: None,
            progress_before: None,
            progress_actions: 0,
            progress_tried: Vec::new(),
            progress_meta_changed: false,
            no_progress_actions: 0,
            end_reason: None,
        });
        if self.task.as_ref().is_some_and(|task| task.waits.is_some()) {
            self.send_task_update("paused", Some("watching the screen".into()))?;
            self.set_label("Watching the screen", Some("Esc twice to stop"))?;
            self.publish(EchoEvent::Watching);
            let watching = self.describe_task();
            self.check_waits()?;
            return Ok(watching);
        }
        self.send_task_update("running", None)?;
        self.acting_label()?;
        let running = self.describe_task();
        let begun = match (extra.agent, extra.ahead) {
            (Some(name), _) => self.ask_for_agent(&name),
            (_, Some(line)) => {
                self.enqueue_line(&line);
                self.drive_queue()
            }
            _ => self.begin_planning(),
        };
        if let Err(error) = begun {
            let _ = self.finish_needs_input(error.clone());
            return Err(error);
        }
        Ok(running)
    }

    fn describe_task(&self) -> Value {
        self.task.as_ref().map_or(Value::Null, |task| {
            json!({
                "task_id": task.id,
                "title": task.title,
                "state": match task.waits.is_some() || task.points() {
                    true => "paused",
                    false => "running",
                },
                "notes": [],
                "origin": "model",
                "outcome": Value::Null,
            })
        })
    }

    /// Starts the task once what it waits for shows on the screen.
    fn check_waits(&mut self) -> Result<(), String> {
        if self.frozen {
            return Ok(());
        }
        let context = self.make_context(1, &[]);
        let Some(waits) = self.task.as_mut().and_then(|task| task.waits.as_mut()) else {
            return Ok(());
        };
        let Some(table) = &context.elements else {
            return Ok(());
        };
        let window = window_id(context.frame_window.as_deref().unwrap_or_default()).join(":");
        if !waits.look(&window, &crate::small::items(table, usize::MAX)) {
            return Ok(());
        }
        let watch = match self.watch_mouse() {
            Ok(watch) => watch,
            Err(error) => {
                self.say(&error)?;
                return self.finish_needs_input(error);
            }
        };
        if let Some(task) = self.task.as_mut() {
            task.waits = None;
            task.watch = watch;
            task.watch_from = Instant::now();
            task.started = Instant::now();
        }
        self.send_task_update("running", None)?;
        self.acting_label()?;
        self.begin_planning()
    }

    /// Nothing is planned or done before the person says yes on the screen.
    fn ask_for_agent(&mut self, name: &str) -> Result<(), String> {
        let Some(task) = self.task.as_mut() else {
            return Ok(());
        };
        let lines = task.fixed.as_deref().filter(|lines| *lines != LOOK);
        let what = lines.unwrap_or(&task.text);
        let what = what.lines().collect::<Vec<_>>().join("; ");
        let summary = format!("{name} (an AI program) wants to: {what}");
        let confirm_id = format!("confirm_task_{}", task.id);
        task.confirm = Some(PendingConfirm {
            id: confirm_id.clone(),
            line: None,
            message: None,
        });
        self.send_confirmation(confirm_id, None, summary)
    }

    /// Takes the newest request back that changed something. None when there
    /// is none, and "undo that" is Ctrl+Z.
    fn undo_lines(&mut self) -> Option<String> {
        let window = self.frame.as_ref().and_then(|frame| frame.window.clone());
        while let Some(past) = self.past.pop() {
            let Some(lines) = crate::undo::lines(&past.done) else {
                continue;
            };
            // Ctrl+Z in another window would undo something else. When the
            // window in front is unknown, take no chance with Ctrl+Z.
            if let Some(why) = undo_window_error(past.window.as_ref(), window.as_ref()) {
                self.past.push(past);
                let reason = if why.starts_with("another window") {
                    "Another window is in front now. Go back to the one I worked in, then say undo that."
                } else {
                    "I cannot see which window is in front now. Go back to the one I worked in, then say undo that."
                };
                return Some(format!("done {}", freefall_lines::commands::quote(reason)));
            }
            return Some(lines);
        }
        None
    }

    /// The line that opens what `step` names, if it may run without a question.
    fn opening(&mut self, step: &str) -> Option<String> {
        let context = self.make_context(1, &[]);
        let directive = self.planner.as_mut()?.local_directive(step, &context);
        let line = directive.ok()??.lines.lines().next()?.to_string();
        let checked = crate::check_lines_with_context(&line, Some(&context));
        let Some(Parsed::Command(command)) = parse_line(&line, None, None, 0, None, true).map(crate::repair_parsed) else {
            return None;
        };
        (command.verb == "open"
            && checked.len() == 1
            && checked[0].verdict == "allow"
            && LineGate::for_task(step, None)
                .check(&command, None)
                .is_none())
        .then_some(line)
    }

    /// "Open Notepad and ...": opens it while the person says what comes next.
    /// Only opening: that is clear without a model and does no harm if the
    /// person changes their mind.
    fn start_ahead(&mut self, text: &str) -> Result<bool, String> {
        // In Background it may not leave its own app.
        let step = crate::phrases::first_step(text).filter(|_| self.mode == ClientMode::Drive);
        let Some((step, _)) = step else {
            return Ok(false);
        };
        let Some(line) = self.opening(&step) else {
            return Ok(false);
        };
        let extra = Extra {
            ahead: Some(line),
            ..Extra::default()
        };
        self.begin_task_with(&step, extra).map(|_| true)
    }

    /// The whole request is there: goes on after the step that already ran.
    /// False when it begins with something else.
    fn say_rest(&mut self, text: &str) -> Result<bool, String> {
        let (step, rest) =
            crate::phrases::first_step(text).unwrap_or_else(|| (text.into(), String::new()));
        let line = self.opening(&step);
        let Some(task) = self
            .task
            .as_mut()
            .filter(|task| task.ahead.as_ref().map(|ahead| &ahead.line) == line.as_ref())
        else {
            return Ok(false);
        };
        task.ahead = None;
        task.started = Instant::now();
        task.title = title(text);
        self.gate = LineGate::for_task(text, self.gate.app_focus.take());
        if rest.is_empty() {
            self.enqueue_line("done \"\"");
            self.drive_queue()?;
            return Ok(true);
        }
        // "Open Notepad, no wait, open Paint."
        let rest = correction(&rest).unwrap_or(rest);
        if crate::instant::is_command(&rest) {
            task.text = rest;
        } else {
            task.text = text.into();
            task.history
                .push(format!("{DONE}{}", line.unwrap_or_default()));
        }
        self.look_again()?;
        Ok(true)
    }

    /// Puts a line of our own in the queue.
    fn enqueue_line(&mut self, line: &str) {
        let parsed = parse_line(line, None, None, 0, None, true).map(crate::repair_parsed);
        let rules = Rules::new(freefall_gate::Platform::host());
        self.enqueue(
            parsed.into_iter().collect(),
            &rules,
            &PlannedChunk::default(),
        );
    }

    /// Starts planning before the task exists. Null when that is not possible.
    fn prepare(&mut self, text: &str) -> Result<Value, String> {
        if self.frozen {
            return Ok(Value::Null);
        }
        let text = text.trim();
        if let Some(ahead) = self.task.as_mut().and_then(|task| task.ahead.as_mut()) {
            ahead.heard = Instant::now();
            return Ok(json!({ "started": true }));
        }
        if self.task.is_some()
            || text.is_empty()
            || crate::undo::is_request(text)
            || guide::request(text).is_some()
        {
            return Ok(Value::Null);
        }
        self.drop_early()?;
        if self.start_ahead(text)? {
            return Ok(json!({ "started": true }));
        }
        // A picture model cannot be stopped halfway, so a guess could delay the real task.
        if self.vision.is_some()
            || !self
                .planner
                .as_ref()
                .is_some_and(|p| p.may_start_early(text))
        {
            return Ok(Value::Null);
        }
        let context = self.make_context(1, &[]);
        self.task_id += 1;
        let id = self.task_id;
        if let Some(planning) = self.launch(id, text.into(), None, context.clone())? {
            self.early = Some(Early {
                id,
                text: text.into(),
                context,
                planning,
                at: Instant::now(),
            });
        }
        Ok(json!({ "preparing": self.early.is_some() }))
    }

    /// The person said something else, or nothing more.
    fn drop_early(&mut self) -> Result<(), String> {
        let Some(early) = self.early.take() else {
            return Ok(());
        };
        early.planning.cancel.cancel();
        self.follow(early.planning);
        self.reclaim_planner()
    }

    fn follow(&mut self, planning: Planning) {
        self.planner_rx = Some(planning.rx);
        self.planner_job = Some(planning.job);
        self.planner_cancel = Some(planning.cancel);
        self.planner_stream = Some(planning.stream);
    }

    /// Stops for as long as the person talks.
    fn hold(&mut self) -> Result<Value, String> {
        if self.frozen {
            return Ok(json!({ "held": true }));
        }
        // It does nothing yet, so it can go on watching.
        if self
            .task
            .as_ref()
            .is_some_and(|task| task.waits.is_some() || task.guide.is_some())
        {
            return Ok(json!({ "held": true }));
        }
        self.pause(TALKING)?;
        if let Some(pause) = self.task.as_mut().and_then(|task| task.paused.as_mut()) {
            pause.offer = Some(Instant::now() + LISTENING);
            pause.until = Instant::now() + OFFER;
            return Ok(json!({ "held": true }));
        }
        Ok(Value::Null)
    }

    /// Puts what the person said behind the request, and goes on with both.
    fn change(&mut self, said: &str) -> Result<Value, String> {
        if self.frozen {
            return Err("Echo is stopped: actions are frozen. Resume first.".into());
        }
        let said = said.trim();
        if said.is_empty() {
            if self.task.as_ref().is_some_and(|task| task.waits.is_some()) {
                return Ok(self.describe_task());
            }
            if self.task.as_ref().is_some_and(|task| task.guide.is_some()) {
                self.next_step(Duration::ZERO)?;
                return Ok(self.describe_task());
            }
            let Some(pause) = self.task.as_mut().and_then(|task| task.paused.as_mut()) else {
                return Ok(Value::Null);
            };
            pause.go_on = true;
            return Ok(self.describe_task());
        }
        // "No wait, open Notepad" is a request of its own.
        if let Some(rest) = correction(said).filter(|rest| crate::instant::is_command(rest)) {
            self.pause(TALKING)?;
            return self.begin_task(&rest);
        }
        if let Some(task) = self.task.as_mut().filter(|task| task.waits.is_some()) {
            task.fixed = None;
            task.text = match task.text.as_str() {
                "" => correction(said).unwrap_or_else(|| said.into()),
                text => format!("{text}{CHANGED}{said}"),
            };
            return Ok(self.describe_task());
        }
        if self.task.as_ref().is_some_and(|task| task.guide.is_some()) {
            self.guide_anew(said)?;
            return Ok(self.describe_task());
        }
        self.pause(TALKING)?;
        if let Some(task) = self.task.as_mut() {
            task.text = format!("{}{CHANGED}{said}", task.text);
            task.history.push(format!("The person said: {said}"));
            if let Some(pause) = task.paused.as_mut() {
                pause.go_on = true;
            }
            return Ok(self.describe_task());
        }
        let Some(past) = self
            .past
            .last()
            .filter(|past| !past.text.is_empty() && past.at.elapsed() < CHANGE_WITHIN)
        else {
            return Ok(Value::Null);
        };
        let text = format!("{}{CHANGED}{said}", past.text);
        let done = past
            .done
            .iter()
            .map(|c| format!("{DONE}{}", crate::undo::name(c)));
        let history = done.collect();
        self.begin_task_with(
            &text,
            Extra {
                history,
                ..Extra::default()
            },
        )
    }

    fn freeze(&mut self) -> Result<Value, String> {
        if !self.frozen {
            self.frozen = true;
            if let Some(task) = self.task.as_mut() {
                let already_waiting =
                    task.paused.is_some() || task.waits.is_some() || task.guide.is_some();
                if already_waiting {
                    task.guard_stop = None;
                    task.progress_before = None;
                    task.progress_actions = 0;
                    task.progress_tried.clear();
                    task.progress_meta_changed = false;
                    task.no_progress_actions = 0;
                }
                if !already_waiting {
                    // Stop the queue and the plan right where it is. A half
                    // typed text may stand in the app already, so it can be
                    // undone; everything after it does not run.
                    task.cut_off_in_flight(
                        "The last command was cut off because Echo was stopped.",
                    );
                    if !task.queue.is_empty() || task.confirm.is_some() {
                        task.history.push("The lines after it did not run.".into());
                    }
                    task.queue.clear();
                    task.confirm = None;
                    task.waiting_frame = false;
                    task.watch = None;
                    task.guard_stop = None;
                    task.progress_before = None;
                    task.progress_actions = 0;
                    task.progress_tried.clear();
                    task.progress_meta_changed = false;
                    task.no_progress_actions = 0;
                    task.paused = Some(Pause {
                        why: FROZEN_WHY,
                        offer: None,
                        until: Instant::now() + Duration::from_secs(365 * 24 * 60 * 60),
                        go_on: false,
                    });
                }
            }
            if let Some(cancel) = self.planner_cancel.take() {
                cancel.cancel();
            }
            self.planner_stream = None;
            if self.is_frozen_pause() {
                self.send_task_update("paused", Some("actions frozen".into()))?;
            }
            self.set_label(
                "Paused",
                Some("Echo stopped. Actions frozen. Press Resume to go on."),
            )?;
        }
        self.publish(EchoEvent::Frozen);
        Ok(json!({ "frozen": true }))
    }

    fn resume(&mut self) -> Result<Value, String> {
        if !self.frozen {
            self.publish(EchoEvent::Resumed);
            return Ok(json!({ "frozen": false }));
        }
        self.frozen = false;
        self.publish(EchoEvent::Resumed);
        if self.is_frozen_pause() {
            if let Some(pause) = self.task.as_mut().and_then(|task| task.paused.as_mut()) {
                pause.go_on = true;
            }
            self.poll_pause()?;
            return Ok(self.describe_task());
        }
        let waiting = self.task.as_ref().is_some_and(|task| task.waits.is_some());
        let guiding = self.task.as_ref().is_some_and(|task| task.guide.is_some());
        if self.task.as_ref().is_some_and(|task| task.paused.is_some()) {
            self.set_label("Paused", Some("Press Continue to go on"))?;
            self.publish(EchoEvent::Paused);
        } else if waiting {
            self.set_label("Watching the screen", Some("Esc twice to stop"))?;
            self.publish(EchoEvent::Watching);
        } else if guiding {
            self.set_label("Looking", Some("Esc twice to stop"))?;
            self.publish(EchoEvent::Pointing);
        } else if self.session_id.is_some() {
            self.set_label("Listening", Some("Esc twice to stop"))?;
        }
        Ok(self.describe_task())
    }

    fn is_frozen_pause(&self) -> bool {
        self.task
            .as_ref()
            .and_then(|task| task.paused.as_ref())
            .is_some_and(|pause| pause.why == FROZEN_WHY)
    }

    fn poll_control(&mut self) -> Result<(), String> {
        let command = match self.control.as_ref() {
            Some(control) => control.receiver.try_recv().ok(),
            None => None,
        };
        let Some(command) = command else {
            return Ok(());
        };
        if command.cancelled.load(Ordering::Acquire) {
            return Ok(());
        }
        let matches = match command.mode {
            crate::Mode::DryRun => self.mode == ClientMode::DryRun,
            crate::Mode::Background => self.mode == ClientMode::Background,
            crate::Mode::Guide => self.mode == ClientMode::Guide,
            // In Background Echo works in its own app, and the mouse stays yours.
            crate::Mode::Drive => {
                matches!(self.mode, ClientMode::Drive | ClientMode::Background)
                    && self.settings.voice_drive
            }
        };
        let result = if matches!(command.ask, Ask::Freeze) {
            self.freeze()
        } else if matches!(command.ask, Ask::Resume) {
            self.resume()
        } else if matches!(command.ask, Ask::GoOn) {
            if self.frozen {
                Err("Echo is stopped: actions are frozen. Resume first.".into())
            } else {
                self.change("")
            }
        } else if let Ask::Send { card, yes } = command.ask {
            if self.frozen {
                Err("Echo is stopped: actions are frozen. Resume first.".into())
            } else {
                self.answer_send(card, yes).map(|_| Value::Null)
            }
        } else if matches!(command.ask, Ask::Stop) {
            self.finish_task("stopped", Some("stopped from the control port".into()))
                .map(|_| json!({ "stopped": true }))
        } else if let Ask::UndoJob { id } = command.ask {
            if self.frozen {
                Err("Echo is stopped: actions are frozen. Resume first.".into())
            } else {
                self.undo_job(id)
            }
        } else if self.frozen {
            Err("Echo is stopped: actions are frozen. Resume first.".into())
        } else if let Ask::Agent { name, lines } = command.ask {
            if self.task.is_some() {
                Err("the person is using Echo now; try again later".into())
            } else if self.settings.agents {
                self.begin_task_with(
                    &command.text,
                    Extra {
                        fixed: lines,
                        agent: Some(name),
                        ..Extra::default()
                    },
                )
            } else {
                Err("other AI programs are off in Settings (echo.agents)".into())
            }
        } else if matches {
            match command.ask {
                Ask::Hold => self.hold(),
                Ask::Change => self.change(&command.text),
                Ask::Prepare => self.prepare(&command.text),
                _ => self.begin_task(&command.text),
            }
        } else if command.mode == crate::Mode::Drive && !self.settings.voice_drive {
            Err("voice control is off in Settings (echo.voice_drive)".into())
        } else {
            Err("the connected Echo session is in a different mode".into())
        };
        let _ = command.reply.send(result);
        Ok(())
    }

    /// Taking the mouse stops the task, also while the model thinks.
    fn poll_mouse(&mut self) -> Result<(), String> {
        if self.frozen {
            return Ok(());
        }
        let Some(task) = &self.task else {
            return Ok(());
        };
        let taken = task.watch.as_ref().is_some_and(Watch::taken);
        // A question on screen is answered with the mouse.
        if !taken || task.confirm.is_some() || Instant::now() < task.watch_from {
            return Ok(());
        }
        self.pause(TOOK_MOUSE)
    }

    /// Stops all work, and offers to go on.
    fn pause(&mut self, why: &'static str) -> Result<(), String> {
        let Some(task) = self.task.as_mut() else {
            return Ok(());
        };
        // In a walkthrough the mouse is the person's all along.
        if task.paused.is_some() || task.waits.is_some() || task.guide.is_some() {
            return Ok(());
        }
        // Half a macro cannot be picked up: its next step may not fit the screen.
        if !matches!(self.mode, ClientMode::Drive | ClientMode::Background)
            || crate::speed::macro_request(&task.text).is_some()
            || task.fixed.is_some()
            || task.ahead.is_some()
        {
            return self.finish_task("stopped", Some(why.into()));
        }
        // Half a text may stand there already.
        task.cut_off_in_flight(
            "The last command was cut off, because the person used the PC or talked.",
        );
        if !task.queue.is_empty() || task.confirm.is_some() {
            task.history.push("The lines after it did not run.".into());
        }
        task.queue.clear();
        task.confirm = None;
        task.waiting_frame = false;
        task.watch = None;
        task.guard_stop = None;
        task.progress_before = None;
        task.progress_actions = 0;
        task.progress_tried.clear();
        task.progress_meta_changed = false;
        task.no_progress_actions = 0;
        task.paused = Some(Pause {
            why,
            offer: Some(match why {
                TALKING => Instant::now() + LISTENING,
                _ => Instant::now(),
            }),
            until: Instant::now() + OFFER,
            go_on: false,
        });
        if let Some(cancel) = self.planner_cancel.take() {
            cancel.cancel();
        }
        self.planner_stream = None;
        self.send_task_update("paused", Some(why.into()))?;
        // Echo's client drops what it still had to do on this label.
        self.set_label("Paused", Some("Press Continue to go on"))?;
        if why == TALKING {
            self.publish(EchoEvent::Stopped);
        }
        self.poll_pause()
    }

    fn poll_pause(&mut self) -> Result<(), String> {
        if self.frozen {
            return Ok(());
        }
        let Some(pause) = self.task.as_mut().and_then(|task| task.paused.as_mut()) else {
            return Ok(());
        };
        if !pause.go_on && pause.offer.is_some_and(|at| Instant::now() >= at) {
            pause.offer = None;
            pause.until = Instant::now() + OFFER;
            self.publish(EchoEvent::Paused);
            return Ok(());
        }
        if pause.go_on {
            return self.go_on();
        }
        if Instant::now() >= pause.until {
            let why = pause.why;
            return self.finish_task("stopped", Some(why.into()));
        }
        Ok(())
    }

    /// Looks at the screen again and plans the rest of the same task.
    fn go_on(&mut self) -> Result<(), String> {
        if self.planner.is_none() {
            if self.planner_rx.is_none() {
                return self.finish_needs_input("planner worker stopped".into());
            }
            // The model is still ending its last answer; try again next time.
            return Ok(());
        }
        let watch = match self.watch_mouse() {
            Ok(watch) => watch,
            Err(error) => {
                self.say(&error)?;
                return self.finish_needs_input(error);
            }
        };
        let Some(task) = self.task.as_mut() else {
            return Ok(());
        };
        task.paused = None;
        task.watch = watch;
        task.started = Instant::now();
        task.lines.clear();
        task.guard_stop = None;
        task.progress_before = None;
        task.progress_actions = 0;
        task.progress_tried.clear();
        task.progress_meta_changed = false;
        task.no_progress_actions = 0;
        // The hand is still on the mouse after pressing the button.
        task.watch_from = Instant::now() + AFTER_ANSWER;
        task.turn = 1;
        if !task.history.is_empty() {
            task.turn = 2;
            task.history.push(
                "The person changed something and asked you to go on. Look at the screen, and do only what is still missing."
                    .into(),
            );
        }
        // The person may have moved the focus.
        let own = if task.agent.is_some() { "" } else { &task.text };
        self.gate = LineGate::for_task(own, None);
        self.send_task_update("running", None)?;
        self.acting_label()?;
        self.begin_planning()
    }

    fn begin_planning(&mut self) -> Result<(), String> {
        let guards = self.guards_actions();
        let Some(task) = self.task.as_mut() else {
            return Ok(());
        };
        let same = !task.changed && !task.lines.is_empty() && task.lines == task.last_lines;
        task.repeats = if same { task.repeats + 1 } else { 1 };
        task.last_lines = std::mem::take(&mut task.lines);
        // Guarded tasks use the action and progress checks; the old repeated-
        // line stop still covers Guide walkthroughs and fixed macros.
        let stuck = if !guards && task.repeats >= MAX_REPEATS {
            Some(("no_change", "I tried the same thing several times and nothing changed."))
        } else if task.turn > MAX_TURNS {
            Some(("max_turns", "This takes too long. Tell me the next step and I go on from there."))
        } else if task.started.elapsed() > MAX_TASK_TIME {
            Some(("time_limit", "This takes too long. Tell me the next step and I go on from there."))
        } else {
            None
        };
        if let Some((reason, stuck)) = stuck {
            task.end_reason = Some(reason);
            let stuck = stuck.to_string();
            self.say(&stuck)?;
            return self.finish_needs_input(stuck);
        }
        let (id, text, turn, history, fixed) = {
            let task = self.task.as_ref().unwrap();
            let fixed =
                task.fixed
                    .as_ref()
                    .map(|lines| match lines == LOOK || task.agent.is_none() {
                        true => lines.clone(),
                        // The screen settles, so the program sees what it did.
                        false => format!("{lines}\nwait 700\ndone \"\""),
                    });
            (
                task.id,
                task.text.clone(),
                task.turn,
                task.history.clone(),
                fixed,
            )
        };
        let mut frame = self.frame.as_ref().map(|frame| frame.seq);
        let planning = match self.early.take() {
            // `begin_task_with` keeps it only for this task.
            Some(early) => {
                frame = early.context.frame_seq;
                early.planning
            }
            None => {
                let context = self.make_context(turn, &history);
                let Some(planning) = self.launch(id, text, fixed, context)? else {
                    self.send_error("busy", "the previous planner is still stopping")?;
                    return Ok(());
                };
                planning
            }
        };
        if let Some(task) = self.task.as_mut() {
            task.planning_frame = frame;
            task.waiting_frame = false;
            task.changed = false;
            task.saw_command = false;
        }
        self.follow(planning);
        Ok(())
    }

    /// None while the planner is still away.
    fn launch(
        &mut self,
        id: u64,
        text: String,
        fixed: Option<String>,
        context: PlanContext,
    ) -> Result<Option<Planning>, String> {
        let stream = PlannerStream::new(id, &context)?;
        let Some(mut planner) = self.planner.take() else {
            return Ok(None);
        };
        let mut vision = self.vision.take();
        let mut uia_cache = std::mem::take(&mut self.uia_cache);
        let cancel = PlannerCancellation::new();
        let (tx, rx) = channel();
        let worker_cancel = cancel.clone();
        let job = std::thread::Builder::new()
            .name(format!("echo-planner-{id}"))
            .spawn(move || {
                let result = plan_turn(
                    id,
                    &text,
                    fixed,
                    &context,
                    planner.as_mut(),
                    vision.as_deref_mut(),
                    &mut uia_cache,
                    &worker_cancel,
                    &tx,
                );
                let _ = tx.send(PlannerEvent::Outcome(PlannerOutcome {
                    task_id: id,
                    result,
                    planner,
                    vision,
                    uia_cache,
                }));
            })
            .map_err(|error| format!("could not start planner worker: {error}"))?;
        Ok(Some(Planning {
            rx,
            job,
            cancel,
            stream,
        }))
    }

    fn poll_planner(&mut self) -> Result<(), String> {
        let event = match self.planner_rx.as_ref() {
            Some(rx) => match rx.try_recv() {
                Ok(event) => Some(event),
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => {
                    self.planner_rx = None;
                    if let Some(job) = self.planner_job.take() {
                        let _ = job.join();
                    }
                    self.planner = None;
                    self.vision = None;
                    self.uia_cache = UiaCache::default();
                    self.planner_cancel = None;
                    self.planner_stream = None;
                    self.finish_needs_input("planner worker stopped".into())?;
                    None
                }
            },
            None => None,
        };
        match event {
            Some(PlannerEvent::Chunk { task_id, chunk }) => self.accept_chunk(task_id, &chunk),
            Some(PlannerEvent::Outcome(outcome)) => self.accept_outcome(outcome),
            None => Ok(()),
        }
    }

    fn accept_chunk(&mut self, task_id: u64, chunk: &PlannedChunk) -> Result<(), String> {
        if self.task.as_ref().map(|task| task.id) != Some(task_id) {
            return Ok(());
        }
        let (parsed, rules) = {
            let Some(stream) = self.planner_stream.as_mut() else {
                return Ok(());
            };
            if stream.task_id != task_id {
                return Ok(());
            }
            let parsed: Vec<Parsed> = stream
                .parser
                .feed(&chunk.text)
                .into_iter()
                .map(crate::repair_parsed)
                .collect();
            if !parsed.is_empty() {
                stream.saw_line = true;
            }
            (parsed, stream.rules.clone())
        };
        self.enqueue(parsed, &rules, chunk);
        self.drive_queue()
    }

    fn collect_planner(
        &mut self,
        outcome: PlannerOutcome,
    ) -> (u64, Result<Vec<PlannedChunk>, String>) {
        self.planner_rx = None;
        if let Some(job) = self.planner_job.take() {
            let _ = job.join();
        }
        let PlannerOutcome {
            task_id,
            result,
            planner,
            vision,
            uia_cache,
        } = outcome;
        self.planner = Some(planner);
        if self.task.as_ref().map(|task| task.id) != Some(task_id) {
            self.planner_finished();
        }
        self.vision = vision;
        self.uia_cache = uia_cache;
        self.planner_cancel = None;
        (task_id, result)
    }

    fn reclaim_planner(&mut self) -> Result<(), String> {
        if self.planner.is_some() || self.planner_rx.is_none() {
            return Ok(());
        }
        let deadline = Instant::now() + PLANNER_RECLAIM_TIMEOUT;
        loop {
            let event = match self.planner_rx.as_ref() {
                Some(rx) => match rx.try_recv() {
                    Ok(event) => Some(event),
                    Err(TryRecvError::Empty) => None,
                    Err(TryRecvError::Disconnected) => {
                        self.planner_rx = None;
                        if let Some(job) = self.planner_job.take() {
                            let _ = job.join();
                        }
                        self.planner_cancel = None;
                        self.planner_stream = None;
                        return Err("planner worker stopped".into());
                    }
                },
                None => None,
            };
            match event {
                Some(PlannerEvent::Chunk { .. }) => {}
                Some(PlannerEvent::Outcome(outcome)) => {
                    let _ = self.collect_planner(outcome);
                    self.planner_stream = None;
                    return Ok(());
                }
                None => {}
            }
            if Instant::now() >= deadline {
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn accept_outcome(&mut self, outcome: PlannerOutcome) -> Result<(), String> {
        let (task_id, result) = self.collect_planner(outcome);
        let Some(stream) = self.planner_stream.take() else {
            return Ok(());
        };
        if self.task.as_ref().map(|task| task.id) != Some(task_id) || stream.task_id != task_id {
            return Ok(());
        }
        let PlannerStream {
            mut parser,
            rules,
            mut saw_line,
            ..
        } = stream;
        match result {
            Ok(chunks) => {
                for chunk in &chunks {
                    let parsed: Vec<Parsed> = parser
                        .feed(&chunk.text)
                        .into_iter()
                        .map(crate::repair_parsed)
                        .collect();
                    saw_line |= !parsed.is_empty();
                    self.enqueue(parsed, &rules, chunk);
                }
                if !saw_line {
                    self.say("The planner returned no command lines.")?;
                    return self.finish_needs_input("planner returned no command lines".into());
                }
                self.drive_queue()
            }
            Err(error) => {
                self.say(&error)?;
                self.finish_needs_input(error)
            }
        }
    }

    fn enqueue(&mut self, parsed: Vec<Parsed>, rules: &Rules, chunk: &PlannedChunk) {
        // A macro may only store a line that is exactly what the planner wrote.
        let source = chunk.source.as_ref().filter(|_| parsed.len() == 1);
        let mut queue = VecDeque::new();
        for parsed in parsed {
            let command = match &parsed {
                Parsed::Command(command) => Some(command.clone()),
                Parsed::Rejected(_) => None,
            };
            let Some(checked) = check_parsed(parsed, rules) else {
                continue;
            };
            queue.push_back(PlannedLine {
                checked,
                command,
                approved: false,
                prepared: None,
                source_line: source.cloned().unwrap_or_default(),
                recordable: source.is_some(),
                force_confirm: chunk.force_confirm,
                defer_turn: chunk.defer_turn,
            });
        }
        if let Some(task) = self.task.as_mut() {
            task.notes.extend(
                queue
                    .iter()
                    .map(|line| format!("{}: {}", line.checked.verdict, line.checked.line)),
            );
            task.lines
                .extend(queue.iter().map(|line| line.checked.line.clone()));
            task.queue.extend(queue);
        }
    }

    fn drive_queue(&mut self) -> Result<(), String> {
        if self.frozen {
            return Ok(());
        }
        loop {
            let Some(task) = self.task.as_ref() else {
                return Ok(());
            };
            if task.awaiting.is_some()
                || task.confirm.is_some()
                || task.waiting_frame
                || task.points()
                || task.guide.as_ref().is_some_and(|g| g.next_at.is_some())
            {
                return Ok(());
            }
            let next = self.task.as_mut().and_then(|task| task.queue.pop_front());
            let Some(mut line) = next else {
                if self.planner_stream.is_some() {
                    return Ok(());
                }
                if let Some(stop) = self.task.as_mut().and_then(|task| task.guard_stop.take()) {
                    return self.finish_guard_stop(stop);
                }
                let saw_command = self.task.as_ref().is_some_and(|task| task.saw_command);
                if saw_command {
                    if let Some(task) = self.task.as_mut() {
                        if let Some(guide) = task.guide.as_mut() {
                            guide.next_at = Some(Instant::now());
                            return Ok(());
                        }
                        task.waiting_frame = true;
                        task.look_by = Instant::now() + REST;
                    }
                    return self.look_again();
                }
                return self.finish_task("done", None);
            };
            let waits = line.command.as_ref().is_some_and(|c| c.verb == "wait");
            let last = self.task.as_ref().is_some_and(|task| task.queue.is_empty());
            if waits && last && self.planner_stream.is_some() {
                // Only as the last line it ends early: see if more comes.
                if let Some(task) = self.task.as_mut() {
                    task.queue.push_front(line);
                }
                return Ok(());
            }
            let guided = self.task.as_ref().and_then(|task| task.guide.as_ref());
            if let (Some(guide), Some(command)) = (guided, &line.command) {
                if !matches!(line.checked.verdict, "deny" | "rejected") {
                    if guide.asked.is_some() {
                        let said = command.args.get("text").and_then(Value::as_str);
                        let said = said.filter(|_| matches!(command.verb.as_str(), "say" | "done"));
                        let said = said.unwrap_or_default().to_string();
                        return self.explain(&said);
                    }
                    if guide::is_step(command) {
                        let command = command.clone();
                        return self.show_step(&command);
                    }
                }
            }
            let table = self.make_context(0, &[]).elements;
            let posts_input = matches!(self.mode, ClientMode::Background | ClientMode::Drive);
            if let Some(command) = line.command.as_ref().filter(|_| posts_input) {
                if !line.approved {
                    if let Some(verdict) = self.gate.check(command, table.as_ref()) {
                        line.checked.verdict = verdict.action.as_str();
                        line.checked.reason = verdict.reason;
                    }
                }
            }
            if matches!(line.checked.verdict, "deny" | "rejected") {
                let message = format!("Blocked: {} ({})", line.checked.line, line.checked.reason);
                self.say(&message)?;
                return self.finish_needs_input(message);
            }
            if let Some(command) = line
                .command
                .as_ref()
                .filter(|command| self.guards_actions() && guardable_command(command))
            {
                if let Some(stop) = self.guard_stop(command) {
                    // A limit or a loop ends the task now, even when the model
                    // sent a whole plan and more lines sit behind this one.
                    if matches!(stop, GuardStop::MaxActions | GuardStop::SlowLoop { .. }) {
                        return self.finish_guard_stop(stop);
                    }
                    let line_text = line.checked.line.clone();
                    if let Some(task) = self.task.as_mut() {
                        task.guard_stop = Some(stop);
                        task.history
                            .push(format!("Skipped a repeated action: {line_text}"));
                        task.notes
                            .push(format!("skipped repeated action: {line_text}"));
                    }
                    continue;
                }
            }
            if !line.approved && posts_input {
                if let Some(what) = self.sends(&line, table.as_ref()) {
                    return self.ask_to_send(line, what);
                }
            }
            if (line.checked.verdict == "confirm" || line.force_confirm) && !line.approved {
                return self.ask_confirmation(line);
            }
            if line.command.is_none() {
                let message = format!("Rejected: {} ({})", line.checked.line, line.checked.reason);
                self.say(&message)?;
                return self.finish_needs_input(message);
            }
            if let Some(command) = &line.command {
                self.gate.note_ran(command, table.as_ref());
            }
            self.dispatch_allowed(&mut line)?;
            if self.task.is_none() {
                return Ok(());
            }
        }
    }

    fn dispatch_allowed(&mut self, line: &mut PlannedLine) -> Result<(), String> {
        let command = line.command.clone().ok_or("missing parsed command")?;
        self.publish(if self.mode == ClientMode::Guide {
            EchoEvent::Pointing
        } else {
            EchoEvent::Acting
        });
        let verb = command.verb.as_str();
        let text = command
            .args
            .get("text")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        match verb {
            "say" => {
                self.say(&text)?;
                return Ok(());
            }
            "done" => {
                if !text.trim().is_empty() {
                    self.say(&text)?;
                }
                return self.finish_task("done", Some(text));
            }
            "note" | "task" => return Ok(()),
            _ => {}
        }
        let context = self
            .task
            .as_ref()
            .map_or_else(PlanContext::default, |task| {
                self.make_context(task.turn, &task.history)
            });
        let record = RecordedStep {
            line: line.source_line.clone(),
            target: ElementExpectation::from_command(&command),
            screen: ScreenFingerprint::capture(&context),
            verdict: line.checked.verdict.to_string(),
            require_confirm: self.mode == ClientMode::Drive
                || line.force_confirm
                || line.checked.verdict == "confirm",
        };
        if let Some(task) = self.task.as_mut() {
            if line.recordable {
                task.records.push(record);
            } else {
                task.macroable = false;
            }
        }
        let last = self.task.as_ref().is_some_and(|task| task.queue.is_empty());
        if verb == "wait" && last {
            let ms = command.int("ms").clamp(0, 10_000) as u64;
            if let Some(task) = self.task.as_mut() {
                task.waiting_frame = true;
                task.until_change = true;
                task.look_by = Instant::now() + Duration::from_millis(ms);
            }
            return Ok(());
        }
        let ran = command.clone();
        let wire_line = wire_line(&command);
        if self.mode == ClientMode::Guide && matches!(verb, "point_at" | "el_point") {
            if let Some(target) = command_target(&command) {
                let label = command
                    .args
                    .get("label")
                    .and_then(Value::as_str)
                    .unwrap_or(&text);
                self.draw_note(target.x, target.y, label)?;
            }
            self.say(&format!("Guide: {wire_line}"))?;
            if line.defer_turn {
                if let Some(task) = self.task.as_mut() {
                    task.waiting_frame = true;
                }
            }
            return Ok(());
        }
        let is_draw = freefall_lines::draw::is_draw_verb(verb);
        let acts = freefall_client_core::lines::parse(&wire_line)
            .map(|parsed| parsed.posts_input())
            .unwrap_or(true)
            && !is_draw;
        if self.mode == ClientMode::Guide && acts {
            self.say(&format!("Guide: {wire_line}"))?;
            if let Some(target) = command_target(&command) {
                let label = command
                    .args
                    .get("label")
                    .and_then(Value::as_str)
                    .unwrap_or(&text);
                self.draw_note(target.x, target.y, label)?;
            }
            if line.defer_turn {
                if let Some(task) = self.task.as_mut() {
                    task.waiting_frame = true;
                }
            }
            return Ok(());
        }
        let wire = match line.prepared.take() {
            Some(wire) => wire,
            None => {
                let id = self.next_command_id();
                self.make_wire(line, &id)?
            }
        };
        self.send(
            ev::COMMANDS,
            &protocol::Commands {
                cmds: vec![wire.clone()],
                frame_seq: wire.frame_seq,
            },
        )?;
        let progress = guardable_command(&command).then(|| ProgressMark::capture(&context));
        let key = progress.as_ref().map(|_| action_key(&command));
        let label = progress.as_ref().map(|_| describe_action(&command));
        if let Some(task) = self.task.as_mut() {
            if let (Some(key), Some(label), Some(progress)) = (key, label, progress) {
                task.actions.push(SentAction {
                    key,
                    label: label.clone(),
                    plain_press: is_plain_press(&command),
                });
                task.progress_before.get_or_insert(progress);
                task.progress_actions += 1;
                task.progress_tried.push(label);
                task.guard_stop = None;
            }
            task.awaiting = Some(wire.cmd_id);
            task.running = Some(ran);
            task.rested = false;
            task.saw_command = true;
        }
        Ok(())
    }

    fn ask_confirmation(&mut self, mut line: PlannedLine) -> Result<(), String> {
        let id = self.next_command_id();
        let wire = self.make_wire(&line, &id)?;
        line.prepared = Some(wire.clone());
        let confirm_id = format!("confirm_{id}");
        let reason = if line.force_confirm && line.checked.reason.is_empty() {
            "replay requires explicit approval"
        } else {
            &line.checked.reason
        };
        let summary = format!("{} — {}", line.checked.line, reason);
        if let Some(task) = self.task.as_mut() {
            task.confirm = Some(PendingConfirm {
                id: confirm_id.clone(),
                line: Some(line),
                message: None,
            });
        }
        self.send_confirmation(confirm_id, Some(wire.cmd_id), summary)
    }

    /// The message this line sends, or None when it sends none.
    fn sends(&self, line: &PlannedLine, table: Option<&ElementTable>) -> Option<Outgoing> {
        let command = line.command.as_ref()?;
        self.gate.outgoing(command, table, self.front.as_deref())
    }

    fn message(&self) -> Option<&ToSend> {
        self.task.as_ref()?.confirm.as_ref()?.message.as_ref()
    }

    /// Shows all of a message and who gets it. The yes is for this line and
    /// this text only.
    fn ask_to_send(&mut self, line: PlannedLine, what: Outgoing) -> Result<(), String> {
        self.command_id += 1;
        let card = self.command_id;
        let shown = self.publish(EchoEvent::Sending(Arc::new(SendCard {
            id: card,
            rows: what.rows.clone(),
            text: what.text.clone(),
            notes: what.notes.clone(),
        })));
        if !shown {
            return self.not_sent(
                "I can't show you the message here, so I did not send it. It is ready in the window: press Send yourself.",
            );
        }
        self.send_task_update("paused", Some(WAITS_FOR_YOU.into()))?;
        self.set_label(
            "Send this?",
            Some("Look at the card at the top of the screen"),
        )?;
        let letters = u32::try_from(what.text.chars().count()).unwrap_or(u32::MAX);
        let window = self.window_in_front();
        if let Some(task) = self.task.as_mut() {
            task.confirm = Some(PendingConfirm {
                id: format!("message_{card}"),
                line: Some(line),
                message: Some(ToSend {
                    card,
                    what,
                    window,
                    until: Instant::now() + SEND_WAITS + READ_LETTER * letters.min(2_000),
                }),
            });
        }
        Ok(())
    }

    /// The card follows the window: its text can come a moment after the keys,
    /// and the person can still change it.
    fn show_newer_message(&mut self) -> Result<(), String> {
        let Some(message) = self.message() else {
            return Ok(());
        };
        let context = self.make_context(0, &[]);
        let line = self.task.as_ref().and_then(|task| {
            let line = task.confirm.as_ref()?.line.clone()?;
            again(line, &context)
        });
        let Some(line) = line.filter(|_| message.window == self.window_in_front()) else {
            return Ok(());
        };
        match self.sends(&line, context.elements.as_ref()) {
            Some(now) if now != message.what => self.ask_to_send(line, now),
            _ => Ok(()),
        }
    }

    fn window_in_front(&self) -> Option<String> {
        let window = self.frame.as_ref()?.window.as_deref()?;
        Some(window_id(window).join(":"))
    }

    fn not_sent(&mut self, why: &str) -> Result<(), String> {
        self.say(why)?;
        self.finish_needs_input(why.into())
    }

    fn answer_send(&mut self, card: u64, yes: bool) -> Result<(), String> {
        if self.frozen {
            return Err("Echo is stopped: actions are frozen. Resume first.".into());
        }
        if self.message().map(|message| message.card) != Some(card) {
            return Ok(());
        }
        let asked = self.task.as_mut().and_then(|task| task.confirm.take());
        let Some(PendingConfirm {
            line: Some(line),
            message: Some(message),
            ..
        }) = asked
        else {
            return Ok(());
        };
        if !yes {
            return self.not_sent("OK, I did not send it.");
        }
        // The window may have changed while the person was reading.
        let changed = "The window changed, so I did not send it.";
        if message.window != self.window_in_front() {
            return self.not_sent(changed);
        }
        let context = self.make_context(0, &[]);
        let Some(mut line) = again(line, &context) else {
            return self.not_sent(changed);
        };
        match self.sends(&line, context.elements.as_ref()) {
            Some(now) if now == message.what => {}
            Some(now) => return self.ask_to_send(line, now),
            None => return self.not_sent(changed),
        }
        line.approved = true;
        if let Some(task) = self.task.as_mut() {
            task.watch_from = Instant::now() + AFTER_ANSWER;
            task.queue.push_front(line);
        }
        self.send_task_update("running", None)?;
        self.acting_label()?;
        self.drive_queue()
    }

    fn send_confirmation(
        &mut self,
        confirm_id: String,
        cmd_id: Option<String>,
        summary: String,
    ) -> Result<(), String> {
        self.send(
            ev::CONFIRM_REQUEST,
            &protocol::ConfirmRequest {
                confirm_id,
                cmd_id,
                summary,
                countdown_s: 10.0,
            },
        )?;
        self.publish(EchoEvent::WaitingForYou);
        Ok(())
    }

    fn handle_confirm_reply(&mut self, reply: brain::ConfirmReply) -> Result<(), String> {
        let pending = self.task.as_mut().and_then(|task| {
            if task.confirm.as_ref().map(|confirm| confirm.id.as_str())
                == Some(reply.confirm_id.as_str())
            {
                task.confirm.take()
            } else {
                None
            }
        });
        let Some(pending) = pending else {
            return Ok(());
        };
        if !reply.approved {
            let message = match &pending.line {
                Some(line) => format!("Not approved: {}", line.checked.line),
                None => "The person said no.".into(),
            };
            self.say(&message)?;
            return self.finish_needs_input(message);
        }
        if let Some(task) = self.task.as_mut() {
            task.watch_from = Instant::now() + AFTER_ANSWER;
        }
        let Some(mut line) = pending.line else {
            return self.begin_planning();
        };
        line.approved = true;
        if let Some(task) = self.task.as_mut() {
            task.queue.push_front(line);
        }
        self.drive_queue()
    }

    fn handle_results(&mut self, results: Vec<brain::CommandResult>) -> Result<(), String> {
        let mut matched = false;
        for result in results {
            // A command that was in flight when the task was stopped may still
            // finish. It must run nothing more, but a success is kept for undo
            // so "undo that" does not claim nothing happened.
            let late = self.task.as_mut().and_then(|task| {
                let is_late = task
                    .cut_off
                    .as_ref()
                    .is_some_and(|(id, _)| id == &result.cmd_id);
                is_late.then(|| task.cut_off.take()).flatten()
            });
            if let Some((_, command)) = late {
                if result.ok {
                    if let Some(task) = self.task.as_mut() {
                        task.done.push(command);
                    }
                }
                continue;
            }
            let current = self.task.as_ref().and_then(|task| task.awaiting.as_deref());
            if current != Some(result.cmd_id.as_str()) {
                continue;
            }
            matched = true;
            if let Some(task) = self.task.as_mut() {
                task.awaiting = None;
                if result.ok {
                    task.done.extend(task.running.take());
                }
            }
            let note = match (&result.error, result.ok) {
                (Some(error), _) => format!("{} failed: {error}", result.cmd_id),
                (None, false) => format!("{} failed", result.cmd_id),
                (_, true) => format!("{} ok", result.cmd_id),
            };
            if let Some(task) = self.task.as_mut() {
                task.history.push(note.clone());
                task.notes.push(note.clone());
            }
            // Echo's client stops typing when the person uses the keyboard.
            if result
                .error
                .as_deref()
                .is_some_and(|e| e.contains("interrupted"))
            {
                return self.pause(TOOK_MOUSE);
            }
            if !result.ok {
                self.say(&note)?;
                return self.finish_needs_input(note);
            }
        }
        if matched {
            self.drive_queue()?;
        }
        Ok(())
    }

    fn handle_frame_meta(&mut self, meta: brain::FrameMeta) -> Result<(), String> {
        let Ok(seq) = u32::try_from(meta.seq) else {
            return Ok(());
        };
        let moved = moved(&meta);
        let reported = reported_change(&meta);
        let settled = meta.settled == Some(true);
        let frame = self.frame.get_or_insert_with(|| Frame {
            seq,
            ..Frame::default()
        });
        if frame.seq != seq {
            *frame = Frame {
                seq,
                ..Frame::default()
            };
        }
        if let Some((_, jpeg)) = self.incoming_jpeg.take_if(|(of, _)| *of == seq) {
            frame.jpeg = Some(jpeg);
        }
        frame.width = meta.width;
        frame.height = meta.height;
        frame.display = meta.display;
        frame.window = meta.window;
        if let Some(task) = self.task.as_mut() {
            task.changed |= moved;
            task.rested |= settled && task.awaiting.is_none();
            if reported
                && task.progress_before.is_some()
                && task.awaiting.is_none()
                && task.planning_frame.is_none_or(|previous| seq > previous)
            {
                task.progress_meta_changed = true;
            }
        }
        self.look_again()
    }

    /// Starts the next turn once there is something new to see.
    fn look_again(&mut self) -> Result<(), String> {
        let Some(seq) = self.frame.as_ref().map(|frame| frame.seq) else {
            return Ok(());
        };
        let Some(task) = self.task.as_mut() else {
            return Ok(());
        };
        let newer = task.planning_frame.is_none_or(|previous| seq > previous);
        let ready = match task.until_change {
            true => task.changed,
            false => task.rested,
        };
        if task.ahead.is_some()
            || !task.waiting_frame
            || !newer
            || !(ready || Instant::now() >= task.look_by)
        {
            return Ok(());
        }
        let after = ProgressMark::capture(&self.make_context(0, &[]));
        let stop = {
            let Some(task) = self.task.as_mut() else {
                return Ok(());
            };
            let mut stop = None;
            if let Some(before) = task.progress_before.take() {
                let actions = std::mem::take(&mut task.progress_actions);
                let reported = std::mem::take(&mut task.progress_meta_changed);
                if actions > 0 {
                    if after == before && !reported {
                        task.no_progress_actions += actions;
                        if task.no_progress_actions >= NO_PROGRESS_LIMIT {
                            stop = Some(task.progress_tried.clone());
                        }
                    } else {
                        task.no_progress_actions = 0;
                        task.progress_tried.clear();
                    }
                }
            } else {
                task.progress_meta_changed = false;
            }
            if stop.is_none() {
                task.until_change = false;
                task.turn += 1;
            }
            stop
        };
        if let Some(tried) = stop {
            let message = no_progress_message(&tried);
            if let Some(task) = self.task.as_mut() {
                task.end_reason = Some("no_progress");
                task.guard_stop = None;
            }
            self.say(&message)?;
            return self.finish_needs_input(message);
        }
        self.begin_planning()
    }

    fn handle_elements(&mut self, elements: brain::AxElements) -> Result<(), String> {
        let value = serde_json::to_value(elements).map_err(|error| error.to_string())?;
        if let Some(object) = value.as_object() {
            if let Err(error) = self.elements.receive(object) {
                self.send_error("bad_elements", error)?;
            }
        }
        self.show_newer_message()?;
        self.check_step()?;
        self.check_waits()
    }

    fn handle_binary(&mut self, bytes: &[u8]) -> Result<(), String> {
        if bytes.len() > MAX_FRAME_BYTES + media::HEADER_BYTES {
            self.send_error("bad_request", "screen frame is too large")?;
            return Ok(());
        }
        let Ok((MediaKind::ScreenFrame, _, seq, jpeg)) = media::decode(bytes) else {
            return Ok(());
        };
        if jpeg.len() > MAX_FRAME_BYTES {
            self.send_error("bad_request", "screen frame is too large")?;
            return Ok(());
        }
        match self.frame.as_mut() {
            Some(frame) if frame.seq == seq => frame.jpeg = Some(jpeg.to_vec()),
            // Keep the last whole frame until the size arrives: without a size,
            // no element can be found and the safety gate cannot see names.
            _ => self.incoming_jpeg = Some((seq, jpeg.to_vec())),
        }
        Ok(())
    }

    fn make_context(&self, turn: usize, history: &[String]) -> PlanContext {
        let frame = self.frame.as_ref();
        let width = frame.and_then(|frame| frame.width);
        let height = frame.and_then(|frame| frame.height);
        let elements = match (frame, width, height) {
            (Some(frame), Some(width), Some(height)) => self
                .elements
                .for_frame(i64::from(width), i64::from(height))
                .filter(|table| {
                    let current = i64::from(frame.seq);
                    table.frame_seq <= current && current - table.frame_seq <= 8
                })
                .cloned(),
            _ => None,
        };
        PlanContext {
            frame_seq: frame.map(|frame| frame.seq),
            frame_width: width,
            frame_height: height,
            frame_display: frame.and_then(|frame| frame.display),
            frame_window: frame.and_then(|frame| frame.window.clone()),
            frame_jpeg: frame.and_then(|frame| frame.jpeg.clone()),
            elements,
            history: history.to_vec(),
            turn,
            mode: Some(match self.mode {
                ClientMode::DryRun => crate::Mode::DryRun,
                ClientMode::Background => crate::Mode::Background,
                ClientMode::Guide => crate::Mode::Guide,
                ClientMode::Drive => crate::Mode::Drive,
            }),
            question: self
                .task
                .as_ref()
                .and_then(|task| task.guide.as_ref())
                .is_some_and(|guide| guide.asked.is_some()),
        }
    }

    fn make_wire(&mut self, line: &PlannedLine, id: &str) -> Result<protocol::WireCommand, String> {
        let command = line.command.as_ref().ok_or("missing parsed command")?;
        let (turn, history) = self
            .task
            .as_ref()
            .map_or((1, Vec::new()), |task| (task.turn, task.history.clone()));
        let context = self.make_context(turn, &history);
        let frame = self.frame.clone().unwrap_or_default();
        let observed_frame_seq = self.frame.as_ref().map(|frame| frame.seq);
        let frame_seq = command
            .args
            .get("table")
            .and_then(Value::as_str)
            .and_then(|table| {
                context
                    .elements
                    .as_ref()
                    .filter(|elements| elements.table == table)
                    .map(|elements| elements.frame_seq)
            })
            .and_then(|seq| u32::try_from(seq).ok())
            .or(observed_frame_seq);
        let mut target = command_target(command);
        if let Some(target) = target.as_mut() {
            target.display = frame.display;
        }
        let element = command_element(command);
        Ok(protocol::WireCommand {
            cmd_id: id.to_string(),
            line: wire_line(command),
            // Opening needs no window. The last picture may still show one that
            // is closed by now, and the hands refuse what is meant for that.
            window: frame.window.filter(|_| !cfg!(target_os = "linux") || command.verb != "open"),
            seq: frame_seq,
            frame_seq,
            mode: Some(self.mode),
            target,
            element,
        })
    }

    fn task_matches(&self, id: &brain::TaskId) -> bool {
        self.task.as_ref().is_some_and(|task| match id {
            brain::TaskId::Int(id) => *id == task.id as i64,
            brain::TaskId::Str(id) => id == &task.id.to_string(),
        })
    }

    fn next_command_id(&mut self) -> String {
        self.command_id += 1;
        format!("c_{}", self.command_id)
    }

    fn send_task_update(&mut self, state: &str, note: Option<String>) -> Result<(), String> {
        let Some(task) = self.task.as_ref() else {
            return Ok(());
        };
        let mut notes = task.notes.clone();
        if let Some(note) = note {
            notes.push(note);
        }
        let update = protocol::TaskUpdated {
            task_id: json!(task.id),
            state: state.to_string(),
            title: task.title.clone(),
            notes: Some(Value::Array(notes.into_iter().map(Value::String).collect())),
        };
        let mut value = serde_json::to_value(&update).map_err(|error| error.to_string())?;
        if let Some(object) = value.as_object_mut() {
            object.insert("origin".into(), json!("model"));
            object.insert(
                "outcome".into(),
                match state {
                    "done" if task.needs_input => json!("needs_input"),
                    "done" => json!("completed"),
                    "stopped" => json!("stopped"),
                    _ => Value::Null,
                },
            );
            if let Some(reason) = task.end_reason {
                object.insert("end_reason".into(), json!(reason));
            }
        }
        // Long jobs leave a short card, with an undo for the last action.
        if matches!(state, "done" | "stopped") {
            if let Some(card) = crate::job_card::card(task.job_started.elapsed(), &task.done) {
                if let Some(object) = value.as_object_mut() {
                    object.insert("job_card".into(), card);
                }
            }
        }
        // The program that asked may see what it did, after a yes to it.
        if task.agent.is_some() && state == "done" && !task.needs_input {
            let table = self.make_context(0, &[]).elements;
            value["screen"] = json!(table.map(|table| table.lines("pixels", 150)));
        }
        if let Some(control) = &self.control {
            control.handle.update(value);
        }
        self.send(ev::TASK_UPDATED, &update)
    }

    /// True when this task's actions are real screen inputs to guard.
    fn guards_actions(&self) -> bool {
        self.mode != ClientMode::Guide
            && self.task.as_ref().is_some_and(|task| task.guide.is_none())
    }

    /// A stop reason for this action, or None when it may run.
    fn guard_stop(&self, command: &Command) -> Option<GuardStop> {
        let task = self.task.as_ref()?;
        if task.actions.len() >= self.max_actions {
            return Some(GuardStop::MaxActions);
        }
        let key = action_key(command);
        let label = describe_action(command);
        let plain_press = is_plain_press(command);
        if let Some(last) = task.actions.last() {
            if last.key == key {
                let repeats = task
                    .actions
                    .iter()
                    .rev()
                    .take_while(|action| action.plain_press && action.key == key)
                    .count();
                let allowed = plain_press && repeats < MAX_KEY_REPEATS;
                if !allowed {
                    return Some(GuardStop::Repeated { action: label });
                }
            } else if task.actions.len() >= 3 {
                let n = task.actions.len();
                if task.actions[n - 2].key == key && task.actions[n - 1].key == task.actions[n - 3].key {
                    return Some(GuardStop::SlowLoop {
                        action: label,
                        previous: task.actions[n - 1].label.clone(),
                    });
                }
            }
        }
        None
    }

    fn finish_guard_stop(&mut self, stop: GuardStop) -> Result<(), String> {
        let message = stop.message(self.max_actions);
        if let Some(task) = self.task.as_mut() {
            task.end_reason = Some(stop.end_reason());
        }
        self.say(&message)?;
        self.finish_needs_input(message)
    }

    fn finish_needs_input(&mut self, note: String) -> Result<(), String> {
        if let Some(task) = self.task.as_mut() {
            task.needs_input = true;
        }
        self.finish_task("done", Some(note))
    }

    fn planner_finished(&mut self) {
        // Still away planning after a stop: `collect_planner` calls this again.
        if let Some(planner) = self.planner.as_mut() {
            planner.finished();
        }
    }

    fn finish_task(&mut self, state: &str, note: Option<String>) -> Result<(), String> {
        if self.task.is_none() {
            return Ok(());
        }
        let outcome = self
            .task
            .as_ref()
            .map_or("unknown", |task| match state {
                "done" if task.needs_input => "needs_input",
                "done" => "completed",
                "stopped" => "stopped",
                _ => "unknown",
            })
            .to_string();
        if let Some(cancel) = self.planner_cancel.take() {
            cancel.cancel();
        }
        self.planner_stream = None;
        self.frozen = false;
        let walked = self.task.as_ref().and_then(|task| task.guide.as_ref());
        if walked.is_some_and(|guide| guide.request.kind == Kind::Walk || state == "stopped") {
            self.clear_drawing()?;
        }
        let event = match state {
            "done" => Some(EchoEvent::Done),
            "stopped" => Some(EchoEvent::Stopped),
            _ => None,
        };
        self.send_task_update(state, note)?;
        if let Some(mut task) = self.task.take() {
            // Undoing again goes one request further back.
            if !task.done.is_empty() && !crate::undo::is_undo(&task.text) {
                if self.past.len() == PAST {
                    self.past.remove(0);
                }
                let own = task.agent.is_none() && crate::speed::macro_request(&task.text).is_none();
                self.past.push(Past {
                    id: task.id,
                    text: if own {
                        task.text.clone()
                    } else {
                        String::new()
                    },
                    done: std::mem::take(&mut task.done),
                    window: self.frame.as_ref().and_then(|frame| frame.window.clone()),
                    at: Instant::now(),
                });
            }
            if let Some(control) = &self.control {
                if let Some(local) = &control.handle.local {
                    let finished = FinishedTask {
                        id: task.id,
                        title: task.title,
                        state: state.to_string(),
                        outcome,
                        mode: self.mode.as_str().to_string(),
                        records: task.records,
                        macroable: task.macroable,
                    };
                    if let Err(error) = local.record_finished(finished) {
                        eprintln!("desktop-agent: could not record Echo history: {error}");
                    }
                }
            }
        }
        self.planner_finished();
        self.set_label("Listening", Some("Esc twice to stop"))?;
        if let Some(event) = event {
            self.publish(event);
        }
        Ok(())
    }

    fn acting_label(&mut self) -> Result<(), String> {
        if self.task.as_ref().is_some_and(|task| task.guide.is_some()) {
            self.set_label("Looking", Some("Esc twice to stop"))?;
            self.publish(EchoEvent::Pointing);
            return Ok(());
        }
        self.set_label("Working", Some("Echo is acting · Esc twice to stop"))?;
        self.set_label("Echo is acting", Some("Esc twice to stop"))?;
        self.publish(if self.mode == ClientMode::Guide {
            EchoEvent::Pointing
        } else {
            EchoEvent::Acting
        });
        Ok(())
    }

    fn set_label(&mut self, label: &str, detail: Option<&str>) -> Result<(), String> {
        self.send(
            ev::LABEL_UPDATED,
            &protocol::LabelUpdated {
                label: label.to_string(),
                detail: detail.map(str::to_string),
            },
        )
    }

    fn say(&mut self, text: &str) -> Result<(), String> {
        self.send(
            ev::SAY,
            &protocol::Say {
                text: text.to_string(),
            },
        )
    }

    /// Draws the step instead of doing it.
    fn show_step(&mut self, command: &Command) -> Result<(), String> {
        let context = self.make_context(0, &[]);
        let table = context.elements.as_ref();
        let element = guide::element(command, table);
        let window = self.window_in_front().unwrap_or_default();
        let place = guide::place(command, element);
        let Some(guide) = self.task.as_mut().and_then(|task| task.guide.as_mut()) else {
            return Ok(());
        };
        let french = guide.request.french;
        let name = element
            .map(|element| freefall_lines::commands::element_name(&Value::Object(element.clone())))
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| guide.request.what.clone());
        if guide.request.kind == Kind::Walk {
            guide.number += 1;
            let text = guide::words(command, element, french);
            let text = format!("{}. {text}", guide.number);
            guide.step = Some(guide::Step::new(
                command,
                element,
                text.clone(),
                window,
                table,
            ));
            if let Some(task) = self.task.as_mut() {
                task.saw_command = true;
                task.macroable = false;
            }
            self.draw_guide(place, &text, None)?;
            self.send_task_update("paused", Some(WAITS_FOR_YOU.into()))?;
            self.set_label("Your turn", Some(&text))?;
            self.publish(EchoEvent::YourTurn);
            return Ok(());
        }
        if guide.request.kind == Kind::Point {
            self.draw_guide(place, &name, Some(guide::STAYS_MS))?;
            return self.finish_task("done", Some(name));
        }
        guide.asked = Some(place);
        guide.request.what = name.clone();
        guide.next_at = Some(Instant::now());
        let question = guide.request.question();
        if let Some(task) = self.task.as_mut() {
            task.queue.clear();
            task.text = question;
        }
        self.planner_stream = None;
        self.draw_guide(place, &name, Some(guide::STAYS_MS))
    }

    /// Puts what the thing does beside it.
    fn explain(&mut self, said: &str) -> Result<(), String> {
        let Some(guide) = self.task.as_ref().and_then(|task| task.guide.as_ref()) else {
            return Ok(());
        };
        let place = guide.asked.flatten();
        let said = match (said.trim(), guide.request.french) {
            ("", false) => "I can see it, but not what it does.",
            ("", true) => "Je le vois, mais pas à quoi il sert.",
            (said, _) => said,
        };
        let text = format!("{}: {said}", guide.request.what);
        self.draw_guide(place, &text, Some(guide::STAYS_MS))?;
        self.finish_task("done", Some(said.to_string()))
    }

    /// `ttl` is None for a step, which stays until it is done.
    fn draw_guide(
        &mut self,
        place: Option<guide::Place>,
        text: &str,
        ttl: Option<u64>,
    ) -> Result<(), String> {
        let size = self
            .frame
            .as_ref()
            .and_then(|frame| frame.width.zip(frame.height));
        let Some((width, height)) = size else {
            return Ok(());
        };
        self.clear_drawing()?;
        let frame = (i64::from(width), i64::from(height));
        let ms = ttl.unwrap_or(30_000);
        for shape in guide::drawing(place, text, frame, ms, ttl.is_none()) {
            self.send(ev::INK_DRAW, &shape)?;
        }
        Ok(())
    }

    fn clear_drawing(&mut self) -> Result<(), String> {
        let all = json!({"shape": "note_hide", "params": {"id": "all"}, "ttl_ms": 100});
        self.send(ev::INK_DRAW, &all)
    }

    /// The person did the step, or pressed Next.
    fn next_step(&mut self, settles: Duration) -> Result<(), String> {
        if self.frozen {
            return Ok(());
        }
        let Some(task) = self.task.as_mut() else {
            return Ok(());
        };
        let Some(guide) = task.guide.as_mut() else {
            return Ok(());
        };
        let Some(step) = guide.step.take() else {
            return Ok(());
        };
        guide.next_at = Some(Instant::now() + settles);
        task.history.push(format!("{} ok", step.line));
        self.clear_drawing()?;
        self.send_task_update("running", None)?;
        self.acting_label()
    }

    /// "No, the other one": plans again from here with what they said.
    fn guide_anew(&mut self, said: &str) -> Result<(), String> {
        if let Some(cancel) = self.planner_cancel.take() {
            cancel.cancel();
        }
        self.planner_stream = None;
        let Some(task) = self.task.as_mut() else {
            return Ok(());
        };
        task.text = format!("{}{CHANGED}{said}", task.text);
        task.history.push(format!("The person said: {said}"));
        task.queue.clear();
        task.waiting_frame = false;
        if let Some(guide) = task.guide.as_mut() {
            guide.step = None;
            guide.asked = None;
            guide.next_at = Some(Instant::now());
        }
        self.clear_drawing()?;
        self.send_task_update("running", None)?;
        self.acting_label()
    }

    /// Sees on the screen that the step is done, and follows what moves.
    fn check_step(&mut self) -> Result<(), String> {
        if !self.task.as_ref().is_some_and(Task::points) {
            return Ok(());
        }
        let context = self.make_context(0, &[]);
        let table = context.elements.as_ref();
        let window = self.window_in_front().unwrap_or_default();
        let guide = self.task.as_mut().and_then(|task| task.guide.as_mut());
        let Some(step) = guide.and_then(|guide| guide.step.as_mut()) else {
            return Ok(());
        };
        if step.is_done(&window, table) {
            return self.next_step(guide::SETTLES);
        }
        let Some(place) = step.moved_to(table) else {
            return Ok(());
        };
        step.place = Some(place);
        self.redraw_step()
    }

    fn redraw_step(&mut self) -> Result<(), String> {
        let guide = self.task.as_mut().and_then(|task| task.guide.as_mut());
        let Some(step) = guide.and_then(|guide| guide.step.as_mut()) else {
            return Ok(());
        };
        step.drawn = Instant::now();
        let (place, text) = (step.place, step.text.clone());
        self.draw_guide(place, &text, None)
    }

    fn poll_guide(&mut self) -> Result<(), String> {
        if self.frozen {
            return Ok(());
        }
        let Some(guide) = self.task.as_ref().and_then(|task| task.guide.as_ref()) else {
            return Ok(());
        };
        if let Some(step) = &guide.step {
            if step.since.elapsed() > guide::STEP_WAITS {
                let why = "Nothing happened for ten minutes, so I ended the walkthrough.";
                self.say(why)?;
                return self.finish_task("stopped", Some(why.into()));
            }
            if step.drawn.elapsed() > guide::REDRAW {
                return self.redraw_step();
            }
            return Ok(());
        }
        if !guide.next_at.is_some_and(|at| Instant::now() >= at) {
            return Ok(());
        }
        // The rest of a plan still fits if it names nothing on the old screen.
        let rest = self.task.as_ref().and_then(|task| task.queue.front());
        let fits = rest
            .and_then(|line| line.command.as_ref())
            .is_some_and(|command| {
                !["element", "x", "x1"]
                    .iter()
                    .any(|key| command.args.contains_key(*key))
            });
        // The model may still be ending its last answer.
        if !fits && self.planner.is_none() {
            return Ok(());
        }
        let Some(task) = self.task.as_mut() else {
            return Ok(());
        };
        if let Some(guide) = task.guide.as_mut() {
            guide.next_at = None;
        }
        if fits {
            return self.drive_queue();
        }
        task.queue.clear();
        task.turn += 1;
        // Only the model's own time counts.
        task.started = Instant::now();
        self.planner_stream = None;
        self.begin_planning()
    }

    fn draw_note(&mut self, x: f64, y: f64, text: &str) -> Result<(), String> {
        self.publish(EchoEvent::Pointing);
        self.send(
            ev::INK_DRAW,
            &json!({
                "shape": "note",
                "params": {"x": x, "y": y, "text": if text.is_empty() { "Guide" } else { text }},
                "ttl_ms": 4000
            }),
        )
    }

    fn send_error(&mut self, code: &str, message: &str) -> Result<(), String> {
        self.send(
            ev::ERROR,
            &protocol::ErrorEvent {
                code: code.to_string(),
                message: message.to_string(),
                speech_fallback: None,
            },
        )
    }

    /// False when nobody can show it.
    fn publish(&mut self, event: EchoEvent) -> bool {
        self.last_heartbeat = Instant::now();
        self.control
            .as_ref()
            .is_some_and(|control| control.handle.publish(event))
    }

    fn send(&mut self, kind: &str, data: &impl Serialize) -> Result<(), String> {
        self.event_id += 1;
        let text = protocol::encode(
            kind,
            self.session_id.as_deref(),
            self.started.elapsed().as_secs_f64(),
            self.event_id,
            data,
        );
        self.transport.send_text(text)
    }
}

impl<T: Transport> Drop for Session<T> {
    fn drop(&mut self) {
        self.publish(EchoEvent::Disconnected);
        if let Some(control) = &self.control {
            if control.registered {
                control.handle.clear();
            }
        }
    }
}

/// Echo's client also sends the title of the window in front with a shared
/// screen, but its own reader knows no such field and refuses the event. The
/// safety gate would then never hear what has the focus.
/// That title comes with it here.
fn parse_event(text: &str) -> Result<(ClientIncoming, Option<String>), String> {
    if !text.contains("\"front_") {
        return ClientIncoming::parse(text).map(|event| (event, None));
    }
    let mut value: Value = serde_json::from_str(text).map_err(|error| error.to_string())?;
    let mut front = None;
    if let Some(data) = value.get_mut("data").and_then(Value::as_object_mut) {
        front = data
            .remove("front_title")
            .and_then(|title| title.as_str().map(str::to_string));
        data.remove("front_program");
    }
    ClientIncoming::parse(&value.to_string()).map(|event| (event, front))
}

/// The same line for the screen as it is now: Echo's client forgets old
/// screens while a person reads. None when what it presses is gone.
fn again(mut line: PlannedLine, context: &PlanContext) -> Option<PlannedLine> {
    line.prepared = None;
    let command = line.command.as_ref()?;
    let Some(expected) = ElementExpectation::from_command(command) else {
        return Some(line);
    };
    let found = crate::uia::find_expected(context.elements.as_ref(), &expected.title, &expected);
    let crate::uia::UiaMatch::Unique(now) = found else {
        return None;
    };
    let before = format!("#{}", command.args.get("el")?.as_i64()?);
    let raw = command.raw.replacen(&before, &format!("#{now}"), 1);
    let mut parser = PlannerStream::new(0, context).ok()?.parser;
    line.command = parser
        .feed(&format!("{raw}\n"))
        .into_iter()
        .find_map(|parsed| match parsed {
            Parsed::Command(command) => Some(command),
            Parsed::Rejected(_) => None,
        });
    line.command.is_some().then_some(line)
}

/// The client says `handle:process:start:place`; a moved window is the same.
/// All that a person who only wants to be told gets.
fn happened(what: &str) -> String {
    let said = format!("It happened: {what}.");
    format!("done {}", freefall_lines::commands::quote(&said))
}

fn title(text: &str) -> String {
    let line = text.lines().next().unwrap_or("");
    line.chars().take(80).collect()
}

fn window_id(stamp: &str) -> Vec<&str> {
    stamp.split(':').take(2).collect()
}

/// Refuses an undo unless the window in front is the one the job left. Two
/// missing stamps mean the platform reports none at all (old tests and some
/// clients); one missing stamp means the window in front cannot be checked,
/// so an undo could land in another window.
fn undo_window_error(then: Option<&String>, now: Option<&String>) -> Option<&'static str> {
    match (then, now) {
        (Some(then), Some(now)) if window_id(then) == window_id(now) => None,
        (None, None) => None,
        (Some(_), Some(_)) => {
            Some("another window is in front now. Go back to the app window first.")
        }
        _ => Some("I cannot see which window is in front now. Go back to the app window first."),
    }
}

/// True if a plan made for the one screen still fits the other.
fn same_screen(before: &PlanContext, now: &PlanContext) -> bool {
    let window = |context: &PlanContext| {
        let stamp = context.frame_window.as_deref().unwrap_or_default();
        window_id(stamp).join(":")
    };
    let place = |c: &PlanContext| (c.frame_width, c.frame_height, c.frame_display);
    place(before) == place(now)
        && window(before) == window(now)
        && match (&before.elements, &now.elements) {
            (Some(before), Some(now)) => before.elements == now.elements,
            _ => before.frame_seq == now.frame_seq,
        }
}

/// A blinking caret is no change, and an unknown one counts as one.
fn moved(meta: &brain::FrameMeta) -> bool {
    let (Some(rect), Some(width), Some(height)) = (&meta.changed_rect, meta.width, meta.height)
    else {
        return true;
    };
    match rect[..] {
        [_, _, w, h] => w * h * 1000 > i64::from(width) * i64::from(height),
        _ => false,
    }
}

/// A screen rectangle the client explicitly reported as changed.
fn reported_change(meta: &brain::FrameMeta) -> bool {
    let (Some(rect), Some(width), Some(height)) = (&meta.changed_rect, meta.width, meta.height)
    else {
        return false;
    };
    match rect[..] {
        [_, _, w, h] => w * h * 1000 > i64::from(width) * i64::from(height),
        _ => false,
    }
}

/// Commands that change the screen, not words or overlay drawings.
fn guardable_command(command: &Command) -> bool {
    let verb = command.verb.as_str();
    !matches!(
        verb,
        "say" | "done" | "note" | "task" | "wait" | "answer" | "point_at" | "el_point"
    ) && !freefall_lines::draw::is_draw_verb(verb)
}

fn is_plain_press(command: &Command) -> bool {
    command.verb == "press"
        && !command.args.contains_key("element")
        && !command.args.contains_key("el")
}

/// The same verb on the same target, without frame or table numbers.
fn action_key(command: &Command) -> String {
    let mut key = command.verb.clone();
    if let Some(element) = command.args.get("element").and_then(Value::as_object) {
        if let Some(expected) = ElementExpectation::from_element(element) {
            key.push_str(&format!(
                " target={}:{}",
                normalize(&expected.role),
                normalize(&expected.title)
            ));
        } else {
            let rect = ["x", "y", "w", "h"]
                .iter()
                .map(|name| element.get(*name).and_then(Value::as_i64))
                .collect::<Vec<_>>();
            key.push_str(&format!(" target={rect:?}"));
        }
    }
    let mut rest = command
        .args
        .iter()
        .filter(|(name, _)| {
            !matches!(
                name.as_str(),
                "el" | "table" | "element" | "frame" | "label"
            )
        })
        .collect::<Vec<_>>();
    rest.sort_by_key(|(name, _)| *name);
    for (name, value) in rest {
        key.push_str(&format!(" {name}={value}"));
    }
    key
}

fn describe_action(command: &Command) -> String {
    if let Some(element) = command.args.get("element").and_then(Value::as_object) {
        if let Some(expected) = ElementExpectation::from_element(element) {
            let verb = match command.verb.as_str() {
                "press" | "el_press" | "click" | "el_click" | "el_focus" => "click",
                "double_click" | "el_double" => "double-click",
                "right_click" => "right-click",
                "type" | "el_type" => "type",
                "scroll" | "el_scroll" => "scroll",
                other => other,
            };
            return format!("{verb} \"{}\"", expected.title);
        }
    }
    match command.verb.as_str() {
        "press" => {
            let keys = command
                .args
                .get("keys")
                .and_then(Value::as_array)
                .map(|keys| {
                    keys.iter()
                        .filter_map(Value::as_str)
                        .collect::<Vec<_>>()
                        .join("+")
                })
                .filter(|keys| !keys.is_empty());
            if let Some(keys) = keys {
                return format!("press {keys}");
            }
            let raw = command.raw.trim();
            if raw.starts_with("press ") {
                return raw.to_string();
            }
            if let Some(key) = command.args.get("key").and_then(Value::as_str) {
                return format!("press {key}");
            }
        }
        "type" => {
            if let Some(text) = command.args.get("text").and_then(Value::as_str) {
                let text: String = text.chars().take(40).collect();
                return format!("type \"{text}\"");
            }
        }
        _ => {}
    }
    let raw = command.raw.trim();
    if raw.is_empty() {
        command.verb.clone()
    } else {
        raw.to_string()
    }
}

fn no_progress_message(tried: &[String]) -> String {
    let mut unique: Vec<&str> = Vec::new();
    for label in tried {
        if !unique.contains(&label.as_str()) {
            unique.push(label.as_str());
        }
        if unique.len() == 4 {
            break;
        }
    }
    let list = match unique.as_slice() {
        [] => String::new(),
        [one] => format!("I tried {one},"),
        [first @ .., last] => format!("I tried {} and {last},", first.join(", ")),
    };
    if list.is_empty() {
        "I tried the same step but nothing changed on the screen. I could not find a working way to do that."
            .to_string()
    } else {
        format!("{list} but nothing changed on the screen. I could not find a working way to do that.")
    }
}

fn echo_mode(mode: ClientMode) -> EchoMode {
    match mode {
        ClientMode::Guide => EchoMode::Guide,
        ClientMode::Drive => EchoMode::Drive,
        ClientMode::DryRun | ClientMode::Background => EchoMode::Other,
    }
}

fn wire_line(command: &Command) -> String {
    if command.verb == "point_at" {
        let x = command.int("x");
        let y = command.int("y");
        let label = command
            .args
            .get("label")
            .and_then(Value::as_str)
            .unwrap_or("");
        return format!("point {x} {y} {}", freefall_lines::commands::quote(label));
    }
    command.raw.clone()
}

fn command_target(command: &Command) -> Option<protocol::Target> {
    if let (Some(x), Some(y)) = (
        command.args.get("x").and_then(Value::as_f64),
        command.args.get("y").and_then(Value::as_f64),
    ) {
        return Some(protocol::Target {
            x,
            y,
            display: None,
        });
    }
    let element = command.args.get("element")?;
    let x = element.get("x")?.as_f64()?;
    let y = element.get("y")?.as_f64()?;
    let w = element.get("w")?.as_f64()?;
    let h = element.get("h")?.as_f64()?;
    Some(protocol::Target {
        x: x + w / 2.0,
        y: y + h / 2.0,
        display: None,
    })
}

fn command_element(command: &Command) -> Option<protocol::ElementRef> {
    Some(protocol::ElementRef {
        table: command.args.get("table")?.as_str()?.to_string(),
        n: u32::try_from(command.args.get("el")?.as_i64()?).ok()?,
    })
}

fn is_disconnect(error: &tungstenite::Error) -> bool {
    match error {
        tungstenite::Error::ConnectionClosed
        | tungstenite::Error::Protocol(
            tungstenite::error::ProtocolError::ResetWithoutClosingHandshake,
        ) => true,
        tungstenite::Error::Io(error) => matches!(
            error.kind(),
            std::io::ErrorKind::UnexpectedEof
                | std::io::ErrorKind::ConnectionReset
                | std::io::ErrorKind::BrokenPipe
        ),
        _ => false,
    }
}

fn is_timeout(error: &std::io::Error) -> bool {
    matches!(
        error.kind(),
        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
    )
}

fn is_socket_timeout(error: &tungstenite::Error) -> bool {
    matches!(error, tungstenite::Error::Io(error) if is_timeout(error))
}

fn session_error(error: tungstenite::Error) -> String {
    if is_socket_timeout(&error) {
        SESSION_TIMEOUT_REASON.to_string()
    } else {
        error.to_string()
    }
}

pub struct ServerTransport {
    writer: WebSocket<TcpStream>,
    socket: TcpStream,
    rx: Receiver<Result<Incoming, String>>,
    close_reason: Arc<Mutex<Option<String>>>,
}

impl ServerTransport {
    fn accept(stream: TcpStream) -> Result<Self, String> {
        Self::accept_with_timeout(stream, SESSION_SOCKET_TIMEOUT)
    }

    fn accept_with_timeout(stream: TcpStream, timeout: Duration) -> Result<Self, String> {
        stream
            .set_read_timeout(Some(timeout))
            .map_err(|error| format!("Could not set the Echo read timeout: {error}"))?;
        stream
            .set_write_timeout(Some(timeout))
            .map_err(|error| format!("Could not set the Echo write timeout: {error}"))?;
        let config = tungstenite::protocol::WebSocketConfig::default()
            .max_message_size(Some(MAX_FRAME_BYTES + media::HEADER_BYTES))
            .max_frame_size(Some(MAX_FRAME_BYTES + media::HEADER_BYTES));
        let mut writer = tungstenite::accept_hdr_with_config(
            stream,
            |request: &tungstenite::handshake::server::Request,
             response: tungstenite::handshake::server::Response|
             -> Result<
                tungstenite::handshake::server::Response,
                tungstenite::handshake::server::ErrorResponse,
            > {
                if request.headers().contains_key("origin") {
                    // Only browsers send Origin: a web page must not pose as Echo.
                    let mut response = tungstenite::handshake::server::ErrorResponse::new(Some(
                        "browsers are not allowed".to_string(),
                    ));
                    *response.status_mut() = tungstenite::http::StatusCode::FORBIDDEN;
                    Err(response)
                } else if request.uri().path() == protocol::SESSION_PATH {
                    Ok(response)
                } else {
                    let mut response = tungstenite::handshake::server::ErrorResponse::new(Some(
                        "expected /v1/session".to_string(),
                    ));
                    *response.status_mut() = tungstenite::http::StatusCode::NOT_FOUND;
                    Err(response)
                }
            },
            Some(config),
        )
        .map_err(|error| match error {
            tungstenite::HandshakeError::Failure(tungstenite::Error::Io(ref error))
                if is_timeout(error) =>
            {
                SESSION_TIMEOUT_REASON.to_string()
            }
            tungstenite::HandshakeError::Interrupted(_) => SESSION_TIMEOUT_REASON.to_string(),
            other => format!("WebSocket handshake failed: {other}"),
        })?;
        let reader_stream = writer
            .get_mut()
            .try_clone()
            .map_err(|error| error.to_string())?;
        let socket = writer
            .get_mut()
            .try_clone()
            .map_err(|error| error.to_string())?;
        let mut reader = WebSocket::from_raw_socket(reader_stream, WsRole::Server, Some(config));
        let (tx, rx) = std::sync::mpsc::sync_channel(64);
        let close_reason = Arc::new(Mutex::new(None));
        let reader_close_reason = close_reason.clone();
        std::thread::Builder::new()
            .name("echo-session-reader".into())
            .spawn(move || loop {
                match reader.read() {
                    Ok(Message::Text(text)) => {
                        if tx.send(Ok(Incoming::Text(text.to_string()))).is_err() {
                            break;
                        }
                    }
                    Ok(Message::Binary(bytes)) => {
                        if tx
                            .send(Ok(Incoming::Binary(bytes.as_ref().to_vec())))
                            .is_err()
                        {
                            break;
                        }
                    }
                    Ok(Message::Close(frame)) => {
                        if let Ok(mut reason) = reader_close_reason.lock() {
                            *reason = frame.map(|frame| frame.reason.to_string());
                        }
                        let _ = tx.send(Ok(Incoming::Closed));
                        break;
                    }
                    Ok(_) => {}
                    Err(error) if is_disconnect(&error) => {
                        let _ = tx.send(Ok(Incoming::Closed));
                        break;
                    }
                    Err(error) if is_socket_timeout(&error) => {
                        let reason = SESSION_TIMEOUT_REASON.to_string();
                        let _ = reader.close(Some(CloseFrame {
                            code: CloseCode::Normal,
                            reason: reason.clone().into(),
                        }));
                        let _ = tx.send(Err(reason));
                        break;
                    }
                    Err(error) => {
                        let _ = tx.send(Err(error.to_string()));
                        break;
                    }
                }
            })
            .map_err(|error| format!("could not start session reader: {error}"))?;
        Ok(Self {
            writer,
            socket,
            rx,
            close_reason,
        })
    }
}

impl Transport for ServerTransport {
    fn send_text(&mut self, text: String) -> Result<(), String> {
        self.writer
            .send(Message::Text(text.into()))
            .map_err(session_error)
    }

    fn send_binary(&mut self, bytes: Vec<u8>) -> Result<(), String> {
        self.writer
            .send(Message::Binary(bytes.into()))
            .map_err(session_error)
    }

    fn recv(&mut self, timeout: Duration) -> Result<Option<Incoming>, String> {
        match self.rx.recv_timeout(timeout) {
            Ok(Ok(incoming)) => Ok(Some(incoming)),
            Ok(Err(error)) => Err(error),
            Err(RecvTimeoutError::Timeout) => Ok(None),
            Err(RecvTimeoutError::Disconnected) => Ok(Some(Incoming::Closed)),
        }
    }

    fn close_reason(&self) -> Option<String> {
        self.close_reason.lock().ok()?.clone()
    }
}

impl Drop for ServerTransport {
    fn drop(&mut self) {
        let _ = self.socket.shutdown(Shutdown::Both);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use freefall_client_core::transport::mem_pair;

    #[test]
    fn the_task_map_keeps_only_recent_tasks() {
        let handle = SessionHandle::new();
        for id in 1..=100 {
            handle.update(json!({"task_id": id, "state": "done"}));
        }
        assert_eq!(handle.tasks().len(), 20);
        assert!(handle.task_status(100).is_some());
        assert!(handle.task_status(1).is_none());
    }

    #[test]
    fn timed_out_control_request_does_not_run_later() {
        let (_client, brain) = mem_pair();
        let handle = SessionHandle::new();
        let mut session = Session::with_handle(
            brain,
            Box::new(crate::LinesPlanner),
            EchoSettings::default(),
            None,
            handle.clone(),
        );
        {
            let control = session.control.as_ref().expect("control channel");
            control.handle.register(control.sender.clone()).unwrap();
        }
        let error = handle.freeze().unwrap_err();
        assert!(error.contains("did not answer in time"), "{error}");
        session.poll_control().unwrap();
        assert!(!session.frozen, "timed-out freeze ran later");
    }

    #[test]
    fn accepted_echo_sockets_have_read_and_write_timeouts() {
        use std::io::{Read, Write};
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let client = std::thread::spawn(move || {
            let mut stream = TcpStream::connect(address).unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(2)))
                .unwrap();
            write!(
                stream,
                "GET /v1/session HTTP/1.1
Host: {address}
Connection: Upgrade
Upgrade: websocket
Sec-WebSocket-Version: 13
Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==

"
            )
            .unwrap();
            let mut reply = [0u8; 256];
            let n = stream.read(&mut reply).unwrap();
            assert!(String::from_utf8_lossy(&reply[..n]).starts_with("HTTP/1.1 101"));
            let mut rest = [0u8; 1];
            let _ = stream.read(&mut rest);
        });
        let (stream, _) = listener.accept().unwrap();
        let transport = ServerTransport::accept(stream).unwrap();
        assert_eq!(
            transport.socket.read_timeout().unwrap(),
            Some(Duration::from_secs(60)),
            "the accepted Echo socket has no read timeout"
        );
        assert_eq!(
            transport.socket.write_timeout().unwrap(),
            Some(Duration::from_secs(60)),
            "the accepted Echo socket has no write timeout"
        );
        drop(transport);
        client.join().unwrap();
    }

    #[test]
    fn a_silent_handshake_times_out_with_a_plain_reason() {
        use std::io::Read;
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let client = std::thread::spawn(move || {
            let mut stream = TcpStream::connect(address).unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(2)))
                .unwrap();
            let mut byte = [0u8; 1];
            let _ = stream.read(&mut byte);
        });
        let (stream, _) = listener.accept().unwrap();
        let error = ServerTransport::accept_with_timeout(stream, Duration::from_millis(100))
            .err()
            .expect("a silent handshake must time out");
        assert!(error.contains("timed out"), "{error}");
        assert!(error.contains("stopped answering"), "{error}");
        client.join().unwrap();
    }

    #[test]
    fn a_silent_echo_client_is_closed_with_a_plain_reason() {
        use std::io::{Read, Write};
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let client = std::thread::spawn(move || {
            let mut stream = TcpStream::connect(address).unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(2)))
                .unwrap();
            write!(
                stream,
                "GET /v1/session HTTP/1.1
Host: {address}
Connection: Upgrade
Upgrade: websocket
Sec-WebSocket-Version: 13
Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==

"
            )
            .unwrap();
            let mut reply = [0u8; 256];
            let n = stream.read(&mut reply).unwrap();
            assert!(String::from_utf8_lossy(&reply[..n]).starts_with("HTTP/1.1 101"));
            let mut close = Vec::new();
            let mut chunk = [0u8; 256];
            loop {
                match stream.read(&mut chunk) {
                    Ok(0) => break,
                    Ok(n) => {
                        close.extend_from_slice(&chunk[..n]);
                        if String::from_utf8_lossy(&close).contains("timed out") {
                            break;
                        }
                    }
                    Err(_) => break,
                }
            }
            String::from_utf8_lossy(&close).into_owned()
        });
        let (stream, _) = listener.accept().unwrap();
        let mut transport =
            ServerTransport::accept_with_timeout(stream, Duration::from_millis(100)).unwrap();
        let deadline = Instant::now() + Duration::from_secs(2);
        let error = loop {
            match transport.recv(Duration::from_millis(20)) {
                Ok(None) => assert!(
                    Instant::now() < deadline,
                    "the silent Echo client did not time out"
                ),
                Ok(Some(_)) => {}
                Err(error) => break error,
            }
        };
        assert!(error.contains("timed out"), "{error}");
        assert!(error.contains("stopped answering"), "{error}");
        let close = client.join().unwrap();
        assert!(
            close.contains("timed out"),
            "the close frame did not give the plain reason: {close:?}"
        );
    }

    /// A planner reply can land after a new screenshot but before its size.
    #[test]
    fn a_half_received_frame_keeps_the_last_whole_one_and_its_elements() {
        let (_client, brain) = mem_pair();
        let planner = Box::new(crate::LinesPlanner);
        let mut session = Session::new(brain, planner, EchoSettings::default(), None);
        let frame = |seq| media::encode(MediaKind::ScreenFrame, 0.0, seq, &[1, 2, 3]);
        let meta = |seq: u32| {
            serde_json::from_value(json!({
                "seq": seq, "width": 400, "height": 300, "display": 1
            }))
            .unwrap()
        };
        session.handle_binary(&frame(1)).unwrap();
        session.handle_frame_meta(meta(1)).unwrap();
        let table = json!({
            "table": "t1", "frame_seq": 1, "frame": [400, 300],
            "elements": [{"n": 1, "role": "button", "title": "Send", "x": 10, "y": 10, "w": 40, "h": 20}]
        });
        session
            .elements
            .receive(table.as_object().unwrap())
            .unwrap();

        session.handle_binary(&frame(2)).unwrap();
        let between = session.make_context(1, &[]);
        assert_eq!(between.frame_seq, Some(1));
        assert!(between.elements.is_some());

        session.handle_frame_meta(meta(2)).unwrap();
        let after = session.make_context(1, &[]);
        assert_eq!(after.frame_seq, Some(2));
        assert_eq!(after.frame_jpeg.as_deref(), Some(&[1, 2, 3][..]));
        assert!(after.elements.is_some());
    }

    /// Echo's client adds the front window's title when the whole screen is
    /// shared, and its own reader refuses that field.
    #[test]
    fn the_state_of_a_shared_screen_is_understood() {
        let state = json!({
            "type": "client.state", "session": "s", "ts": 1.0, "id": "e1",
            "data": {
                "held": [], "pointer": {"x": 1.0, "y": 1.0},
                "ax_focus": {"role": "textfield", "title": "Search"},
                "front_title": "Notes - Notepad", "front_program": "notepad",
            },
        })
        .to_string();
        assert!(ClientIncoming::parse(&state).is_err());
        let (state, front) = parse_event(&state).unwrap();
        assert_eq!(front.as_deref(), Some("Notes - Notepad"));
        let ClientEvent::ClientState(state) = state.event else {
            panic!("another event");
        };
        assert_eq!(state.ax_focus.unwrap().role, "textfield");
    }

    /// Mid-click panic stop: the click was already sent when stop arrived. Its
    /// late result must run nothing more, yet stay recorded for undo.
    #[test]
    fn panic_stop_mid_click_keeps_the_click_for_undo_and_runs_nothing_more() {
        let (_client, brain) = mem_pair();
        let mut session = Session::new(
            brain,
            Box::new(crate::LinesPlanner),
            EchoSettings::default(),
            None,
        );
        session.mode = ClientMode::Background;
        session
            .begin_task_with(
                "click the button",
                Extra {
                    fixed: Some("click 5 5\ndone \"after\"".into()),
                    ..Extra::default()
                },
            )
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(2);
        while session.task.as_ref().is_some_and(|task| task.awaiting.is_none()) {
            assert!(Instant::now() < deadline, "the click was never sent");
            session.poll_planner().unwrap();
            std::thread::sleep(Duration::from_millis(5));
        }
        let click_id = session.task.as_ref().unwrap().awaiting.clone().unwrap();
        let click = session.task.as_ref().unwrap().running.clone().unwrap();
        assert_eq!(click.verb, "click");

        session.freeze().unwrap();
        {
            let task = session.task.as_ref().unwrap();
            assert!(task.awaiting.is_none());
            assert!(task.queue.is_empty(), "the rest of the plan is dropped");
            assert!(task.paused.is_some());
            assert_eq!(
                task.cut_off.as_ref().map(|(id, _)| id.as_str()),
                Some(click_id.as_str())
            );
        }
        // The click was already on its way: its result arrives after the stop.
        session
            .handle_results(vec![brain::CommandResult {
                cmd_id: click_id,
                ok: true,
                at: 0.0,
                error: None,
                observed: None,
            }])
            .unwrap();
        let task = session.task.as_ref().unwrap();
        assert!(
            task.done.iter().any(|command| command.verb == "click"),
            "the click that landed is kept for undo"
        );
        assert_eq!(task.done.len(), 1);
        assert!(task.cut_off.is_none());
        assert!(task.awaiting.is_none());
        assert!(task
            .history
            .iter()
            .any(|line| line.contains("cut off")));
    }

    #[test]
    fn undo_job_refuses_when_another_window_is_in_front_or_the_front_window_is_unknown() {
        let (_client, brain) = mem_pair();
        let mut session = Session::new(
            brain,
            Box::new(crate::LinesPlanner),
            EchoSettings::default(),
            None,
        );
        let then = "100:42:5:[0, 0, 800, 600]".to_string();
        session.past.push(Past {
            id: 1,
            text: "type hello".into(),
            done: Vec::new(),
            window: Some(then.clone()),
            at: Instant::now(),
        });
        session.frame = Some(Frame {
            window: Some("200:42:5:[0, 0, 800, 600]".into()),
            ..Frame::default()
        });
        let error = session.undo_job(1).unwrap_err();
        assert!(
            error.contains("another window is in front now"),
            "{error}"
        );
        assert_eq!(session.past.len(), 1, "a refused undo keeps the job action");

        session.frame = Some(Frame::default());
        let error = session.undo_job(1).unwrap_err();
        assert!(
            error.contains("cannot see which window is in front now"),
            "{error}"
        );
        assert_eq!(session.past.len(), 1);

        assert_eq!(undo_window_error(Some(&then), Some(&then)), None);
        assert_eq!(
            undo_window_error(Some(&then), Some(&"background".into())),
            Some("another window is in front now. Go back to the app window first.")
        );
        assert_eq!(
            undo_window_error(None, Some(&then)),
            Some("I cannot see which window is in front now. Go back to the app window first.")
        );
        assert_eq!(undo_window_error(None, None), None);
    }
}
