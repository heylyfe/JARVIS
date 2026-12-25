use desktop_agent::speed::{LocalState, Macro, MacroStep};
use desktop_agent::uia::{
    ElementExpectation, ScreenFingerprint, UiaCache, UiaMatch, UIA_CACHE_TTL,
};
use desktop_agent::{PlanContext, Planner, SpeedPlanner};
use freefall_client_core::fakes::FIXTURE_JPEG;
use freefall_lines::elements::parse_table;
use serde_json::json;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Instant;

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "desktop-agent-speed-integration-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct CountingPlanner(Arc<AtomicUsize>);

impl Planner for CountingPlanner {
    fn plan(&mut self, _task: &str) -> Result<String, String> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Ok("done \"model\"".into())
    }

    fn plan_with_context(&mut self, _task: &str, _context: &PlanContext) -> Result<String, String> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Ok("done \"model\"".into())
    }
}

fn table(title: &str, number: i64) -> freefall_lines::elements::ElementTable {
    let value = json!({
        "table": format!("table-{number}"),
        "frame_seq": 7,
        "frame": [1280, 800],
        "elements": [{
            "n": number,
            "role": "button",
            "title": title,
            "x": 560,
            "y": 280,
            "w": 120,
            "h": 40,
            "enabled": true
        }]
    });
    parse_table(value.as_object().unwrap()).unwrap()
}

fn make_context(title: &str, number: i64) -> PlanContext {
    PlanContext {
        frame_seq: Some(7),
        frame_width: Some(1280),
        frame_height: Some(800),
        frame_window: Some("FixtureApp".into()),
        frame_jpeg: Some(FIXTURE_JPEG.to_vec()),
        elements: Some(table(title, number)),
        turn: 1,
        ..PlanContext::default()
    }
}

fn write_macro(root: &Path, macro_value: &Macro) {
    std::fs::write(
        root.join("macros.json"),
        json!({"version": 1, "macros": [macro_value]}).to_string(),
    )
    .unwrap();
}

fn hotkey_macro(name: &str, line: &str, context: &PlanContext, confirm: bool) -> Macro {
    Macro {
        name: name.into(),
        task: "fake task".into(),
        steps: vec![MacroStep {
            line: line.into(),
            target: None,
            screen: ScreenFingerprint::capture(context),
            require_confirm: confirm,
        }],
    }
}

fn named_macro(name: &str, context: &PlanContext) -> Macro {
    let table = context.elements.as_ref().unwrap();
    let expected = ElementExpectation::from_element(table.get(1).unwrap()).unwrap();
    Macro {
        name: name.into(),
        task: "fake task".into(),
        steps: vec![MacroStep {
            line: "click @\"Inbox\"".into(),
            target: Some(expected),
            screen: ScreenFingerprint::capture(context),
            require_confirm: false,
        }],
    }
}

#[test]
fn instant_commands_never_call_the_model_planner() {
    let dir = TempDir::new();
    let calls = Arc::new(AtomicUsize::new(0));
    let mut planner = SpeedPlanner::new(
        Box::new(CountingPlanner(calls.clone())),
        LocalState::with_root(dir.0.clone()),
    );
    let context = make_context("Inbox", 1);
    let directive = planner.plan_directive("open inbox", &context).unwrap();
    assert_eq!(directive.lines, "press #1\ndone \"\"");
    assert!(!directive.allow_vision);
    assert_eq!(calls.load(Ordering::SeqCst), 0);

    assert_eq!(
        planner.plan_directive("new tab", &context).unwrap().lines,
        "press ctrl+t\ndone \"\""
    );
    assert_eq!(
        planner
            .plan_directive("show desktop", &context)
            .unwrap()
            .lines,
        "press win+d\ndone \"\""
    );
    assert_eq!(
        planner
            .plan_directive("switch to Inbox", &context)
            .unwrap()
            .lines,
        "press #1\ndone \"\""
    );
    assert!(planner
        .plan_directive("open inbox", &make_context("Something else", 1))
        .unwrap_err()
        .contains("no model call"));
    assert_eq!(calls.load(Ordering::SeqCst), 0);
}

#[test]
fn open_names_the_installed_app_and_click_forgives_a_misheard_name() {
    let dir = TempDir::new();
    let calls = Arc::new(AtomicUsize::new(0));
    let mut planner = SpeedPlanner::new(
        Box::new(CountingPlanner(calls.clone())),
        LocalState::with_root(dir.0.clone()).with_apps(|| {
            vec![
                "Tern".into(),
                "Google Chrome".into(),
                "Uninstall Tern".into(),
            ]
        }),
    );
    let context = make_context("Compose", 1);
    for (said, line) in [
        ("Open turn.", "open \"Tern\""),
        ("ouvre l'app chrome", "open \"Google Chrome\""),
        ("Lance Chrome, s'il te plaît", "open \"Google Chrome\""),
        ("switch to tern", "open \"Tern\""),
        ("open youtube", "open \"youtube\""),
        ("click compose", "press #1"),
        ("clique sur composé", "press #1"),
        ("scroll down", "scroll 640 400 0 600"),
        ("ferme l'onglet", "press ctrl+w"),
    ] {
        let directive = planner.plan_directive(said, &context).unwrap();
        assert_eq!(directive.lines, format!("{line}\ndone \"\""), "{said}");
    }
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    for said in ["open the third email", "click the blue thing"] {
        planner.plan_directive(said, &context).unwrap();
    }
    assert_eq!(calls.load(Ordering::SeqCst), 2, "the model gets the rest");
}

#[test]
fn macro_replay_succeeds_without_a_model_and_stops_on_screen_change() {
    let dir = TempDir::new();
    let context = make_context("Inbox", 1);
    write_macro(&dir.0, &named_macro("inbox", &context));
    let calls = Arc::new(AtomicUsize::new(0));
    let mut planner = SpeedPlanner::new(
        Box::new(CountingPlanner(calls.clone())),
        LocalState::with_root(dir.0.clone()),
    );
    let first = planner.plan_directive("macro:inbox", &context).unwrap();
    assert_eq!(first.lines, "press #1");
    assert!(first.defer_turn);
    assert!(!first.allow_vision);
    let mut next = context.clone();
    next.turn = 2;
    next.frame_seq = Some(8);
    assert!(planner
        .plan_directive("macro:inbox", &next)
        .unwrap()
        .lines
        .starts_with("done"));
    assert_eq!(calls.load(Ordering::SeqCst), 0);

    let mut changed = context.clone();
    changed.frame_jpeg = Some(vec![9, 9, 9]);
    assert!(planner
        .plan_directive("macro:inbox", &changed)
        .unwrap_err()
        .contains("screen differs"));
    assert_eq!(calls.load(Ordering::SeqCst), 0);
}

#[test]
fn macro_replay_rejects_a_skipped_completion_frame() {
    let dir = TempDir::new();
    let context = make_context("Inbox", 1);
    write_macro(&dir.0, &named_macro("inbox", &context));
    let calls = Arc::new(AtomicUsize::new(0));
    let mut planner = SpeedPlanner::new(
        Box::new(CountingPlanner(calls.clone())),
        LocalState::with_root(dir.0.clone()),
    );
    planner.plan_directive("macro:inbox", &context).unwrap();
    let mut skipped = context.clone();
    skipped.turn = 3;
    assert!(planner
        .plan_directive("macro:inbox", &skipped)
        .unwrap_err()
        .contains("fresh frame"));
    assert_eq!(calls.load(Ordering::SeqCst), 0);
}

#[test]
fn replay_missing_element_and_forced_confirmations_stop_the_fast_path() {
    let dir = TempDir::new();
    let original = make_context("Inbox", 1);
    let mut missing = make_context("Inbox", 1);
    missing.elements = Some(table("Different", 1));
    let mut macro_value = named_macro("missing", &missing);
    macro_value.steps[0].target = named_macro("target", &original).steps[0].target.clone();
    write_macro(&dir.0, &macro_value);
    let calls = Arc::new(AtomicUsize::new(0));
    let mut planner = SpeedPlanner::new(
        Box::new(CountingPlanner(calls.clone())),
        LocalState::with_root(dir.0.clone()),
    );
    assert!(planner
        .plan_directive("macro:missing", &missing)
        .unwrap_err()
        .contains("element is missing"));

    write_macro(
        &dir.0,
        &hotkey_macro("risky", "press alt+f4", &original, false),
    );
    let risky = planner.plan_directive("macro:risky", &original).unwrap();
    assert!(risky.force_confirm);
    assert_eq!(risky.lines, "press alt+f4");

    write_macro(
        &dir.0,
        &hotkey_macro("drive", "press ctrl+t", &original, true),
    );
    let drive = planner.plan_directive("macro:drive", &original).unwrap();
    assert!(drive.force_confirm);

    write_macro(
        &dir.0,
        &hotkey_macro("current-drive", "press ctrl+t", &original, false),
    );
    let mut drive_context = original.clone();
    drive_context.mode = Some(desktop_agent::Mode::Drive);
    let current_drive = planner
        .plan_directive("macro:current-drive", &drive_context)
        .unwrap();
    assert!(current_drive.force_confirm);
    assert_eq!(calls.load(Ordering::SeqCst), 0);
}

#[test]
fn fake_uia_cache_revalidates_and_reports_only_fake_timing() {
    let context = make_context("Inbox", 1);
    let now = Instant::now();
    let mut cache = UiaCache::with_ttl(UIA_CACHE_TTL);
    let started = Instant::now();
    assert_eq!(
        cache.resolve_at("Inbox", &context, now),
        UiaMatch::Unique(1)
    );
    let first = started.elapsed();

    let started = Instant::now();
    for _ in 0..1000 {
        assert_eq!(
            cache.resolve_at("Inbox", &context, now + UIA_CACHE_TTL),
            UiaMatch::Unique(1)
        );
    }
    let cached = started.elapsed() / 1000;
    println!("fake backend UIA timing: first={first:?}, cached_avg={cached:?}");

    let mut ambiguous = context.clone();
    let element = ambiguous.elements.as_ref().unwrap().elements[0].1.clone();
    ambiguous
        .elements
        .as_mut()
        .unwrap()
        .elements
        .push((2, element));
    assert_eq!(
        cache.resolve_at("Inbox", &ambiguous, now + UIA_CACHE_TTL),
        UiaMatch::Ambiguous
    );

    let moved = make_context("Inbox", 2);
    assert_eq!(
        cache.resolve_at("Inbox", &moved, now + UIA_CACHE_TTL),
        UiaMatch::Unique(2)
    );
    let expired = make_context("Inbox", 3);
    assert_eq!(
        cache.resolve_at("Inbox", &expired, now + UIA_CACHE_TTL + UIA_CACHE_TTL),
        UiaMatch::Unique(3)
    );
    assert_eq!(
        cache.resolve_at(
            "Inbox",
            &make_context("Different", 3),
            now + UIA_CACHE_TTL + UIA_CACHE_TTL
        ),
        UiaMatch::Missing
    );
}
