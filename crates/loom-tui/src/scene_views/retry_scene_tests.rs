use super::tests::live_screen;
use std::fmt::Write as _;
use std::time::Duration;

use loom_core::EventEnvelope;
use ratatui::{Terminal, backend::TestBackend};

use crate::glyphs::GlyphSet;
use crate::picker::ModelPricing;
use crate::reducer::Reducer;
use crate::theme;

use super::{LiveViewOptions, draw_live};

fn events(fixture: &str) -> Vec<EventEnvelope> {
    fixture
        .lines()
        .map(serde_json::from_str::<EventEnvelope>)
        .collect::<Result<Vec<_>, _>>()
        .expect("fixture is valid NDJSON")
}

fn options(glyph_set: GlyphSet) -> LiveViewOptions<'static> {
    LiveViewOptions {
        sidebar_visible: true,
        elapsed: Some(Duration::from_secs(19)),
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
    }
}

fn render(reducer: &Reducer, width: u16, height: u16, glyph_set: GlyphSet) -> String {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
    terminal
        .draw(|frame| draw_live(frame, reducer, "", 0, options(glyph_set)))
        .unwrap();
    super::tests::snapshot(terminal.backend().buffer())
}

fn render_plain(reducer: &Reducer, width: u16, height: u16, glyph_set: GlyphSet) -> String {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
    terminal
        .draw(|frame| draw_live(frame, reducer, "", 0, options(glyph_set)))
        .unwrap();
    terminal
        .backend()
        .buffer()
        .content
        .chunks(usize::from(width))
        .map(|row| {
            row.iter()
                .map(ratatui::buffer::Cell::symbol)
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn push_snapshots(out: &mut String, reducer: &Reducer, name: &str, now: u64) {
    let mut state = reducer.clone();
    state.tick(now);
    for (width, height) in [(140, 40), (100, 30), (70, 24)] {
        for (mode, glyph_set) in [("unicode", GlyphSet::Unicode), ("ascii", GlyphSet::Ascii)] {
            let _ = writeln!(out, "=== {name} {width}x{height} {mode} ===");
            out.push_str(&render(&state, width, height, glyph_set));
        }
    }
}

#[test]
#[allow(clippy::wildcard_enum_match_arm)]
fn retry_fixture_replays_at_deterministic_checkpoints() {
    let fixture = include_str!("../../tests/fixtures/retry-then-success.ndjson");
    let trace = events(fixture);
    let mut reducer = Reducer::default();
    reducer.begin_task("Explain how the DeepSeek adapter normalizes finish reasons.");
    let mut snapshots = String::new();

    for event in &trace {
        let timestamp = event.timestamp_millis.unwrap_or(0);
        reducer.reduce(event, timestamp);
        match &event.kind {
            loom_core::EventKind::ModelRetry { attempt: 2, .. } => {
                push_snapshots(&mut snapshots, &reducer, "waiting", timestamp);
                push_snapshots(&mut snapshots, &reducer, "mid-countdown", timestamp + 1_500);
            }
            loom_core::EventKind::ModelRequestStarted { attempt: 3 } => {
                push_snapshots(&mut snapshots, &reducer, "attempt-started", timestamp);
            }
            _ => {}
        }
    }

    let failures = events(include_str!(
        "../../tests/fixtures/retries-exhausted.ndjson"
    ));
    let mut failed = Reducer::default();
    failed.begin_task("Explain how the DeepSeek adapter normalizes finish reasons.");
    for event in &failures {
        failed.reduce(event, event.timestamp_millis.unwrap_or(0));
    }
    push_snapshots(
        &mut snapshots,
        &failed,
        "retries-exhausted",
        failures
            .last()
            .and_then(|event| event.timestamp_millis)
            .unwrap_or(0),
    );

    if std::env::var_os("UPDATE_TUI_SNAPSHOTS").is_some() {
        let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests/snapshots/retry-replay.snap");
        std::fs::write(path, &snapshots).unwrap();
    }
    assert_eq!(
        snapshots,
        include_str!("../../tests/snapshots/retry-replay.snap")
    );
}

#[test]
fn terminal_failure_fixtures_render_their_card_and_never_raw_reason_only() {
    for (fixture, expected, action) in [
        (
            include_str!("../../tests/fixtures/max-tokens.ndjson"),
            "MaxTokens",
            "Raise --max-tokens or narrow the task.",
        ),
        (
            include_str!("../../tests/fixtures/quota-exhausted.ndjson"),
            "QuotaExhausted",
            "Top up, or switch accounts in /account.",
        ),
        (
            include_str!("../../tests/fixtures/content-filter.ndjson"),
            "ContentFilter",
            "Rephrase the task and run it again.",
        ),
    ] {
        let mut reducer = Reducer::default();
        reducer.begin_task("Explain how the DeepSeek adapter normalizes finish reasons.");
        for event in events(fixture) {
            reducer.reduce(&event, event.timestamp_millis.unwrap_or(0));
        }
        for (width, height, set) in [
            (140, 40, GlyphSet::Unicode),
            (140, 40, GlyphSet::Ascii),
            (70, 24, GlyphSet::Ascii),
        ] {
            let text = render_plain(&reducer, width, height, set);
            assert!(text.contains(expected), "{expected} missing\n{text}");
            assert!(text.contains(action), "{action} clipped\n{text}");
            assert!(!text.contains("Task failed ·"), "raw reason leaked\n{text}");
        }
    }
}

#[test]
fn cancel_mid_batch_renders_the_three_group_ledger_and_keeps_real_results() {
    let mut reducer = Reducer::default();
    reducer.begin_task("Inspect every module for the event sink.");
    for event in events(include_str!("../../tests/fixtures/cancel-mid-batch.ndjson")) {
        reducer.reduce(&event, event.timestamp_millis.unwrap_or(0));
    }
    let partition = reducer.tool_partition();
    assert_eq!(
        (
            partition.total(),
            partition.completed(),
            partition.completed_ok,
            partition.completed_failed,
            partition.interrupted,
            partition.not_run
        ),
        (20, 7, 6, 1, 8, 5)
    );
    // calls == results: every completed call kept real content; the
    // transcript ToolResult bodies arrive via session reconcile.
    for tool in reducer.tools.values() {
        if matches!(
            tool.status,
            Some(
                loom_core::kernel::transcript::ToolStatus::Success
                    | loom_core::kernel::transcript::ToolStatus::Error(_)
            )
        ) {
            assert!(
                tool.content_head
                    .as_deref()
                    .is_some_and(|head| !head.is_empty()),
                "completed call {} lost its result",
                tool.name
            );
        }
    }
    for (width, height, set) in [
        (140, 40, GlyphSet::Unicode),
        (140, 40, GlyphSet::Ascii),
        (70, 24, GlyphSet::Ascii),
    ] {
        let text = render_plain(&reducer, width, height, set);
        // Thread-side strings appear at every width; the ledger split
        // lives in the sidebar, which narrow layouts hide.
        let expected: &[&str] = if width >= 90 {
            &[
                "cancelled by you",
                "completed 7",
                "6 ok · 1 error",
                "real results kept",
                "interrupted 8",
                "not run 5",
                "Nothing was lost.",
                "next task sees exactly what ran.",
                "These were read-only, so none did.",
            ]
        } else {
            &[
                "cancelled by you",
                "completed 7",
                "interrupted 8",
                "not run 5",
            ]
        };
        for expected in expected {
            assert!(text.contains(expected), "{expected} missing\n{text}");
        }
    }
}

#[test]
fn cancelled_write_names_the_side_effects() {
    let mut reducer = Reducer::default();
    reducer.begin_task("Patch the event sink.");
    for event in events(include_str!("../../tests/fixtures/cancel-write.ndjson")) {
        reducer.reduce(&event, event.timestamp_millis.unwrap_or(0));
    }
    let text = render_plain(&reducer, 140, 40, GlyphSet::Unicode);
    assert!(text.contains("Nothing was lost."), "notice missing\n{text}");
    assert!(
        text.contains("side effects: write_file"),
        "write side effect not named\n{text}"
    );
    assert!(
        text.contains("Check the working tree."),
        "working-tree advice missing\n{text}"
    );
}

#[test]
fn five_turn_complete_run_reports_record_efficiency_and_tools() {
    let mut reducer = Reducer::default();
    reducer.begin_task("Map the event flow across the workspace.");
    for event in events(include_str!(
        "../../tests/fixtures/five-turn-complete.ndjson"
    )) {
        reducer.reduce(&event, event.timestamp_millis.unwrap_or(0));
    }
    assert_eq!(reducer.usage.input_tokens, 45_625);
    assert_eq!(reducer.usage.output_tokens, 1_827);
    assert_eq!(reducer.tool_partition().total(), 12);
    let text = render_plain(&reducer, 140, 40, GlyphSet::Unicode);
    for expected in [
        "RUN RECORD",
        "turns 5",
        "requests 5",
        "retries 0",
        "TOOLS · 12 CALLS",
        "11 ok",
        "InvalidInput 1",
        "tasks / turn 0.20",
        "tasks / M tokens 21.1",
        "EndTurn",
    ] {
        assert!(text.contains(expected), "{expected} missing\n{text}");
    }
    assert!(
        text.contains("src/sink.rs:12-30"),
        "relevant file refs missing\n{text}"
    );
}

#[test]
fn never_retried_failure_fixtures_render_their_card_copy() {
    for (fixture, expected, action) in [
        (
            include_str!("../../tests/fixtures/auth-rejected.ndjson"),
            "The key was rejected. Not retried.",
            "/account to fix the key.",
        ),
        (
            include_str!("../../tests/fixtures/context-full.ndjson"),
            "The context is full. Not retried.",
            "/compact, or start /new.",
        ),
        (
            include_str!("../../tests/fixtures/invalid-request.ndjson"),
            "The request was rejected as invalid. Not retried.",
            "/export the run record and report it.",
        ),
        (
            include_str!("../../tests/fixtures/protocol-malformed.ndjson"),
            "The provider sent a malformed stream. Not retried.",
            "/export the run record and report it.",
        ),
    ] {
        let mut reducer = Reducer::default();
        reducer.begin_task("Explain the failure.");
        for event in events(fixture) {
            reducer.reduce(&event, event.timestamp_millis.unwrap_or(0));
        }
        let text = render_plain(&reducer, 140, 40, GlyphSet::Unicode);
        assert!(text.contains(expected), "{expected} missing\n{text}");
        assert!(text.contains(action), "{action} missing\n{text}");
    }
}

#[test]
fn unknown_failure_is_reported_with_the_raw_reason_and_export() {
    let mut reducer = Reducer::default();
    reducer.begin_task("Explain the failure.");
    for event in events(include_str!("../../tests/fixtures/unknown-failure.ndjson")) {
        reducer.reduce(&event, event.timestamp_millis.unwrap_or(0));
    }
    let text = render_plain(&reducer, 140, 40, GlyphSet::Unicode);
    assert!(
        text.contains("kaboom: the provider exploded"),
        "raw reason missing\n{text}"
    );
    assert!(text.contains("/export"), "export action missing\n{text}");
}

#[test]
fn dropped_events_mark_both_the_footer_and_the_run_record() {
    let mut reducer = Reducer::default();
    reducer.begin_task("Inspect the event sink.");
    for event in events(include_str!("../../tests/fixtures/events-dropped.ndjson")) {
        reducer.reduce(&event, event.timestamp_millis.unwrap_or(0));
    }
    let terminal = live_screen(
        (140, 40),
        &reducer,
        "",
        0,
        &LiveViewOptions {
            dropped: Some(2),
            ..options(GlyphSet::Unicode)
        },
    );
    let text = terminal
        .backend()
        .buffer()
        .content
        .chunks(140)
        .map(|row| {
            row.iter()
                .map(ratatui::buffer::Cell::symbol)
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n");
    for expected in [
        "events 5 · dropped 2 · trace incomplete",
        "run record incomplete",
        "2 events",
    ] {
        assert!(text.contains(expected), "{expected} missing\n{text}");
    }
}

#[test]
fn terminal_state_snapshots_render_at_every_layout_checkpoint() {
    let mut out = String::new();
    let mut cancelled = Reducer::default();
    cancelled.begin_task("Inspect every module for the event sink.");
    for event in events(include_str!("../../tests/fixtures/cancel-mid-batch.ndjson")) {
        cancelled.reduce(&event, event.timestamp_millis.unwrap_or(0));
    }
    push_snapshots(
        &mut out,
        &cancelled,
        "cancelled mid-batch",
        1_760_000_008_000,
    );
    let mut completed = Reducer::default();
    completed.begin_task("Map the event flow across the workspace.");
    for event in events(include_str!(
        "../../tests/fixtures/five-turn-complete.ndjson"
    )) {
        completed.reduce(&event, event.timestamp_millis.unwrap_or(0));
    }
    push_snapshots(
        &mut out,
        &completed,
        "five-turn complete",
        1_760_000_009_000,
    );
    let mut failed = Reducer::default();
    failed.begin_task("Explain the failure.");
    for event in events(include_str!("../../tests/fixtures/auth-rejected.ndjson")) {
        failed.reduce(&event, event.timestamp_millis.unwrap_or(0));
    }
    push_snapshots(&mut out, &failed, "auth rejected", 1_760_000_000_050);
    let path = "tests/snapshots/terminal-states.snap";
    if std::env::var("UPDATE_TUI_SNAPSHOTS").is_ok() {
        std::fs::write(path, &out).unwrap();
    }
    assert_eq!(
        out,
        include_str!("../../tests/snapshots/terminal-states.snap")
    );
}

#[test]
fn retry_after_fixture_uses_the_event_delay() {
    let mut reducer = Reducer::default();
    reducer.begin_task("Explain the retry policy.");
    for event in events(include_str!("../../tests/fixtures/retry-after.ndjson")) {
        let timestamp = event.timestamp_millis.unwrap_or(0);
        reducer.reduce(&event, timestamp);
        if matches!(
            &event.kind,
            loom_core::EventKind::ModelRetry { attempt: 1, .. }
        ) {
            assert_eq!(reducer.retry_wait.as_ref().unwrap().delay_ms, 1_234);
            reducer.tick(timestamp + 1_000);
            assert_eq!(reducer.retry_wait.as_ref().unwrap().remaining_millis(), 234);
        }
    }
}

#[test]
fn esc_during_backoff_cancels_without_starting_another_attempt() {
    let mut reducer = Reducer::default();
    reducer.begin_task("Explain the retry policy.");
    for event in events(include_str!(
        "../../tests/fixtures/esc-during-backoff.ndjson"
    )) {
        reducer.reduce(&event, event.timestamp_millis.unwrap_or(0));
    }
    assert_eq!(
        reducer.task.status,
        Some(loom_core::kernel::session::TaskStatus::Cancelled)
    );
    assert!(!reducer.is_retrying());
    assert_eq!(reducer.retries.len(), 1);
    assert_eq!(reducer.attempt, Some(2));
    assert!(reducer.failure.is_none());
}
