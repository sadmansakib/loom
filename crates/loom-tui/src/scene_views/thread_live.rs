//! Live-task thread: committed turns, streaming output, tool batches and
//! result excerpts. This module reads reducer state only; it performs no I/O.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use loom_core::kernel::agent::tools::DEFAULT_MAX_CONCURRENCY;
use loom_core::kernel::transcript::{Item, ToolCall, ToolResult, ToolStatus};
use ratatui::{
    Frame,
    layout::Rect,
    style::Modifier,
    text::{Line, Span},
};

use crate::{
    glyphs::{self, Glyph},
    reducer::{Reducer, Selection, ToolGroup, ToolState},
    theme,
};

use super::{
    fg, format_compact_tokens, glyph_set,
    thread::{self},
};

const READ_ONLY_TOOLS: [&str; 6] = ["read_file", "search", "list_dir", "grep", "glob", "read"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Rail {
    Committed,
    Provisional,
}

impl Rail {
    fn glyph(self) -> Glyph {
        match self {
            Self::Committed => Glyph::Vertical,
            Self::Provisional => Glyph::Dotted,
        }
    }

    fn color(self) -> ratatui::style::Color {
        match self {
            Self::Committed => theme::THREAD,
            Self::Provisional => theme::DOTTED,
        }
    }
}

#[allow(clippy::too_many_lines, clippy::wildcard_enum_match_arm)] // ordered rendering; Item is non-exhaustive
pub(super) fn draw(
    frame: &mut Frame<'_>,
    area: Rect,
    reducer: &Reducer,
    thread_scroll_back: usize,
    approval_path: Option<&str>,
) {
    let set = glyph_set();
    let width = usize::from(area.width).max(1);
    let mut lines = Vec::new();

    if let Some(prompt) = reducer
        .original_instruction
        .as_deref()
        .or_else(|| reducer.task.display_prompts.first().map(String::as_str))
    {
        lines.push(Line::from(vec![
            Span::styled(
                format!("{} ", glyphs::glyph(Glyph::Prompt, set)),
                fg(theme::AMBER),
            ),
            Span::styled(
                prompt.to_owned(),
                fg(theme::IVORY).add_modifier(Modifier::BOLD),
            ),
        ]));
    }
    let mut rendered_retries = BTreeSet::new();
    let mut rendered_call_ids = BTreeSet::new();
    let mut selected_anchor = None;
    let results = reducer
        .committed_transcript
        .iter()
        .filter_map(|item| match item {
            Item::ToolResult(result) => Some((result.call_id.to_string(), result)),
            _ => None,
        })
        .collect::<BTreeMap<_, _>>();

    let completed = reducer.task.status == Some(loom_core::kernel::session::TaskStatus::Completed);
    let cancelled = reducer.task.status == Some(loom_core::kernel::session::TaskStatus::Cancelled);
    let failed = reducer.task.status == Some(loom_core::kernel::session::TaskStatus::Failed);
    // Completed view: settled turns collapse to one line; ^O expands them all.
    let collapsed = completed && !reducer.expanded.tools;
    let last_turn_key = reducer.execution_turns.keys().next_back().copied();

    for (turn_number, turn) in &reducer.execution_turns {
        let display_turn = turn
            .engine_turn
            .or_else(|| turn.run.is_none().then_some(*turn_number));
        let turn_label =
            display_turn.map_or_else(|| "history".to_owned(), |number| format!("turn {number}"));
        if let Some((_, chars)) = reducer
            .compactions
            .iter()
            .find(|(turn, _)| turn == turn_number)
        {
            lines.push(Line::from(vec![
                Span::styled("── ", fg(theme::THREAD)),
                Span::styled("compacted", fg(theme::AMBER)),
                Span::styled(
                    format!(" · {turn_label} · {chars} chars of handoff summary ──"),
                    fg(theme::DIM),
                ),
            ]));
        }

        let live = display_turn == reducer.turn
            && reducer.task.status == Some(loom_core::kernel::session::TaskStatus::Running);
        let wait = reducer
            .retry_wait
            .as_ref()
            .filter(|wait| wait.turn == Some(*turn_number));
        let retrying = live && wait.is_some();
        let streaming =
            live && (reducer.has_provisional_output() || reducer.provisional.attempt.is_some());
        let has_retries = reducer
            .retries
            .iter()
            .any(|retry| retry.turn == Some(*turn_number));
        let rail = if streaming || retrying || has_retries {
            Rail::Provisional
        } else {
            Rail::Committed
        };
        let turn_selected = matches!(
            reducer.selected,
            Some(Selection::Turn(selected)) if selected == *turn_number
        );
        if turn_selected {
            selected_anchor = Some(lines.len());
        }
        if cancelled && Some(*turn_number) == last_turn_key {
            // The cancelled turn renders as the cancellation ledger: prompts,
            // a stopped node, then every call grouped by how far it got.
            for prompt in &turn.user_inputs {
                lines.push(Line::from(vec![
                    Span::styled(
                        format!("{} ", glyphs::glyph(Glyph::Prompt, set)),
                        fg(theme::AMBER),
                    ),
                    Span::styled(
                        prompt.clone(),
                        fg(theme::IVORY).add_modifier(Modifier::BOLD),
                    ),
                ]));
            }
            let cancelled_anchor = cancelled_turn_block(
                &mut lines,
                reducer,
                *turn_number,
                display_turn,
                width.saturating_sub(2),
                set,
            );
            if selected_anchor.is_none() {
                selected_anchor = Some(cancelled_anchor);
            }
            continue;
        }
        if collapsed && Some(*turn_number) != last_turn_key {
            // One settled line per earlier turn; ^O expands everything.
            lines.push(settled_turn_line(
                *turn_number,
                display_turn,
                width.saturating_sub(2),
                turn_selected,
                reducer,
                set,
            ));
            continue;
        }
        if failed && Some(*turn_number) == last_turn_key {
            // Name the failure on the node; the card below carries the body.
            lines.push(failed_turn_heading(
                *turn_number,
                display_turn,
                width.saturating_sub(2),
                turn_selected,
                reducer,
                set,
            ));
        } else if collapsed {
            // The final turn is the answer; it stays open.
            lines.push(answer_turn_heading(
                *turn_number,
                display_turn,
                width.saturating_sub(2),
                turn_selected,
                reducer,
                set,
            ));
        } else {
            lines.push(turn_heading(
                *turn_number,
                display_turn,
                width.saturating_sub(2),
                streaming,
                retrying,
                turn_selected,
                rail,
                reducer,
                set,
            ));
        }

        if !collapsed {
            for input in &turn.user_inputs {
                lines.push(Line::from(vec![
                    Span::styled(
                        format!("{} ", glyphs::glyph(Glyph::Prompt, set)),
                        fg(theme::AMBER),
                    ),
                    Span::styled(
                        input.as_str().to_owned(),
                        fg(theme::IVORY).add_modifier(Modifier::BOLD),
                    ),
                ]));
            }
        }

        for (retry_index, retry) in reducer
            .retries
            .iter()
            .enumerate()
            .filter(|(_, retry)| retry.turn == Some(*turn_number))
        {
            rendered_retries.insert(retry_index);
            let discarded = retry
                .discarded_reasoning_tokens
                .saturating_add(retry.discarded_text_tokens);
            let mut spans = vec![
                Span::styled(
                    format!(
                        "{} attempt {} · discarded ~{} reasoning tokens · ",
                        glyphs::glyph(Glyph::Retry, set),
                        retry.attempt,
                        format_compact_tokens(discarded)
                    ),
                    fg(theme::DIM),
                ),
                Span::styled(retry.kind.clone(), fg(theme::CORAL)),
            ];
            if let Some(status) = retry.http_status {
                spans.push(Span::styled(format!(" · HTTP {status}"), fg(theme::DIM)));
            }
            lines.push(rail_line(rail, spans));
        }
        if let Some(wait) = wait {
            lines.push(rail_line(
                rail,
                vec![
                    Span::styled(
                        format!(
                            "{} attempt {} · ",
                            glyphs::glyph(Glyph::Spinner, set),
                            wait.next_attempt
                        ),
                        fg(theme::AMBER),
                    ),
                    Span::styled(
                        format!("waiting {}", seconds(wait.remaining_millis())),
                        fg(theme::AMBER).add_modifier(Modifier::BOLD),
                    ),
                    Span::styled(
                        format!(
                            " (backoff {} ±{}%)",
                            seconds(reducer.retry_policy.base_backoff_ms(wait.next_attempt)),
                            reducer.retry_policy.jitter_percent
                        ),
                        fg(theme::DIM),
                    ),
                ],
            ));
            lines.push(rail_line(rail, progress_spans(wait.progress(), width, set)));
        }

        for item in &turn.transcript {
            if let Item::Assistant(message) = item {
                if let Some(reasoning) = message
                    .reasoning
                    .as_ref()
                    .filter(|trace| !trace.text.is_empty())
                {
                    let expanded = live || reducer.expanded.reasoning;
                    let size = thread::reasoning_size(&reasoning.text, reducer, *turn_number);
                    let duration = turn_duration(reducer, *turn_number);
                    let fold = if expanded {
                        Glyph::Collapse
                    } else {
                        Glyph::Expand
                    };
                    lines.push(rail_line(
                        rail,
                        vec![Span::styled(
                            format!("{} reasoning · {size}{duration}", glyphs::glyph(fold, set)),
                            fg(theme::VIOLET).add_modifier(Modifier::ITALIC),
                        )],
                    ));
                    if expanded {
                        let text = if thread::looks_like_structured_json(&reasoning.text) {
                            "(structured output hidden)".to_owned()
                        } else {
                            reasoning.text.clone()
                        };
                        lines.extend(rail_wrapped(rail, &text, width, theme::VIOLET));
                    }
                }
                if !message.content.trim().is_empty() {
                    for line in thread::markdown_lines(&message.content) {
                        lines.push(rail_existing(rail, line));
                    }
                }
                lines.extend(render_tool_batch(
                    reducer,
                    rail,
                    width,
                    Some(&message.tool_calls),
                    approval_path,
                    &results,
                    &mut rendered_call_ids,
                    &mut selected_anchor,
                    lines.len(),
                    set,
                ));
            }
        }

        let uncommitted = reducer
            .tools
            .iter()
            .filter(|(id, _)| {
                reducer.tool_call_turn(id) == Some(*turn_number) && !rendered_call_ids.contains(*id)
            })
            .collect::<Vec<_>>();
        if !uncommitted.is_empty() {
            let read_only = uncommitted
                .iter()
                .all(|(_, tool)| READ_ONLY_TOOLS.contains(&tool.name.as_str()));
            let (active, queued, done) =
                uncommitted
                    .iter()
                    .fold((0, 0, 0), |(active, queued, done), (_, tool)| {
                        match (tool.status, tool.started_at_millis) {
                            (Some(_), _) => (active, queued, done + 1),
                            (None, Some(_)) => (active + 1, queued, done),
                            (None, None) => (active, queued + 1, done),
                        }
                    });
            lines.push(rail_line(
                rail,
                vec![Span::styled(
                    live_batch_label(uncommitted.len(), read_only, active, queued, done),
                    fg(theme::DIM),
                )],
            ));
            for (index, (call_id, tool)) in uncommitted.iter().enumerate() {
                let last = index + 1 == uncommitted.len();
                let selected = matches!(
                    &reducer.selected,
                    Some(Selection::ToolCall { call_id: selected, .. }) if selected == *call_id
                );
                if selected {
                    selected_anchor = Some(lines.len());
                }
                lines.extend(render_live_tool_row(
                    reducer,
                    rail,
                    width,
                    tool.name.as_str(),
                    tool.arguments.as_deref().unwrap_or(""),
                    tool.status,
                    tool.content_head.as_deref(),
                    live_duration(tool, reducer.now_millis),
                    tool.status.is_none() && tool.started_at_millis.is_none(),
                    last,
                    selected,
                    call_id,
                    approval_path.is_some_and(|path| {
                        !path.is_empty()
                            && tool
                                .arguments
                                .as_deref()
                                .is_some_and(|args| args.contains(path))
                    }),
                    set,
                ));
            }
        }

        if live {
            if !reducer.provisional.reasoning.is_empty() {
                let size =
                    thread::reasoning_size(&reducer.provisional.reasoning, reducer, *turn_number);
                lines.push(rail_line(
                    rail,
                    vec![Span::styled(
                        format!("{} reasoning · {size}", glyphs::glyph(Glyph::Collapse, set)),
                        fg(theme::VIOLET).add_modifier(Modifier::ITALIC),
                    )],
                ));
                lines.extend(rail_wrapped_with_cursor(
                    rail,
                    &reducer.provisional.reasoning,
                    width,
                    theme::VIOLET,
                    set,
                ));
            }
            if !reducer.provisional.text.is_empty() {
                let mut rendered = thread::markdown_lines(&reducer.provisional.text);
                if rendered.is_empty() {
                    rendered.push(Line::from(""));
                }
                if let Some(last) = rendered.last_mut() {
                    last.spans.push(Span::styled(
                        streaming_cursor(set),
                        fg(theme::AMBER).add_modifier(Modifier::BOLD),
                    ));
                }
                lines.extend(rendered.into_iter().map(|line| rail_existing(rail, line)));
            }
        }

        lines.push(Line::from(""));
    }

    if reducer.execution_turns.is_empty() {
        for item in &reducer.committed_transcript {
            if let Item::Assistant(message) = item {
                lines.extend(thread::markdown_lines(&message.content));
            }
        }
    }
    if completed && let Some(answer) = reducer.final_answer() {
        lines.push(Line::from(""));
        lines.extend(thread::relevant_files_lines(&answer));
    }
    for (retry_index, retry) in reducer.retries.iter().enumerate() {
        if !rendered_retries.contains(&retry_index) {
            lines.push(Line::from(vec![
                Span::styled(
                    format!(
                        "{} attempt {}",
                        glyphs::glyph(Glyph::Retry, set),
                        retry.attempt
                    ),
                    fg(theme::CORAL),
                ),
                Span::styled(format!(" · {} · discarded", retry.kind), fg(theme::DIM)),
            ]));
        }
    }
    if lines.is_empty() {
        lines.push(Line::from(Span::styled(
            "No task transcript yet. Enter a task to start.",
            fg(theme::DIM),
        )));
    }
    if reducer.task.status == Some(loom_core::kernel::session::TaskStatus::Running) {
        for prompt in reducer.task.display_prompts.iter().skip(1) {
            lines.push(Line::from(vec![
                Span::styled("  ↳ queued · ", fg(theme::AMBER)),
                Span::styled(prompt.as_str(), fg(theme::IVORY)),
            ]));
        }
    }
    if reducer.follow_up_queued && reducer.task.display_prompts.len() <= 1 {
        lines.push(Line::from(Span::styled(
            "follow-up queued for next turn",
            fg(theme::AMBER),
        )));
    }

    thread::render_thread_scrolled_to(frame, area, &lines, thread_scroll_back, selected_anchor);
}

#[allow(clippy::too_many_arguments)] // one heading line assembled from reducer state
fn turn_heading(
    turn_key: u32,
    engine_turn: Option<u32>,
    width: usize,
    streaming: bool,
    retrying: bool,
    selected: bool,
    rail: Rail,
    reducer: &Reducer,
    set: crate::glyphs::GlyphSet,
) -> Line<'static> {
    let label = engine_turn.map_or_else(|| "history".to_owned(), |turn| format!("turn {turn}"));
    let mut spans = vec![
        Span::styled(
            format!("{} ", glyphs::glyph(Glyph::Bullet, set)),
            fg(theme::AMBER),
        ),
        Span::styled(
            label,
            fg(if selected { theme::AMBER } else { theme::DIM }).add_modifier(if selected {
                Modifier::BOLD
            } else {
                Modifier::empty()
            }),
        ),
    ];
    if streaming {
        let attempt = reducer
            .provisional
            .attempt
            .map_or(String::new(), |attempt| format!(" · attempt {attempt}"));
        spans.push(Span::styled(
            format!(
                "  {} streaming{attempt}",
                glyphs::glyph(Glyph::Spinner, set)
            ),
            fg(theme::AMBER),
        ));
    } else if retrying && let Some(wait) = &reducer.retry_wait {
        spans.push(Span::styled(
            format!(
                "  {} retry {} / {}",
                glyphs::glyph(Glyph::Retry, set),
                wait.next_attempt,
                reducer.retry_policy.max_attempts
            ),
            fg(theme::AMBER),
        ));
    }
    let left = spans
        .iter()
        .map(|span| span.content.chars().count())
        .sum::<usize>();
    let right = if retrying {
        "nothing from failed attempts is committed".to_owned()
    } else {
        turn_usage(reducer, turn_key, streaming)
    };
    let gap = width
        .saturating_sub(left)
        .saturating_sub(right.chars().count())
        .saturating_sub(2);
    spans.push(Span::styled(
        format!(" {} ", glyphs::glyph(Glyph::Horizontal, set).repeat(gap)),
        fg(theme::BORDER),
    ));
    spans.push(Span::styled(right, fg(theme::DIM)));
    rail_line(rail, spans)
}

fn turn_usage(reducer: &Reducer, turn_key: u32, streaming: bool) -> String {
    if streaming {
        return "provisional · discarded on retry".to_owned();
    }
    let Some(metrics) = reducer.turn_metrics.get(&turn_key) else {
        return String::new();
    };
    if !metrics.usage_reported {
        return String::new();
    }
    let usage = metrics.usage;
    let input = usage
        .cached_input_tokens
        .filter(|cached| *cached > 0)
        .map_or_else(
            || format!("{} in", format_count(usage.input_tokens)),
            |cached| {
                format!(
                    "{} in ({} cached)",
                    format_count(usage.input_tokens),
                    format_count(cached)
                )
            },
        );
    let mut parts = vec![input];
    if usage.output_tokens > 0 {
        parts.push(format!("{} out", format_count(usage.output_tokens)));
    }
    if let (Some(start), Some(end)) = (metrics.started_at_millis, metrics.completed_at_millis) {
        parts.push(seconds(end.saturating_sub(start)));
    }
    parts.join(" · ")
}

/// One-line summary of a settled turn in the collapsed completed view:
/// `● turn N ✓ 4 calls · 9,870 in · 301 out` with a dim ^O affordance.
/// One cancelled turn's call, projected from transcript + reducer tool map.
struct CancelledCall {
    call_id: String,
    name: String,
    arguments: Option<String>,
    status: Option<ToolStatus>,
    content: Option<String>,
    /// Both timestamps exist only for calls that finished before the cancel.
    duration_ms: Option<u64>,
}

fn cancelled_calls(reducer: &Reducer, turn_key: u32) -> Vec<CancelledCall> {
    let mut calls = Vec::new();
    let mut seen = BTreeSet::new();
    if let Some(turn) = reducer.execution_turns.get(&turn_key) {
        for item in &turn.transcript {
            if let Item::Assistant(message) = item {
                for call in &message.tool_calls {
                    if seen.insert(call.id.to_string()) {
                        calls.push(cancelled_call(reducer, call.id.to_string(), &call.name));
                    }
                }
            }
        }
    }
    for call_id in reducer.tools.keys() {
        if reducer.tool_call_turn(call_id) == Some(turn_key)
            && seen.insert(call_id.clone())
            && let Some(tool) = reducer.tools.get(call_id)
        {
            calls.push(CancelledCall {
                call_id: call_id.clone(),
                name: tool.name.clone(),
                arguments: tool.arguments.clone(),
                status: tool.status,
                content: tool.content_head.clone(),
                duration_ms: None,
            });
        }
    }
    calls
}

fn cancelled_call(reducer: &Reducer, call_id: String, name: &str) -> CancelledCall {
    let tool = reducer.tools.get(&call_id);
    let arguments = tool.map_or_else(|| None, |tool| tool.arguments.clone());
    CancelledCall {
        arguments,
        status: tool.and_then(|tool| tool.status),
        content: tool.and_then(|tool| tool.content_head.clone()),
        duration_ms: tool.and_then(|tool| {
            Some(
                tool.completed_at_millis?
                    .saturating_sub(tool.started_at_millis?),
            )
        }),
        call_id,
        name: name.to_owned(),
    }
}

fn group_of(status: Option<&ToolStatus>) -> ToolGroup {
    match status {
        Some(ToolStatus::Success | ToolStatus::Error(_)) => ToolGroup::Completed,
        Some(ToolStatus::Cancelled { started: true }) => ToolGroup::Interrupted,
        _ => ToolGroup::NotRun,
    }
}

/// True when a tool name is in the known read-only set. Unknown names count
/// as possibly writing; the ledger only claims "read-only" when every call
/// in the turn is known-safe.
fn is_known_read_only(name: &str) -> bool {
    READ_ONLY_TOOLS.contains(&name)
}

/// Renders the cancelled turn: stopped node, tool-class line, the three
/// ledger groups, and the nothing-was-lost notice. Returns the line index
/// of the node line for selection scrolling.
fn cancelled_turn_block<'a>(
    lines: &mut Vec<Line<'a>>,
    reducer: &'a Reducer,
    turn_key: u32,
    display_turn: Option<u32>,
    width: usize,
    set: crate::glyphs::GlyphSet,
) -> usize {
    let turn_label =
        display_turn.map_or_else(|| "history".to_owned(), |number| format!("turn {number}"));
    let anchor = lines.len();
    // Node line: `● turn 4  ⊘ cancelled by you` with committed usage right.
    let usage = turn_usage(reducer, turn_key, false);
    let left = format!(
        "{} {turn_label}  {} cancelled by you",
        glyphs::glyph(Glyph::Bullet, set),
        glyphs::glyph(Glyph::Cancel, set),
    );
    let right = if usage.is_empty() {
        "committed".to_owned()
    } else {
        format!("committed · {usage}")
    };
    let gap = width
        .saturating_sub(left.chars().count() + right.chars().count() + 2)
        .max(1);
    lines.push(Line::from(vec![
        Span::styled(format!("{left}  "), fg(theme::AMBER)),
        Span::raw(" ".repeat(gap.saturating_sub(2))),
        Span::styled(right, fg(theme::DIM)),
    ]));

    let calls = cancelled_calls(reducer, turn_key);
    let read_only = calls.iter().all(|call| is_known_read_only(&call.name));
    let class = if read_only { "read-only " } else { "" };
    lines.push(Line::from(Span::styled(
        format!(
            "{} {class}calls · concurrency bound {DEFAULT_MAX_CONCURRENCY}",
            calls.len()
        ),
        fg(theme::DIM),
    )));

    for group in [
        ToolGroup::Completed,
        ToolGroup::Interrupted,
        ToolGroup::NotRun,
    ] {
        cancelled_group_rows(lines, reducer, &calls, group, width, set);
    }

    lines.extend(cancelled_notice_lines(&calls, turn_key, set));
    lines.push(Line::from(""));
    anchor
}

/// One ledger group: header row, up to three member rows (all rows when the
/// group is expanded), and a `⠇ N more · ^O` collapse tail.
fn cancelled_group_rows(
    lines: &mut Vec<Line<'_>>,
    reducer: &Reducer,
    calls: &[CancelledCall],
    group: ToolGroup,
    width: usize,
    set: crate::glyphs::GlyphSet,
) {
    let members: Vec<&CancelledCall> = calls
        .iter()
        .filter(|call| group_of(call.status.as_ref()) == group)
        .collect();
    if members.is_empty() {
        return;
    }
    let (glyph, color, word) = match group {
        ToolGroup::Completed => (Glyph::Check, theme::SAGE, "completed"),
        ToolGroup::Interrupted => (Glyph::Warning, theme::AMBER, "interrupted"),
        ToolGroup::NotRun => (Glyph::Pending, theme::DIM, "not run"),
    };
    let group_selected = matches!(
        reducer.selected,
        Some(Selection::ToolGroup(selected)) if selected == group
    );
    let mut header_style = fg(color);
    if group_selected {
        header_style = header_style.add_modifier(Modifier::BOLD);
    }
    lines.push(rail_existing(
        Rail::Committed,
        Line::from(Span::styled(
            format!("{} {word} {}", glyphs::glyph(glyph, set), members.len()),
            header_style,
        )),
    ));
    let expanded = reducer.expanded_groups.contains(&group);
    let shown = if expanded {
        &members[..]
    } else {
        &members[..members.len().min(3)]
    };
    for call in shown {
        lines.extend(render_live_tool_row(
            reducer,
            Rail::Committed,
            width,
            &call.name,
            call.arguments.as_deref().unwrap_or("{}"),
            call.status,
            call.content.as_deref(),
            call.duration_ms,
            false,
            false,
            false,
            &call.call_id,
            false,
            set,
        ));
    }
    let hidden = members.len() - shown.len();
    if hidden > 0 {
        lines.push(rail_existing(
            Rail::Committed,
            Line::from(Span::styled(
                format!(
                    "{} {hidden} more {word} · ^O",
                    glyphs::glyph(Glyph::Spinner, set)
                ),
                fg(theme::DIM),
            )),
        ));
    }
}

/// The notice under the ledger. The read-only claim is only made when every
/// interrupted call is provably side-effect free.
fn cancelled_notice_lines(
    calls: &[CancelledCall],
    turn_key: u32,
    set: crate::glyphs::GlyphSet,
) -> Vec<Line<'static>> {
    let completed = calls
        .iter()
        .filter(|call| group_of(call.status.as_ref()) == ToolGroup::Completed)
        .count();
    let interrupted: Vec<&CancelledCall> = calls
        .iter()
        .filter(|call| group_of(call.status.as_ref()) == ToolGroup::Interrupted)
        .collect();
    let writing: Vec<&str> = interrupted
        .iter()
        .filter(|call| !is_known_read_only(&call.name))
        .map(|call| call.name.as_str())
        .collect();
    let safety = if writing.is_empty() {
        Span::styled(
            "Interrupted calls may have side effects. These were read-only, so none did.",
            fg(theme::DIM),
        )
    } else {
        Span::styled(
            format!(
                "Interrupted calls may have side effects: {}. Check the working tree.",
                writing.join(", ")
            ),
            fg(theme::AMBER),
        )
    };
    // Line-based renderer: the amber border reads as thin rules around the
    // notice instead of a widget Block.
    let rule = Span::styled("─".repeat(28), fg(theme::AMBER));
    vec![
        Line::from(rule.clone()),
        Line::from(Span::styled(
            format!(
                "{} Task cancelled. Nothing was lost.",
                glyphs::glyph(Glyph::Cancel, set)
            ),
            fg(theme::AMBER).add_modifier(Modifier::BOLD),
        )),
        Line::from(Span::styled(
            format!(
                "Turn {turn_key} was committed whole: {completed} results for {completed} calls. The next task sees exactly what ran."
            ),
            fg(theme::IVORY),
        )),
        Line::from(safety),
        Line::from(rule),
    ]
}

/// `● turn N ✓ <calls> calls · <in> in · <out> out` — one line per settled
/// turn while the completed view is collapsed.
fn settled_turn_line(
    turn_key: u32,
    engine_turn: Option<u32>,
    width: usize,
    selected: bool,
    reducer: &Reducer,
    set: crate::glyphs::GlyphSet,
) -> Line<'static> {
    let label = engine_turn.map_or_else(|| "history".to_owned(), |turn| format!("turn {turn}"));
    let (calls, errors) = turn_call_outcomes(reducer, turn_key);
    let calls_label = if errors > 0 {
        format!(
            "{calls} calls, {errors} error{}",
            if errors == 1 { "" } else { "s" }
        )
    } else {
        format!("{calls} calls")
    };
    let usage = turn_usage(reducer, turn_key, false);
    let mut summary = format!("{} {calls_label}", glyphs::glyph(Glyph::Check, set));
    if !usage.is_empty() {
        summary.push_str(" · ");
        summary.push_str(&usage);
    }
    let mut spans = vec![
        Span::styled(
            format!("{} ", glyphs::glyph(Glyph::Bullet, set)),
            fg(theme::AMBER),
        ),
        Span::styled(
            label,
            fg(if selected { theme::AMBER } else { theme::DIM }).add_modifier(if selected {
                Modifier::BOLD
            } else {
                Modifier::empty()
            }),
        ),
        Span::styled(format!("  {summary}"), fg(theme::SAGE)),
    ];
    let left = spans
        .iter()
        .map(|span| span.content.chars().count())
        .sum::<usize>();
    let gap = width.saturating_sub(left).saturating_sub(2);
    spans.push(Span::styled(
        format!(" {} ", glyphs::glyph(Glyph::Horizontal, set).repeat(gap)),
        fg(theme::BORDER),
    ));
    spans.push(Span::styled("^O".to_owned(), fg(theme::DIM)));
    rail_line(Rail::Committed, spans)
}

/// Heading of the final turn in the completed view: `● turn N answer` in
/// sage with the committed usage and stop reason right-aligned.
/// `● turn N  ✗ failed · <reason>` — the failed run's last turn. The card
/// under the thread carries the full body; the node names the kind only.
fn failed_turn_heading(
    turn_key: u32,
    engine_turn: Option<u32>,
    width: usize,
    selected: bool,
    reducer: &Reducer,
    set: crate::glyphs::GlyphSet,
) -> Line<'static> {
    let label = engine_turn.map_or_else(|| "history".to_owned(), |turn| format!("turn {turn}"));
    let reason = reducer.failure.as_ref().map_or_else(
        || "failed".to_owned(),
        |failure| format!("failed · {}", failure.title),
    );
    let usage = turn_usage(reducer, turn_key, false);
    let right = if usage.is_empty() {
        String::new()
    } else {
        usage
    };
    let mut spans = vec![
        Span::styled(
            format!("{} ", glyphs::glyph(Glyph::Bullet, set)),
            fg(theme::AMBER),
        ),
        Span::styled(
            label,
            fg(if selected { theme::AMBER } else { theme::DIM }).add_modifier(if selected {
                Modifier::BOLD
            } else {
                Modifier::empty()
            }),
        ),
        Span::styled(
            format!("  {}", glyphs::glyph(Glyph::Cross, set)),
            fg(theme::CORAL),
        ),
        Span::styled(
            format!(" {reason}"),
            fg(theme::CORAL).add_modifier(Modifier::BOLD),
        ),
    ];
    let left = spans
        .iter()
        .map(|span| span.content.chars().count())
        .sum::<usize>();
    let gap = width
        .saturating_sub(left)
        .saturating_sub(right.chars().count())
        .saturating_sub(2);
    spans.push(Span::styled(
        " ".repeat(gap.max(1).saturating_sub(1)),
        fg(theme::DIM),
    ));
    spans.push(Span::styled(right, fg(theme::DIM)));
    rail_line(Rail::Committed, spans)
}

fn answer_turn_heading(
    turn_key: u32,
    engine_turn: Option<u32>,
    width: usize,
    selected: bool,
    reducer: &Reducer,
    set: crate::glyphs::GlyphSet,
) -> Line<'static> {
    let label = engine_turn.map_or_else(|| "history".to_owned(), |turn| format!("turn {turn}"));
    let usage = turn_usage(reducer, turn_key, false);
    let right = if usage.is_empty() {
        "EndTurn".to_owned()
    } else {
        format!("{usage} · EndTurn")
    };
    let mut spans = vec![
        Span::styled(
            format!("{} ", glyphs::glyph(Glyph::Bullet, set)),
            fg(theme::AMBER),
        ),
        Span::styled(
            label,
            fg(if selected { theme::AMBER } else { theme::DIM }).add_modifier(if selected {
                Modifier::BOLD
            } else {
                Modifier::empty()
            }),
        ),
        Span::styled(
            format!("  {}", glyphs::glyph(Glyph::Check, set)),
            fg(theme::SAGE),
        ),
        Span::styled(" answer", fg(theme::SAGE).add_modifier(Modifier::BOLD)),
    ];
    let left = spans
        .iter()
        .map(|span| span.content.chars().count())
        .sum::<usize>();
    let gap = width
        .saturating_sub(left)
        .saturating_sub(right.chars().count())
        .saturating_sub(2);
    spans.push(Span::styled(
        format!(" {} ", glyphs::glyph(Glyph::Horizontal, set).repeat(gap)),
        fg(theme::BORDER),
    ));
    spans.push(Span::styled(right, fg(theme::DIM)));
    rail_line(Rail::Committed, spans)
}

/// Tool calls observed for one turn: (total, errors). Every call the trace
/// shows for the turn is counted once, from transcript bodies or the
/// settled tool states.
fn turn_call_outcomes(reducer: &Reducer, turn_key: u32) -> (usize, usize) {
    let Some(turn) = reducer.execution_turns.get(&turn_key) else {
        return (0, 0);
    };
    let mut call_ids: Vec<String> = Vec::new();
    for item in &turn.transcript {
        if let Item::Assistant(message) = item {
            for call in &message.tool_calls {
                call_ids.push(call.id.to_string());
            }
        }
    }
    for id in reducer.tools.keys() {
        if reducer.tool_call_turn(id) == Some(turn_key) && !call_ids.iter().any(|seen| seen == id) {
            call_ids.push(id.clone());
        }
    }
    let errors = call_ids
        .iter()
        .filter(|id| {
            matches!(
                reducer
                    .tools
                    .get(id.as_str())
                    .and_then(|tool| tool.status.as_ref()),
                Some(ToolStatus::Error(_))
            )
        })
        .count();
    (call_ids.len(), errors)
}

fn turn_duration(reducer: &Reducer, turn: u32) -> String {
    reducer
        .turn_metrics
        .get(&turn)
        .and_then(|metrics| {
            Some(seconds(
                metrics
                    .completed_at_millis?
                    .saturating_sub(metrics.started_at_millis?),
            ))
        })
        .map_or(String::new(), |duration| format!(" · {duration}"))
}

fn progress_spans(progress: f64, width: usize, set: crate::glyphs::GlyphSet) -> Vec<Span<'static>> {
    let bar_width = width.saturating_sub(6).max(4);
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_precision_loss
    )]
    let filled = ((progress.clamp(0.0, 1.0) * bar_width as f64).round() as usize).min(bar_width);
    let glyph = glyphs::glyph(Glyph::Horizontal, set);
    vec![
        Span::styled(format!("    {}", glyph.repeat(filled)), fg(theme::AMBER)),
        Span::styled(glyph.repeat(bar_width - filled), fg(theme::DOTTED)),
    ]
}

fn seconds(millis: u64) -> String {
    #[allow(clippy::cast_precision_loss)]
    let seconds = millis as f64 / 1000.0;
    if seconds >= 10.0 {
        format!("{seconds:.0} s")
    } else {
        format!("{seconds:.1} s")
    }
}

fn format_count(tokens: u64) -> String {
    let digits = tokens.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (index, character) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            out.push(',');
        }
        out.push(character);
    }
    out
}

fn batch_label(count: usize, read_only: bool) -> String {
    let noun = if read_only {
        "read-only call"
    } else {
        "tool call"
    };
    let plural = if count == 1 { "" } else { "s" };
    format!("{count} {noun}{plural}")
}

fn live_batch_label(
    count: usize,
    read_only: bool,
    active: usize,
    queued: usize,
    done: usize,
) -> String {
    let mut label = batch_label(count, read_only);
    if active == 0 && queued == 0 {
        return label;
    }
    if active > 0 {
        let _ = write!(label, " · {active} active");
    }
    if queued > 0 {
        let _ = write!(label, " · {queued} queued");
    }
    if done > 0 {
        let _ = write!(label, " · {done} done");
    }
    label
}

#[allow(clippy::too_many_arguments)] // one row of the event stream
fn render_tool_batch(
    reducer: &Reducer,
    rail: Rail,
    width: usize,
    calls: Option<&[ToolCall]>,
    approval_path: Option<&str>,
    results: &BTreeMap<String, &ToolResult>,
    rendered: &mut BTreeSet<String>,
    selected_anchor: &mut Option<usize>,
    line_base: usize,
    set: crate::glyphs::GlyphSet,
) -> Vec<Line<'static>> {
    let Some(calls) = calls.filter(|calls| !calls.is_empty()) else {
        return Vec::new();
    };
    let live = reducer.task.status == Some(loom_core::kernel::session::TaskStatus::Running);
    let (active, queued, done) = calls
        .iter()
        .fold((0, 0, 0), |(active, queued, done), call| {
            let call_id = call.id.to_string();
            let state = reducer.tools.get(&call_id);
            let has_result = results.contains_key(&call_id);
            if state.and_then(|tool| tool.status).is_some() || has_result {
                (active, queued, done + 1)
            } else if state.is_some_and(|tool| tool.started_at_millis.is_some()) {
                (active + 1, queued, done)
            } else if live {
                (active, queued + 1, done)
            } else {
                (active, queued, done)
            }
        });
    let mut lines = vec![rail_line(
        rail,
        vec![Span::styled(
            live_batch_label(
                calls.len(),
                calls
                    .iter()
                    .all(|call| READ_ONLY_TOOLS.contains(&call.name.as_str())),
                active,
                queued,
                done,
            ),
            fg(theme::DIM),
        )],
    )];
    for (index, call) in calls.iter().enumerate() {
        let call_id = call.id.to_string();
        rendered.insert(call_id.clone());
        let state = reducer.tools.get(&call_id);
        let result = results.get(&call_id).copied();
        let status = state
            .and_then(|tool| tool.status)
            .or(result.map(|r| r.status));
        let content = state
            .and_then(|tool| tool.content_head.as_deref())
            .or(result.map(|result| result.content.as_str()));
        let selected = matches!(
            &reducer.selected,
            Some(Selection::ToolCall { call_id: selected, .. }) if selected == &call_id
        );
        if selected {
            *selected_anchor = Some(line_base + lines.len());
        }
        lines.extend(render_live_tool_row(
            reducer,
            rail,
            width,
            call.name.as_str(),
            &call.arguments.to_string(),
            status,
            content,
            state.and_then(|tool| live_duration(tool, reducer.now_millis)),
            live && status.is_none()
                && result.is_none()
                && state.is_none_or(|tool| tool.started_at_millis.is_none()),
            index + 1 == calls.len(),
            selected,
            &call_id,
            approval_path
                .is_some_and(|path| !path.is_empty() && call.arguments.to_string().contains(path)),
            set,
        ));
    }
    lines
}

#[allow(
    clippy::too_many_arguments,
    clippy::too_many_lines,
    clippy::fn_params_excessive_bools
)] // one row plus optional excerpt
fn render_live_tool_row(
    reducer: &Reducer,
    rail: Rail,
    width: usize,
    name: &str,
    raw_arguments: &str,
    status: Option<ToolStatus>,
    content: Option<&str>,
    duration: Option<u64>,
    queued: bool,
    last: bool,
    selected: bool,
    call_id: &str,
    awaiting: bool,
    set: crate::glyphs::GlyphSet,
) -> Vec<Line<'static>> {
    let queued = queued && status.is_none();
    let (marker, color, running) = if awaiting && status.is_none() {
        (Glyph::Needs, theme::AMBER, false)
    } else {
        match status {
            Some(ToolStatus::Success) => (Glyph::Check, theme::SAGE, false),
            Some(ToolStatus::Error(_)) => (Glyph::Cross, theme::CORAL, false),
            Some(ToolStatus::Cancelled { started: true }) => (Glyph::Warning, theme::AMBER, false),
            Some(ToolStatus::Cancelled { started: false }) => (Glyph::Pending, theme::DIM, false),
            Some(_) => (Glyph::Check, theme::DIM, false),
            None if queued => (Glyph::Pending, theme::DIM, false),
            None => (Glyph::Spinner, theme::AMBER, true),
        }
    };
    let branch = if last {
        Glyph::BranchLast
    } else {
        Glyph::Branch
    };
    let argument = tool_argument(raw_arguments);
    let mut summary = tool_summary(name, status, content, running);
    if awaiting && status.is_none() {
        "awaiting".clone_into(&mut summary);
    } else if queued {
        "queued".clone_into(&mut summary);
    }
    let duration = duration.map_or(String::new(), |millis| format!("{millis} ms"));
    let right_width = summary.chars().count()
        + if duration.is_empty() {
            0
        } else {
            duration.chars().count() + 2
        };
    let fixed = 2
        + glyphs::glyph(branch, set).chars().count()
        + 1
        + glyphs::glyph(marker, set).chars().count()
        + 1
        + name.chars().count()
        + 2;
    let arg_limit = width.saturating_sub(fixed + right_width + 2).max(4);
    let argument = thread::truncate_chars(&argument, arg_limit);
    let gap = width
        .saturating_sub(fixed + argument.chars().count() + right_width)
        .max(1);
    let summary_color = if matches!(status, Some(ToolStatus::Error(_))) {
        theme::CORAL
    } else if awaiting && status.is_none() {
        theme::AMBER
    } else {
        theme::DIM
    };
    let mut spans = vec![
        rail_span(rail),
        Span::styled(
            format!("{} ", glyphs::glyph(branch, set)),
            fg(if selected { theme::AMBER } else { theme::DIM }),
        ),
        Span::styled(format!("{} ", glyphs::glyph(marker, set)), fg(color)),
        Span::styled(
            name.to_owned(),
            fg(theme::BLUE).add_modifier(Modifier::BOLD),
        ),
        Span::styled(format!("  {argument}"), fg(theme::IVORY)),
        Span::styled(" ".repeat(gap), fg(theme::BG)),
        Span::styled(summary, fg(summary_color)),
    ];
    if !duration.is_empty() {
        spans.push(Span::styled(format!("  {duration}"), fg(theme::DIM)));
    }
    let mut lines = vec![Line::from(spans)];

    if matches!(status, Some(ToolStatus::Error(_)))
        && let Some(message) = content.and_then(first_error_line)
    {
        lines.push(rail_line(
            rail,
            vec![Span::styled(
                format!("  model sees: error: {message}"),
                fg(theme::DIM),
            )],
        ));
    }

    let expanded = reducer.expanded_result.as_deref() == Some(call_id);
    if selected || expanded {
        lines.extend(result_excerpt(rail, width, content, expanded, set));
    }
    lines
}

fn tool_summary(
    name: &str,
    status: Option<ToolStatus>,
    content: Option<&str>,
    running: bool,
) -> String {
    if let Some(ToolStatus::Error(failure)) = status {
        return failure_title(failure);
    }
    if running {
        return String::new();
    }
    let Some(content) = content.filter(|content| !content.trim().is_empty()) else {
        return String::new();
    };
    match name {
        "read_file" | "read" => numbered_summary(content).map_or_else(
            || first_line(content),
            |(range, bytes)| format!("{range} · {bytes}"),
        ),
        "list_dir" => {
            let entries = content
                .lines()
                .filter(|line| !line.trim().is_empty())
                .count();
            format!("{entries} entries")
        }
        _ => first_line(content),
    }
}

fn numbered_summary(content: &str) -> Option<(String, String)> {
    let (header, body) = content.split_once('\n')?;
    let lines = header.trim_end().strip_suffix(" lines")?;
    let count = lines.rsplit_once(' ')?.1.parse::<usize>().ok()?;
    let mut first = None;
    let mut last = None;
    for line in body.lines() {
        let Some((number, _)) = line.split_once('\t') else {
            continue;
        };
        let Ok(number) = number.trim().parse::<usize>() else {
            continue;
        };
        first.get_or_insert(number);
        last = Some(number);
    }
    let (first, last) = (first?, last?);
    let bytes = content.len();
    Some((format!("{first}-{last} of {count}"), format_bytes(bytes)))
}

fn format_bytes(bytes: usize) -> String {
    #[allow(clippy::cast_precision_loss)]
    if bytes >= 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    } else {
        format!("{bytes} B")
    }
}

fn first_line(content: &str) -> String {
    content
        .lines()
        .find(|line| !line.trim().is_empty())
        .map_or_else(String::new, |line| thread::truncate_chars(line, 48))
}

fn first_error_line(content: &str) -> Option<String> {
    let line = content.lines().find(|line| !line.trim().is_empty())?;
    Some(line.trim().trim_start_matches("error:").trim().to_owned())
}

fn failure_title(failure: loom_core::kernel::transcript::ToolFailure) -> String {
    use loom_core::kernel::transcript::ToolFailure;
    match failure {
        ToolFailure::UnknownTool => "UnknownTool",
        ToolFailure::NotExposed => "NotExposed",
        ToolFailure::InvalidInput => "InvalidInput",
        ToolFailure::Execution => "Execution",
        ToolFailure::Timeout => "Timeout",
        ToolFailure::RepeatedCall => "RepeatedCall",
        ToolFailure::Declined => "Declined",
        _ => "Error",
    }
    .to_owned()
}

fn tool_argument(raw: &str) -> String {
    if let Ok(value) = serde_json::from_str::<serde_json::Value>(raw)
        && let Some(object) = value.as_object()
    {
        for key in ["path", "pattern", "query", "command"] {
            if let Some(value) = object.get(key).and_then(serde_json::Value::as_str) {
                return value.to_owned();
            }
        }
    }
    thread::concise_arguments(raw)
}

fn result_excerpt(
    rail: Rail,
    width: usize,
    content: Option<&str>,
    expanded: bool,
    set: crate::glyphs::GlyphSet,
) -> Vec<Line<'static>> {
    let Some(content) = content.filter(|content| !content.trim().is_empty()) else {
        return Vec::new();
    };
    let rows = numbered_rows(content);
    let total = rows.len();
    let cap = if expanded { 16 } else { 3 };
    let mut lines = Vec::new();
    if let Some(header) = content
        .lines()
        .next()
        .filter(|line| line.trim_end().ends_with(" lines"))
    {
        lines.push(rail_line(
            rail,
            vec![Span::styled(format!("  {}", header.trim()), fg(theme::DIM))],
        ));
    }
    for (number, text) in rows.iter().take(cap) {
        let style = if text.trim_start().starts_with("//") || text.trim_start().starts_with('#') {
            theme::DIM
        } else {
            theme::IVORY
        };
        lines.push(rail_line(
            rail,
            vec![
                Span::styled(format!("  {number} │ "), fg(theme::DIM)),
                Span::styled(
                    thread::truncate_chars(text, width.saturating_sub(8)),
                    fg(style),
                ),
            ],
        ));
    }
    let remaining = total.saturating_sub(cap);
    let action = if expanded {
        format!("{} collapse", glyphs::glyph(Glyph::Collapse, set))
    } else {
        format!("{} expand", glyphs::glyph(Glyph::Expand, set))
    };
    let marker = if remaining == 0 {
        format!("  ^O {action}")
    } else {
        format!("  … {remaining} more lines · ^O {action}")
    };
    lines.push(rail_line(rail, vec![Span::styled(marker, fg(theme::DIM))]));
    lines
}

fn numbered_rows(content: &str) -> Vec<(usize, String)> {
    let mut rows = Vec::new();
    let mut lines = content.lines();
    let mut first = true;
    for line in lines.by_ref() {
        if first && line.trim_end().ends_with(" lines") {
            first = false;
            continue;
        }
        first = false;
        if let Some((number, text)) = line.split_once('\t')
            && let Ok(number) = number.trim().parse::<usize>()
        {
            rows.push((number, text.to_owned()));
            continue;
        }
        let number = rows.len() + 1;
        rows.push((number, line.to_owned()));
    }
    rows
}

fn live_duration(tool: &ToolState, now_millis: u64) -> Option<u64> {
    let start = tool.started_at_millis?;
    Some(
        tool.completed_at_millis
            .unwrap_or(now_millis)
            .saturating_sub(start),
    )
}

fn rail_span(rail: Rail) -> Span<'static> {
    Span::styled(
        format!("{} ", glyphs::glyph(rail.glyph(), glyph_set())),
        fg(rail.color()),
    )
}

fn rail_line(rail: Rail, spans: Vec<Span<'static>>) -> Line<'static> {
    let mut all = Vec::with_capacity(spans.len() + 1);
    all.push(rail_span(rail));
    all.extend(spans);
    Line::from(all)
}

fn rail_existing(rail: Rail, line: Line<'static>) -> Line<'static> {
    let mut spans = Vec::with_capacity(line.spans.len() + 1);
    spans.push(rail_span(rail));
    spans.extend(line.spans);
    Line::from(spans)
}

fn rail_wrapped(
    rail: Rail,
    text: &str,
    width: usize,
    color: ratatui::style::Color,
) -> Vec<Line<'static>> {
    wrap_text(text, width.saturating_sub(2))
        .into_iter()
        .map(|line| {
            rail_line(
                rail,
                vec![Span::styled(line, fg(color).add_modifier(Modifier::ITALIC))],
            )
        })
        .collect()
}

fn rail_wrapped_with_cursor(
    rail: Rail,
    text: &str,
    width: usize,
    color: ratatui::style::Color,
    set: crate::glyphs::GlyphSet,
) -> Vec<Line<'static>> {
    let mut lines = rail_wrapped(rail, text, width, color);
    if let Some(last) = lines.last_mut() {
        last.spans.push(Span::styled(
            streaming_cursor(set),
            fg(theme::AMBER).add_modifier(Modifier::BOLD),
        ));
    }
    lines
}

fn wrap_text(text: &str, width: usize) -> Vec<String> {
    let width = width.max(1);
    let mut lines = Vec::new();
    for logical in text.lines() {
        if logical.is_empty() {
            lines.push(String::new());
            continue;
        }
        let mut line = String::new();
        for word in logical.split_whitespace() {
            let word_width = word.chars().count();
            if !line.is_empty() && line.chars().count() + 1 + word_width > width {
                lines.push(line.clone());
                line.clear();
            }
            if word_width > width {
                for chunk in word.chars().collect::<Vec<_>>().chunks(width) {
                    if !line.is_empty() {
                        lines.push(line.clone());
                        line.clear();
                    }
                    line.extend(chunk);
                    if line.chars().count() >= width {
                        lines.push(line.clone());
                        line.clear();
                    }
                }
            } else {
                if !line.is_empty() {
                    line.push(' ');
                }
                line.push_str(word);
            }
        }
        lines.push(line);
    }
    if lines.is_empty() {
        lines.push(String::new());
    }
    lines
}

fn streaming_cursor(set: crate::glyphs::GlyphSet) -> &'static str {
    if set == crate::glyphs::GlyphSet::Unicode {
        "▌"
    } else {
        "|"
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::glyphs::GlyphSet;

    fn row_text(queued: bool) -> String {
        let lines = render_live_tool_row(
            &Reducer::default(),
            Rail::Provisional,
            80,
            "read_file",
            "",
            None,
            None,
            None,
            queued,
            true,
            false,
            "call-1",
            false,
            GlyphSet::Unicode,
        );
        lines
            .iter()
            .flat_map(|line| line.spans.iter().map(|span| span.content.as_ref()))
            .collect()
    }

    #[test]
    fn live_batch_label_reports_each_phase() {
        assert_eq!(
            live_batch_label(3, true, 1, 1, 1),
            "3 read-only calls · 1 active · 1 queued · 1 done"
        );
        assert_eq!(
            live_batch_label(1, false, 1, 0, 0),
            "1 tool call · 1 active"
        );
        assert_eq!(
            live_batch_label(2, false, 0, 0, 2),
            "2 tool calls",
            "a settled batch needs no live counts"
        );
    }

    #[test]
    fn queued_calls_do_not_spin() {
        assert!(row_text(true).contains("queued"));
        assert!(!row_text(false).contains("queued"));
    }

    #[test]
    fn live_duration_advances_and_freezes_on_completion() {
        let mut tool = ToolState {
            name: "read_file".to_owned(),
            arguments: None,
            status: None,
            content_head: None,
            started_at_millis: Some(1_000),
            completed_at_millis: None,
        };
        assert_eq!(live_duration(&tool, 2_500), Some(1_500));
        tool.completed_at_millis = Some(1_800);
        assert_eq!(live_duration(&tool, 9_999), Some(800));
    }
}
