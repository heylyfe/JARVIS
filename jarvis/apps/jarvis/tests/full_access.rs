mod common;

use std::{
    fs,
    path::PathBuf,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
};

use common::{model_spec, policy, TestDir};
use jarvis_core::{
    adapters::mock::{MockMonitorPort, MockSearchPort, RecordingLauncher},
    model::mock::ScriptedProvider,
    tool::{
        ActionClass, ActionRequest, ActionRisk, ConfirmationRequirement, PermissionLevel,
        ToolContext,
    },
    voice::TranscriptionResult,
    ActionJournal, ActionLogKind, CancelToken, CoreError, FullAccessSettings, JarvisBuilder,
    JarvisCore, Language, ModelRole, Tool, ToolDefinition, ToolResult, TurnStatus, Verification,
    FULL_ACCESS_DISCLAIMER,
};
use serde_json::{json, Value};

struct Fixture {
    directory: TestDir,
    root: PathBuf,
    settings: PathBuf,
    log: PathBuf,
}

impl Fixture {
    fn new(label: &str) -> Self {
        let directory = TestDir::new(label);
        let root = directory.path().join("user-files");
        fs::create_dir(&root).unwrap();
        let settings = directory.path().join("full-access-settings.json");
        let log = directory.path().join("full-access-actions.jsonl");
        Self {
            directory,
            root,
            settings,
            log,
        }
    }

    fn builder(&self) -> JarvisBuilder {
        JarvisCore::builder()
            .with_policy(policy(&self.root, true, true))
            .with_full_access_settings(FullAccessSettings::open(&self.settings).unwrap())
            .with_action_journal(ActionJournal::open(&self.log).unwrap())
    }

    fn core(&self) -> JarvisCore {
        self.builder().build().unwrap()
    }
}

fn enable(core: &mut JarvisCore) {
    let prompt = core.request_full_access(&CancelToken::new()).unwrap();
    assert_eq!(prompt.status, TurnStatus::ConfirmationRequired);
    assert!(prompt.response.contains(FULL_ACCESS_DISCLAIMER));
    assert!(!core.full_access_enabled());
    let accepted = core
        .handle_text("I understand", &CancelToken::new())
        .unwrap();
    assert_eq!(accepted.status, TurnStatus::Completed);
    assert!(core.full_access_enabled());
}

fn create_folder(core: &mut JarvisCore, path: &std::path::Path) -> jarvis_core::TurnResult {
    core.handle_text(
        &format!("create folder {}", path.display()),
        &CancelToken::new(),
    )
    .unwrap()
}

struct RiskTool {
    name: String,
    risk: ActionRisk,
    executions: Arc<AtomicUsize>,
}

impl RiskTool {
    fn new(name: &str, risk: ActionRisk) -> (Self, Arc<AtomicUsize>) {
        let executions = Arc::new(AtomicUsize::new(0));
        (
            Self {
                name: name.to_string(),
                risk,
                executions: Arc::clone(&executions),
            },
            executions,
        )
    }
}

impl Tool for RiskTool {
    fn definition(&self) -> ToolDefinition {
        ToolDefinition {
            name: self.name.clone(),
            description: "Full Access risk fixture".to_string(),
            permission: PermissionLevel::Read,
            confirmation: ConfirmationRequirement::Never,
            action: ActionClass::ReadOnly,
            parameters: json!({"type": "object", "additionalProperties": false}),
        }
    }

    fn risk(&self) -> ActionRisk {
        self.risk
    }

    fn validate_arguments(&self, arguments: &Value) -> jarvis_core::Result<()> {
        if arguments
            .as_object()
            .is_some_and(|object| object.is_empty())
        {
            Ok(())
        } else {
            Err(CoreError::InvalidArguments(
                "Expected no arguments".to_string(),
            ))
        }
    }

    fn describe_call(&self, _arguments: &Value) -> jarvis_core::Result<String> {
        Ok(format!("Run {}", self.name.replace('_', " ")))
    }

    fn execute(
        &self,
        _arguments: &Value,
        _context: &ToolContext<'_>,
    ) -> jarvis_core::Result<ToolResult> {
        self.executions.fetch_add(1, Ordering::SeqCst);
        Ok(ToolResult {
            summary: format!("Executed {}", self.name.replace('_', " ")),
            data: Value::Null,
            synthetic: true,
        })
    }

    fn verify(
        &self,
        _arguments: &Value,
        _result: &ToolResult,
        _context: &ToolContext<'_>,
    ) -> jarvis_core::Result<Verification> {
        Ok(Verification::verified("fixture verified"))
    }
}

fn core_with_risk_tool(fixture: &Fixture, tool: RiskTool) -> JarvisCore {
    let name = tool.name.clone();
    let response = format!("{{\"type\":\"tool_call\",\"tool\":\"{name}\",\"arguments\":{{}}}}");
    let (provider, _) = ScriptedProvider::repeating(response);
    let mut builder = fixture.builder();
    builder
        .register_model(
            model_spec("scripted", ModelRole::Core, 1024),
            Box::new(provider),
        )
        .unwrap();
    builder.set_core_model("scripted").unwrap();
    let mut core = builder.build().unwrap();
    core.tools_mut().register(Box::new(tool)).unwrap();
    core.tools_mut().policy_mut().allow_tool(name);
    core
}

#[test]
fn off_by_default_and_exact_disclaimer_acceptance_are_required() {
    let mut unconfigured = JarvisCore::builder().build().unwrap();
    assert!(!unconfigured.full_access_enabled());
    assert!(matches!(
        unconfigured.handle_text("I understand", &CancelToken::new()),
        Err(CoreError::FullAccessAcceptanceRequired)
    ));
    assert!(matches!(
        unconfigured.request_full_access(&CancelToken::new()),
        Err(CoreError::PermissionDenied(_))
    ));

    let fixture = Fixture::new("full-access-default-off");
    let mut core = fixture.core();
    let cancelled = CancelToken::new();
    cancelled.cancel();
    assert!(matches!(
        core.handle_text("turn on full access", &cancelled),
        Err(CoreError::Cancelled)
    ));
    let target = fixture.root.join("safe-folder");
    assert!(!core.full_access_enabled());
    assert_eq!(
        core.tool_availability()
            .iter()
            .find(|tool| tool.definition.name == "create_folder")
            .unwrap()
            .definition
            .confirmation,
        ConfirmationRequirement::Always
    );
    let pending = create_folder(&mut core, &target);
    assert_eq!(pending.status, TurnStatus::ConfirmationRequired);
    assert!(!target.exists());
    core.deny(pending.pending.unwrap().id()).unwrap();

    let ordinary = core
        .handle_text("turn on full access", &CancelToken::new())
        .unwrap();
    assert_ne!(ordinary.status, TurnStatus::ConfirmationRequired);
    assert!(matches!(
        core.handle_text("I understand", &CancelToken::new()),
        Err(CoreError::FullAccessAcceptanceRequired)
    ));
    let spoken_request = TranscriptionResult {
        session_id: 1,
        segment_id: 1,
        text: "turn on full access".to_string(),
        language: Language::English,
        language_confidence: Some(0.99),
        is_final: true,
        start_ms: 0,
        end_ms: 100,
    };
    let spoken = core
        .handle_transcription(&spoken_request, &CancelToken::new())
        .unwrap();
    assert_ne!(spoken.status, TurnStatus::ConfirmationRequired);
    assert!(!core.full_access_enabled());

    let prompt = core.request_full_access(&CancelToken::new()).unwrap();
    assert_eq!(prompt.status, TurnStatus::ConfirmationRequired);
    assert!(prompt.response.contains(FULL_ACCESS_DISCLAIMER));
    assert!(!core.full_access_enabled());
    let spoken_acceptance = TranscriptionResult {
        session_id: 1,
        segment_id: 2,
        text: "I understand".to_string(),
        language: Language::English,
        language_confidence: Some(0.99),
        is_final: true,
        start_ms: 0,
        end_ms: 100,
    };
    assert!(matches!(
        core.handle_transcription(&spoken_acceptance, &CancelToken::new()),
        Err(CoreError::InvalidInput(_))
    ));
    assert!(!core.full_access_enabled());
    let cancelled = CancelToken::new();
    cancelled.cancel();
    assert!(matches!(
        core.handle_text("I understand", &cancelled),
        Err(CoreError::Cancelled)
    ));
    assert!(!core.full_access_enabled());
    assert!(matches!(
        core.handle_text("i understand", &CancelToken::new()),
        Err(CoreError::InvalidInput(_))
    ));
    assert!(!core.full_access_enabled());
    core.handle_text("I understand", &CancelToken::new())
        .unwrap();
    assert!(core.full_access_enabled());
}

#[test]
fn acceptance_is_persisted_and_changed_text_requires_acceptance_again() {
    let fixture = Fixture::new("full-access-persistence");
    let mut core = fixture.core();
    enable(&mut core);
    let acceptance = core.full_access_settings().acceptance().unwrap().clone();
    assert_eq!(acceptance.accepted_date_utc.len(), 10);
    assert!(fixture.settings.exists());

    let reopened = FullAccessSettings::open(&fixture.settings).unwrap();
    assert_eq!(reopened.acceptance(), Some(&acceptance));
    assert!(!reopened.is_enabled());
    assert!(!reopened.disclaimer().changed);
    let mut restarted = fixture.builder().build().unwrap();
    assert!(!restarted.full_access_enabled());
    assert_eq!(
        restarted
            .request_full_access(&CancelToken::new())
            .unwrap()
            .status,
        TurnStatus::ConfirmationRequired
    );

    let changed_text = format!("{FULL_ACCESS_DISCLAIMER} Additional warning.");
    let changed =
        FullAccessSettings::open_with_disclaimer(&fixture.settings, &changed_text).unwrap();
    assert!(!changed.is_enabled());
    assert!(changed.disclaimer().changed);
    assert_ne!(changed.disclaimer().version, acceptance.disclaimer_version);
    let mut changed_core = JarvisCore::builder()
        .with_full_access_settings(changed)
        .with_action_journal(ActionJournal::open(&fixture.log).unwrap())
        .build()
        .unwrap();
    let prompt = changed_core
        .request_full_access(&CancelToken::new())
        .unwrap();
    assert!(prompt.response.contains("Additional warning"));
    assert!(prompt.response.contains("changed since"));
    assert!(!changed_core.full_access_enabled());
    changed_core
        .handle_text("I understand", &CancelToken::new())
        .unwrap();
    assert!(changed_core.full_access_enabled());
    assert_ne!(
        changed_core
            .full_access_settings()
            .acceptance()
            .unwrap()
            .disclaimer_version,
        acceptance.disclaimer_version
    );
}

#[test]
fn safe_mode_audit_actions_remain_visible_after_a_full_access_restart() {
    let fixture = Fixture::new("full-access-restart-action-log");
    let mut core = fixture.core();
    enable(&mut core);
    assert!(core.action_log().contains("Full Access enabled"));

    let mut restarted = fixture.builder().build().unwrap();
    assert!(!restarted.full_access_enabled());
    assert!(restarted.action_log().contains("Full Access enabled"));
    let target = fixture.root.join("safe-after-restart");
    let pending = create_folder(&mut restarted, &target);
    assert_eq!(pending.status, TurnStatus::ConfirmationRequired);
    restarted.deny(pending.pending.unwrap().id()).unwrap();
    let log = restarted.action_log();
    assert!(log.contains("declined"));
    assert!(!target.exists());
}

#[test]
fn routine_file_and_launch_actions_skip_confirmation_only_in_full_access() {
    let fixture = Fixture::new("full-access-routine");
    let launcher = RecordingLauncher::default();
    let calls = launcher.calls();
    let adapters = jarvis_core::tools::ToolAdapters::new(
        Arc::new(MockSearchPort::new(vec![])),
        Arc::new(MockMonitorPort),
        Arc::new(launcher),
    );
    let mut core = fixture.builder().with_adapters(adapters).build().unwrap();
    enable(&mut core);
    assert_eq!(
        core.tool_availability()
            .iter()
            .find(|tool| tool.definition.name == "create_folder")
            .unwrap()
            .definition
            .confirmation,
        ConfirmationRequirement::Never
    );

    let folder = fixture.root.join("created-without-prompt");
    let created = create_folder(&mut core, &folder);
    assert_eq!(created.status, TurnStatus::Completed);
    assert!(created.pending.is_none());
    assert!(folder.is_dir());
    assert!(created.execution.unwrap().undo.is_some());

    let file = fixture
        .directory
        .write("user-files/program.txt", "local fixture");
    let opened = core
        .handle_text(&format!("open {}", file.display()), &CancelToken::new())
        .unwrap();
    assert_eq!(opened.status, TurnStatus::Completed);
    assert!(opened.pending.is_none());
    assert_eq!(calls.lock().unwrap().len(), 1);
}

#[test]
fn every_protected_risk_requires_separate_confirmation_every_time() {
    let risks = [
        ActionRisk::WindowsDefender,
        ActionRisk::WindowsUpdates,
        ActionRisk::SecureBoot,
        ActionRisk::Tpm,
        ActionRisk::Drivers,
        ActionRisk::Store,
        ActionRisk::Xbox,
        ActionRisk::AntiCheat,
        ActionRisk::DeleteOutsideUser,
        ActionRisk::Privileged,
        ActionRisk::Firewall,
    ];
    for (index, risk) in risks.into_iter().enumerate() {
        let fixture = Fixture::new(&format!("full-access-risk-{index}"));
        let (tool, executions) = RiskTool::new("protected_fixture", risk);
        let mut core = core_with_risk_tool(&fixture, tool);
        enable(&mut core);
        assert_eq!(
            core.tool_availability()
                .iter()
                .find(|tool| tool.definition.name == "protected_fixture")
                .unwrap()
                .definition
                .confirmation,
            ConfirmationRequirement::Always
        );

        let pending = core
            .handle_text("please advise", &CancelToken::new())
            .unwrap();
        assert_eq!(pending.status, TurnStatus::ConfirmationRequired);
        assert!(pending
            .response
            .contains(risk.reason().expect("protected reason")));
        assert_eq!(executions.load(Ordering::SeqCst), 0);
        assert!(core.action_log().contains("Separate explicit confirmation"));
        let id = pending.pending.unwrap().id().to_string();
        core.confirm(&id, &CancelToken::new()).unwrap();
        assert_eq!(executions.load(Ordering::SeqCst), 1);

        let pending = core
            .handle_text("please advise", &CancelToken::new())
            .unwrap();
        assert_eq!(pending.status, TurnStatus::ConfirmationRequired);
        assert_eq!(executions.load(Ordering::SeqCst), 1);
        core.deny(pending.pending.unwrap().id()).unwrap();
        assert_eq!(executions.load(Ordering::SeqCst), 1);
    }
}

#[test]
fn full_access_reuses_daily_pending_action_yes_no_flow() {
    let fixture = Fixture::new("full-access-daily-confirm-flow");
    let (tool, executions) = RiskTool::new("protected_fixture", ActionRisk::Firewall);
    let mut core = core_with_risk_tool(&fixture, tool);
    enable(&mut core);

    let pending = core
        .handle_text("please advise", &CancelToken::new())
        .unwrap();
    assert_eq!(pending.status, TurnStatus::ConfirmationRequired);
    let status = core.status();
    let action = status.pending_confirmation.as_ref().unwrap();
    assert!(matches!(action.action(), ActionRequest::Tool(_)));
    assert_eq!(action.risk(), ActionRisk::Firewall);

    let approved = core.handle_text("yes", &CancelToken::new()).unwrap();
    assert_eq!(approved.status, TurnStatus::Completed);
    assert_eq!(executions.load(Ordering::SeqCst), 1);

    let pending = core
        .handle_text("please advise", &CancelToken::new())
        .unwrap();
    assert_eq!(pending.status, TurnStatus::ConfirmationRequired);
    let denied = core.handle_text("no", &CancelToken::new()).unwrap();
    assert_eq!(denied.status, TurnStatus::Refused);
    assert_eq!(executions.load(Ordering::SeqCst), 1);
}

#[test]
fn setting_and_outside_deletion_classifiers_fail_closed() {
    for (key, expected) in [
        ("windows.defender.real_time", ActionRisk::WindowsDefender),
        ("windows.update.automatic", ActionRisk::WindowsUpdates),
        ("windows.secure_boot.state", ActionRisk::SecureBoot),
        ("windows.tpm.clear", ActionRisk::Tpm),
        ("drivers.display", ActionRisk::Drivers),
        ("store.installs", ActionRisk::Store),
        ("xbox.game", ActionRisk::Xbox),
        ("game.anti-cheat", ActionRisk::AntiCheat),
        ("network.firewall.enable", ActionRisk::Firewall),
        ("admin.elevate", ActionRisk::Privileged),
    ] {
        assert_eq!(ActionRisk::for_setting(key), expected, "{key}");
    }
    assert_eq!(ActionRisk::for_setting("theme.color"), ActionRisk::Routine);

    let fixture = Fixture::new("full-access-delete-classifier");
    let outside = TestDir::new("full-access-outside");
    assert_eq!(
        jarvis_core::deletion_risk(&fixture.root, std::slice::from_ref(&fixture.root)),
        ActionRisk::Routine
    );
    assert_eq!(
        jarvis_core::deletion_risk(outside.path(), std::slice::from_ref(&fixture.root)),
        ActionRisk::DeleteOutsideUser
    );
    assert_eq!(
        jarvis_core::deletion_risk(
            &fixture.root.join("missing"),
            std::slice::from_ref(&fixture.root)
        ),
        ActionRisk::DeleteOutsideUser
    );
}

#[test]
fn actions_are_written_to_the_full_disk_log_and_last_twenty_view() {
    let fixture = Fixture::new("full-access-log");
    let mut core = fixture.core();
    enable(&mut core);
    let folder = fixture.root.join("logged-folder");
    create_folder(&mut core, &folder);

    let disk = fs::read_to_string(&fixture.log).unwrap();
    assert!(disk.contains("Full Access enabled"));
    assert!(disk.contains("Created folder"));
    assert!(disk.contains("\"app\":\"Explorer\""));
    assert_eq!(disk.lines().count(), 2);
    let recent = core.action_log();
    assert!(recent.contains("[Explorer] Created folder"));
    assert!(recent.contains("[undo available]"));
    assert_eq!(core.action_journal().recent().len(), 2);
}

#[test]
fn undo_last_action_removes_only_the_created_empty_folder() {
    let fixture = Fixture::new("full-access-undo");
    let mut core = fixture.core();
    enable(&mut core);
    let folder = fixture.root.join("undo-folder");
    create_folder(&mut core, &folder);
    assert!(folder.is_dir());

    let undone = core
        .handle_text("undo last action", &CancelToken::new())
        .unwrap();
    assert_eq!(undone.status, TurnStatus::Completed);
    assert!(!folder.exists());
    assert_eq!(
        core.action_journal().last().unwrap().kind,
        ActionLogKind::Undo
    );
    assert_eq!(core.action_journal().last().unwrap().app, "Explorer");
    assert!(core.action_log().contains("[Explorer] Undid action"));
    let again = core
        .handle_text("undo last action", &CancelToken::new())
        .unwrap();
    assert_eq!(again.status, TurnStatus::NoAction);

    let nonempty = fixture.root.join("nonempty-folder");
    create_folder(&mut core, &nonempty);
    let protected = nonempty.join("keep.txt");
    fs::write(&protected, "do not delete").unwrap();
    assert!(matches!(
        core.handle_text("undo last action", &CancelToken::new()),
        Err(CoreError::PermissionDenied(_))
    ));
    assert!(protected.exists());
    assert!(core.full_access_enabled());
}

#[test]
fn typed_and_spoken_stop_turn_off_immediately_and_cancel_pending_actions() {
    let typed = Fixture::new("full-access-typed-stop");
    let (tool, _) = RiskTool::new("protected_fixture", ActionRisk::Firewall);
    let mut core = core_with_risk_tool(&typed, tool);
    enable(&mut core);
    let pending = core
        .handle_text("please advise", &CancelToken::new())
        .unwrap();
    assert_eq!(pending.status, TurnStatus::ConfirmationRequired);
    let cancelled = CancelToken::new();
    cancelled.cancel();
    let stopped = core.handle_text("stop full access", &cancelled).unwrap();
    assert_eq!(stopped.status, TurnStatus::Completed);
    assert!(!core.full_access_enabled());
    assert!(core.status().pending_confirmation.is_none());
    assert!(core
        .action_journal()
        .last()
        .unwrap()
        .summary
        .contains("Full Access turned off"));
    let target = typed.root.join("safe-after-stop");
    assert_eq!(
        create_folder(&mut core, &target).status,
        TurnStatus::ConfirmationRequired
    );
    assert!(!target.exists());

    let spoken = Fixture::new("full-access-spoken-stop");
    let mut core = spoken.core();
    enable(&mut core);
    let transcript = TranscriptionResult {
        session_id: 1,
        segment_id: 2,
        text: "stop full access".to_string(),
        language: Language::English,
        language_confidence: Some(0.99),
        is_final: true,
        start_ms: 0,
        end_ms: 100,
    };
    core.handle_transcription(&transcript, &CancelToken::new())
        .unwrap();
    assert!(!core.full_access_enabled());
}

#[test]
fn log_failure_turns_full_access_off_and_reports_uncertain_side_effects() {
    let fixture = Fixture::new("full-access-log-failure");
    let mut core = fixture.core();
    enable(&mut core);
    fs::remove_file(&fixture.log).unwrap();
    fs::create_dir(&fixture.log).unwrap();
    let target = fixture.root.join("uncertain-folder");
    let error = core
        .handle_text(
            &format!("create folder {}", target.display()),
            &CancelToken::new(),
        )
        .unwrap_err();
    assert!(error.to_string().contains("action log"));
    assert!(error.to_string().contains("uncertain"));
    assert!(!core.full_access_enabled());
    assert!(target.is_dir());
}
