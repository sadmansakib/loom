use super::tests::symbols;
use crate::approval::Request;
use crate::glyphs::GlyphSet;
use crate::picker::ModelPricing;
use crate::reducer::Reducer;
use crate::scene_views::{LiveViewOptions, draw_live};
use crate::theme;
use loom_core::tools::WriteProposal;
use ratatui::{Terminal, backend::TestBackend};
use std::env;
use std::time::Duration;
use tokio::sync::oneshot;

#[test]
fn pending_section_lists_the_open_write_request() {
    let (reply, _rx) = oneshot::channel();
    let request = Request::Write {
        proposal: WriteProposal {
            path: "notes.md".to_owned(),
            content: "hello".to_owned(),
            ..WriteProposal::default()
        },
        reply,
    };
    let reducer = crate::reducer::Reducer::default();
    let options = LiveViewOptions {
        approval: Some(&request),
        sidebar_visible: true,
        ..LiveViewOptions::default()
    };
    let mut terminal = Terminal::new(TestBackend::new(154, 80)).unwrap();
    terminal
        .draw(|frame| draw_live(frame, &reducer, "", 0, options))
        .unwrap();
    let text = symbols(&terminal);
    assert!(
        text.contains("◇ notes.md"),
        "pending path missing from sidebar"
    );
    assert!(
        text.contains("y once   a session   n deny"),
        "pending keys missing"
    );
}

#[test]
fn blocked_write_row_reads_awaiting_not_running() {
    use loom_core::EventEnvelope;
    use loom_core::EventKind;
    use loom_core::TaskId;
    use loom_core::kernel::event::EVENT_SCHEMA_VERSION;
    use loom_core::kernel::model::ModelResponse;
    use loom_core::kernel::transcript::{AssistantMessage, ToolArguments, ToolCall, ToolCallId};

    let mut reducer = crate::reducer::Reducer::default();
    reducer.begin_task("write the notes");
    let call = ToolCallId::try_from("w-1".to_owned()).unwrap();
    reducer.reduce(
        &EventEnvelope {
            schema_version: EVENT_SCHEMA_VERSION,
            timestamp_millis: None,
            sequence: 0,
            task_id: TaskId::new(),
            kind: EventKind::TurnStarted { turn: 1 },
        },
        1,
    );
    reducer.reduce(
        &EventEnvelope {
            schema_version: EVENT_SCHEMA_VERSION,
            timestamp_millis: None,
            sequence: 1,
            task_id: TaskId::new(),
            kind: EventKind::ModelCompleted {
                response: ModelResponse::from(AssistantMessage::calling(
                    "",
                    vec![ToolCall {
                        id: call.clone(),
                        name: "write_file".to_owned(),
                        arguments: ToolArguments::try_from(serde_json::json!({
                            "path": "notes.md"
                        }))
                        .unwrap(),
                    }],
                )),
            },
        },
        100,
    );
    reducer.reduce(
        &EventEnvelope {
            schema_version: EVENT_SCHEMA_VERSION,
            timestamp_millis: None,
            sequence: 2,
            task_id: TaskId::new(),
            kind: EventKind::ToolStarted {
                name: "write_file".into(),
                call_id: call,
                arguments: r#"{"path":"notes.md"}"#.to_owned(),
            },
        },
        200,
    );
    let (reply, _rx) = oneshot::channel();
    let request = Request::Write {
        proposal: WriteProposal {
            path: "notes.md".to_owned(),
            content: "hello".to_owned(),
            ..WriteProposal::default()
        },
        reply,
    };
    let options = LiveViewOptions {
        approval: Some(&request),
        sidebar_visible: true,
        ..LiveViewOptions::default()
    };
    let mut terminal = Terminal::new(TestBackend::new(154, 80)).unwrap();
    terminal
        .draw(|frame| draw_live(frame, &reducer, "", 0, options))
        .unwrap();
    let text = symbols(&terminal);
    assert!(text.contains("write_file"), "tool row missing");
    assert!(text.contains("awaiting"), "needs-you state missing");
}
#[test]
#[allow(clippy::wildcard_enum_match_arm)] // only the four checkpoint events matter
fn live_fixture_replays_through_the_pure_reducer_at_layout_checkpoints() {
    use std::fmt::Write as _;

    let fixture = include_str!("../../tests/fixtures/live-read-only.ndjson");
    let events = fixture
        .lines()
        .map(serde_json::from_str::<loom_core::EventEnvelope>)
        .collect::<Result<Vec<_>, _>>()
        .expect("fixture is valid NDJSON");
    let mut reducer = Reducer::default();
    reducer.begin_task("Inspect this repository and report the event-sink call chain");
    let mut snapshots = String::new();
    let mut tool_completions = 0;
    let mut model_completions = 0;

    for event in &events {
        reducer.reduce(event, event.timestamp_millis.unwrap_or(0));
        let checkpoint = match &event.kind {
            loom_core::EventKind::TurnStarted { turn: 1 } => Some("after-turn-started"),
            loom_core::EventKind::ToolCompleted { .. } => {
                tool_completions += 1;
                (tool_completions == 2).then_some("mid-batch")
            }
            loom_core::EventKind::ModelCompleted { .. } => {
                model_completions += 1;
                (model_completions == 2).then_some("after-model-completed")
            }
            loom_core::EventKind::ReasoningDelta { .. } => Some("mid-stream"),
            _ => None,
        };
        let Some(checkpoint) = checkpoint else {
            continue;
        };
        for (width, height) in [(140, 40), (100, 30), (70, 24)] {
            for (mode, glyph_set) in [("unicode", GlyphSet::Unicode), ("ascii", GlyphSet::Ascii)] {
                let mut state = reducer.clone();
                if checkpoint == "after-model-completed" {
                    state.expanded_result = Some("call-read".to_owned());
                }
                let options = LiveViewOptions {
                    sidebar_visible: true,
                    elapsed: Some(Duration::from_secs(102)),
                    dropped: Some(0),
                    workspace: Some("~/work/loom"),
                    session_id: Some("0194a7e2-1f9c-7c3e-9b2a-4d5e6f7a8b9c"),
                    model: Some("deepseek-flash"),
                    effort: Some("high"),
                    thinking: Some("on"),
                    task_mode: Some("read-only"),
                    task_label: Some("benchmark B1"),
                    billing_period: Some("off-peak"),
                    turn_limit: Some(50),
                    pricing: Some(ModelPricing {
                        input_per_million: Some(0.14),
                        output_per_million: Some(0.28),
                    }),
                    depth: Some(theme::Depth::TrueColor),
                    glyph_set: Some(glyph_set),
                    ..LiveViewOptions::default()
                };
                let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
                terminal
                    .draw(|frame| draw_live(frame, &state, "", 0, options))
                    .unwrap();
                let _ = writeln!(snapshots, "=== {checkpoint} {width}x{height} {mode} ===");
                snapshots.push_str(&super::tests::snapshot(terminal.backend().buffer()));
            }
        }
    }

    if env::var_os("UPDATE_TUI_SNAPSHOTS").is_some() {
        let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests/snapshots/live-replay.snap");
        std::fs::write(path, &snapshots).unwrap();
    }
    assert_eq!(
        snapshots,
        include_str!("../../tests/snapshots/live-replay.snap")
    );
}
