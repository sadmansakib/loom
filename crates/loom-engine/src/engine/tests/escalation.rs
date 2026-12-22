//! Stall escalation by fork (item 36) and the no-model default.

use super::*;

/// One script: a read-only tool call that never mutates the
/// workspace (item 36's stall shape — progress-less turns).
fn read_only_turn_script() -> Vec<Result<ModelEvent, ModelError>> {
    use loom_kernel::transcript::{ToolArguments, ToolCall, ToolCallId};
    let call = ToolCall {
        id: ToolCallId::try_from(format!("ro-{}", std::process::id())).unwrap(),
        name: "read_file".to_owned(),
        arguments: ToolArguments::try_from(serde_json::json!({
            "path": "Cargo.toml",
        }))
        .expect("arguments"),
    };
    vec![Ok(ModelEvent::Completed(ModelResponse::from(
        AssistantMessage::calling("", vec![call]),
    )))]
}

fn escalation_agent() -> Agent {
    Agent::new(
        Box::new(FakeProvider::scripted(vec![FakeProvider::end_turn_script(
            "the escalation model recovered",
        )])),
        Box::new(DefaultContextCompiler::default()),
        loom_kernel::tool::ToolRegistry::new(),
        AgentConfig::new(PathBuf::from("."), "test escalation"),
        "escalation-model",
    )
}

/// Item 36: a task that exhausts its turns after a loop nudge is
/// retried on a fork with the escalation model; the original
/// session keeps its stalled transcript and the fork carries the
/// recovery.
#[tokio::test]
async fn stalled_task_forks_and_escalates_on_a_second_model() {
    let base = tempfile::tempdir().expect("tempdir");
    std::fs::write(base.path().join("Cargo.toml"), "[workspace]\n").expect("fixture");
    let mut config = test_config_in(base.path());
    config.persist = true;
    config.max_turns = 14; // nudge lands at 12, exhaustion at 14
    let main_scripts: Vec<_> = std::iter::repeat_n(read_only_turn_script(), 14).collect();
    let engine = Engine::open_with(
        config,
        EngineOverrides {
            fast_paths: Some(false),
            stall_escalation: Some(("escalation-model".to_owned(), Arc::new(escalation_agent()))),
            ..replay(main_scripts)
        },
    )
    .expect("engine");

    let (sink, mut receiver) = loom_kernel::event::ChannelEventSink::new();
    let mut session = engine.new_session();
    let summary = engine
        .run_task(
            &mut session,
            "churn without changing anything",
            &sink,
            &crate::TaskControl::default(),
        )
        .await
        .expect("the escalated attempt reports success");

    // The nudge fired, the escalation notice names the fork and
    // the model, and the success came from the escalation agent.
    let kinds = drain(&mut receiver);
    assert!(
        kinds
            .iter()
            .any(|kind| matches!(kind, EventKind::LoopNudge { .. }))
    );
    // EventKind is #[non_exhaustive]; this probe only wants the escalation notice
    #[allow(clippy::wildcard_enum_match_arm)]
    let notice = kinds
        .iter()
        .find_map(|kind| match kind {
            EventKind::HarnessNotice { category, detail } if category == "escalation" => {
                Some(detail.clone())
            }
            _ => None,
        })
        .expect("escalation notice");
    assert!(notice.starts_with("stalled after nudge; forked to "));
    assert!(notice.ends_with(", retrying with escalation-model"));
    assert!(summary.turns >= 1);

    // Never-worse on the original: the caller's session keeps the
    // stalled transcript — the recovery lives on the fork.
    let last_assistant = session
        .transcript
        .iter()
        .rev()
        .find_map(|item| match item {
            loom_kernel::transcript::Item::Assistant(message) => Some(message.content.clone()),
            loom_kernel::transcript::Item::User { .. }
            | loom_kernel::transcript::Item::ToolResult(_)
            | _ => None,
        })
        .unwrap_or_default();
    assert_eq!(last_assistant, "");
}

/// Item 36's default-off contract: without an escalation model
/// wired, an exhausted task surfaces its original error — the
/// fork path never engages.
#[tokio::test]
async fn plain_exhaustion_without_nudge_does_not_escalate() {
    let base = tempfile::tempdir().expect("tempdir");
    std::fs::write(base.path().join("Cargo.toml"), "[workspace]\n").expect("fixture");
    let mut config = test_config_in(base.path());
    config.persist = true;
    config.max_turns = 3; // below the nudge threshold
    let main_scripts: Vec<_> = std::iter::repeat_n(read_only_turn_script(), 3).collect();
    let engine = Engine::open_with(
        config,
        EngineOverrides {
            fast_paths: Some(false),
            ..replay(main_scripts)
        },
    )
    .expect("engine");

    let (sink, mut receiver) = loom_kernel::event::ChannelEventSink::new();
    let mut session = engine.new_session();
    let outcome = engine
        .run_task(
            &mut session,
            "churn without changing anything",
            &sink,
            &crate::TaskControl::default(),
        )
        .await;
    // Never-worse default: the original error surfaces untouched.
    assert!(matches!(outcome, Err(TaskError::MaxTurns { .. })));
    let kinds = drain(&mut receiver);
    assert!(!kinds.iter().any(|kind| matches!(
        kind,
        EventKind::HarnessNotice { category, .. } if category == "escalation"
    )));
}

/// A committed repository holding one file, under `base/ws`.
fn git_workspace(base: &std::path::Path) -> PathBuf {
    let workspace = base.join("ws");
    std::fs::create_dir_all(&workspace).expect("workspace");
    std::fs::write(workspace.join("Cargo.toml"), "[workspace]\n").expect("fixture");
    git(&workspace, &["init", "-q"]);
    commit_all(&workspace);
    workspace
}

fn git(workspace: &std::path::Path, args: &[&str]) {
    let status = std::process::Command::new("git")
        .arg("-C")
        .arg(workspace)
        .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
        .args(["-c", "commit.gpgsign=false"])
        .args(args)
        .status()
        .expect("git runs");
    assert!(status.success(), "git {args:?}");
}

fn commit_all(workspace: &std::path::Path) {
    git(workspace, &["add", "-A"]);
    git(workspace, &["commit", "-q", "-m", "state"]);
}

/// What one stalled-then-escalated run left behind.
struct Escalated {
    outcome: Result<loom_kernel::agent::TaskSummary, TaskError>,
    notices: Vec<String>,
    workspace: PathBuf,
}

/// Runs a task that writes `kept.txt` and then `bad.txt`, stalls, and is
/// retried from `mode` with `retry` as the escalation model's one reply.
/// `before` runs on the workspace once the session's start is recorded.
async fn escalate(
    base: &std::path::Path,
    mode: EscalationWorkspace,
    retry: Vec<Result<ModelEvent, ModelError>>,
    before: impl FnOnce(&std::path::Path),
) -> Escalated {
    use loom_kernel::store::SessionStore as _;
    use loom_kernel::transcript::{ToolArguments, ToolCall, ToolCallId};
    let write = |path: &str| {
        let call = ToolCall {
            id: ToolCallId::try_from(format!("write-{path}")).unwrap(),
            name: "write_file".to_owned(),
            arguments: ToolArguments::try_from(serde_json::json!({
                "path": path,
                "content": "stalled attempt\n",
            }))
            .expect("arguments"),
        };
        vec![Ok(ModelEvent::Completed(ModelResponse::from(
            AssistantMessage::calling("", vec![call]),
        )))]
    };
    let workspace = git_workspace(base);
    let mut config = test_config_in(&workspace);
    config.db_path = base.join("loom.db");
    config.persist = true;
    config.max_turns = 15; // nudged at 14, after the two writes
    config.stall_escalation_workspace = mode;
    let mut scripts = vec![write("kept.txt"), write("bad.txt")];
    scripts.extend(std::iter::repeat_n(read_only_turn_script(), 13));
    let agent = Agent::new(
        Box::new(FakeProvider::scripted(vec![retry])),
        Box::new(DefaultContextCompiler::default()),
        loom_kernel::tool::ToolRegistry::new(),
        AgentConfig::new(PathBuf::from("."), "test escalation"),
        "escalation-model",
    );
    let engine = Engine::open_with(
        config,
        EngineOverrides {
            fast_paths: Some(false),
            stall_escalation: Some(("escalation-model".to_owned(), Arc::new(agent))),
            ..replay(scripts)
        },
    )
    .expect("engine");
    let mut session = engine.new_session();
    let store = loom_store::SqliteStore::open(base.join("loom.db")).expect("store");
    store.ensure_session(&session.id).expect("session row");
    store
        .record_start_checkpoint(&session.id, &crate::workspace::snapshot_start(&workspace))
        .expect("checkpoint");
    before(&workspace);

    let (sink, mut receiver) = loom_kernel::event::ChannelEventSink::new();
    let outcome = engine
        .run_task(
            &mut session,
            "write, then churn",
            &sink,
            &crate::TaskControl::default(),
        )
        .await;
    let notices = drain(&mut receiver)
        .into_iter()
        .filter_map(|kind| {
            if let EventKind::HarnessNotice { category, detail } = kind
                && category == "escalation"
            {
                Some(detail)
            } else {
                None
            }
        })
        .collect();
    Escalated {
        outcome,
        notices,
        workspace,
    }
}

#[tokio::test]
async fn a_retry_can_start_before_the_last_edit() {
    let base = tempfile::tempdir().expect("tempdir");
    let run = escalate(
        base.path(),
        EscalationWorkspace::BeforeLastEdit,
        FakeProvider::end_turn_script("recovered"),
        |_| {},
    )
    .await;
    run.outcome.expect("the retry succeeds");
    assert!(run.workspace.join("kept.txt").exists());
    assert!(!run.workspace.join("bad.txt").exists());
    assert!(
        run.notices[0].contains("undid the last edit"),
        "{:?}",
        run.notices
    );
}

#[tokio::test]
async fn a_retry_can_start_from_the_session_start() {
    let base = tempfile::tempdir().expect("tempdir");
    let run = escalate(
        base.path(),
        EscalationWorkspace::SessionStart,
        FakeProvider::end_turn_script("recovered"),
        |_| {},
    )
    .await;
    run.outcome.expect("the retry succeeds");
    assert!(
        !run.workspace.join("kept.txt").exists(),
        "{:?}",
        run.notices
    );
    assert!(!run.workspace.join("bad.txt").exists());
    assert!(
        run.notices[0].contains("reset to the session start"),
        "{:?}",
        run.notices
    );
}

/// Never-worse: a failed retry gives back the stalled files and the
/// original error.
#[tokio::test]
async fn a_failed_retry_puts_the_stalled_files_back() {
    for mode in [
        EscalationWorkspace::SessionStart,
        EscalationWorkspace::BeforeLastEdit,
    ] {
        let base = tempfile::tempdir().expect("tempdir");
        let error = ModelError::new(ModelErrorKind::Auth, "retry refused");
        let run = escalate(base.path(), mode, vec![Err(error)], |_| {}).await;
        assert!(matches!(run.outcome, Err(TaskError::MaxTurns { .. })));
        for file in ["kept.txt", "bad.txt"] {
            assert_eq!(
                std::fs::read_to_string(run.workspace.join(file))
                    .ok()
                    .as_deref(),
                Some("stalled attempt\n"),
                "{file} after {mode:?}: {:?}",
                run.notices
            );
        }
        assert!(
            run.notices
                .last()
                .is_some_and(|notice| notice.contains("put the stalled files back")),
            "{:?}",
            run.notices
        );
    }
}

/// Refusals keep every file and still retry.
#[tokio::test]
async fn an_unsafe_restore_retries_on_the_workspace_as_it_is() {
    type Setup = fn(&std::path::Path);
    let cases: [(EscalationWorkspace, Setup, &str); 2] = [
        (
            EscalationWorkspace::SessionStart,
            |workspace| {
                std::fs::write(workspace.join("mine.txt"), "user work").expect("write");
                commit_all(workspace);
            },
            "commits were made since the session started",
        ),
        (
            EscalationWorkspace::BeforeLastEdit,
            |workspace| {
                std::fs::write(workspace.join(".gitignore"), "bad.txt\n").expect("write");
            },
            "git ignores bad.txt",
        ),
    ];
    for (mode, setup, reason) in cases {
        let base = tempfile::tempdir().expect("tempdir");
        let run = escalate(
            base.path(),
            mode,
            FakeProvider::end_turn_script("recovered"),
            setup,
        )
        .await;
        run.outcome.expect("the retry still runs");
        assert!(run.workspace.join("kept.txt").exists());
        assert!(run.workspace.join("bad.txt").exists());
        assert!(run.notices[0].contains(reason), "{:?}", run.notices);
    }
}
