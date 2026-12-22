use super::FailureKind;
use loom_core::kernel::event::EVENT_SCHEMA_VERSION;
use loom_core::kernel::model::{ModelErrorKind, ModelResponse, StopReason, Usage};
use loom_core::kernel::session::{TaskRecord, TaskStatus};
use loom_core::kernel::transcript::{AssistantMessage, Item, ReasoningTrace};
use loom_core::{EventEnvelope, EventKind, Session, SessionId, TaskId};

use super::{ExecutionTurn, RECENT_EVENT_LIMIT, Reducer, RetryRecord, ToolStatus};

fn event(sequence: u64, task_id: TaskId, kind: EventKind) -> EventEnvelope {
    EventEnvelope {
        schema_version: EVENT_SCHEMA_VERSION,
        timestamp_millis: None,
        sequence,
        task_id,
        kind,
    }
}

fn response(text: &str) -> ModelResponse {
    ModelResponse::from(AssistantMessage {
        content: text.into(),
        reasoning: Some(ReasoningTrace {
            text: "authoritative reasoning".into(),
            provider_data: None,
        }),
        tool_calls: Vec::new(),
        stop_reason: StopReason::EndTurn,
    })
}

#[test]
fn retry_discards_deltas_and_records_attempt_history() {
    let task_id = TaskId::new();
    let mut reducer = Reducer::default();
    reducer.reduce(
        &event(0, task_id, EventKind::ModelRequestStarted { attempt: 1 }),
        10,
    );
    reducer.reduce(
        &event(
            1,
            task_id,
            EventKind::TextDelta {
                text: "partial".into(),
            },
        ),
        11,
    );
    reducer.reduce(
        &event(
            2,
            task_id,
            EventKind::ReasoningDelta {
                text: "private partial".into(),
            },
        ),
        12,
    );
    reducer.reduce(
        &event(
            3,
            task_id,
            EventKind::ModelRetry {
                attempt: 1,
                kind: loom_core::kernel::model::ModelErrorKind::Transport,
                delay_ms: 250,
                response_started: true,
                http_status: None,
                policy: None,
                idle_timeout_ms: None,
            },
        ),
        13,
    );

    assert!(!reducer.has_provisional_output());
    assert_eq!(reducer.provisional.text, "");
    assert_eq!(
        reducer.retries,
        [RetryRecord {
            attempt: 1,
            kind: "transport".into(),
            delay_ms: 250,
            response_started: true,
            http_status: None,
            turn: None,
            discarded_reasoning_tokens: 5,
            discarded_text_tokens: 2,
        }]
    );
}

#[test]
fn a_completed_retry_clears_the_backoff_and_attempt_history() {
    let task_id = TaskId::new();
    let mut reducer = Reducer::default();
    for (sequence, kind, timestamp) in [
        (0, EventKind::TaskStarted, 1),
        (1, EventKind::TurnStarted { turn: 1 }, 2),
        (2, EventKind::ModelRequestStarted { attempt: 1 }, 3),
        (
            3,
            EventKind::ModelRetry {
                attempt: 1,
                kind: ModelErrorKind::Transport,
                delay_ms: 5_000,
                response_started: false,
                http_status: None,
                policy: None,
                idle_timeout_ms: None,
            },
            4,
        ),
    ] {
        reducer.reduce(&event(sequence, task_id, kind), timestamp);
    }
    assert!(reducer.is_retrying());

    reducer.reduce(
        &event(
            4,
            task_id,
            EventKind::ModelCompleted {
                response: response("recovered"),
            },
        ),
        5,
    );

    assert!(!reducer.is_retrying());
    assert!(reducer.retry_wait.is_none());
    assert_eq!(reducer.retries.len(), 0);
    assert!(reducer.failure.is_none());
}

#[test]
fn completed_response_is_authoritative_over_streamed_deltas() {
    let task_id = TaskId::new();
    let mut reducer = Reducer::default();
    reducer.reduce(
        &event(0, task_id, EventKind::ModelRequestStarted { attempt: 1 }),
        0,
    );
    reducer.reduce(
        &event(
            1,
            task_id,
            EventKind::TextDelta {
                text: "not final".into(),
            },
        ),
        1,
    );
    reducer.reduce(
        &event(
            2,
            task_id,
            EventKind::ModelCompleted {
                response: response("final answer"),
            },
        ),
        2,
    );

    assert!(!reducer.has_provisional_output());
    assert_eq!(reducer.committed_transcript.len(), 1);
    assert!(matches!(
        &reducer.committed_transcript[0],
        Item::Assistant(message) if message.content == "final answer"
    ));
}

#[test]
fn deltas_never_touch_a_committed_turn() {
    let task_id = TaskId::new();
    let mut reducer = Reducer::default();
    reducer.begin_task("summarize the sink");
    reducer.reduce(&event(0, task_id, EventKind::TaskStarted), 0);
    reducer.reduce(&event(1, task_id, EventKind::TurnStarted { turn: 1 }), 0);
    reducer.reduce(
        &event(
            2,
            task_id,
            EventKind::ModelCompleted {
                response: response("committed"),
            },
        ),
        1,
    );
    reducer.reduce(
        &event(
            3,
            task_id,
            EventKind::TextDelta {
                text: " provisional".into(),
            },
        ),
        2,
    );
    reducer.reduce(
        &event(
            4,
            task_id,
            EventKind::ReasoningDelta {
                text: "thinking".into(),
            },
        ),
        3,
    );

    assert_eq!(reducer.provisional.text, " provisional");
    assert_eq!(reducer.provisional.reasoning, "thinking");
    assert!(matches!(
        reducer
            .committed_transcript
            .iter()
            .find(|item| matches!(item, Item::Assistant(_))),
        Some(Item::Assistant(message)) if message.content == "committed"
    ));
    let committed = &reducer.execution_turns[&1].transcript;
    assert!(matches!(
        committed.last(),
        Some(Item::Assistant(message)) if message.content == "committed"
    ));
    assert!(!committed.iter().any(
        |item| matches!(item, Item::Assistant(message) if message.content.contains("provisional"))
    ));
}

#[test]
fn tool_completion_updates_only_its_own_row() {
    use loom_core::kernel::transcript::ToolCallId;

    let task_id = TaskId::new();
    let call = |id: &str| ToolCallId::try_from(id.to_owned()).unwrap();
    let mut reducer = Reducer::default();
    reducer.reduce(
        &event(
            0,
            task_id,
            EventKind::ToolStarted {
                name: "read_file".into(),
                call_id: call("first"),
                arguments: "{}".into(),
            },
        ),
        0,
    );
    reducer.reduce(
        &event(
            1,
            task_id,
            EventKind::ToolStarted {
                name: "search".into(),
                call_id: call("second"),
                arguments: "{}".into(),
            },
        ),
        1,
    );
    reducer.reduce(
        &event(
            2,
            task_id,
            EventKind::ToolCompleted {
                name: "search".into(),
                call_id: call("second"),
                status: ToolStatus::Success,
                content_head: "14 matches · 9 files".into(),
            },
        ),
        2,
    );

    assert_eq!(reducer.tools["first"].status, None);
    assert_eq!(reducer.tools["second"].status, Some(ToolStatus::Success));
    assert_eq!(reducer.tools["second"].completed_at_millis, Some(2));
}

#[test]
fn terminal_events_are_accepted_without_panicking() {
    let task_id = TaskId::new();
    let kinds = [
        EventKind::TaskCompleted,
        EventKind::TaskFailed {
            reason: "provider gave up".into(),
            model_kind: None,
            http_status: None,
            stop_reason: None,
        },
        EventKind::TaskCancelled,
        EventKind::TaskPaused,
    ];
    for kind in kinds {
        let mut reducer = Reducer::default();
        reducer.reduce(&event(0, task_id, kind), 1);
    }
}

#[test]
fn lifecycle_uses_explicit_timestamps_and_terminal_reason() {
    let task_id = TaskId::new();
    let mut reducer = Reducer::default();
    reducer.reduce(&event(0, task_id, EventKind::TaskStarted), 1234);
    reducer.reduce(
        &event(
            1,
            task_id,
            EventKind::TaskFailed {
                reason: "provider failed".into(),
                model_kind: None,
                http_status: None,
                stop_reason: None,
            },
        ),
        2345,
    );

    assert_eq!(reducer.task.task_id, Some(task_id));
    assert_eq!(
        reducer.task.status,
        Some(loom_core::kernel::session::TaskStatus::Failed)
    );
    assert_eq!(reducer.task.started_at_millis, Some(1234));
    assert_eq!(reducer.task.completed_at_millis, Some(2345));
    assert_eq!(
        reducer.task.failure_reason.as_deref(),
        Some("provider failed")
    );
}

#[test]
fn event_history_retains_scrollable_recent_events() {
    let task_id = TaskId::new();
    let mut reducer = Reducer::default();
    for sequence in 0..300 {
        reducer.reduce(
            &event(
                sequence,
                task_id,
                EventKind::TurnStarted {
                    turn: u32::try_from(sequence).unwrap_or(u32::MAX),
                },
            ),
            sequence,
        );
    }

    assert_eq!(reducer.event_count, 300);
    assert_eq!(reducer.recent_events.len(), RECENT_EVENT_LIMIT);
    assert_eq!(reducer.recent_events.first().unwrap(), "#299 TurnStarted");
    assert_eq!(reducer.recent_events.last().unwrap(), "#44 TurnStarted");
}

#[test]
fn long_running_multi_turn_task_projects_turns_tools_and_steering() {
    use loom_core::kernel::transcript::ToolCallId;

    let task_id = TaskId::new();
    let mut reducer = Reducer::default();
    reducer.begin_task("refactor the parser");
    reducer.push_display_prompt("also keep the tests green");

    let call = |n: u32| ToolCallId::try_from(format!("call-{n}")).unwrap();
    let mut sequence = 0;
    let mut next = |kind: EventKind| {
        let envelope = event(sequence, task_id, kind);
        sequence += 1;
        envelope
    };

    reducer.reduce(&next(EventKind::TaskStarted), 1);
    // Turn 1: model asks for a tool, the tool runs, then the model answers.
    reducer.reduce(&next(EventKind::TurnStarted { turn: 1 }), 10);
    reducer.reduce(
        &next(EventKind::ToolStarted {
            name: "read_file".into(),
            call_id: call(1),
            arguments: "{}".into(),
        }),
        11,
    );
    reducer.reduce(
        &next(EventKind::ToolCompleted {
            name: "read_file".into(),
            call_id: call(1),
            status: ToolStatus::Success,
            content_head: "fn parse()".into(),
        }),
        12,
    );
    reducer.reduce(
        &next(EventKind::ModelCompleted {
            response: response("read it"),
        }),
        13,
    );
    // Turn 2: the user's follow-up is applied at the boundary and steers it.
    reducer.reduce(&next(EventKind::TurnStarted { turn: 2 }), 20);
    reducer.reduce(
        &next(EventKind::SteeringApplied {
            turn: 2,
            messages: 1,
        }),
        21,
    );
    reducer.reduce(
        &next(EventKind::ToolStarted {
            name: "run_command".into(),
            call_id: call(2),
            arguments: "{}".into(),
        }),
        22,
    );
    reducer.reduce(
        &next(EventKind::ToolCompleted {
            name: "run_command".into(),
            call_id: call(2),
            status: ToolStatus::Success,
            content_head: "exit 0".into(),
        }),
        23,
    );
    reducer.reduce(
        &next(EventKind::ModelCompleted {
            response: response("tests pass"),
        }),
        24,
    );
    // Turn 3: the run finishes after a third model response.
    reducer.reduce(&next(EventKind::TurnStarted { turn: 3 }), 30);
    reducer.reduce(
        &next(EventKind::ModelCompleted {
            response: response("done"),
        }),
        31,
    );
    reducer.reduce(&next(EventKind::TaskCompleted), 40);

    assert_eq!(reducer.turn, Some(3));
    assert_eq!(reducer.tool_calls_started, 2);
    assert_eq!(reducer.event_count, sequence);
    assert_eq!(reducer.sequence, sequence - 1);
    assert_eq!(reducer.task.status, Some(TaskStatus::Completed));
    assert_eq!(
        reducer.original_instruction.as_deref(),
        Some("refactor the parser")
    );
    let turns: Vec<u32> = reducer.execution_turns.keys().copied().collect();
    assert_eq!(turns, vec![1, 2, 3]);
    assert_eq!(reducer.tools.len(), 2);
}

#[test]
fn follow_up_input_is_associated_with_the_steered_turn() {
    let task_id = TaskId::new();
    let mut reducer = Reducer::default();
    reducer.begin_task("opening instruction");
    reducer.push_display_prompt("follow up");
    reducer.reduce(&event(0, task_id, EventKind::TurnStarted { turn: 1 }), 10);
    reducer.reduce(
        &event(
            1,
            task_id,
            EventKind::ModelCompleted {
                response: response("first"),
            },
        ),
        20,
    );
    reducer.reduce(&event(2, task_id, EventKind::TurnStarted { turn: 2 }), 30);
    reducer.reduce(
        &event(
            3,
            task_id,
            EventKind::SteeringApplied {
                turn: 2,
                messages: 1,
            },
        ),
        31,
    );
    reducer.reduce(
        &event(
            4,
            task_id,
            EventKind::ModelCompleted {
                response: response("second"),
            },
        ),
        40,
    );

    assert_eq!(
        reducer.original_instruction.as_deref(),
        Some("opening instruction")
    );
    assert_eq!(
        reducer.execution_turns[&1].user_inputs,
        Vec::<String>::new()
    );
    assert_eq!(reducer.execution_turns[&1].transcript.len(), 1);
    assert_eq!(reducer.execution_turns[&2].user_inputs, ["follow up"]);
    assert_eq!(reducer.execution_turns[&2].transcript.len(), 1);
    assert!(!reducer.turn_metrics[&1].usage_reported);
}

#[test]
fn context_progress_keeps_unbounded_distinct_from_exhausted() {
    let task_id = TaskId::new();
    let census = serde_json::from_value(serde_json::json!({
        "system_prompt": 1,
        "repo_facts": 2,
        "user_items": 3,
        "assistant_history": 4,
        "reasoning_replay": 5,
        "tool_results": 6,
        "tool_specs": 7,
        "total": 28
    }))
    .unwrap();
    let remaining_budget = serde_json::from_value(serde_json::json!({
        "input_tokens": 0,
        "output_tokens": null,
        "total_tokens": 9,
        "tool_calls": null,
        "wall_time": null
    }))
    .unwrap();
    let mut reducer = Reducer::default();
    reducer.reduce(
        &event(
            1,
            task_id,
            EventKind::ContextProgress {
                turn: 2,
                context_budget: loom_core::kernel::context::ContextBudget {
                    max_input_tokens: 30,
                    reserved_output_tokens: 10,
                },
                census,
                remaining_budget,
                prefix_stable: Some(false),
            },
        ),
        100,
    );

    let progress = reducer.context_progress.expect("context event projected");
    assert_eq!(progress.turn, 2);
    assert_eq!(progress.census.total, 28);
    assert_eq!(progress.remaining_budget.input_tokens, Some(0));
    assert_eq!(progress.remaining_budget.output_tokens, None);
    assert_eq!(progress.remaining_budget.total_tokens, Some(9));
    assert_eq!(progress.elapsed_at_compile, None);
    assert_eq!(reducer.cacheable_prefix_stable, Some(false));
    assert_eq!(progress.tool_calls_used, 0);
}

#[test]
fn tool_status_and_follow_up_queue_are_reduced() {
    let task_id = TaskId::new();
    let call_id = loom_core::kernel::transcript::ToolCallId::try_from("call_1".to_owned()).unwrap();
    let mut reducer = Reducer::default();
    reducer.reduce(
        &event(
            0,
            task_id,
            EventKind::ToolStarted {
                name: "read_file".into(),
                call_id: call_id.clone(),
                arguments: "{}".into(),
            },
        ),
        0,
    );
    reducer.reduce(
        &event(
            1,
            task_id,
            EventKind::ToolCompleted {
                name: "read_file".into(),
                call_id,
                status: ToolStatus::Success,
                content_head: "ok".into(),
            },
        ),
        1,
    );
    reducer.set_follow_up_queued(true);
    reducer.reduce(
        &event(
            2,
            task_id,
            EventKind::SteeringApplied {
                turn: 1,
                messages: 1,
            },
        ),
        2,
    );

    let tool = &reducer.tools["call_1"];
    assert_eq!(tool.status, Some(ToolStatus::Success));
    assert_eq!(tool.content_head.as_deref(), Some("ok"));
    assert!(!reducer.follow_up_queued);
}

#[test]
fn reconcile_session_replaces_event_projection_with_exact_history() {
    let mut session = Session::new(SessionId::new());
    session
        .push_item(Item::User {
            text: "hello".into(),
        })
        .unwrap();
    let mut reducer = Reducer::default();
    reducer.provisional.text = "pending".into();
    reducer.reconcile_session(&session);

    assert_eq!(reducer.committed_transcript, session.transcript);
    assert!(!reducer.has_provisional_output());
}

#[test]
fn restore_session_rebuilds_readable_history_and_last_task() {
    let assistant = |content: &str| AssistantMessage::text(content);
    let mut session = Session::new(SessionId::new());
    session
        .push_item(Item::User {
            text: "old prompt".into(),
        })
        .unwrap();
    session
        .push_item(Item::Assistant(assistant("old answer")))
        .unwrap();
    let task_id = TaskId::new();
    session.tasks.push(TaskRecord {
        id: task_id,
        status: TaskStatus::Completed,
        turns: 3,
        usage: Usage::default(),
        started_at_millis: 10,
        completed_at_millis: Some(20),
        effort: Some("high".into()),
        end_reason: Some("end_turn".into()),
    });

    let mut reducer = Reducer::default();
    reducer.restore_session(&session);

    assert!(reducer.restored);
    assert_eq!(reducer.task.task_id, Some(task_id));
    assert_eq!(reducer.task.status, Some(TaskStatus::Completed));
    assert_eq!(reducer.turn, Some(3));
    let turn = &reducer.execution_turns[&1];
    assert_eq!(turn.run, Some(1));
    assert_eq!(turn.engine_turn, None, "no events means no invented turns");
    assert_eq!(turn.user_inputs, ["old prompt"]);
    assert!(matches!(
        &turn.transcript[0],
        Item::Assistant(message) if message.content == "old answer"
    ));
}

#[test]
fn restore_replays_turns_per_run_without_synthetic_numbers() {
    let first = TaskId::new();
    let second = TaskId::new();
    let mut session = Session::new(SessionId::new());
    session
        .push_item(Item::User {
            text: "first task".into(),
        })
        .unwrap();
    session
        .push_item(Item::Assistant(response("first answer").message))
        .unwrap();
    session
        .push_item(Item::Assistant(response("first follow-up").message))
        .unwrap();
    session
        .push_item(Item::User {
            text: "second task".into(),
        })
        .unwrap();
    session
        .push_item(Item::Assistant(response("second answer").message))
        .unwrap();
    for (id, turns, started) in [(first, 2, 10), (second, 1, 30)] {
        session.tasks.push(TaskRecord {
            id,
            status: TaskStatus::Completed,
            turns,
            usage: Usage::default(),
            started_at_millis: started,
            completed_at_millis: Some(started + 10),
            effort: Some("high".into()),
            end_reason: Some("end_turn".into()),
        });
    }
    let mut events = vec![
        event(0, first, EventKind::TaskStarted),
        event(1, first, EventKind::TurnStarted { turn: 1 }),
        event(
            2,
            first,
            EventKind::ModelCompleted {
                response: response("first answer"),
            },
        ),
        event(3, first, EventKind::TurnStarted { turn: 2 }),
        event(
            4,
            first,
            EventKind::ModelCompleted {
                response: response("first follow-up"),
            },
        ),
        event(5, first, EventKind::TaskCompleted),
        event(0, second, EventKind::TaskStarted),
        event(1, second, EventKind::TurnStarted { turn: 1 }),
        event(
            2,
            second,
            EventKind::ModelCompleted {
                response: response("second answer"),
            },
        ),
        event(3, second, EventKind::TaskCompleted),
    ];
    for (index, envelope) in events.iter_mut().enumerate() {
        envelope.timestamp_millis =
            Some(1000 + u64::try_from(index).unwrap_or(0).saturating_mul(10));
    }

    let mut reducer = Reducer::default();
    reducer.restore_session_with_events(&session, &events);

    assert_eq!(reducer.execution_turns.len(), 3);
    let first_turn = &reducer.execution_turns[&1];
    assert_eq!(first_turn.run, Some(1));
    assert_eq!(first_turn.engine_turn, Some(1));
    assert_eq!(first_turn.user_inputs, ["first task"]);
    assert_eq!(reducer.execution_turns[&2].engine_turn, Some(2));
    let second_run = &reducer.execution_turns[&3];
    assert_eq!(second_run.run, Some(2));
    assert_eq!(second_run.engine_turn, Some(1));
    assert_eq!(second_run.user_inputs, ["second task"]);
    assert_eq!(reducer.restored_runs[&1].turns, 2);
    assert_eq!(reducer.restored_runs[&2].turns, 1);
    assert_eq!(reducer.task.task_id, Some(second));
    assert_eq!(reducer.turn_metrics[&1].started_at_millis, Some(1010));
    assert_eq!(reducer.turn_metrics[&1].completed_at_millis, Some(1030));

    for envelope in &mut events {
        envelope.timestamp_millis = None;
    }
    let mut legacy = Reducer::default();
    legacy.restore_session_with_events(&session, &events);
    assert_eq!(legacy.turn_metrics[&1].started_at_millis, None);
    assert_eq!(legacy.turn_metrics[&1].completed_at_millis, None);
}

#[test]
fn restore_uses_envelope_timestamps_for_tool_durations() {
    use loom_core::kernel::transcript::ToolCallId;

    let task_id = TaskId::new();
    let call_id = ToolCallId::try_from("call-timed".to_owned()).unwrap();
    let session = Session::new(SessionId::new());
    let mut events = vec![
        event(0, task_id, EventKind::TaskStarted),
        event(1, task_id, EventKind::TurnStarted { turn: 1 }),
        event(
            2,
            task_id,
            EventKind::ToolStarted {
                name: "read_file".into(),
                call_id: call_id.clone(),
                arguments: "{}".into(),
            },
        ),
        event(
            3,
            task_id,
            EventKind::ToolCompleted {
                name: "read_file".into(),
                call_id,
                status: ToolStatus::Success,
                content_head: "done".into(),
            },
        ),
        event(
            4,
            task_id,
            EventKind::ModelCompleted {
                response: response("done"),
            },
        ),
        event(5, task_id, EventKind::TaskCompleted),
    ];
    for (index, envelope) in events.iter_mut().enumerate() {
        envelope.timestamp_millis =
            Some(1000 + u64::try_from(index).unwrap_or(0).saturating_mul(10));
    }

    let mut reducer = Reducer::default();
    reducer.restore_session_with_events(&session, &events);

    let tool = &reducer.tools["call-timed"];
    assert_eq!(tool.started_at_millis, Some(1020));
    assert_eq!(tool.completed_at_millis, Some(1030));
}

#[test]
fn restore_display_prompt_hides_expanded_attachment_body() {
    let mut reducer = Reducer::default();
    reducer.begin_task("Please read @README.md");
    reducer.committed_transcript[0] = Item::User {
        text: "Please read @README.md\n\n<attached file: README.md>\nlarge file body".into(),
    };

    reducer.restore_display_prompt();

    assert!(matches!(
        &reducer.committed_transcript[0],
        Item::User { text } if text == "Please read @README.md"
    ));
}

#[test]
fn restore_display_prompts_keeps_multiple_attachment_prompts_compact() {
    let mut reducer = Reducer::default();
    reducer.begin_task("Read @README.md");
    reducer.push_display_prompt("Now inspect @src/lib.rs");
    reducer.reduce(
        &event(0, TaskId::new(), EventKind::TurnStarted { turn: 1 }),
        1,
    );
    reducer.reduce(
        &event(
            1,
            TaskId::new(),
            EventKind::SteeringApplied {
                turn: 1,
                messages: 1,
            },
        ),
        2,
    );
    reducer.committed_transcript = vec![
        Item::User {
            text: "Read @README.md\n<attached file: README.md> huge contents".into(),
        },
        Item::User {
            text: "Now inspect @src/lib.rs\n<attached file: src/lib.rs> huge contents".into(),
        },
    ];

    reducer.restore_display_prompt();

    assert!(matches!(
        &reducer.committed_transcript[0],
        Item::User { text } if text == "Read @README.md"
    ));
    assert!(matches!(
        &reducer.committed_transcript[1],
        Item::User { text } if text.contains("huge contents")
    ));
    assert_eq!(
        reducer.execution_turns[&1].user_inputs,
        ["Now inspect @src/lib.rs"]
    );
}

#[test]
fn task_end_settles_a_tool_waiting_for_approval() {
    use loom_core::kernel::transcript::ToolCallId;

    let task_id = TaskId::new();
    let mut reducer = Reducer::default();
    reducer.begin_task("write a file");
    reducer.reduce(&event(0, task_id, EventKind::TurnStarted { turn: 1 }), 1);
    reducer.reduce(
        &event(
            1,
            task_id,
            EventKind::ToolStarted {
                name: "write_file".into(),
                call_id: ToolCallId::try_from("call-wait".to_string()).unwrap(),
                arguments: "{}".into(),
            },
        ),
        2,
    );
    assert_eq!(reducer.tools["call-wait"].status, None);

    reducer.reduce(&event(2, task_id, EventKind::TaskCancelled), 3);

    assert!(matches!(
        reducer.tools["call-wait"].status,
        Some(ToolStatus::Cancelled { started: true })
    ));
}

#[test]
#[allow(clippy::wildcard_enum_match_arm)] // Item is non_exhaustive
fn reconcile_keeps_only_the_current_tasks_assistants() {
    let assistant = |content: &str| AssistantMessage::text(content);
    let mut session = Session::new(SessionId::new());
    session
        .push_item(Item::User {
            text: "first".into(),
        })
        .unwrap();
    session
        .push_item(Item::Assistant(assistant("first answer")))
        .unwrap();
    session
        .push_item(Item::User {
            text: "second".into(),
        })
        .unwrap();
    session
        .push_item(Item::Assistant(assistant("second answer")))
        .unwrap();

    let mut reducer = Reducer::default();
    reducer.begin_task("second");
    reducer.execution_turns.insert(
        1,
        ExecutionTurn {
            number: 1,
            transcript: vec![Item::Assistant(assistant("second answer"))],
            ..ExecutionTurn::default()
        },
    );
    reducer.reconcile_session(&session);

    let shown = reducer.execution_turns[&1]
        .transcript
        .iter()
        .filter_map(|item| match item {
            Item::Assistant(message) => Some(message.content.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(shown, ["second answer"]);
}

#[test]
fn countdown_depends_only_on_injected_time() {
    use loom_core::kernel::model::ModelErrorKind;

    let task_id = TaskId::new();
    let mut reducer = Reducer::default();
    reducer.reduce(&event(0, task_id, EventKind::TaskStarted), 1_000);
    reducer.reduce(
        &event(1, task_id, EventKind::TurnStarted { turn: 1 }),
        1_000,
    );
    reducer.reduce(
        &event(2, task_id, EventKind::ModelRequestStarted { attempt: 1 }),
        1_100,
    );
    reducer.reduce(
        &event(
            3,
            task_id,
            EventKind::ModelRetry {
                attempt: 1,
                kind: ModelErrorKind::Transport,
                delay_ms: 5_000,
                response_started: false,
                http_status: None,
                policy: None,
                idle_timeout_ms: None,
            },
        ),
        2_000,
    );

    assert_eq!(
        reducer.retry_wait.as_ref().unwrap().remaining_millis(),
        5_000
    );
    reducer.tick(4_500);
    assert_eq!(
        reducer.retry_wait.as_ref().unwrap().remaining_millis(),
        2_500
    );
    reducer.tick(1_000);
    assert_eq!(
        reducer.retry_wait.as_ref().unwrap().remaining_millis(),
        5_000
    );
    reducer.tick(8_000);
    assert_eq!(reducer.retry_wait.as_ref().unwrap().remaining_millis(), 0);
    assert_eq!(reducer.retry_wait.as_ref().unwrap().progress(), 1.0);
}

#[test]
fn failed_attempt_output_is_never_committed() {
    use loom_core::kernel::model::ModelErrorKind;

    let task_id = TaskId::new();
    let mut reducer = Reducer::default();
    reducer.begin_task("inspect");
    reducer.reduce(&event(0, task_id, EventKind::TaskStarted), 1);
    reducer.reduce(&event(1, task_id, EventKind::TurnStarted { turn: 1 }), 2);
    reducer.reduce(
        &event(2, task_id, EventKind::ModelRequestStarted { attempt: 1 }),
        3,
    );
    reducer.reduce(
        &event(
            3,
            task_id,
            EventKind::TextDelta {
                text: "not committed".into(),
            },
        ),
        4,
    );
    reducer.reduce(
        &event(
            4,
            task_id,
            EventKind::ModelRetry {
                attempt: 1,
                kind: ModelErrorKind::Server,
                delay_ms: 100,
                response_started: true,
                http_status: None,
                policy: None,
                idle_timeout_ms: None,
            },
        ),
        5,
    );

    assert!(!reducer.committed_transcript.iter().any(|item| matches!(
        item,
        Item::Assistant(message) if message.content.contains("not committed")
    )));
    assert_eq!(reducer.retries[0].discarded_text_tokens, 4);
}

#[test]
fn cancelled_request_clears_the_backoff_and_is_never_retried() {
    use loom_core::kernel::model::ModelErrorKind;

    let task_id = TaskId::new();
    let mut reducer = Reducer::default();
    reducer.reduce(&event(0, task_id, EventKind::TaskStarted), 1);
    reducer.reduce(&event(1, task_id, EventKind::TurnStarted { turn: 1 }), 2);
    reducer.reduce(
        &event(2, task_id, EventKind::ModelRequestStarted { attempt: 1 }),
        3,
    );
    reducer.reduce(
        &event(
            3,
            task_id,
            EventKind::ModelRetry {
                attempt: 1,
                kind: ModelErrorKind::Transport,
                delay_ms: 5_000,
                response_started: false,
                http_status: None,
                policy: None,
                idle_timeout_ms: None,
            },
        ),
        4,
    );
    assert!(reducer.is_retrying());

    reducer.reduce(&event(4, task_id, EventKind::TaskCancelled), 5);

    assert!(!reducer.is_retrying());
    assert_eq!(reducer.task.status, Some(TaskStatus::Cancelled));
    assert_eq!(reducer.retries.len(), 1);
}

#[test]
fn unknown_failure_reason_renders_an_other_card_without_panicking() {
    let task_id = TaskId::new();
    let mut reducer = Reducer::default();
    reducer.reduce(&event(0, task_id, EventKind::TaskStarted), 1);
    reducer.reduce(
        &event(
            1,
            task_id,
            EventKind::TaskFailed {
                reason: "something new happened".into(),
                model_kind: None,
                http_status: None,
                stop_reason: None,
            },
        ),
        2,
    );

    let failure = reducer.failure.expect("failure card");
    assert_eq!(failure.kind, FailureKind::Other);
    assert_eq!(failure.body, "something new happened");
}

#[test]
fn attempt_numbers_are_clamped_to_the_policy_maximum() {
    let task_id = TaskId::new();
    let mut reducer = Reducer::default();
    reducer.reduce(
        &event(0, task_id, EventKind::ModelRequestStarted { attempt: 99 }),
        1,
    );
    assert_eq!(reducer.attempts_used(), reducer.retry_policy.max_attempts);
    assert_eq!(
        reducer.provisional.attempt,
        Some(reducer.retry_policy.max_attempts)
    );
}

#[test]
fn retry_event_policy_replaces_the_mirrored_defaults() {
    use loom_core::kernel::event::RetryPolicySnapshot;

    let task_id = TaskId::new();
    let mut reducer = Reducer::default();
    reducer.reduce(&event(0, task_id, EventKind::TaskStarted), 1);
    reducer.reduce(
        &event(
            1,
            task_id,
            EventKind::ModelRetry {
                attempt: 1,
                kind: ModelErrorKind::Overloaded,
                delay_ms: 4_000,
                response_started: false,
                http_status: Some(503),
                policy: Some(RetryPolicySnapshot {
                    max_attempts: 7,
                    initial_backoff_ms: 500,
                    backoff_factor: 3,
                    max_backoff_ms: 20_000,
                    jitter_percent: 10,
                }),
                idle_timeout_ms: Some(300_000),
            },
        ),
        2,
    );

    assert_eq!(reducer.retry_policy.max_attempts, 7);
    assert_eq!(reducer.retry_policy.initial_backoff_ms, 500);
    assert_eq!(reducer.retry_policy.backoff_factor, 3);
    assert_eq!(reducer.retry_policy.max_backoff_ms, 20_000);
    assert_eq!(reducer.retry_policy.jitter_percent, 10);
    assert_eq!(reducer.retry_policy.idle_timeout_ms, Some(300_000));
    assert_eq!(reducer.retries[0].http_status, Some(503));
    assert_eq!(reducer.retry_wait.as_ref().unwrap().next_attempt, 2);
}

#[test]
fn credit_errors_mentioning_max_tokens_are_quota_not_output_limit() {
    // OpenRouter's 402 reads "requires more credits, or fewer max_tokens".
    let task_id = TaskId::new();
    let mut reducer = Reducer::default();
    reducer.reduce(&event(0, task_id, EventKind::TaskStarted), 1);
    reducer.reduce(
        &event(
            1,
            task_id,
            EventKind::TaskFailed {
                reason: "model request failed: HTTP 402 This request requires more \
                             credits, or fewer max_tokens."
                    .into(),
                model_kind: None,
                http_status: None,
                stop_reason: None,
            },
        ),
        2,
    );
    let card = reducer.failure.unwrap();
    assert_eq!(card.kind, FailureKind::QuotaExhausted);
    assert_eq!(card.http_status, Some(402));
}

#[test]
fn failure_cards_classify_the_four_reference_shapes() {
    use loom_core::kernel::model::ModelErrorKind;

    let task_id = TaskId::new();
    let mut quota = Reducer::default();
    quota.reduce(&event(0, task_id, EventKind::TaskStarted), 1);
    quota.reduce(
        &event(
            1,
            task_id,
            EventKind::TaskFailed {
                reason: "model request failed: [quota_exhausted] HTTP 402".into(),
                model_kind: Some(ModelErrorKind::QuotaExhausted),
                http_status: Some(402),
                stop_reason: None,
            },
        ),
        2,
    );
    let card = quota.failure.unwrap();
    assert_eq!(card.kind, FailureKind::QuotaExhausted);
    assert_eq!(card.http_status, Some(402));

    let mut max_tokens = Reducer::default();
    max_tokens.reduce(&event(0, task_id, EventKind::TaskStarted), 1);
    max_tokens.reduce(
        &event(
            1,
            task_id,
            EventKind::TaskFailed {
                reason: "model stopped with `max_tokens`".into(),
                model_kind: None,
                http_status: None,
                stop_reason: Some("max_tokens".into()),
            },
        ),
        2,
    );
    assert_eq!(max_tokens.failure.unwrap().kind, FailureKind::MaxTokens);

    let mut filtered = Reducer::default();
    filtered.reduce(&event(0, task_id, EventKind::TaskStarted), 1);
    filtered.reduce(
        &event(
            1,
            task_id,
            EventKind::TaskFailed {
                reason: "model stopped with `content_filter`".into(),
                model_kind: None,
                http_status: None,
                stop_reason: Some("content_filter".into()),
            },
        ),
        2,
    );
    assert_eq!(filtered.failure.unwrap().kind, FailureKind::ContentFilter);

    let mut exhausted = Reducer::default();
    exhausted.reduce(&event(0, task_id, EventKind::TaskStarted), 1);
    exhausted.reduce(&event(1, task_id, EventKind::TurnStarted { turn: 1 }), 2);
    exhausted.reduce(
        &event(2, task_id, EventKind::ModelRequestStarted { attempt: 1 }),
        3,
    );
    exhausted.reduce(
        &event(
            3,
            task_id,
            EventKind::ModelRetry {
                attempt: 1,
                kind: ModelErrorKind::Overloaded,
                delay_ms: 10,
                response_started: false,
                http_status: None,
                policy: None,
                idle_timeout_ms: None,
            },
        ),
        4,
    );
    exhausted.reduce(
        &event(
            4,
            task_id,
            EventKind::TaskFailed {
                reason: "model request failed: [overloaded] HTTP 503".into(),
                model_kind: Some(ModelErrorKind::Overloaded),
                http_status: Some(503),
                stop_reason: None,
            },
        ),
        5,
    );
    let card = exhausted.failure.unwrap();
    assert_eq!(card.kind, FailureKind::RetriesExhausted);
    assert_eq!(card.subtitle.as_deref(), Some("overloaded ×4"));
}
