use std::env;
use std::time::Duration;

use loom_core::kernel::session::TaskStatus;
use ratatui::{
    Frame,
    layout::{Alignment, Constraint, Direction, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, Clear, Paragraph, Wrap},
};

mod failure_cards;
pub(crate) mod sidebar;
mod thread;
mod thread_live;
mod wrap;

use sidebar::{draw_runtime_sidebar, draw_scene_sidebar};
use thread::draw_reducer_thread;

/// Sidebar width in columns for the wide (>=120) and overlay layouts.
pub(crate) const SIDEBAR_WIDTH: u16 = 38;

use crate::{
    glyphs::{self, Glyph, GlyphSet},
    picker::{ModelPricing, PickerState},
    recent::RecentSession,
    reducer::Reducer,
    theme,
};

/// Data-free preview routes. They render the same shell without fabricating task state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scene {
    /// Empty main task view.
    Main,
    /// Empty cancellation-state view.
    Cancel,
    /// Empty retry-state view.
    Retry,
    /// Empty completion-state view.
    Complete,
    /// Empty model picker.
    Picker,
    /// Keyboard and event mapping guide.
    Help,
    /// Design spec: palette, glyphs, grid and recipe.
    Spec,
    /// Narrow (under 90 columns) layout.
    Narrow,
    /// `/compact` notice hidden under the `/context` modal.
    CompactA,
    /// The compact notice revealed in the status bar after Esc.
    CompactB,
}

/// Establish the application's ground colour across the whole frame before
/// any widget runs. Ratatui patches styles cell by cell, so a region that no
/// widget touches — or a widget with empty lines / unstyled spans — keeps the
/// terminal's own default background. Ghostty's default differs from our
/// near-black ground, which shows up as grey rectangles. Painting the base
/// first makes every region own its background, in every terminal.
pub(crate) fn paint_base(frame: &mut Frame<'_>) {
    frame.render_widget(
        Block::default().style(Style::default().bg(adapt_color(theme::BG))),
        frame.area(),
    );
}

/// Render a `--scene` route without inventing task history or runtime metrics.
pub fn draw(frame: &mut Frame<'_>, scene: Scene) {
    paint_base(frame);
    match scene {
        Scene::Main | Scene::Cancel | Scene::Retry | Scene::Complete => {
            draw_live(
                frame,
                &Reducer::default(),
                "",
                0,
                LiveViewOptions {
                    scene: Some(scene),
                    ..LiveViewOptions::default()
                },
            );
        }
        Scene::Help => draw_help(frame),
        Scene::Picker => draw_empty_picker(frame),
        Scene::Spec => crate::wireframe_scenes::draw_spec(frame),
        Scene::Narrow => crate::wireframe_scenes::draw_narrow(frame),
        Scene::CompactA => crate::wireframe_scenes::draw_compact_a(frame),
        Scene::CompactB => crate::wireframe_scenes::draw_compact_b(frame),
    }
}

/// Defaults and permissions shown on the idle sidebar. The TUI does not
/// invent these: [`IdleFacts::resolve`] reads the engine config, the saved
/// writes choice, and the workspace's command policy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IdleFacts {
    pub tool_call_budget: Option<u32>,
    pub wall_budget: Option<Duration>,
    pub read_permission: &'static str,
    pub write_permission: &'static str,
    pub shell_permission: &'static str,
}

impl IdleFacts {
    /// The budgets and permissions the next task will run with.
    ///
    /// `session_allow` is the operator's `a` answer for this TUI run. Reads
    /// the trust store and the command manifest, so callers cache the result
    /// instead of resolving per frame.
    pub(crate) fn resolve(config: &loom_core::EngineConfig, session_allow: bool) -> Self {
        use loom_core::tools::policy::{CommandPolicy, PolicyVerdict};
        let writes_allowed =
            session_allow || loom_core::tools::trust::writes_allowed(&config.workspace);
        Self {
            tool_call_budget: config.task_budget.max_tool_calls,
            wall_budget: config.task_budget.max_wall_time,
            write_permission: if writes_allowed { "allowed" } else { "ask" },
            // The verdict for programs the manifest has no rule for; ruled
            // programs always run and denied ones never do.
            shell_permission: match CommandPolicy::from_manifest(&config.workspace)
                .map(|policy| policy.unknown_verdict())
            {
                Ok(PolicyVerdict::Allow) => "sandboxed",
                Ok(PolicyVerdict::Ask) => "ask",
                Ok(PolicyVerdict::Deny) => "listed only",
                Ok(_) => "manifest policy",
                Err(_) => "invalid manifest",
            },
            ..Self::default()
        }
    }
}

/// The wireframe's sample values.
impl Default for IdleFacts {
    fn default() -> Self {
        Self {
            tool_call_budget: None,
            wall_budget: None,
            // Wireframe: `read 4 on`. Pinned to the built-in read-tool count by a test.
            read_permission: "5 on",
            write_permission: "ask",
            shell_permission: "ask",
        }
    }
}

#[derive(Default, Clone, Copy)]
pub struct LiveViewOptions<'a> {
    pub sidebar_visible: bool,
    pub elapsed: Option<Duration>,
    pub dropped: Option<u64>,
    pub workspace: Option<&'a str>,
    pub session_id: Option<&'a str>,
    pub model: Option<&'a str>,
    pub effort: Option<&'a str>,
    pub thinking: Option<&'a str>,
    /// Task mode shown under TASK, e.g. `read-only`.
    pub task_mode: Option<&'a str>,
    /// Human label shown under TASK, e.g. `benchmark B1`.
    pub task_label: Option<&'a str>,
    /// Billing period label, `off-peak` or `peak`.
    pub billing_period: Option<&'a str>,
    pub turn_limit: Option<u32>,
    pub thread_scroll_back: usize,
    pub sidebar_scroll_back: usize,
    pub file_suggestions: &'a [String],
    pub recent: &'a [RecentSession],
    /// Write awaiting the operator; drawn as an amber box over the thread.
    pub approval: Option<&'a crate::approval::Request>,
    /// One-line status message (`/export` result, `/compact` note).
    pub notice: Option<&'a str>,
    /// Highlighted row while the `/` command palette is open.
    pub palette_selected: usize,
    pub pricing: Option<ModelPricing>,
    pub scene: Option<Scene>,
    /// Idle budget and permission summary; defaults are the TUI policy.
    pub idle: IdleFacts,
    /// Test/static override. `None` reads `LOOM_ASCII` at draw time.
    pub glyph_set: Option<GlyphSet>,
    /// Test/static override. `None` renders truecolor.
    pub depth: Option<theme::Depth>,
    /// Skip the composer cursor when an overlay modal owns the frame.
    pub hide_cursor: bool,
}

#[allow(clippy::large_types_passed_by_value)] // one options value per frame
pub fn draw_live(
    frame: &mut Frame<'_>,
    reducer: &Reducer,
    input: &str,
    cursor: usize,
    options: LiveViewOptions<'_>,
) {
    draw_live_scrolled(frame, reducer, input, cursor, options);
}

#[allow(clippy::too_many_lines)] // ordered layout composition for the live screen
#[allow(clippy::large_types_passed_by_value)]
pub fn draw_live_scrolled(
    frame: &mut Frame<'_>,
    reducer: &Reducer,
    input: &str,
    cursor: usize,
    options: LiveViewOptions<'_>,
) {
    let LiveViewOptions {
        sidebar_visible,
        elapsed,
        dropped,
        thread_scroll_back,
        file_suggestions,
        pricing,
        scene,
        recent,
        approval,
        ..
    } = options;
    set_depth(options.depth.unwrap_or(theme::Depth::TrueColor));
    let set = options.glyph_set.unwrap_or_else(glyph_set);
    paint_base(frame);
    let area = frame.area();
    let compact = area.width < 90;
    let wide = area.width >= 120;
    let terminal = matches!(
        reducer.task.status,
        Some(TaskStatus::Completed | TaskStatus::Failed | TaskStatus::Cancelled)
    );
    let prompt_label = if approval.is_some() {
        "Task paused. Answer the prompt above, or type to queue a follow-up."
    } else if reducer.task.status == Some(TaskStatus::Running) {
        "Task running. Type to queue a follow-up."
    } else if terminal {
        "Next task in this session…"
    } else {
        "Describe a task…"
    };
    let prompt_display = if input.is_empty() {
        prompt_label
    } else {
        input
    };
    let queue_count = if reducer.task.status == Some(TaskStatus::Running) {
        reducer.task.display_prompts.len().saturating_sub(1)
    } else {
        0
    };
    let input_rows = u16::try_from(input.lines().count().clamp(1, 3)).unwrap_or(3);
    // The `/` palette replaces the @file suggestion slot while open.
    let palette_open = crate::palette::is_open(input);
    let suggestion_height = if palette_open {
        u16::try_from(crate::palette::matching(input).len().min(9) + 3).unwrap_or(12)
    } else if file_suggestions.is_empty() {
        0
    } else {
        u16::try_from(file_suggestions.len().min(5)).unwrap_or(5) + 2
    };
    let header_height = 1;
    let rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(header_height),
            Constraint::Min(5),
            Constraint::Length(
                input_rows + suggestion_height + 4 + u16::from(options.notice.is_some()),
            ),
        ])
        .split(area);
    draw_live_header(frame, rows[0], reducer, scene, &options, set);
    let footer = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(
                suggestion_height.min(rows[2].height.saturating_sub(input_rows + 4)),
            ),
            Constraint::Length(input_rows + 2),
            Constraint::Length(1),
            Constraint::Length(u16::from(options.notice.is_some())),
            Constraint::Min(0),
        ])
        .split(rows[2]);
    let show_sidebar = wide || (area.width >= 90 && sidebar_visible);
    let body = if wide {
        Layout::default()
            .direction(Direction::Horizontal)
            .constraints([Constraint::Min(65), Constraint::Length(SIDEBAR_WIDTH)])
            .split(rows[1])
    } else {
        Layout::default()
            .direction(Direction::Horizontal)
            .constraints([Constraint::Percentage(100)])
            .split(rows[1])
    };
    // The wireframes inset the thread, composer and footer by one text
    // margin; full-bleed chrome is the one thing that reads as unfinished.
    let gutter = |area: Rect| Rect {
        x: area.x.saturating_add(2),
        width: area.width.saturating_sub(4),
        ..area
    };
    let panel_height = if reducer.is_retrying() && body[0].height >= 9 {
        4
    } else {
        0
    };
    let failure_height = if reducer.failure.is_some() && body[0].height >= 14 {
        if body[0].width >= 120 { 7 } else { 9 }
    } else {
        0
    };
    let main = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Min(5),
            Constraint::Length(panel_height),
            Constraint::Length(failure_height),
        ])
        .split(body[0]);
    let thread_area = gutter(main[0]);
    if reducer.execution_turns.is_empty()
        && reducer.original_instruction.is_none()
        && reducer.task.display_prompts.is_empty()
        && !reducer.restored
        && scene.is_none()
    {
        draw_idle_home(frame, thread_area, recent, set);
    } else {
        draw_reducer_thread(
            frame,
            thread_area,
            reducer,
            compact,
            thread_scroll_back,
            scene,
            options.approval.map(crate::approval::Request::label),
        );
    }
    if panel_height > 0 {
        draw_retry_panel(frame, gutter(main[1]));
    }
    if failure_height > 0
        && let Some(failure) = &reducer.failure
    {
        failure_cards::draw(frame, gutter(main[2]), failure);
    }
    let composer = gutter(footer[1]);
    let (cursor_x, cursor_y, prompt_scroll) = prompt_cursor(input, cursor, composer);
    if let Some(request) = options.approval {
        draw_approval_box(frame, thread_area, request);
    }
    if !options.hide_cursor {
        frame.set_cursor_position((cursor_x, cursor_y));
    }
    let mut prompt_spans = vec![
        Span::styled(
            format!("{} ", glyphs::glyph(Glyph::Prompt, set)),
            fg(theme::AMBER).add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            prompt_display,
            if input.is_empty() {
                fg(theme::DIM)
            } else {
                fg(theme::IVORY).add_modifier(Modifier::BOLD)
            },
        ),
    ];
    let show_queue = reducer.task.status == Some(TaskStatus::Running);
    // Terminal states replace the queue count with a history note: the
    // session keeps everything committed, the run is what ended.
    let history_note = if terminal {
        let turns = reducer.committed_turns();
        match reducer.task.status {
            Some(TaskStatus::Completed) => Some(format!("history: {turns} turns")),
            Some(TaskStatus::Cancelled) => Some(format!("session keeps {turns} turns of history")),
            Some(TaskStatus::Failed) => reducer
                .failure
                .as_ref()
                .map(|failure| format!("session intact at turn {}", failure.intact_turn)),
            _ => None,
        }
    } else {
        None
    };
    let composer_note = if show_queue {
        Some(format!("queued {queue_count}"))
    } else {
        history_note
    };
    if let Some(note) = composer_note {
        // Right-align the note on the composer's first line.
        let first_line = prompt_display.lines().next().unwrap_or("").chars().count();
        let inner = usize::from(composer.width.saturating_sub(2));
        let pad = inner.saturating_sub(first_line + 2 + note.chars().count());
        prompt_spans.push(Span::raw(" ".repeat(pad)));
        prompt_spans.push(Span::styled(note, fg(theme::DIM)));
    }
    frame.render_widget(
        Paragraph::new(Line::from(prompt_spans))
            .block(
                Block::default()
                    .borders(Borders::ALL)
                    .border_style(fg(theme::AMBER)),
            )
            .style(Style::default().bg(theme::BG))
            .scroll((prompt_scroll, 0))
            .wrap(Wrap { trim: false }),
        composer,
    );
    if palette_open && footer[0].height > 0 {
        draw_palette(frame, footer[0], input, options.palette_selected, set);
    } else if !file_suggestions.is_empty() && footer[0].height > 0 {
        let suggestions = file_suggestions
            .iter()
            .map(|path| Line::from(Span::styled(format!("  @{path}"), fg(theme::BLUE))))
            .collect::<Vec<_>>();
        frame.render_widget(
            Paragraph::new(suggestions)
                .block(
                    Block::default()
                        .title(" FILES · Tab completes ")
                        .borders(Borders::LEFT | Borders::RIGHT | Borders::TOP | Borders::BOTTOM)
                        .border_style(fg(theme::BORDER)),
                )
                .style(Style::default().bg(theme::BG)),
            footer[0],
        );
    }
    let footer_area = gutter(footer[2]);
    let (counters, counter_color) = if scene.is_some() {
        (String::new(), theme::DIM)
    } else {
        match dropped {
            Some(dropped) if dropped > 0 => (
                format!(
                    "events {} · dropped {dropped} · trace incomplete",
                    reducer.event_count
                ),
                theme::CORAL,
            ),
            Some(dropped) => (
                format!("events {} · dropped {dropped}", reducer.event_count),
                theme::DIM,
            ),
            // Idle has no sink yet; zero events is a fact, not missing data.
            None if reducer.task.status.is_none() => (
                format!("events {} · dropped 0", reducer.event_count),
                theme::DIM,
            ),
            None => ("events unavailable".to_owned(), theme::DIM),
        }
    };
    let footer_hint = if scene.is_some() {
        key_hint_line(&[
            ("Enter", "start task"),
            ("Tab", "@file"),
            ("F2", "models"),
            ("F1", "help"),
        ])
    } else if compact {
        // Narrow keeps one hint only; the counters share the status row.
        key_hint_line(&[("/help", "help")])
    } else if reducer.is_retrying() {
        key_hint_line(&[
            ("Esc", "cancel"),
            ("/retry", "retry now"),
            ("^O", "expand"),
            ("/help", "help"),
        ])
    } else if terminal {
        // Shared terminal footer: the composer owns the keyboard again, so
        // every action is a command; /copy appears only when an answer exists.
        // The hint set is long, so trailing hints drop off before the right
        // counters instead of clipping mid-keycap.
        let mut hints = vec![("Enter", "send"), ("Up", "edit last task")];
        if reducer.final_answer().is_some() {
            hints.push(("/copy", "copy answer"));
        }
        hints.push(("/export", "export run record"));
        hints.push(("/new", "new session"));
        hints.push(("/help", "help"));
        let budget = usize::from(footer_area.width)
            .saturating_sub(counters.chars().count())
            .saturating_sub(1);
        key_hint_line(&fit_hints(&hints, budget))
    } else if reducer.task.status == Some(TaskStatus::Running) {
        let mut hints = vec![
            ("Esc", "cancel"),
            ("^O", "expand"),
            ("/reasoning", "reasoning"),
            ("/sidebar", "sidebar"),
        ];
        if thread_scroll_back > 0 || reducer.selected.is_some() {
            hints.push(("^End", "latest"));
        }
        hints.push(("/help", "help"));
        key_hint_line(&hints)
    } else {
        key_hint_line(&[
            ("Enter", "send"),
            ("/", "commands"),
            ("/help", "help"),
            ("/new", "new session"),
        ])
    };
    let counter_width = u16::try_from(counters.chars().count()).unwrap_or(u16::MAX);
    let footer_columns = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Min(0),
            Constraint::Length(counter_width.min(footer_area.width)),
        ])
        .split(footer_area);
    frame.render_widget(Paragraph::new(footer_hint), footer_columns[0]);
    if !counters.is_empty() {
        frame.render_widget(
            Paragraph::new(counters)
                .style(fg(counter_color))
                .alignment(Alignment::Right),
            footer_columns[1],
        );
    }
    if let Some(notice) = options.notice {
        frame.render_widget(
            Paragraph::new(Line::from(vec![
                Span::styled("· ", fg(theme::AMBER)),
                Span::styled(notice, fg(theme::IVORY)),
            ])),
            gutter(footer[3]),
        );
    }
    let draw_side = |frame: &mut Frame<'_>, sidebar: Rect| match scene {
        None => {
            draw_runtime_sidebar(frame, sidebar, reducer, elapsed, pricing, &options);
        }
        Some(scene) => {
            draw_scene_sidebar(frame, sidebar, reducer, elapsed, scene, options.turn_limit);
        }
    };
    if wide {
        draw_side(frame, body[1]);
    } else if show_sidebar {
        let overlay = Rect::new(
            area.x + area.width.saturating_sub(SIDEBAR_WIDTH),
            rows[1].y,
            area.width.min(SIDEBAR_WIDTH),
            rows[1].height,
        );
        // The medium-width sidebar floats over the thread: clear the
        // cells first or the text underneath shows through the gaps.
        frame.render_widget(ratatui::widgets::Clear, overlay);
        frame.render_widget(
            ratatui::widgets::Block::default().style(Style::default().bg(theme::BG)),
            overlay,
        );
        draw_side(frame, overlay);
    }
}

fn prompt_cursor(input: &str, cursor: usize, area: Rect) -> (u16, u16, u16) {
    let inner_x = area.x.saturating_add(1);
    let inner_y = area.y.saturating_add(1);
    let width = area.width.saturating_sub(2).max(1) as usize;
    let before = &input[..cursor.min(input.len())];
    // The prompt glyph and its trailing space occupy the first two cells.
    let (mut row, mut column) = (0_usize, 2_usize.min(width));
    for character in before.chars() {
        if character == '\n' {
            row += 1;
            column = 0;
        } else {
            if column == width {
                row += 1;
                column = 0;
            }
            column += 1;
        }
    }
    if column == width {
        row += 1;
        column = 0;
    }
    let visible_rows = usize::from(area.height.saturating_sub(2).max(1));
    let scroll = row.saturating_sub(visible_rows.saturating_sub(1));
    (
        inner_x
            .saturating_add(u16::try_from(column.min(width.saturating_sub(1))).unwrap_or(u16::MAX)),
        inner_y.saturating_add(u16::try_from(row.saturating_sub(scroll)).unwrap_or(u16::MAX)),
        u16::try_from(scroll.min(usize::from(u16::MAX))).unwrap_or(u16::MAX),
    )
}

#[allow(clippy::too_many_lines)] // assembles picker rows and responsive detail pane together
pub fn draw_picker(frame: &mut Frame<'_>, picker: &PickerState) {
    paint_base(frame);
    let area = design_area(frame.area());
    let wide = area.width >= 120;
    let rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(3),
            Constraint::Min(5),
            Constraint::Length(3),
        ])
        .split(area);
    draw_header(frame, rows[0], "model picker");
    let columns = if wide {
        Layout::default()
            .direction(Direction::Horizontal)
            .constraints([Constraint::Min(65), Constraint::Length(SIDEBAR_WIDTH)])
            .split(rows[1])
    } else {
        Layout::default()
            .direction(Direction::Horizontal)
            .constraints([Constraint::Percentage(100)])
            .split(rows[1])
    };
    let filtered = picker.filtered_indices();
    // Window the list so the selection stays visible in short terminals;
    // heading, search, and efforts lines are fixed panel overhead.
    // shortcut: counts logical lines; wrapped rows can still overflow on very narrow terminals
    let capacity = usize::from(columns[0].height.saturating_sub(2))
        .saturating_sub(3)
        .max(1);
    let position = filtered
        .iter()
        .position(|index| *index == picker.selected)
        .unwrap_or(0);
    let total = filtered.len();
    let start = if total > capacity {
        position.saturating_sub(capacity - 1).min(total - capacity)
    } else {
        0
    };
    let heading_text = if total > capacity {
        format!("AVAILABLE MODELS · {} of {total}", position + 1)
    } else {
        "AVAILABLE MODELS".to_owned()
    };
    let mut lines = vec![heading(&heading_text)];
    lines.push(Line::from(vec![
        Span::styled("SEARCH / ", fg(theme::DIM)),
        Span::styled(
            if picker.searching {
                format!("{}▏", picker.search_query)
            } else if picker.search_query.is_empty() {
                "type / to filter provider or model".to_owned()
            } else {
                picker.search_query.clone()
            },
            fg(theme::IVORY),
        ),
    ]));
    let filtered = picker.filtered_indices();
    for index in filtered.iter().copied().skip(start).take(capacity) {
        let choice = &picker.choices[index];
        let selected = index == picker.selected;
        let capability = choice.capabilities.map_or_else(
            || "capabilities not reported".to_owned(),
            |cap| {
                format!(
                    "{} · {} context",
                    if cap.tool_calls { "tools" } else { "text only" },
                    cap.max_context_tokens
                )
            },
        );
        lines.push(Line::from(vec![
            Span::styled(
                format!("{} ", if selected { ">" } else { " " }),
                fg(theme::AMBER),
            ),
            Span::styled(
                format!("{} · {}", choice.provider, choice.model),
                if selected {
                    theme::SELECTED
                } else {
                    fg(theme::IVORY)
                },
            ),
            Span::styled(format!("  {capability}"), fg(theme::DIM)),
        ]));
    }
    if picker.filtered_indices().is_empty() {
        lines.push(muted(if picker.choices.is_empty() {
            picker.notice.as_deref().unwrap_or("No models discovered.")
        } else {
            "No models match this search. Press Esc to clear it."
        }));
    }
    let effort_text = picker
        .choices
        .get(picker.selected)
        .filter(|choice| !choice.efforts.is_empty())
        .map_or_else(
            || "not reported".to_owned(),
            |choice| {
                choice
                    .efforts
                    .iter()
                    .map(|effort| format!("{effort:?}").to_lowercase())
                    .collect::<Vec<_>>()
                    .join(" · ")
            },
        );
    lines.push(Line::from(vec![
        Span::styled("REPORTED EFFORTS  ", fg(theme::DIM)),
        Span::styled(effort_text, fg(theme::IVORY)),
    ]));
    render_panel(frame, columns[0], "model · capabilities", lines);
    if wide {
        let selected = picker.choices.get(picker.selected);
        let detail = selected.map_or_else(
            || vec![muted("selection unavailable")],
            |choice| {
                // Inner width of the detail panel: borders and padding come off.
                let inner = usize::from(SIDEBAR_WIDTH).saturating_sub(4);
                let mut selection = vec![
                    heading("SELECTION"),
                    body(&format!("provider  {}", choice.provider)),
                ];
                if "model     ".len() + choice.model.chars().count() <= inner {
                    selection.push(body(&format!("model     {}", choice.model)));
                } else {
                    selection.push(body("model"));
                    selection.extend(
                        sidebar::wrap_identifier(&choice.model, inner.saturating_sub(2))
                            .iter()
                            .map(|piece| body(&format!("  {piece}"))),
                    );
                }
                selection.extend(vec![
                    body(&format!(
                        "effort    {}",
                        if choice.efforts.is_empty() {
                            "not reported"
                        } else {
                            picker.effort.as_str()
                        }
                    )),
                    muted(""),
                    heading("CAPABILITIES"),
                    muted(&choice.capabilities.map_or_else(
                        || "not reported".to_owned(),
                        |cap| {
                            format!(
                                "context {} · tools {}",
                                cap.max_context_tokens, cap.tool_calls
                            )
                        },
                    )),
                    if choice.capabilities.is_some_and(|cap| !cap.tool_calls) {
                        Line::from(Span::styled(
                            "⚠ no tool calling: tasks cannot read or edit files",
                            fg(theme::AMBER),
                        ))
                    } else {
                        Line::default()
                    },
                ]);
                selection
            },
        );
        render_panel(frame, columns[1], "selected", detail);
    }
    // The notice (e.g. "catalog unavailable") is a status line on top of
    // the key hints, never a replacement for them: first-run users have a
    // notice showing and still need to know how to drive the list.
    let mut footer = Vec::new();
    if let Some(notice) = picker.notice.as_deref() {
        footer.push(Line::from(vec![
            Span::styled("· ", fg(theme::AMBER)),
            Span::styled(notice, fg(theme::IVORY)),
        ]));
    }
    footer.push(Line::from(Span::styled(
        "↑/↓ choose · PgUp/PgDn page · Home/End · / search · Tab effort · Enter apply · Esc back · r refresh",
        fg(theme::DIM),
    )));
    frame.render_widget(Paragraph::new(footer).wrap(Wrap { trim: true }), rows[2]);
}

fn draw_empty_picker(frame: &mut Frame<'_>) {
    let area = design_area(frame.area());
    let rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(3), Constraint::Min(1)])
        .split(area);
    draw_header(frame, rows[0], "model picker");
    render_panel(
        frame,
        rows[1],
        "discovery",
        vec![muted(
            "Model discovery has not run in a static scene preview.",
        )],
    );
}

fn draw_help(frame: &mut Frame<'_>) {
    let area = design_area(frame.area());
    let rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(3), Constraint::Min(1)])
        .split(area);
    draw_header(frame, rows[0], "keys · commands · events · crate seam");
    let columns = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Length(54), Constraint::Min(1)])
        .split(rows[1]);
    let mut left = Vec::new();
    for section in crate::keys::KEYMAP {
        left.push(heading(section.title));
        left.extend(
            section
                .rows
                .iter()
                .map(|row| help_key(row.keys, row.action)),
        );
    }
    render_panel(frame, columns[0], "controls", left);
    let event_lines = [
        ("TaskStarted", "status becomes Running"),
        ("TurnStarted", "begin a task turn"),
        ("ModelRequestStarted", "set request attempt"),
        ("TextDelta / ReasoningDelta", "provisional only"),
        ("ModelRetry", "discard provisional output"),
        ("ModelCompleted", "commit authoritative response"),
        (
            "ToolStarted / ToolCompleted",
            "update call state and output head",
        ),
        ("TaskCompleted / Failed / Cancelled", "set terminal status"),
    ];
    let mut right = vec![heading("EVENT TO WIDGET")];
    right.extend(event_lines.into_iter().map(|(event, meaning)| {
        Line::from(vec![
            Span::styled(
                format!("{event:<36}"),
                fg(theme::BLUE).add_modifier(Modifier::BOLD),
            ),
            Span::styled(meaning, fg(theme::IVORY)),
        ])
    }));
    right.push(muted(""));
    right.push(heading("COMMANDS"));
    right.push(muted("Type / to filter; Enter runs the selected command."));
    right.extend(command_rows(columns[1].width));
    right.push(muted(""));
    right.push(heading("DESIGN REFERENCE"));
    right.push(muted(
        "Static --scene views show no task data; live values come from events and session.",
    ));
    right.push(muted(""));
    right.push(heading("CRATE SEAM"));
    right.push(body(
        "loom-cli → Engine::run_task → EventSink → channel → reducer → Ratatui",
    ));
    right.push(muted(
        "Session.transcript is authoritative; events are observations.",
    ));
    render_panel(frame, columns[1], "events · commands", right);
}

fn draw_idle_home(frame: &mut Frame<'_>, area: Rect, recent: &[RecentSession], set: GlyphSet) {
    if area.width == 0 || area.height == 0 {
        return;
    }
    let brand = format!("{} loom", glyphs::glyph(Glyph::Brand, set));
    let brand_rows = area.height.min(8);
    let brand_area = Rect {
        height: brand_rows,
        ..area
    };
    frame.render_widget(
        Paragraph::new(vec![
            Line::from(""),
            Line::from(""),
            Line::from(Span::styled(
                brand,
                fg(theme::AMBER).add_modifier(Modifier::BOLD),
            )),
            Line::from(""),
            Line::from(Span::styled(
                "Describe a task. It runs as one thread.",
                fg(theme::DIM),
            )),
        ])
        .alignment(Alignment::Center),
        brand_area,
    );
    let list_y = area.y.saturating_add(6);
    if list_y >= area.y.saturating_add(area.height) {
        return;
    }
    let list_area = Rect {
        y: list_y,
        height: area.height.saturating_sub(6),
        ..area
    };
    let width = usize::from(list_area.width);
    // Section labels are uppercase and dim. A terminal cell cannot
    // letter-space, so uppercase plus dim carries the label instead.
    let mut lines = vec![Line::from(Span::styled("RECENT", fg(theme::DIM)))];
    if recent.is_empty() {
        lines.push(Line::from(Span::styled(
            "no past sessions yet",
            fg(theme::DIM),
        )));
    }
    let prompt = glyphs::glyph(Glyph::Prompt, set);
    for session in recent.iter().take(3) {
        let status = match session.status {
            Some(TaskStatus::Completed) => glyphs::glyph(Glyph::Check, set),
            Some(TaskStatus::Failed) => glyphs::glyph(Glyph::Cross, set),
            Some(TaskStatus::Cancelled) => glyphs::glyph(Glyph::Cancel, set),
            _ => glyphs::glyph(Glyph::Pending, set),
        };
        // Outcome is metadata: glyph + word, dim, never colour alone.
        let tail = format!("{status} {} turns", session.turns);
        let room = width.saturating_sub(tail.chars().count() + 4).max(8);
        let title = thread::truncate_chars(&session.title, room);
        let gap = width
            .saturating_sub(2 + title.chars().count() + tail.chars().count())
            .max(1);
        lines.push(Line::from(vec![
            Span::styled(format!("{prompt} "), fg(theme::AMBER)),
            Span::styled(title, fg(theme::IVORY)),
            Span::raw(" ".repeat(gap)),
            Span::styled(tail, fg(theme::DIM)),
        ]));
    }
    lines.push(Line::from(""));
    lines.push(Line::from(Span::styled("TRY", fg(theme::DIM))));
    lines.push(Line::from(Span::styled(
        "Explain this crate · Find where X is defined · Add a test for Y",
        fg(theme::DIM),
    )));
    frame.render_widget(Paragraph::new(lines), list_area);
}

/// Amber box for the backoff wait; the countdown itself lives in the thread.
fn draw_retry_panel(frame: &mut Frame<'_>, area: Rect) {
    if area.height == 0 || area.width == 0 {
        return;
    }
    let hints = Line::from(vec![
        Span::styled("[Esc]", fg(theme::IVORY)),
        Span::styled(" cancel now  ·  ", fg(theme::DIM)),
        Span::styled("[/retry]", fg(theme::IVORY)),
        Span::styled(" retry immediately", fg(theme::DIM)),
    ]);
    let mut lines = vec![Line::from(Span::styled(
        "Waiting to retry. Your task is still running.",
        fg(theme::AMBER).add_modifier(Modifier::BOLD),
    ))];
    if area.height >= 5 {
        lines.push(Line::from(Span::styled(
            "The failed attempt was discarded; nothing from it can be committed.",
            fg(theme::DIM),
        )));
    }
    lines.push(hints);
    frame.render_widget(
        Paragraph::new(lines)
            .block(
                Block::default()
                    .borders(Borders::ALL)
                    .border_style(fg(theme::AMBER)),
            )
            .style(Style::default().bg(theme::BG))
            .wrap(Wrap { trim: false }),
        area,
    );
}

fn draw_approval_box(frame: &mut Frame<'_>, area: Rect, request: &crate::approval::Request) {
    // Inline at the bottom of the thread, like the wireframe: the paused
    // task, its prose and the pending tool row stay readable above it.
    let mut lines = match request {
        crate::approval::Request::Ask {
            line,
            sandboxed,
            network,
            ..
        } => ask_box_lines(line, *sandboxed, *network),
        crate::approval::Request::Write { proposal, .. } => {
            if proposal.replacements.is_empty() && proposal.is_editable() {
                write_box_lines(&proposal.path, &proposal.content, area.width)
            } else {
                edit_box_lines(proposal, area.width)
            }
        }
    };
    let available = usize::from(area.height.saturating_sub(2)).max(1);
    // When the thread pane is short, drop the diff before the answer keys:
    // the operator must always see how to answer.
    while lines.len() > available && lines.len() > 3 {
        // From the bottom of the preview up: the file list and the moves
        // and deletions above it matter more than the changed lines.
        lines.remove(lines.len().saturating_sub(3).max(2));
    }
    if lines.len() > available {
        // The last line names the keys this prompt really takes.
        let keys = lines.pop();
        lines.truncate(available.max(2) - 1);
        lines.extend(keys);
    }
    let height = area
        .height
        .min(u16::try_from(lines.len() + 2).unwrap_or(area.height));
    let box_area = Rect {
        y: area.y + area.height.saturating_sub(height),
        height,
        ..area
    };
    frame.render_widget(Clear, box_area);
    frame.render_widget(
        Paragraph::new(lines)
            .block(
                Block::default()
                    .borders(Borders::ALL)
                    .border_style(fg(theme::AMBER)),
            )
            .style(Style::default().bg(theme::BG)),
        box_area,
    );
}

fn ask_box_lines(line: &str, sandboxed: bool, network: bool) -> Vec<Line<'static>> {
    vec![
        Line::from(Span::styled(
            "◇ Allow this command? The task is paused, not failed.",
            fg(theme::AMBER).add_modifier(Modifier::BOLD),
        )),
        Line::from(vec![
            Span::styled("  ", fg(theme::DIM)),
            Span::styled(line.to_owned(), fg(theme::BLUE)),
        ]),
        Line::from(Span::styled(
            format!(
                "  sandboxed: {} · network: {}",
                if sandboxed { "yes" } else { "NO" },
                if network { "YES" } else { "no" },
            ),
            fg(theme::DIM),
        )),
        Line::from(Span::styled(
            "  Pre-approve safe programs in .loom/commands.toml.",
            fg(theme::DIM),
        )),
        Line::from(Span::styled(
            "  [y] allow once   [n] deny",
            fg(theme::IVORY),
        )),
    ]
}

fn write_box_lines(path: &str, content: &str, width: u16) -> Vec<Line<'static>> {
    let body: Vec<&str> = content.lines().collect();
    let mut lines = vec![
        Line::from(Span::styled(
            "◇ Allow this write? The task is paused, not failed.",
            fg(theme::AMBER).add_modifier(Modifier::BOLD),
        )),
        Line::from(vec![
            Span::styled("  ", fg(theme::DIM)),
            Span::styled(path.to_owned(), fg(theme::BLUE)),
            Span::styled(format!("   +{} −0", body.len()), fg(theme::SAGE)),
        ]),
    ];
    if !body.is_empty() {
        // A proposal is a whole-file insert: every line is an addition.
        let name = path.rsplit('/').next().unwrap_or(path);
        lines.push(Line::from(Span::styled(
            format!("  @@ {name} · {} lines", body.len()),
            fg(theme::DIM),
        )));
        let shown: Vec<&str> = body
            .iter()
            .filter(|line| !line.trim().is_empty())
            .take(2)
            .copied()
            .collect();
        for line in &shown {
            lines.push(Line::from(vec![
                Span::styled("  + ", fg(theme::SAGE)),
                Span::styled(
                    thread::truncate_chars(line, usize::from(width).saturating_sub(8)),
                    fg(theme::SAGE),
                ),
            ]));
        }
        let non_empty = body.iter().filter(|line| !line.trim().is_empty()).count();
        if non_empty > shown.len() {
            lines.push(Line::from(Span::styled(
                format!("  … {} more lines · ^O expand", non_empty - shown.len()),
                fg(theme::DIM),
            )));
        }
    }
    lines.extend(write_box_footer(true));
    lines
}

/// `editable` is false when one answer covers several files.
fn write_box_footer(editable: bool) -> [Line<'static>; 2] {
    [
        Line::from(Span::styled(
            "  Writes touch your working tree. Reads never ask.",
            fg(theme::DIM),
        )),
        Line::from(Span::styled(
            if editable {
                "  [y] once   [a] session   [n] deny   [e] edit first"
            } else {
                "  [y] once   [a] session   [n] deny"
            },
            fg(theme::IVORY),
        )),
    ]
}

/// Changed lines an edit prompt shows before it says how many are left.
const EDIT_PREVIEW_LINES: usize = 10;

/// File operations an edit prompt names before it says how many are left.
const EDIT_OPERATION_LINES: usize = 5;

fn edit_box_lines(proposal: &loom_core::tools::WriteProposal, width: u16) -> Vec<Line<'static>> {
    let other_files = &proposal.other_files;
    let mut changed: Vec<(char, &str)> = Vec::new();
    for (old, new) in &proposal.replacements {
        let (removed, added) = changed_lines(old, new);
        changed.extend(removed.into_iter().map(|line| ('−', line)));
        changed.extend(added.into_iter().map(|line| ('+', line)));
    }
    let removed = changed.iter().filter(|(sign, _)| *sign == '−').count();
    let mut lines = vec![
        Line::from(Span::styled(
            if other_files.is_empty() {
                "◇ Allow this edit? The task is paused, not failed.".to_owned()
            } else {
                format!(
                    "◇ Allow this edit to {} files? The task is paused, not failed.",
                    other_files.len() + 1
                )
            },
            fg(theme::AMBER).add_modifier(Modifier::BOLD),
        )),
        Line::from(vec![
            Span::styled("  ", fg(theme::DIM)),
            Span::styled(proposal.path.clone(), fg(theme::BLUE)),
            Span::styled(
                format!("   +{} −{removed}", changed.len() - removed),
                fg(theme::SAGE),
            ),
        ]),
    ];
    if !other_files.is_empty() {
        let list = format!("also {}", other_files.join(", "));
        lines.push(Line::from(Span::styled(
            format!(
                "  {}",
                thread::truncate_chars(&list, usize::from(width).saturating_sub(6))
            ),
            fg(theme::BLUE),
        )));
    }
    let operations = &proposal.file_operations;
    for operation in operations.iter().take(EDIT_OPERATION_LINES) {
        let operation = thread::truncate_chars(operation, usize::from(width).saturating_sub(6));
        lines.push(Line::from(Span::styled(
            format!("  {operation}"),
            fg(theme::CORAL),
        )));
    }
    if operations.len() > EDIT_OPERATION_LINES {
        lines.push(Line::from(Span::styled(
            format!(
                "  … {} more files created, moved, or deleted",
                operations.len() - EDIT_OPERATION_LINES
            ),
            fg(theme::CORAL),
        )));
    }
    for (sign, line) in changed.iter().take(EDIT_PREVIEW_LINES) {
        let color = if *sign == '+' {
            theme::SAGE
        } else {
            theme::CORAL
        };
        let line = thread::truncate_chars(line, usize::from(width).saturating_sub(8));
        lines.push(Line::from(Span::styled(
            format!("  {sign} {line}"),
            fg(color),
        )));
    }
    if changed.len() > EDIT_PREVIEW_LINES {
        lines.push(Line::from(Span::styled(
            format!(
                "  … {} more changed lines",
                changed.len() - EDIT_PREVIEW_LINES
            ),
            fg(theme::DIM),
        )));
    }
    lines.extend(write_box_footer(proposal.is_editable()));
    lines
}

/// The lines a replacement really changes: models quote unchanged lines
/// around an edit to make it unique, so shared leading and trailing lines
/// are left out.
fn changed_lines<'a>(old: &'a str, new: &'a str) -> (Vec<&'a str>, Vec<&'a str>) {
    let mut old: Vec<&str> = old.lines().collect();
    let mut new: Vec<&str> = new.lines().collect();
    let head = old.iter().zip(&new).take_while(|(a, b)| a == b).count();
    old.drain(..head);
    new.drain(..head);
    let tail = old
        .iter()
        .rev()
        .zip(new.iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    old.truncate(old.len() - tail);
    new.truncate(new.len() - tail);
    (old, new)
}

/// Dismiss-on-any-key panel: `/stats` today, `/rewind` listings next.
pub(crate) struct InfoPanel {
    pub(crate) title: String,
    pub(crate) lines: Vec<Line<'static>>,
}

/// Same numbers `loom stats` prints, as a panel for the live session.
pub(crate) fn stats_panel(stats: &loom_core::kernel::analytics::SessionStats) -> InfoPanel {
    let totals = &stats.totals;
    let mut lines = vec![
        Line::from(Span::styled(
            format!(
                "{} turns · {} tool calls ({} failed, {} malformed)",
                stats.turns, totals.calls, totals.failed, stats.malformed_calls,
            ),
            fg(theme::IVORY),
        )),
        Line::from(Span::styled(
            format!(
                "identical repeats {} · repairs {} · spills {}",
                stats.identical_repeats,
                stats.repairs,
                stats.spills.len(),
            ),
            fg(theme::DIM),
        )),
    ];
    let mut tools: Vec<_> = stats.tools.iter().collect();
    tools.sort_by(|a, b| b.1.calls.cmp(&a.1.calls).then(a.0.cmp(b.0)));
    if !tools.is_empty() {
        lines.push(Line::from(Span::styled("tools by calls:", fg(theme::DIM))));
        for (name, counts) in tools.into_iter().take(10) {
            lines.push(Line::from(vec![
                Span::styled(format!("  {name}  "), fg(theme::IVORY)),
                Span::styled(
                    format!("{} ok · {} failed", counts.success, counts.failed),
                    fg(theme::DIM),
                ),
            ]));
        }
    }
    if !stats.skills.is_empty() {
        let names: Vec<&str> = stats.skills.keys().map(String::as_str).collect();
        lines.push(Line::from(Span::styled(
            format!("skills: {}", names.join(", ")),
            fg(theme::DIM),
        )));
    }
    InfoPanel {
        title: "Session stats".into(),
        lines,
    }
}

/// The boundary listing `loom rewind` prints, as a panel: the indices
/// a fork may cut at, plus the fork command form.
pub(crate) fn rewind_panel(rows: &[loom_core::kernel::rewind::RewindBoundary]) -> InfoPanel {
    let mut lines = vec![Line::from(Span::styled(
        "the fork keeps [0, IDX) · the original session stays intact",
        fg(theme::DIM),
    ))];
    // The fork is conversation-only unless a restore flag is passed;
    // the panel names both tiers so the tree is never silently left
    // behind and the heavier reset is discoverable.
    lines.push(Line::from(Span::styled(
        "later file edits stay in the tree by default",
        fg(theme::DIM),
    )));
    lines.push(Line::from(Span::styled(
        "  IDX --restore   reverts the recorded edits",
        fg(theme::DIM),
    )));
    lines.push(Line::from(Span::styled(
        "  IDX --to-start  resets to the session-start commit (clean start only)",
        fg(theme::DIM),
    )));
    lines.push(Line::from(Span::styled(
        "  --recover [ID]  puts back the state saved before a restore",
        fg(theme::DIM),
    )));
    let shown = rows.len().min(20);
    for row in &rows[..shown] {
        lines.push(Line::from(vec![
            Span::styled(format!("{:>3} ", row.index), fg(theme::AMBER)),
            Span::styled(format!("{:<9}", row.kind), fg(theme::DIM)),
            Span::styled(row.head.clone(), fg(theme::IVORY)),
        ]));
    }
    if rows.len() > shown {
        lines.push(Line::from(Span::styled(
            format!(
                "… {} more · /rewind IDX accepts any listed index",
                rows.len() - shown
            ),
            fg(theme::DIM),
        )));
    }
    if rows.is_empty() {
        lines.push(Line::from(Span::styled(
            "no boundaries yet · the transcript has no user or assistant items",
            fg(theme::DIM),
        )));
    }
    InfoPanel {
        title: "Rewind boundaries".into(),
        lines,
    }
}

/// The recovery points written before every restore, newest first.
pub(crate) fn recovery_panel(points: &[loom_core::engine::workspace::RecoveryPoint]) -> InfoPanel {
    let mut lines = vec![Line::from(Span::styled(
        "a full tree snapshot taken before each restore · HEAD does not move",
        fg(theme::DIM),
    ))];
    let shown = points.len().min(20);
    for point in &points[..shown] {
        lines.push(Line::from(vec![
            Span::styled(format!("{:<16} ", point.id), fg(theme::AMBER)),
            Span::styled(point.when.clone(), fg(theme::DIM)),
        ]));
    }
    if points.len() > shown {
        lines.push(Line::from(Span::styled(
            format!(
                "… {} more · /rewind --recover ID restores one",
                points.len() - shown
            ),
            fg(theme::DIM),
        )));
    }
    if points.is_empty() {
        lines.push(Line::from(Span::styled(
            "no recovery points yet · one is written before every restore",
            fg(theme::DIM),
        )));
    }
    InfoPanel {
        title: "Recovery points".into(),
        lines,
    }
}

pub(crate) fn draw_info_box(frame: &mut Frame<'_>, area: Rect, panel: &InfoPanel) {
    let height = (u16::try_from(panel.lines.len()).unwrap_or(u16::MAX - 2) + 2).min(area.height);
    let modal = crate::modal::centered(area, height);
    crate::modal::dim_scene(frame, area, modal);
    frame.render_widget(Clear, modal);
    frame.render_widget(
        Paragraph::new(panel.lines.clone()).block(
            Block::default()
                .borders(Borders::ALL)
                .border_style(fg(theme::AMBER))
                .title(Span::styled(
                    format!(" {} · any key closes ", panel.title),
                    fg(theme::AMBER).add_modifier(Modifier::BOLD),
                )),
        ),
        modal,
    );
}

/// Filtered `/` command list anchored over the composer. Selection is
/// highlighted in amber; meaning is carried by the `❯` marker as well.
fn draw_palette(frame: &mut Frame<'_>, area: Rect, input: &str, selected: usize, set: GlyphSet) {
    let matches = crate::palette::matching(input);
    let prompt = glyphs::glyph(Glyph::Prompt, set);
    // Keep the selected command on screen when the list is taller than its slot.
    let rows = usize::from(area.height.saturating_sub(3)).max(1);
    let start = if matches.len() > rows {
        selected.saturating_sub(rows - 1).min(matches.len() - rows)
    } else {
        0
    };
    // Pad every name to the widest match so the descriptions line up in a
    // column instead of ragged-following each name.
    let name_width = matches
        .iter()
        .map(|command| command.name.chars().count())
        .max()
        .unwrap_or(0);
    let mut lines: Vec<Line<'_>> = matches
        .iter()
        .enumerate()
        .skip(start)
        .take(rows)
        .map(|(index, command)| {
            let selected_row = index == selected;
            let marker = if selected_row {
                format!("{prompt} ")
            } else {
                "  ".to_owned()
            };
            Line::from(vec![
                Span::styled(
                    format!("{marker}{:<name_width$}", command.name),
                    fg(if selected_row {
                        theme::AMBER
                    } else {
                        theme::IVORY
                    })
                    .add_modifier(if selected_row {
                        Modifier::BOLD
                    } else {
                        Modifier::empty()
                    }),
                ),
                Span::styled(format!("   {}", command.blurb), fg(theme::DIM)),
            ])
        })
        .collect();
    if lines.is_empty() {
        lines.push(Line::from(Span::styled(
            "no matching command",
            fg(theme::DIM),
        )));
    }
    lines.push(Line::from(Span::styled(
        " ↑↓ pick · Tab complete · Enter run · Esc dismiss",
        fg(theme::DIM),
    )));
    frame.render_widget(Clear, area);
    frame.render_widget(
        Paragraph::new(lines)
            .style(Style::default().bg(theme::BG))
            .block(
                Block::default()
                    .title(" commands ")
                    .borders(Borders::ALL)
                    .border_style(fg(theme::AMBER)),
            ),
        area,
    );
}

#[allow(clippy::too_many_lines)] // one header composition for wide and narrow
fn draw_live_header(
    frame: &mut Frame<'_>,
    area: Rect,
    reducer: &Reducer,
    scene: Option<Scene>,
    options: &LiveViewOptions<'_>,
    set: GlyphSet,
) {
    // One-row header bar. Paint the bar first so every cell owns the shade.
    frame.render_widget(
        Block::default().style(Style::default().bg(adapt_color(theme::HEADER))),
        area,
    );
    if area.width < 4 {
        return;
    }
    let content = Rect {
        x: area.x.saturating_add(2),
        width: area.width.saturating_sub(4),
        height: 1,
        ..area
    };
    let brand = format!("{} loom", glyphs::glyph(Glyph::Brand, set));
    let model = if scene.is_some() {
        "model not available in static preview"
    } else {
        reducer
            .observed_model
            .as_deref()
            .or(options.model)
            .unwrap_or("model not reported")
    };
    let workspace = options.workspace.unwrap_or("workspace unavailable");
    let session = options.session_id.map_or_else(
        || "new".to_owned(),
        |id| id.chars().take(8).collect::<String>(),
    );

    // Narrow: one status line carries state, turn and cost instead of the
    // full header. The brand stays visible for orientation.
    if scene.is_none() && area.width < 90 {
        let (_, label, color) = live_header_state(reducer, options.approval.is_some(), set)
            .unwrap_or_else(|| {
                (
                    glyphs::glyph(Glyph::Spinner, set).to_owned(),
                    "running".to_owned(),
                    theme::AMBER,
                )
            });
        let turn = reducer.turn.unwrap_or(0);
        let cost = if reducer.usage_reported {
            pricing_label(pricing_value(options.pricing, reducer))
        } else {
            "—".to_owned()
        };
        let status = format!("{label} · turn {turn} · cost {cost}");
        let columns = Layout::default()
            .direction(Direction::Horizontal)
            .constraints([Constraint::Length(9), Constraint::Min(0)])
            .split(content);
        frame.render_widget(
            Paragraph::new(Line::from(vec![
                Span::styled(
                    format!("{} ", glyphs::glyph(Glyph::Brand, set)),
                    header_fg(theme::AMBER).add_modifier(Modifier::BOLD),
                ),
                Span::styled("loom", header_fg(theme::AMBER).add_modifier(Modifier::BOLD)),
            ]))
            .style(Style::default().bg(adapt_color(theme::HEADER))),
            columns[0],
        );
        frame.render_widget(
            Paragraph::new(status)
                .style(header_fg(color))
                .alignment(Alignment::Right),
            columns[1],
        );
        return;
    }

    let state = if scene.is_some() {
        None
    } else {
        live_header_state(reducer, options.approval.is_some(), set)
    };
    let state_text = state.as_ref().map(|(glyph, label, _)| {
        if glyph.is_empty() {
            label.to_owned()
        } else {
            format!("{glyph} {label}")
        }
    });
    let effort = options.effort.unwrap_or("not reported");
    let thinking = options.thinking.unwrap_or("not reported");
    let model = thread::truncate_chars(model, 24);

    let model_len = model.chars().count();
    let state_len = state_text.as_ref().map_or(0, |text| text.chars().count());
    let effort_len = 7 + effort.chars().count(); // "effort "
    let thinking_len = 9 + thinking.chars().count(); // "thinking "
    let mut right_len = state_len + 3 + model_len;
    let room_for_right = usize::from(content.width).saturating_sub(20);
    let show_effort = right_len + 3 + effort_len <= room_for_right;
    if show_effort {
        right_len += 3 + effort_len;
    }
    let show_thinking = show_effort && right_len + 3 + thinking_len <= room_for_right;
    if show_thinking {
        right_len += 3 + thinking_len;
    }
    let right_width = u16::try_from(right_len)
        .unwrap_or(u16::MAX)
        .min(content.width);
    let columns = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Min(0), Constraint::Length(right_width)])
        .split(content);
    let left_width = usize::from(columns[0].width);

    let left = if scene.is_some() {
        Line::from(vec![
            Span::styled(brand, header_fg(theme::AMBER).add_modifier(Modifier::BOLD)),
            Span::styled("  · preview · no live data", header_fg(theme::DIM)),
        ])
    } else {
        let mode = options
            .task_mode
            .map_or_default(|mode| format!(" · {mode}"));
        let meta = format!("{workspace} · session {session}{mode}");
        let room = left_width.saturating_sub(brand.chars().count() + 3);
        let meta = thread::truncate_chars(&meta, room.max(8));
        Line::from(vec![
            Span::styled(brand, header_fg(theme::AMBER).add_modifier(Modifier::BOLD)),
            Span::styled(format!("   {meta}"), header_fg(theme::DIM)),
        ])
    };

    let mut right_spans = Vec::new();
    if let Some((_, _, color)) = &state
        && let Some(state_text) = state_text
    {
        right_spans.push(Span::styled(
            state_text,
            header_fg(*color).add_modifier(Modifier::BOLD),
        ));
        right_spans.push(Span::raw("   "));
    }
    right_spans.push(Span::styled(model, header_fg(theme::BLUE)));
    if show_effort {
        right_spans.push(Span::styled("   effort ", header_fg(theme::DIM)));
        right_spans.push(Span::styled(
            effort,
            header_fg(theme::IVORY).add_modifier(Modifier::BOLD),
        ));
    }
    if show_thinking {
        right_spans.push(Span::styled("   thinking ", header_fg(theme::DIM)));
        right_spans.push(Span::styled(
            thinking,
            header_fg(theme::IVORY).add_modifier(Modifier::BOLD),
        ));
    }
    let right = Line::from(right_spans);

    frame.render_widget(Paragraph::new(left), columns[0]);
    frame.render_widget(
        Paragraph::new(right)
            .style(Style::default().bg(adapt_color(theme::HEADER)))
            .alignment(Alignment::Right),
        columns[1],
    );
}

/// `$0.0000` when both usage and pricing are known, otherwise `—`.
fn pricing_value(pricing: Option<ModelPricing>, reducer: &Reducer) -> Option<f64> {
    pricing.and_then(|pricing| {
        pricing.estimate(
            reducer
                .usage
                .input_tokens
                .saturating_add(reducer.usage.cached_input_tokens.unwrap_or_default()),
            reducer.usage.output_tokens,
        )
    })
}

fn pricing_label(cost: Option<f64>) -> String {
    cost.map_or_else(|| "—".to_owned(), |cost| format!("${cost:.4}"))
}

/// Glyph + word + color: the design rule that state is never color alone.
fn header_state(
    reducer: &Reducer,
    approval_pending: bool,
    set: GlyphSet,
) -> (&'static str, &'static str, Color) {
    if approval_pending || reducer.task.status == Some(TaskStatus::Paused) {
        return (glyphs::glyph(Glyph::Needs, set), "needs you", theme::AMBER);
    }
    match reducer.task.status {
        Some(TaskStatus::Running) => (glyphs::glyph(Glyph::Spinner, set), "running", theme::AMBER),
        Some(TaskStatus::Completed) => (glyphs::glyph(Glyph::Check, set), "completed", theme::SAGE),
        Some(TaskStatus::Failed) => (glyphs::glyph(Glyph::Cross, set), "failed", theme::CORAL),
        Some(TaskStatus::Cancelled) => {
            (glyphs::glyph(Glyph::Cancel, set), "cancelled", theme::AMBER)
        }
        // Idle is quiet: the word carries the meaning, no glyph needed.
        _ => ("", "idle", theme::DIM),
    }
}

/// The header chip is reserved for anything not plainly running; a live
/// model request borrows it to show the attempt (mapping in the design notes).
fn live_header_state(
    reducer: &Reducer,
    approval_pending: bool,
    set: GlyphSet,
) -> Option<(String, String, Color)> {
    if approval_pending
        || reducer.task.status == Some(TaskStatus::Paused)
        || reducer.task.status != Some(TaskStatus::Running)
    {
        let (glyph, label, color) = header_state(reducer, approval_pending, set);
        return Some((glyph.to_owned(), label.to_owned(), color));
    }
    if let Some(wait) = &reducer.retry_wait {
        return Some((
            glyphs::glyph(Glyph::Retry, set).to_owned(),
            format!(
                "retrying {} / {}",
                wait.next_attempt, reducer.retry_policy.max_attempts
            ),
            theme::AMBER,
        ));
    }
    reducer.provisional.attempt.map(|attempt| {
        (
            glyphs::glyph(Glyph::Spinner, set).to_owned(),
            format!("streaming · attempt {attempt}"),
            theme::AMBER,
        )
    })
}

#[cfg(test)]
fn draw_test_live(frame: &mut Frame<'_>, reducer: &Reducer, input: &str) {
    draw_live(
        frame,
        reducer,
        input,
        input.len(),
        LiveViewOptions {
            sidebar_visible: true,
            ..LiveViewOptions::default()
        },
    );
}

fn render_panel(frame: &mut Frame<'_>, area: Rect, title: &str, lines: Vec<Line<'_>>) {
    frame.render_widget(
        Paragraph::new(lines)
            .block(
                Block::default()
                    .title(format!(" {title} "))
                    .borders(Borders::ALL),
            )
            .style(Style::default().bg(theme::BG))
            .wrap(Wrap { trim: false }),
        area,
    );
}

fn draw_header(frame: &mut Frame<'_>, area: Rect, title: &str) {
    frame.render_widget(
        Paragraph::new(Line::from(vec![
            Span::styled("◆ loom", fg(theme::AMBER).add_modifier(Modifier::BOLD)),
            Span::styled(
                format!("  /  {title}"),
                fg(theme::IVORY).add_modifier(Modifier::BOLD),
            ),
            Span::styled("    one thread per task", fg(theme::DIM)),
        ]))
        .block(
            Block::default()
                .borders(Borders::BOTTOM)
                .border_style(fg(theme::BORDER)),
        ),
        area,
    );
}

fn help_key(key: &'static str, description: &'static str) -> Line<'static> {
    Line::from(vec![
        Span::styled(format!("{key:<14}"), fg(theme::AMBER)),
        Span::styled(description, fg(theme::IVORY)),
    ])
}

fn command_rows(width: u16) -> Vec<Line<'static>> {
    const COLUMN_WIDTH: usize = 18;
    let inner = usize::from(width.saturating_sub(2));
    let columns = (inner / COLUMN_WIDTH).clamp(2, 3);
    crate::palette::COMMANDS
        .chunks(columns)
        .map(|group| {
            Line::from(
                (0..columns)
                    .map(|index| {
                        let name = group.get(index).map_or("", |command| command.name);
                        Span::styled(format!("{name:<COLUMN_WIDTH$}"), fg(theme::AMBER))
                    })
                    .collect::<Vec<_>>(),
            )
        })
        .collect()
}

fn design_area(area: Rect) -> Rect {
    area
}

/// `[key] label` pairs in the wireframes' footer style: key ivory, label dim.
fn key_hint_line(pairs: &[(&str, &str)]) -> Line<'static> {
    let mut spans = Vec::new();
    for (index, (key, label)) in pairs.iter().enumerate() {
        if index > 0 {
            spans.push(Span::raw("   "));
        }
        spans.push(Span::styled(
            format!("[{key}]"),
            fg(theme::IVORY)
                .bg(adapt_color(theme::PANEL))
                .add_modifier(Modifier::BOLD),
        ));
        spans.push(Span::styled(format!(" {label}"), fg(theme::DIM)));
    }
    Line::from(spans)
}

/// Drops trailing hints until the line fits `budget` cells; the first hint
/// (send) always survives.
fn fit_hints<'a>(hints: &[(&'a str, &'a str)], budget: usize) -> Vec<(&'a str, &'a str)> {
    let mut fitted = hints.to_vec();
    while fitted.len() > 1 && hint_line_width(&fitted) > budget {
        fitted.pop();
    }
    fitted
}

fn hint_line_width(hints: &[(&str, &str)]) -> usize {
    hints
        .iter()
        .map(|(key, label)| key.chars().count() + label.chars().count() + 3)
        .sum::<usize>()
        + 3 * hints.len().saturating_sub(1)
}

fn heading(text: &str) -> Line<'static> {
    // Section labels are quiet chrome; amber is reserved for live state.
    Line::from(Span::styled(text.to_owned(), fg(theme::DIM)))
}
fn body(text: &str) -> Line<'static> {
    Line::from(Span::styled(text.to_owned(), fg(theme::IVORY)))
}
fn muted(text: &str) -> Line<'static> {
    Line::from(Span::styled(text.to_owned(), fg(theme::DIM)))
}
fn tinted(text: &str, color: Color) -> Line<'static> {
    Line::from(Span::styled(text.to_owned(), fg(color)))
}

#[allow(clippy::cast_precision_loss)] // compact display rounds to one decimal anyway
fn format_compact_tokens(tokens: u64) -> String {
    if tokens >= 1_000_000 {
        format!("{:.1}M", tokens as f64 / 1_000_000.0)
    } else if tokens >= 1_000 {
        format!("{:.1}K", tokens as f64 / 1000.0)
    } else {
        tokens.to_string()
    }
}
fn status_label(reducer: &Reducer) -> &'static str {
    match reducer.task.status {
        Some(TaskStatus::Running) => "Running",
        Some(TaskStatus::Completed) => "Completed",
        Some(TaskStatus::Cancelled) => "Cancelled",
        Some(TaskStatus::Failed) => "Failed",
        Some(TaskStatus::Paused) => "Awaiting input",
        _ => "Idle",
    }
}

/// State glyph alone, for panels that print the word beside it.
fn status_glyph(reducer: &Reducer) -> &'static str {
    let set = glyph_set();
    match reducer.task.status {
        Some(TaskStatus::Running) => glyphs::glyph(Glyph::Spinner, set),
        Some(TaskStatus::Completed) => glyphs::glyph(Glyph::Check, set),
        Some(TaskStatus::Cancelled) => glyphs::glyph(Glyph::Cancel, set),
        Some(TaskStatus::Failed) => glyphs::glyph(Glyph::Cross, set),
        Some(TaskStatus::Paused) => glyphs::glyph(Glyph::Needs, set),
        _ => glyphs::glyph(Glyph::Pending, set),
    }
}
fn fg(color: Color) -> Style {
    Style::default()
        .fg(adapt_color(color))
        .bg(adapt_color(theme::BG))
}
/// Header spans sit on the header bar, not the ground.
fn header_fg(color: Color) -> Style {
    Style::default()
        .fg(adapt_color(color))
        .bg(adapt_color(theme::HEADER))
}
pub(crate) fn glyph_set() -> GlyphSet {
    if env::var_os("LOOM_ASCII").is_some_and(|value| value == "1") {
        GlyphSet::Ascii
    } else {
        GlyphSet::Unicode
    }
}
thread_local! {
    /// Set once per draw from [`LiveViewOptions::depth`]. Rendering stays a
    /// pure function of state plus this capability value.
    static DEPTH: std::cell::Cell<theme::Depth> =
        const { std::cell::Cell::new(theme::Depth::TrueColor) };
}
pub(crate) fn set_depth(depth: theme::Depth) {
    DEPTH.with(|cell| cell.set(depth));
}
fn adapt_color(color: Color) -> Color {
    DEPTH.with(|cell| theme::adapt(color, cell.get()))
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod approval_render_tests;

#[cfg(test)]
mod pending_sidebar_tests;

#[cfg(test)]
mod idle_sidebar_tests;

#[cfg(test)]
mod retry_scene_tests;
