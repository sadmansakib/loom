use super::*;
use loom_kernel::event::EventKind;
use loom_kernel::id::SessionId;
use loom_kernel::model::Usage;
use loom_kernel::session::{Session, TaskRecord, TaskStatus};
use loom_kernel::transcript::Item;

fn envelope(sequence: u64, task_id: TaskId, kind: EventKind) -> EventEnvelope {
    EventEnvelope {
        schema_version: EVENT_SCHEMA_VERSION,
        timestamp_millis: None,
        sequence,
        task_id,
        kind,
    }
}

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("loom-trace-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

fn session_with_items() -> Session {
    let mut session = Session::new(SessionId::new());
    session
        .push_item(Item::User {
            text: "do it".into(),
        })
        .unwrap();
    session.push_task(TaskRecord {
        id: TaskId::new(),
        status: TaskStatus::Running,
        turns: 0,
        usage: Usage::default(),
        started_at_millis: 0,
        completed_at_millis: None,
        effort: None,
        end_reason: None,
    });
    session
}

#[test]
fn events_round_trip_and_dir_is_lazy() {
    let base = temp_dir("roundtrip");
    let task = TaskId::new();
    let mut writer = TraceWriter::new(base.clone());
    assert!(!base.exists(), "no directory before the first event");

    writer.record(&envelope(0, task, EventKind::TaskStarted));
    writer.record(&envelope(
        1,
        task,
        EventKind::TextDelta { text: "hi".into() },
    ));
    writer.record(&envelope(
        2,
        TaskId::new(),
        EventKind::TextDelta {
            text: "other task".into(),
        },
    ));

    writer.flush();
    let events_path = base.join(task.to_string()).join(EVENTS_FILE_NAME);
    let lines: Vec<_> = std::fs::read_to_string(&events_path)
        .unwrap()
        .lines()
        .map(serde_json::from_str::<EventEnvelope>)
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(lines.len(), 2);
    assert_eq!(lines[0].sequence, 0);
    assert_eq!(lines[1].sequence, 1);
    // The foreign-task envelope was refused, not merged.
    assert_eq!(writer.events_write_failures, 1);
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn finish_writes_manifest_and_transcript() {
    let base = temp_dir("finish");
    let task = TaskId::new();
    let mut writer = TraceWriter::new(base.clone());
    writer.record(&envelope(0, task, EventKind::TaskStarted));

    let session = session_with_items();
    let dir = writer
        .finish(
            &session,
            TraceMeta {
                provider: "deepseek",
                model: "deepseek-flash",
                reasoning_effort: ReasoningEffort::High,
                max_turns: 40,
                persisted: true,
            },
            Outcome::Completed,
            None,
        )
        .unwrap()
        .expect("events were recorded");

    let manifest: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(dir.join(MANIFEST_FILE_NAME)).unwrap())
            .unwrap();
    assert_eq!(manifest["loom_version"], env!("CARGO_PKG_VERSION"));
    assert_eq!(manifest["event_schema_version"], EVENT_SCHEMA_VERSION);
    assert_eq!(manifest["task_id"], task.to_string());
    assert_eq!(manifest["harness"]["model"], "deepseek-flash");
    assert_eq!(manifest["harness"]["reasoning_effort"], "high");
    assert_eq!(manifest["outcome"]["status"], "completed");
    assert_eq!(manifest["outcome"]["end_reason"], "end_turn");
    assert!(manifest["summary"].is_null(), "no summary, no block");
    assert_eq!(manifest["events_written"], 1);

    let transcript: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(dir.join(TRANSCRIPT_FILE_NAME)).unwrap())
            .unwrap();
    assert_eq!(transcript["items"][0]["item"]["kind"], "user");
    assert_eq!(transcript["items"][0]["item"]["text"], "do it");
    assert_eq!(transcript["tasks"][0]["status"], "running");
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn summary_snapshot_serializes_the_census() {
    let snapshot = SummarySnapshot {
        turns: 3,
        model_requests: 4,
        input_tokens: 1_000,
        output_tokens: 200,
        cached_input_tokens: Some(500),
        successful_tool_calls: 6,
        failed_tool_calls: 1,
        wall_time_millis: 2_500,
        events_dropped: 0,
        last_context_census: CensusSnapshot {
            system_prompt: 100,
            repo_facts: 50,
            user_items: 10,
            assistant_history: 400,
            reasoning_replay: 200,
            tool_results: 400,
            tool_specs: 40,
            total: 1_200,
        },
    };
    let body = serde_json::to_value(&snapshot).unwrap();
    assert_eq!(body["turns"], 3);
    assert_eq!(body["cached_input_tokens"], 500);
    assert_eq!(body["wall_time_millis"], 2_500);
    assert_eq!(body["last_context_census"]["total"], 1_200);
}

#[test]
fn no_events_leaves_nothing_and_returns_none() {
    let base = temp_dir("empty");
    let session = session_with_items();
    let writer = TraceWriter::new(base.clone());
    let dir = writer
        .finish(
            &session,
            TraceMeta {
                provider: "deepseek",
                model: "deepseek-flash",
                reasoning_effort: ReasoningEffort::High,
                max_turns: 40,
                persisted: false,
            },
            Outcome::Ended {
                status: "failed",
                end_reason: "model_error".into(),
            },
            None,
        )
        .unwrap();
    assert!(dir.is_none());
    assert!(!base.exists());
}
