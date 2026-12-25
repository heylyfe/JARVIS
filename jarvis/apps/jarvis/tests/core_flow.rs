mod common;

use std::{sync::Arc, time::Duration};

use common::{policy, TestDir};
use jarvis_core::{
    adapters::{
        mock::{MockMonitorPort, MockSearchPort, RecordingLauncher},
        SearchResult,
    },
    tools::ToolAdapters,
    CancelToken, CoreError, JarvisCore, RouteSource, TurnStatus, VerificationStatus,
};

fn search_result() -> SearchResult {
    SearchResult {
        id: "synthetic:report".to_string(),
        title: "Synthetic report".to_string(),
        subtitle: "Fixture".to_string(),
        path: None,
        synthetic: true,
    }
}

#[test]
fn deterministic_search_uses_typed_port_without_activation() {
    let search = MockSearchPort::new(vec![search_result()]);
    let search_calls = search.calls();
    let launcher = RecordingLauncher::default();
    let launch_calls = launcher.calls();
    let adapters = ToolAdapters::new(
        Arc::new(search),
        Arc::new(MockMonitorPort),
        Arc::new(launcher),
    );
    let mut core = JarvisCore::builder()
        .with_adapters(adapters)
        .build()
        .unwrap();
    let turn = core
        .handle_text("find report", &CancelToken::new())
        .unwrap();
    assert_eq!(turn.route, RouteSource::Deterministic);
    assert_eq!(turn.status, TurnStatus::Completed);
    assert_eq!(turn.execution.unwrap().tool, "search");
    assert_eq!(*search_calls.lock().unwrap(), vec!["report"]);
    assert!(launch_calls.lock().unwrap().is_empty());
    assert!(turn.response.contains("Synthetic"));
}

#[test]
fn french_search_and_monitor_routes_are_deterministic() {
    let adapters = ToolAdapters::new(
        Arc::new(MockSearchPort::new(vec![search_result()])),
        Arc::new(MockMonitorPort),
        Arc::new(RecordingLauncher::default()),
    );
    let mut core = JarvisCore::builder()
        .with_adapters(adapters)
        .build()
        .unwrap();
    let search = core
        .handle_text("recherche report", &CancelToken::new())
        .unwrap();
    assert_eq!(search.language, jarvis_core::Language::French);
    assert_eq!(search.route, RouteSource::Deterministic);
    let monitor = core
        .handle_text("Utilisation CPU.", &CancelToken::new())
        .unwrap();
    assert_eq!(monitor.language, jarvis_core::Language::French);
    assert_eq!(monitor.execution.unwrap().tool, "monitor");
}

#[test]
fn action_log_labels_builtin_apps() {
    let root = TestDir::new("action-app-labels");
    let file = root.write("note.txt", "contents");
    let adapters = ToolAdapters::new(
        Arc::new(MockSearchPort::new(vec![search_result()])),
        Arc::new(MockMonitorPort),
        Arc::new(RecordingLauncher::default()),
    );
    let mut core = JarvisCore::builder()
        .with_policy(policy(root.path(), false, false))
        .with_adapters(adapters)
        .build()
        .unwrap();
    core.handle_text("find report", &CancelToken::new())
        .unwrap();
    core.handle_text("monitor cpu", &CancelToken::new())
        .unwrap();
    core.handle_text(
        &format!("file info {}", file.display()),
        &CancelToken::new(),
    )
    .unwrap();

    let log = core.action_log();

    assert!(log.contains("[Search]"), "{log}");
    assert!(log.contains("[Monitor]"), "{log}");
    assert!(log.contains("[Explorer]"), "{log}");
}

#[test]
fn write_requires_confirmation_and_approval_is_consumed_once() {
    let root = TestDir::new("confirm");
    let target = root.path().join("new-folder");
    let mut core = JarvisCore::builder()
        .with_policy(policy(root.path(), true, false))
        .build()
        .unwrap();
    let pending = core
        .handle_text(
            &format!("create folder {}", target.display()),
            &CancelToken::new(),
        )
        .unwrap();
    assert_eq!(pending.status, TurnStatus::ConfirmationRequired);
    assert!(!target.exists());
    let id = pending.pending.unwrap().id().to_string();
    assert!(matches!(
        core.handle_text("help", &CancelToken::new()),
        Err(CoreError::ConfirmationPending)
    ));
    assert!(matches!(
        core.confirm("wrong", &CancelToken::new()),
        Err(CoreError::ConfirmationNotFound)
    ));
    let confirmed = core.confirm(&id, &CancelToken::new()).unwrap();
    assert_eq!(confirmed.status, TurnStatus::Completed);
    assert_eq!(
        confirmed.execution.unwrap().verification.status,
        VerificationStatus::Verified
    );
    assert!(target.is_dir());
    assert!(matches!(
        core.confirm(&id, &CancelToken::new()),
        Err(CoreError::ConfirmationNotFound)
    ));
}

#[test]
fn denied_write_never_executes() {
    let root = TestDir::new("deny");
    let target = root.path().join("new-folder");
    let mut core = JarvisCore::builder()
        .with_policy(policy(root.path(), true, false))
        .build()
        .unwrap();
    let pending = core
        .handle_text(
            &format!("create folder {}", target.display()),
            &CancelToken::new(),
        )
        .unwrap();
    let id = pending.pending.unwrap().id().to_string();
    let denied = core.deny(&id).unwrap();
    assert_eq!(denied.status, TurnStatus::Refused);
    assert!(!target.exists());
}

#[test]
fn launch_is_disabled_by_default() {
    let root = TestDir::new("launch-disabled");
    let file = root.write("file.txt", "contents");
    let launcher = RecordingLauncher::default();
    let calls = launcher.calls();
    let adapters = ToolAdapters::new(
        Arc::new(MockSearchPort::new(vec![])),
        Arc::new(MockMonitorPort),
        Arc::new(launcher),
    );
    let mut core = JarvisCore::builder()
        .with_policy(policy(root.path(), false, false))
        .with_adapters(adapters)
        .build()
        .unwrap();
    let error = core
        .handle_text(&format!("open {}", file.display()), &CancelToken::new())
        .unwrap_err();
    assert!(matches!(error, CoreError::PermissionDenied(_)));
    assert!(calls.lock().unwrap().is_empty());
}

#[test]
fn approved_launch_has_an_honest_unverified_result() {
    let root = TestDir::new("launch-approved");
    let file = root.write("file.txt", "contents");
    let launcher = RecordingLauncher::default();
    let calls = launcher.calls();
    let adapters = ToolAdapters::new(
        Arc::new(MockSearchPort::new(vec![])),
        Arc::new(MockMonitorPort),
        Arc::new(launcher),
    );
    let mut core = JarvisCore::builder()
        .with_policy(policy(root.path(), false, true))
        .with_adapters(adapters)
        .build()
        .unwrap();
    let pending = core
        .handle_text(&format!("open {}", file.display()), &CancelToken::new())
        .unwrap();
    let id = pending.pending.unwrap().id().to_string();
    let confirmed = core.confirm(&id, &CancelToken::new()).unwrap();
    let execution = confirmed.execution.unwrap();
    assert_eq!(execution.verification.status, VerificationStatus::Unverified);
    assert!(confirmed.response.contains("Verification incomplete"));
    assert_eq!(calls.lock().unwrap().len(), 1);
}

#[test]
fn shell_and_destructive_requests_are_refused() {
    let mut core = JarvisCore::builder().build().unwrap();
    for input in ["run calc", "execute something", "delete C:\\tmp\\file"] {
        let turn = core.handle_text(input, &CancelToken::new()).unwrap();
        assert_eq!(turn.status, TurnStatus::Refused);
        assert_eq!(turn.route, RouteSource::Safety);
        assert!(turn.execution.is_none());
    }
}

#[test]
fn unavailable_search_is_visible() {
    let mut core = JarvisCore::builder().build().unwrap();
    assert!(matches!(
        core.handle_text("find report", &CancelToken::new()),
        Err(CoreError::ToolUnavailable(_))
    ));
}

#[test]
fn general_input_without_a_model_is_a_no_action() {
    let mut core = JarvisCore::builder().build().unwrap();
    let turn = core
        .handle_text("something unstructured", &CancelToken::new())
        .unwrap();
    assert_eq!(turn.status, TurnStatus::NoAction);
    assert!(turn.execution.is_none());
}

#[test]
fn cancelled_input_never_reaches_a_tool() {
    let root = TestDir::new("cancelled");
    let file = root.write("file.txt", "contents");
    let mut core = JarvisCore::builder()
        .with_policy(policy(root.path(), false, false))
        .build()
        .unwrap();
    let cancel = CancelToken::new();
    cancel.cancel();
    assert!(matches!(
        core.handle_text(&format!("file info {}", file.display()), &cancel),
        Err(CoreError::Cancelled)
    ));
}

#[test]
fn expired_confirmation_is_not_executed() {
    let root = TestDir::new("expired");
    let target = root.path().join("new-folder");
    let mut core = JarvisCore::builder()
        .with_policy(policy(root.path(), true, false))
        .with_confirmation_timeout(Duration::ZERO)
        .build()
        .unwrap();
    let pending = core
        .handle_text(
            &format!("create folder {}", target.display()),
            &CancelToken::new(),
        )
        .unwrap();
    let id = pending.pending.unwrap().id().to_string();
    assert!(matches!(
        core.confirm(&id, &CancelToken::new()),
        Err(CoreError::ConfirmationExpired)
    ));
    assert!(!target.exists());
}

#[test]
fn approval_revalidates_current_policy() {
    let root = TestDir::new("revalidate");
    let target = root.path().join("new-folder");
    let mut core = JarvisCore::builder()
        .with_policy(policy(root.path(), true, false))
        .build()
        .unwrap();
    let pending = core
        .handle_text(
            &format!("create folder {}", target.display()),
            &CancelToken::new(),
        )
        .unwrap();
    let id = pending.pending.unwrap().id().to_string();
    core.tools_mut().policy_mut().set_write_enabled(false);
    assert!(matches!(
        core.confirm(&id, &CancelToken::new()),
        Err(CoreError::PermissionDenied(_))
    ));
    assert!(!target.exists());
    assert!(core.status().pending_confirmation.is_none());
}
