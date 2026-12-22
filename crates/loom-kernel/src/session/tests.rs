use super::*;
use crate::model::Usage;
use crate::transcript::{ToolArguments, ToolCall, ToolCallId, ToolStatus};

fn assistant_with_calls(call_ids: &[&str]) -> AssistantMessage {
    AssistantMessage::calling(
        "working",
        call_ids
            .iter()
            .map(|id| ToolCall {
                id: ToolCallId::try_from((*id).to_string()).unwrap(),
                name: "read_file".into(),
                arguments: ToolArguments::try_from(serde_json::json!({"path": "x"})).unwrap(),
            })
            .collect(),
    )
}

fn result_for(call_id: &str) -> ToolResult {
    ToolResult::new(
        ToolCallId::try_from(call_id.to_string()).unwrap(),
        ToolStatus::Success,
        "ok",
        false,
    )
}

#[test]
fn push_item_assigns_sequential_indices() {
    let mut session = Session::new(crate::id::SessionId::new());
    let a = session
        .push_item(Item::User {
            text: "hello".into(),
        })
        .unwrap();
    let b = session
        .push_item(Item::User {
            text: "again".into(),
        })
        .unwrap();
    assert_eq!(a.as_u32(), 0);
    assert_eq!(b.as_u32(), 1);
    assert_eq!(session.next_index().as_u32(), 2);
}

#[test]
fn append_turn_writes_assistant_then_results_in_order() {
    let mut session = Session::new(crate::id::SessionId::new());
    let [assistant_at, results_at] = session
        .append_turn(
            assistant_with_calls(&["call_1", "call_2"]),
            vec![result_for("call_1"), result_for("call_2")],
        )
        .unwrap();

    assert_eq!(assistant_at.as_u32(), 0);
    assert_eq!(results_at.as_u32(), 1);
    // Assistant first, then one result per call, call order preserved.
    assert!(matches!(session.transcript[0], Item::Assistant(_)));
    assert!(matches!(session.transcript[1], Item::ToolResult(_)));
    assert!(matches!(session.transcript[2], Item::ToolResult(_)));
    let Item::ToolResult(second) = &session.transcript[2] else {
        panic!("expected tool result");
    };
    assert_eq!(second.call_id.as_str(), "call_2");
}

#[test]
fn append_turn_rejects_wrong_order_and_keeps_transcript_untouched() {
    let mut session = Session::new(crate::id::SessionId::new());
    session.push_item(Item::User { text: "hi".into() }).unwrap();
    let before = session.transcript.len();

    let err = session
        .append_turn(
            assistant_with_calls(&["call_1", "call_2"]),
            // Right ids, wrong order — must fail before any append.
            vec![result_for("call_2"), result_for("call_1")],
        )
        .unwrap_err();
    assert!(matches!(err, SessionError::ToolResultsMismatch { .. }));
    assert_eq!(session.transcript.len(), before, "atomic: nothing appended");
}

#[test]
fn append_turn_rejects_missing_and_surplus_results() {
    let mut session = Session::new(crate::id::SessionId::new());

    // Missing results, none given: the first unanswered call (c1).
    let err = session
        .append_turn(assistant_with_calls(&["call_1"]), vec![])
        .unwrap_err();
    assert!(
        matches!(&err, SessionError::ToolResultsMismatch { call_id } if call_id == "call_1"),
        "got: {err:?}"
    );

    // Missing results, some given: the *unanswered* call (c2), not
    // the correctly answered c1.
    let err = session
        .append_turn(
            assistant_with_calls(&["call_1", "call_2"]),
            vec![result_for("call_1")],
        )
        .unwrap_err();
    assert!(
        matches!(&err, SessionError::ToolResultsMismatch { call_id } if call_id == "call_2"),
        "got: {err:?}"
    );

    // Surplus result: the extra result's id (c9), not the answered c1.
    let err = session
        .append_turn(
            assistant_with_calls(&["call_1"]),
            vec![result_for("call_1"), result_for("call_9")],
        )
        .unwrap_err();
    assert!(
        matches!(&err, SessionError::ToolResultsMismatch { call_id } if call_id == "call_9"),
        "got: {err:?}"
    );

    // A no-tool-call turn (EndTurn) commits fine with no results.
    session
        .append_turn(assistant_with_calls(&[]), vec![])
        .unwrap();
    assert_eq!(session.transcript.len(), 1);
}

#[test]
fn push_item_rejects_assistant_with_tool_calls_in_every_build() {
    let mut session = Session::new(crate::id::SessionId::new());
    let err = session
        .push_item(Item::Assistant(assistant_with_calls(&["call_1"])))
        .unwrap_err();
    assert!(matches!(
        err,
        SessionError::AssistantToolCallsNeedAppendTurn
    ));
    assert_eq!(session.transcript.len(), 0, "nothing appended");
}

#[test]
fn task_record_lifecycle() {
    let mut record = TaskRecord::new(TaskId::new(), 1_000);
    assert_eq!(record.status, TaskStatus::Running);
    assert_eq!(record.usage, Usage::default());

    record.turns += 1;
    record.usage = record.usage
        + Usage {
            input_tokens: 10,
            output_tokens: 5,
            cached_input_tokens: Some(2),
            thinking_tokens: None,
            cache_creation_input_tokens: None,
            cost_usd: None,
        };
    record.finish(TerminalTaskStatus::Completed, 2_000, "end_turn".into());

    assert_eq!(record.status, TaskStatus::Completed);
    assert_eq!(record.completed_at_millis, Some(2_000));
    assert_eq!(record.end_reason.as_deref(), Some("end_turn"));

    // Terminal state is final: a second finish is ignored.
    record.finish(TerminalTaskStatus::Failed, 3_000, "oops".into());
    assert_eq!(record.status, TaskStatus::Completed);
}

#[test]
fn session_round_trips_through_serde() {
    let mut session = Session::new(crate::id::SessionId::new());
    session
        .push_item(Item::User {
            text: "build it".into(),
        })
        .unwrap();
    session
        .append_turn(
            assistant_with_calls(&["call_1"]),
            vec![result_for("call_1")],
        )
        .unwrap();
    let mut task = TaskRecord::new(TaskId::new(), 42);
    task.finish(TerminalTaskStatus::Cancelled, 99, "user_cancelled".into());
    session.push_task(task);

    let json = serde_json::to_string(&session).unwrap();
    let back: Session = serde_json::from_str(&json).unwrap();
    assert_eq!(session, back);
}

#[test]
fn task_lookup_by_id() {
    let mut session = Session::new(crate::id::SessionId::new());
    let id = TaskId::new();
    session.push_task(TaskRecord::new(id, 0));
    assert!(session.task_mut(id).is_some());
    assert!(session.task_mut(TaskId::new()).is_none());
}

#[test]
fn todo_ids_are_stable_and_sequential_across_replaces() {
    let mut todos = TodoList::default();
    assert_eq!(todos.add("first"), "1");
    assert_eq!(todos.add("second"), "2");
    todos.replace(vec!["fresh".to_owned()]);
    // Ids keep counting: the replaced list's ids are never reused.
    assert_eq!(
        todos
            .items
            .iter()
            .map(|i| i.id.as_str())
            .collect::<Vec<_>>(),
        ["3"]
    );
    assert_eq!(todos.add("another"), "4");
}

#[test]
fn todo_mark_sets_status_or_reports_unknown_id() {
    let mut todos = TodoList::default();
    todos.add("write the test");
    assert!(todos.mark("1", TodoStatus::InProgress));
    assert_eq!(todos.items[0].status, TodoStatus::InProgress);
    let revision = todos.revision;
    assert!(!todos.mark("9", TodoStatus::Done), "unknown id");
    assert_eq!(
        todos.revision, revision,
        "a failed mark must not bump the revision"
    );
    assert_eq!(todos.items[0].status, TodoStatus::InProgress);
}

#[test]
fn todo_render_is_compact_markdown_with_a_stable_header() {
    let mut todos = TodoList::default();
    assert_eq!(todos.render(), "", "an empty list projects nothing");
    todos.add("write the test");
    todos.add("fix the bug");
    todos.mark("1", TodoStatus::Done);
    todos.mark("2", TodoStatus::InProgress);
    assert_eq!(
        todos.render(),
        "## todo (kernel)\n- [x] 1: write the test\n- [~] 2: fix the bug"
    );
}

#[test]
fn todo_status_parses_its_wire_form_and_rejects_the_rest() {
    for (wire, status) in [
        ("pending", TodoStatus::Pending),
        ("in_progress", TodoStatus::InProgress),
        ("done", TodoStatus::Done),
        ("cancelled", TodoStatus::Cancelled),
    ] {
        assert_eq!(TodoStatus::parse(wire), Some(status));
    }
    assert_eq!(TodoStatus::parse("Complete"), None);
}

#[test]
fn session_todo_state_round_trips_and_defaults_for_old_files() {
    // `#[serde(default)]`: a session serialized before todo state
    // existed still deserializes, with an empty list.
    let mut session = Session::new(crate::id::SessionId::new());
    session.todos.add("plan");
    let json = serde_json::to_string(&session).unwrap();
    let back: Session = serde_json::from_str(&json).unwrap();
    assert_eq!(back.todos, session.todos);

    // The pre-todo wire shape: the same object without a `todos` key.
    let mut value = serde_json::to_value(&session).unwrap();
    value.as_object_mut().unwrap().remove("todos");
    let old: Session = serde_json::from_value(value).unwrap();
    assert_eq!(old.todos.items.len(), 0);
}
