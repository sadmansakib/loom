use super::sidebar::*;
use super::thread::*;
use super::*;
use loom_core::EventKind;
use loom_core::kernel::transcript::{Item, ToolStatus};
use loom_core::kernel::{
    agent::RemainingBudget,
    context::{ContextBudget, ContextCensus},
    event::EVENT_SCHEMA_VERSION,
    model::ModelResponse,
    transcript::{AssistantMessage, ToolArguments, ToolCall, ToolCallId},
};
use ratatui::{Terminal, backend::TestBackend};

/// A terminal of `size` after one [`draw_live`] pass.
pub(super) fn live_screen(
    (width, height): (u16, u16),
    reducer: &Reducer,
    input: &str,
    cursor: usize,
    options: &LiveViewOptions<'_>,
) -> Terminal<TestBackend> {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
    terminal
        .draw(|frame| draw_live(frame, reducer, input, cursor, *options))
        .unwrap();
    terminal
}

/// Every cell of the screen, row by row, without line breaks.
pub(super) fn symbols(terminal: &Terminal<TestBackend>) -> String {
    let cells = terminal.backend().buffer().content.iter();
    cells.map(ratatui::buffer::Cell::symbol).collect()
}

fn render(scene: Scene) -> ratatui::buffer::Buffer {
    let mut terminal = Terminal::new(TestBackend::new(154, 40)).unwrap();
    terminal.draw(|frame| draw(frame, scene)).unwrap();
    terminal.backend().buffer().clone()
}

/// The picker list must window around the selection so ↑/↓ can always
/// reach every model, even when the catalog overflows the panel.
#[test]
fn picker_list_windows_to_keep_selection_visible() {
    let mut picker = crate::picker::PickerState::empty();
    picker.choices = (0..60)
        .map(|index| {
            crate::picker::model_choice("openrouter".into(), format!("m{index:03}"), None, None)
        })
        .collect();
    picker.selected = 55;
    let mut terminal = Terminal::new(TestBackend::new(80, 20)).unwrap();
    terminal.draw(|frame| draw_picker(frame, &picker)).unwrap();
    let rendered: String = terminal
        .backend()
        .buffer()
        .content()
        .iter()
        .map(ratatui::buffer::Cell::symbol)
        .collect();
    assert!(
        rendered.contains("m055"),
        "selected model must stay visible"
    );
    assert!(rendered.contains("of 60"), "overflow count must show");
    assert!(
        !rendered.contains("m001"),
        "off-window models must not render"
    );
    assert!(
        rendered.contains("REPORTED EFFORTS"),
        "efforts line must stay pinned"
    );
}

/// A picker notice (engine-open failure, discovery state) must be
/// visible in the footer, and must not displace the key hints: on first
/// run a notice is always showing and the hints are the only guidance.
#[test]
fn picker_footer_shows_the_notice() {
    let mut picker = crate::picker::PickerState::empty();
    picker.notice = Some("no custom credentials: export CUSTOM_API_KEY".into());
    let mut terminal = Terminal::new(TestBackend::new(80, 20)).unwrap();
    terminal.draw(|frame| draw_picker(frame, &picker)).unwrap();
    let rendered: String = terminal
        .backend()
        .buffer()
        .content()
        .iter()
        .map(ratatui::buffer::Cell::symbol)
        .collect();
    assert!(rendered.contains("no custom credentials"));
    assert!(
        rendered.contains("↑/↓ choose"),
        "the key hints stay visible beside the notice"
    );
}

/// The live view must own its background on every cell. If any region is
/// left with the default background, terminals whose own background
/// differs from ours (notably Ghostty) paint it grey — the reported
/// "grey rectangle" corruption. This guards that root cause directly.
#[test]
fn live_frame_owns_its_background_everywhere() {
    let reducer = crate::reducer::Reducer::default();
    let terminal = live_screen((120, 40), &reducer, "", 0, &LiveViewOptions::default());
    for cell in terminal.backend().buffer().content() {
        assert_ne!(
            cell.bg,
            Color::Reset,
            "a cell fell back to the terminal default background"
        );
    }
}

#[test]
fn live_sidebar_keeps_a_two_cell_right_margin() {
    let reducer = crate::reducer::Reducer::default();
    let terminal = live_screen((120, 40), &reducer, "", 0, &LiveViewOptions::default());
    for y in 0..40 {
        for x in [118, 119] {
            assert_eq!(
                terminal.backend().buffer().cell((x, y)).unwrap().symbol(),
                " ",
                "column {x} row {y} still reaches the terminal edge"
            );
        }
    }
}

#[test]
fn restored_history_renders_run_boundaries_and_exact_turns() {
    use crate::reducer::{ExecutionTurn, RestoredRun};

    let mut reducer = Reducer::default();
    reducer.restored = true;
    reducer.task.status = Some(TaskStatus::Completed);
    for (key, run, prompt) in [(1, 1, "first task"), (2, 2, "second task")] {
        reducer.execution_turns.insert(
            key,
            ExecutionTurn {
                number: key,
                engine_turn: Some(1),
                run: Some(run),
                user_inputs: vec![prompt.into()],
                transcript: Vec::new(),
            },
        );
        reducer.restored_runs.insert(
            run,
            RestoredRun {
                status: Some(TaskStatus::Completed),
                turns: 1,
                ..RestoredRun::default()
            },
        );
    }
    let terminal = live_screen((120, 40), &reducer, "", 0, &LiveViewOptions::default());
    let rendered = symbols(&terminal);
    assert!(rendered.contains("run 1 · completed"));
    assert!(rendered.contains("run 2 · completed"));
    assert_eq!(rendered.matches("turn 1").count(), 2);
}

#[test]
fn static_scenes_snapshot_text_and_styles_without_runtime_data() {
    use std::{fmt::Write as _, fs, path::PathBuf};

    let scenes = [
        ("main", Scene::Main),
        ("cancel", Scene::Cancel),
        ("retry", Scene::Retry),
        ("complete", Scene::Complete),
        ("picker", Scene::Picker),
        ("help", Scene::Help),
        ("spec", Scene::Spec),
        ("narrow", Scene::Narrow),
        ("compact-a", Scene::CompactA),
        ("compact-b", Scene::CompactB),
    ];
    let mut actual = String::new();
    for (name, scene) in scenes {
        let buffer = render(scene);
        let _ = writeln!(actual, "=== {name} ===");
        actual.push_str(&snapshot(&buffer));
    }

    if env::var_os("UPDATE_TUI_SNAPSHOTS").is_some() {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/snapshots/scenes.snap");
        fs::write(path, &actual).unwrap();
    }
    assert_eq!(actual, include_str!("../../tests/snapshots/scenes.snap"));
}

#[test]
fn help_lists_every_palette_command() {
    let buffer = render(Scene::Help);
    let text = buffer
        .content()
        .iter()
        .map(ratatui::buffer::Cell::symbol)
        .collect::<String>();
    for command in crate::palette::COMMANDS {
        assert!(
            text.contains(command.name),
            "help is missing {}",
            command.name
        );
    }
}

#[test]
fn help_lists_every_keyboard_binding() {
    let buffer = render(Scene::Help);
    let text = buffer
        .content()
        .iter()
        .map(ratatui::buffer::Cell::symbol)
        .collect::<String>();
    for section in crate::keys::KEYMAP {
        assert!(
            text.contains(section.title),
            "help is missing section {}",
            section.title
        );
        for row in section.rows {
            assert!(text.contains(row.action), "help is missing {}", row.action);
        }
    }
}

#[test]
fn idle_screen_snapshots_at_three_widths_in_both_glyph_modes() {
    use std::{fmt::Write as _, fs, path::PathBuf};

    let recent = [
        crate::recent::RecentSession {
            title: "Read every module that touches the event sink and report the call chain"
                .to_owned(),
            turns: 5,
            status: Some(TaskStatus::Completed),
        },
        crate::recent::RecentSession {
            title: "Add a regression test for the retry loop".to_owned(),
            turns: 4,
            status: Some(TaskStatus::Cancelled),
        },
    ];
    let mut actual = String::new();
    for (width, height) in [(140, 40), (100, 30), (70, 24)] {
        for (mode, set) in [("unicode", GlyphSet::Unicode), ("ascii", GlyphSet::Ascii)] {
            for (state, input) in [("closed", ""), ("open", "/")] {
                let _ = writeln!(actual, "=== {width}x{height} {mode} {state} ===");
                let options = LiveViewOptions {
                    workspace: Some("~/work/loom"),
                    session_id: Some("0194a7e2-1f9c-7c3e-9b2a-4d5e6f7a8b9c"),
                    model: Some("deepseek-flash"),
                    effort: Some("high"),
                    thinking: Some("on"),
                    turn_limit: Some(50),
                    idle: IdleFacts {
                        tool_call_budget: Some(200),
                        wall_budget: Some(Duration::from_secs(600)),
                        ..IdleFacts::default()
                    },
                    recent: &recent,
                    glyph_set: Some(set),
                    depth: Some(theme::Depth::TrueColor),
                    ..LiveViewOptions::default()
                };
                let terminal =
                    live_screen((width, height), &Reducer::default(), input, 0, &options);
                actual.push_str(&snapshot(terminal.backend().buffer()));
            }
        }
    }

    if env::var_os("UPDATE_TUI_SNAPSHOTS").is_some() {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/snapshots/idle.snap");
        fs::write(path, &actual).unwrap();
    }
    assert_eq!(actual, include_str!("../../tests/snapshots/idle.snap"));
}

#[test]
fn idle_facts_come_from_the_config_and_the_command_manifest() {
    let workspace = tempfile::tempdir().unwrap();
    let mut config = loom_core::EngineConfig::new(
        "deepseek",
        "deepseek-flash",
        workspace.path().to_path_buf(),
        workspace.path().join("loom.db"),
    );
    let facts = IdleFacts::resolve(&config, false);
    assert_eq!(facts.tool_call_budget, None);
    assert_eq!(facts.wall_budget, None);
    assert_eq!(facts.write_permission, "ask · edits on");
    assert_eq!(facts.shell_permission, "sandboxed");

    config.task_budget = config
        .task_budget
        .with_max_tool_calls(40)
        .with_max_wall_time(Duration::from_secs(90));
    let manifest = workspace.path().join(".loom/commands.toml");
    std::fs::create_dir_all(manifest.parent().unwrap()).unwrap();
    for (verdict, shown) in [("ask", "ask"), ("deny", "listed only")] {
        std::fs::write(&manifest, format!("[policy]\nunknown = \"{verdict}\"\n")).unwrap();
        let facts = IdleFacts::resolve(&config, true);
        assert_eq!(facts.tool_call_budget, Some(40));
        assert_eq!(facts.wall_budget, Some(Duration::from_secs(90)));
        assert_eq!(facts.write_permission, "allowed");
        assert_eq!(facts.shell_permission, shown);
    }
    std::fs::write(&manifest, "not toml").unwrap();
    let facts = IdleFacts::resolve(&config, false);
    assert_eq!(facts.shell_permission, "invalid manifest");
}

fn idle_options() -> LiveViewOptions<'static> {
    LiveViewOptions {
        workspace: Some("~/work/loom"),
        session_id: Some("0194a7e2-1f9c-7c3e-9b2a-4d5e6f7a8b9c"),
        model: Some("deepseek-flash"),
        effort: Some("high"),
        thinking: Some("on"),
        turn_limit: Some(50),
        idle: IdleFacts {
            tool_call_budget: Some(200),
            wall_budget: Some(Duration::from_secs(600)),
            ..IdleFacts::default()
        },
        glyph_set: Some(GlyphSet::Unicode),
        depth: Some(theme::Depth::TrueColor),
        ..LiveViewOptions::default()
    }
}

#[allow(clippy::large_types_passed_by_value)]
fn text_rows(width: u16, height: u16, input: &str, options: LiveViewOptions<'_>) -> Vec<String> {
    let terminal = live_screen((width, height), &Reducer::default(), input, 0, &options);
    let buffer = terminal.backend().buffer();
    (0..buffer.area.height)
        .map(|y| {
            (0..buffer.area.width)
                .map(|x| buffer.cell((x, y)).unwrap().symbol())
                .collect::<String>()
        })
        .collect()
}

#[test]
fn wide_layout_reserves_exactly_38_columns_for_the_sidebar() {
    let mut terminal = Terminal::new(TestBackend::new(140, 40)).unwrap();
    let options = LiveViewOptions {
        sidebar_visible: true,
        ..idle_options()
    };
    terminal
        .draw(|frame| {
            draw_live(frame, &Reducer::default(), "", 0, options);
        })
        .unwrap();
    let buffer = terminal.backend().buffer();
    for y in [2_u16, 10, 20, 30] {
        assert_eq!(
            buffer.cell((140 - SIDEBAR_WIDTH, y)).unwrap().symbol(),
            "│",
            "sidebar must start 38 columns from the right at row {y}"
        );
    }
}

#[test]
fn medium_hides_the_sidebar_until_it_is_opened() {
    let closed = text_rows(
        100,
        30,
        "",
        LiveViewOptions {
            sidebar_visible: false,
            ..idle_options()
        },
    );
    assert!(!closed.iter().any(|row| row.contains("DEFAULT BUDGET")));
    let open = text_rows(
        100,
        30,
        "",
        LiveViewOptions {
            sidebar_visible: true,
            ..idle_options()
        },
    );
    assert!(open.iter().any(|row| row.contains("DEFAULT BUDGET")));
    assert!(open.iter().any(|row| row.contains("no turns yet")));
}

#[test]
fn no_color_ascii_and_16_colour_still_carry_words_and_glyphs() {
    for depth in [theme::Depth::NoColor, theme::Depth::Ansi16] {
        let rows = text_rows(
            140,
            40,
            "",
            LiveViewOptions {
                sidebar_visible: true,
                glyph_set: Some(GlyphSet::Ascii),
                depth: Some(depth),
                ..idle_options()
            },
        );
        let text = rows.join("\n");
        assert!(text.contains("# loom"), "missing ASCII brand: {text}");
        assert!(text.contains("> Describe a task…"));
        assert!(text.contains("SESSION"));
        assert!(text.contains("no turns yet"));
        assert!(text.contains("[/help] help"));
    }
}

pub(super) fn snapshot(buffer: &ratatui::buffer::Buffer) -> String {
    let mut output = String::new();
    for y in 0..buffer.area.height {
        let mut row = Vec::<(String, String)>::new();
        for x in 0..buffer.area.width {
            let cell = buffer.cell((x, y)).unwrap();
            let style = format!("{:?}/{:?}/{:?}", cell.fg, cell.bg, cell.modifier);
            if let Some((text, current_style)) = row.last_mut()
                && *current_style == style
            {
                text.push_str(cell.symbol());
                continue;
            }
            row.push((cell.symbol().to_owned(), style));
        }
        while let Some((text, _)) = row.last_mut() {
            let trimmed = text.trim_end();
            if trimmed.len() == text.len() {
                break;
            }
            text.truncate(trimmed.len());
            if text.is_empty() {
                row.pop();
            }
        }
        if row.is_empty() {
            output.push('\n');
            continue;
        }
        for (text, style) in row {
            use std::fmt::Write as _;
            let _ = write!(output, "[{style}]{text}");
        }
        output.push('\n');
    }
    output
}

#[test]
fn static_task_scenes_never_render_synthetic_run_values() {
    for scene in [Scene::Main, Scene::Cancel, Scene::Retry, Scene::Complete] {
        let rendered = render(scene)
            .content
            .iter()
            .map(ratatui::buffer::Cell::symbol)
            .collect::<String>();
        assert!(rendered.contains("not available in static preview"));
        match scene {
            Scene::Cancel => assert!(rendered.contains("No cancellation event")),
            Scene::Retry => assert!(rendered.contains("No retry events")),
            Scene::Complete => assert!(rendered.contains("No completed task")),
            Scene::Main
            | Scene::Picker
            | Scene::Help
            | Scene::Spec
            | Scene::Narrow
            | Scene::CompactA
            | Scene::CompactB => {}
        }
    }
}

#[test]
fn narrow_view_puts_status_in_the_header_and_keeps_one_hint() {
    let reducer = Reducer::default();
    let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
    terminal
        .draw(|frame| draw_live(frame, &reducer, "", 0, LiveViewOptions::default()))
        .unwrap();
    let buffer = terminal.backend().buffer();
    let rows: Vec<String> = (0..buffer.area.height)
        .map(|y| {
            (0..buffer.area.width)
                .map(|x| buffer.cell((x, y)).unwrap().symbol())
                .collect::<String>()
        })
        .collect();
    assert!(
        rows.iter()
            .any(|row| row.contains("idle · turn") && row.contains("cost")),
        "no status line in {rows:#?}"
    );
    assert!(rows.iter().any(|row| row.contains("[/help] help")));
    assert!(
        !rows
            .iter()
            .any(|row| row.contains("[Esc]") || row.contains("models"))
    );
}

#[test]
fn command_palette_scrolls_to_keep_the_selected_command_visible() {
    let last = crate::palette::COMMANDS.len() - 1;
    let mut terminal = Terminal::new(TestBackend::new(40, 12)).unwrap();
    terminal
        .draw(|frame| draw_palette(frame, frame.area(), "/", last, GlyphSet::Unicode))
        .unwrap();
    let buffer = terminal.backend().buffer();
    let rows: Vec<String> = (0..buffer.area.height)
        .map(|y| {
            (0..buffer.area.width)
                .map(|x| buffer.cell((x, y)).unwrap().symbol())
                .collect::<String>()
        })
        .collect();
    assert!(
        rows.iter()
            .any(|row| row.contains(crate::palette::COMMANDS[last].name))
    );
}

#[test]
fn slash_input_opens_the_command_palette_over_the_composer() {
    let reducer = Reducer::default();
    let mut terminal = Terminal::new(TestBackend::new(130, 30)).unwrap();
    terminal
        .draw(|frame| {
            draw_live(
                frame,
                &reducer,
                "/mod",
                4,
                LiveViewOptions {
                    palette_selected: 0,
                    ..LiveViewOptions::default()
                },
            );
        })
        .unwrap();
    let buffer = terminal.backend().buffer();
    let rows: Vec<String> = (0..buffer.area.height)
        .map(|y| {
            (0..buffer.area.width)
                .map(|x| buffer.cell((x, y)).unwrap().symbol())
                .collect::<String>()
        })
        .collect();
    assert!(rows.iter().any(|row| row.contains("commands")));
    assert!(rows.iter().any(|row| row.contains("/model")));
    assert!(
        !rows.iter().any(|row| row.contains("/export")),
        "filter should hide non-matching commands"
    );
    assert!(rows.iter().any(|row| row.contains("Enter run")));

    // A notice renders above the footer.
    terminal
        .draw(|frame| {
            draw_live(
                frame,
                &reducer,
                "",
                0,
                LiveViewOptions {
                    notice: Some("exported to /tmp/x"),
                    ..LiveViewOptions::default()
                },
            );
        })
        .unwrap();
    let buffer = terminal.backend().buffer();
    let text: String = (0..buffer.area.height)
        .map(|y| {
            (0..buffer.area.width)
                .map(|x| buffer.cell((x, y)).unwrap().symbol())
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n");
    assert!(text.contains("exported to /tmp/x"));
}

#[test]
fn medium_header_truncates_workspace_instead_of_gluing_onto_the_model() {
    let reducer = Reducer::default();
    let long_path = "/var/folders/sf/kblwt_lj3c1gbsvjy52tt2fr0000gn/T/tmp.oTHmCBHiSr/ws";
    let terminal = live_screen(
        (105, 40),
        &reducer,
        "",
        0,
        &LiveViewOptions {
            workspace: Some(long_path),
            model: Some("deepseek-flash"),
            ..LiveViewOptions::default()
        },
    );
    let buffer = terminal.backend().buffer();
    let header: String = (0..buffer.area.width)
        .map(|x| buffer.cell((x, 0)).unwrap().symbol())
        .collect::<String>();
    assert!(header.contains('…'), "workspace not truncated: {header}");
    assert!(
        !header.contains("wsdeepseek-flash"),
        "workspace glued onto model: {header}"
    );
    assert!(header.contains("deepseek-flash"));
}

#[test]
fn idle_home_lists_recent_sessions_and_try_hints() {
    let reducer = Reducer::default();
    let recent = [crate::recent::RecentSession {
        title: "Inspect the retry path".into(),
        turns: 5,
        status: Some(TaskStatus::Completed),
    }];
    let terminal = live_screen(
        (154, 40),
        &reducer,
        "",
        0,
        &LiveViewOptions {
            recent: &recent,
            ..LiveViewOptions::default()
        },
    );
    let buffer = terminal.backend().buffer();
    let rendered = (0..buffer.area.height)
        .map(|y| {
            (0..buffer.area.width)
                .map(|x| buffer.cell((x, y)).unwrap().symbol())
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n");
    assert!(rendered.contains("RECENT"));
    assert!(rendered.contains("Inspect the retry path"));
    assert!(rendered.contains("✓ 5 turns"));
    assert!(rendered.contains("TRY"));
    assert!(rendered.contains("Explain this crate"));
}

#[test]
fn live_renderer_reflects_reducer_state_and_keeps_missing_usage_unknown() {
    let mut reducer = Reducer::default();
    reducer.begin_task("live task provided by user");
    reducer.observed_model = Some("model-from-event".into());
    let terminal = live_screen(
        (154, 40),
        &reducer,
        "",
        0,
        &LiveViewOptions {
            elapsed: Some(Duration::ZERO),
            ..LiveViewOptions::default()
        },
    );
    let buffer = terminal.backend().buffer();
    let rendered = (0..buffer.area.height)
        .map(|y| {
            (0..buffer.area.width)
                .map(|x| buffer.cell((x, y)).unwrap().symbol())
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n");
    assert!(rendered.contains("live task provided by user"));
    assert!(rendered.contains("model-from-event"));
    assert!(rendered.contains("not reported"));
    assert!(!rendered.contains("cost    "));
}

#[test]
fn live_header_falls_back_to_configured_model_before_reporting_unknown() {
    let reducer = Reducer::default();
    let terminal = live_screen(
        (154, 40),
        &reducer,
        "",
        0,
        &LiveViewOptions {
            model: Some("configured-model"),
            ..LiveViewOptions::default()
        },
    );
    let rendered = symbols(&terminal);
    assert!(rendered.contains("configured-model"));
    assert!(!rendered.contains("model not reported"));
}

#[test]
fn read_only_profile_is_visible_in_the_header() {
    let reducer = Reducer::default();
    let terminal = live_screen(
        (154, 40),
        &reducer,
        "",
        0,
        &LiveViewOptions {
            task_mode: Some("read-only"),
            ..LiveViewOptions::default()
        },
    );
    let rendered = symbols(&terminal);
    assert!(rendered.contains("read-only"));
    assert!(rendered.contains("blocked"));
    assert!(!rendered.contains("asks each time"));
}

#[test]
fn live_read_file_result_shows_a_bounded_numbered_preview() {
    let mut reducer = Reducer::default();
    reducer.begin_task("inspect the file");
    reducer.reduce(
        &loom_core::EventEnvelope {
            schema_version: loom_core::kernel::event::EVENT_SCHEMA_VERSION,
            timestamp_millis: None,
            sequence: 0,
            task_id: loom_core::TaskId::new(),
            kind: loom_core::EventKind::TurnStarted { turn: 1 },
        },
        1,
    );
    reducer.reduce(
        &loom_core::EventEnvelope {
            schema_version: loom_core::kernel::event::EVENT_SCHEMA_VERSION,
            timestamp_millis: None,
            sequence: 1,
            task_id: loom_core::TaskId::new(),
            kind: loom_core::EventKind::ToolStarted {
                name: "read_file".into(),
                call_id: loom_core::kernel::transcript::ToolCallId::try_from("read-1".to_owned())
                    .unwrap(),
                arguments: r#"{"path":"src/lib.rs"}"#.to_owned(),
            },
        },
        1,
    );
    let read_window = concat!(
        "src/lib.rs: 6 lines\n",
        "1\tfn main() {\n",
        "2\t    // comment explaining the next line\n",
        "3\t    first_visible_call()\n",
        "4\t    fourth_line_hidden_when_collapsed()\n",
        "5\t    fifth_line_hidden_when_collapsed()\n",
        "6\t    sixth_line_hidden_when_collapsed()",
    );
    let call_id = loom_core::kernel::transcript::ToolCallId::try_from("read-1".to_owned()).unwrap();
    reducer.reduce(
        &loom_core::EventEnvelope {
            schema_version: loom_core::kernel::event::EVENT_SCHEMA_VERSION,
            timestamp_millis: None,
            sequence: 2,
            task_id: loom_core::TaskId::new(),
            kind: loom_core::EventKind::ToolCompleted {
                name: "read_file".into(),
                call_id,
                status: loom_core::kernel::transcript::ToolStatus::Success,
                content_head: read_window.to_owned(),
            },
        },
        2,
    );
    reducer.committed_transcript.push(Item::ToolResult(
        loom_core::kernel::transcript::ToolResult::new(
            loom_core::kernel::transcript::ToolCallId::try_from("read-1".to_owned()).unwrap(),
            loom_core::kernel::transcript::ToolStatus::Success,
            read_window,
            false,
        ),
    ));
    let mut session = loom_core::Session::new(loom_core::SessionId::new());
    session.transcript.clone_from(&reducer.committed_transcript);
    reducer.reconcile_session(&session);
    reducer.selected = Some(crate::reducer::Selection::ToolCall {
        turn: 1,
        call_id: "read-1".to_owned(),
    });
    let mut terminal = Terminal::new(TestBackend::new(154, 40)).unwrap();
    terminal
        .draw(|frame| draw_test_live(frame, &reducer, "inspect the file"))
        .unwrap();
    let rendered = symbols(&terminal);

    // The window header summarizes the read and the preview keeps the
    // numbered gutter for the first lines.
    assert!(rendered.contains("src/lib.rs: 6 lines"));
    assert!(rendered.contains("1 │ fn main() {"));
    assert!(rendered.contains("2 │     // comment explaining the next line"));
    assert!(rendered.contains("3 │     first_visible_call()"));
    // Lines past the collapsed cap are elided with an honest count.
    assert!(!rendered.contains("fourth_line_hidden_when_collapsed"));
    assert!(rendered.contains("… 3 more lines · ^O"));
}

#[test]
fn tool_errors_keep_their_category_and_message() {
    let mut reducer = Reducer::default();
    reducer.begin_task("run the tool");
    reducer.reduce(
        &loom_core::EventEnvelope {
            schema_version: loom_core::kernel::event::EVENT_SCHEMA_VERSION,
            timestamp_millis: None,
            sequence: 0,
            task_id: loom_core::TaskId::new(),
            kind: loom_core::EventKind::TurnStarted { turn: 1 },
        },
        1,
    );
    // The model requested the tool before it executed: a real
    // ModelCompleted registers the assistant message (and its tool call)
    // in the turn transcript so the branch line renders.
    reducer.reduce(
        &loom_core::EventEnvelope {
            schema_version: EVENT_SCHEMA_VERSION,
            timestamp_millis: None,
            sequence: 1,
            task_id: loom_core::TaskId::new(),
            kind: loom_core::EventKind::ModelCompleted {
                response: ModelResponse::from(AssistantMessage::calling(
                    "",
                    vec![ToolCall {
                        id: ToolCallId::try_from("cmd-1".to_owned()).unwrap(),
                        name: "run_command".to_owned(),
                        arguments: ToolArguments::try_from(serde_json::json!({
                            "program": "cargo"
                        }))
                        .unwrap(),
                    }],
                )),
            },
        },
        900,
    );
    reducer.reduce(
        &loom_core::EventEnvelope {
            schema_version: EVENT_SCHEMA_VERSION,
            timestamp_millis: None,
            sequence: 2,
            task_id: loom_core::TaskId::new(),
            kind: loom_core::EventKind::ToolStarted {
                name: "run_command".into(),
                call_id: ToolCallId::try_from("cmd-1".to_owned()).unwrap(),
                arguments: r#"{"program":"cargo"}"#.to_owned(),
            },
        },
        1000,
    );
    let call_id = loom_core::kernel::transcript::ToolCallId::try_from("cmd-1".to_owned()).unwrap();
    reducer.reduce(
        &loom_core::EventEnvelope {
            schema_version: loom_core::kernel::event::EVENT_SCHEMA_VERSION,
            timestamp_millis: None,
            sequence: 3,
            task_id: loom_core::TaskId::new(),
            kind: loom_core::EventKind::ToolCompleted {
                name: "run_command".into(),
                call_id,
                status: loom_core::kernel::transcript::ToolStatus::Error(
                    loom_core::kernel::transcript::ToolFailure::Timeout,
                ),
                content_head: "timed out after 30s waiting for cargo test".to_owned(),
            },
        },
        1250,
    );
    reducer.committed_transcript.push(Item::ToolResult(
        loom_core::kernel::transcript::ToolResult::new(
            loom_core::kernel::transcript::ToolCallId::try_from("cmd-1".to_owned()).unwrap(),
            loom_core::kernel::transcript::ToolStatus::Error(
                loom_core::kernel::transcript::ToolFailure::Timeout,
            ),
            "timed out after 30s waiting for cargo test",
            false,
        ),
    ));
    let mut session = loom_core::Session::new(loom_core::SessionId::new());
    session.transcript.clone_from(&reducer.committed_transcript);
    reducer.reconcile_session(&session);
    let mut terminal = Terminal::new(TestBackend::new(154, 40)).unwrap();
    terminal
        .draw(|frame| draw_test_live(frame, &reducer, "run the tool"))
        .unwrap();
    let rendered = symbols(&terminal);

    assert!(rendered.contains("Timeout"));
    assert!(rendered.contains("model sees: error: timed out after 30s waiting for cargo test"));
    // Duration stays visible even though the call failed.
    assert!(rendered.contains("250 ms"), "{rendered}");
    assert!(!rendered.contains("· done"));
}

#[test]
fn streaming_turn_shows_cursor_and_provisional_reasoning() {
    let mut reducer = Reducer::default();
    reducer.begin_task("streaming task");
    reducer.reduce(
        &loom_core::EventEnvelope {
            schema_version: loom_core::kernel::event::EVENT_SCHEMA_VERSION,
            timestamp_millis: None,
            sequence: 0,
            task_id: loom_core::TaskId::new(),
            kind: loom_core::EventKind::TaskStarted,
        },
        0,
    );
    reducer.reduce(
        &loom_core::EventEnvelope {
            schema_version: loom_core::kernel::event::EVENT_SCHEMA_VERSION,
            timestamp_millis: None,
            sequence: 1,
            task_id: loom_core::TaskId::new(),
            kind: loom_core::EventKind::TurnStarted { turn: 1 },
        },
        1,
    );
    reducer.provisional.reasoning = "weighing two approaches".to_owned();
    reducer.provisional.text = "partial answer so far".to_owned();
    let mut terminal = Terminal::new(TestBackend::new(154, 40)).unwrap();
    terminal
        .draw(|frame| draw_test_live(frame, &reducer, "streaming task"))
        .unwrap();
    let rendered = symbols(&terminal);

    assert!(rendered.contains("reasoning ·"));
    assert!(rendered.contains("weighing two approaches"));
    assert!(rendered.contains("partial answer so far"));
    assert!(rendered.contains("▌"));
}

#[test]
fn paused_task_awaits_input() {
    let mut reducer = Reducer::default();
    reducer.begin_task("paused task");
    reducer.task.status = Some(TaskStatus::Paused);
    let mut terminal = Terminal::new(TestBackend::new(154, 40)).unwrap();
    terminal
        .draw(|frame| draw_test_live(frame, &reducer, "paused task"))
        .unwrap();
    let rendered = symbols(&terminal);

    assert!(rendered.contains("Needs you"));
    assert!(!rendered.contains("Paused"));
}

#[test]
fn run_cost_uses_catalog_per_million_prices_when_provider_cost_is_missing() {
    let mut reducer = Reducer::default();
    reducer.usage.input_tokens = 2_000;
    reducer.usage.output_tokens = 1_000;
    let pricing = ModelPricing {
        input_per_million: Some(3.0),
        output_per_million: Some(15.0),
    };

    assert_eq!(
        format_run_cost(&reducer, Some(pricing)),
        Some("~$0.0210 est.".to_owned())
    );
}

#[test]
fn reported_run_cost_takes_precedence_over_catalog_estimate() {
    let mut reducer = Reducer::default();
    reducer.usage.input_tokens = 2_000;
    reducer.usage.cost_usd = Some(0.0042);
    let pricing = ModelPricing {
        input_per_million: Some(3.0),
        output_per_million: Some(15.0),
    };

    assert_eq!(
        format_run_cost(&reducer, Some(pricing)),
        Some("$0.0042".to_owned())
    );
}

#[test]
fn live_prompt_is_bordered_cursorable_and_final_answer_stays_visible() {
    let mut reducer = Reducer::default();
    reducer.begin_task("explain the result");
    reducer.committed_transcript.push(Item::Assistant(
        loom_core::kernel::transcript::AssistantMessage::text("The final answer is visible."),
    ));
    let mut terminal = Terminal::new(TestBackend::new(154, 40)).unwrap();
    terminal
        .draw(|frame| draw_test_live(frame, &reducer, "ask @src/lib.rs"))
        .unwrap();
    let buffer = terminal.backend().buffer();
    let rendered = buffer
        .content
        .iter()
        .map(ratatui::buffer::Cell::symbol)
        .collect::<String>();
    assert!(rendered.contains("❯ ask @src/lib.rs"));
    assert!(rendered.contains("final answer"));
    assert!(rendered.contains("The final answer is visible."));
    assert!(rendered.contains("ask @src/lib.rs"));
    assert!(terminal.backend().cursor_visible());
}

#[test]
fn file_suggestions_are_visible_below_the_prompt() {
    let reducer = Reducer::default();
    let mut terminal = Terminal::new(TestBackend::new(100, 36)).unwrap();
    terminal
        .draw(|frame| {
            let suggestions = ["README.md".to_owned()];
            draw_live_scrolled(
                frame,
                &reducer,
                "inspect @REA",
                12,
                LiveViewOptions {
                    file_suggestions: &suggestions,
                    ..LiveViewOptions::default()
                },
            );
        })
        .unwrap();
    let text = symbols(&terminal);
    assert!(text.contains("FILES · Tab completes"));
    assert!(text.contains("@README.md"));
}

#[test]
fn markdown_is_rendered_without_syntax_markers() {
    let lines = markdown_lines(
        "## Repo state\n`main`, **59 commits ahead**\n\n- first item\n- second *emphasis*\n\n\
             ```rust\nfn main() {}\n```\n| a | b |\n|---|---|\n| 1 | 2 |\n\n> quoted",
    );
    let rendered = lines
        .iter()
        .map(|line| {
            line.spans
                .iter()
                .map(|span| span.content.as_ref())
                .collect::<String>()
        })
        .collect::<Vec<_>>();
    assert_eq!(rendered[0], "Repo state");
    assert_eq!(rendered[1], "main, 59 commits ahead");
    assert!(rendered.iter().any(|line| line == "• first item"));
    assert!(rendered.iter().any(|line| line == "• second emphasis"));
    assert!(rendered.iter().any(|line| line.trim() == "fn main() {}"));
    assert!(rendered.iter().any(|line| line == "a │ b"));
    assert!(rendered.iter().any(|line| line == "│ quoted"));
    assert!(
        rendered.iter().all(|line| !line.contains("**")
            && !line.contains('`')
            && !line.contains("---")
            && !line.contains("##")),
        "markdown markers must not reach the screen: {rendered:?}"
    );
}

#[test]
fn thread_text_does_not_run_under_the_scrollbar() {
    let mut terminal = Terminal::new(TestBackend::new(20, 10)).unwrap();
    let mut lines: Vec<Line<'static>> = (0..12).map(|_| Line::from("filler")).collect();
    lines.push(Line::from("aaaa bbbb cccc ddddd"));
    terminal
        .draw(|frame| render_thread_scrolled(frame, frame.area(), &lines, 0))
        .unwrap();
    let text = symbols(&terminal);
    assert!(
        text.contains("ddddd"),
        "wrapped text must not be overwritten by the scrollbar: {text:?}"
    );
}

#[test]
fn structured_payloads_are_not_dumped_into_the_thread() {
    assert_eq!(
        human_readable_content(r#"{"type":"thinking","secret":"x"}"#),
        "(structured output hidden)"
    );
    assert_eq!(
        concise_arguments(r#"{"path":"src/lib.rs","recursive":true}"#),
        "path=src/lib.rs · recursive=true"
    );
    assert_eq!(tool_result_summary(r#"{"files":["a","b"]}"#), "result · 19");
    assert_eq!(
        tool_result_summary("Found README.md\nextra output"),
        "Found README.md"
    );
    assert_eq!(
        tool_result_summary("src/a.rs: 42 lines\n1\tsecret_file_content"),
        "src/a.rs: 42 lines"
    );
}

#[test]
fn prompt_cursor_sits_after_the_prompt_glyph_and_scrolls_with_wrapped_input() {
    let area = Rect::new(4, 7, 12, 3);
    assert_eq!(prompt_cursor("", 0, area), (7, 8, 0));
    assert_eq!(prompt_cursor("abc", 3, area), (10, 8, 0));
    let input = "abcdefghijklmno";
    assert_eq!(prompt_cursor(input, input.len(), area), (12, 8, 1));
}

#[test]
fn live_context_and_remaining_budget_render_authoritative_event_values() {
    let mut reducer = Reducer::default();
    let context_budget = ContextBudget {
        max_input_tokens: 12_000,
        reserved_output_tokens: 2_000,
    };
    let census: ContextCensus = serde_json::from_value(serde_json::json!({
        "system_prompt": 120,
        "repo_facts": 30,
        "user_items": 40,
        "assistant_history": 300,
        "reasoning_replay": 50,
        "tool_results": 60,
        "tool_specs": 70,
        "total": 670
    }))
    .unwrap();
    let remaining_budget: RemainingBudget = serde_json::from_value(serde_json::json!({
        "input_tokens": 800,
        "output_tokens": null,
        "total_tokens": 1300,
        "tool_calls": 2,
        "wall_time": {"secs": 478, "nanos": 0}
    }))
    .unwrap();
    reducer.context_progress = Some(crate::reducer::ContextProgress {
        turn: 3,
        context_budget,
        census,
        remaining_budget,
        elapsed_at_compile: Some(Duration::from_secs(102)),
        tool_calls_used: 7,
    });
    reducer.tool_calls_started = 7;
    let terminal = live_screen(
        (154, 60),
        &reducer,
        "",
        0,
        &LiveViewOptions {
            elapsed: Some(Duration::from_secs(102)),
            ..LiveViewOptions::default()
        },
    );
    let text = symbols(&terminal);
    assert!(text.contains("800 remaining"));
    assert!(text.contains("system + tools"));
    assert!(text.contains("7 / 9"));
    assert!(text.contains("01:42 / 09:40"), "{text:?}");
    assert!(
        terminal
            .backend()
            .buffer()
            .content
            .iter()
            .filter(|cell| cell.symbol() == "━")
            .count()
            >= 40,
        "expected tool-call and wall-time budget bars"
    );
}

#[test]
fn runtime_sidebar_keeps_every_section_and_events_visible() {
    let mut reducer = Reducer::default();
    reducer.task.task_id = Some(loom_core::TaskId::new());
    reducer.task.status = Some(loom_core::kernel::session::TaskStatus::Running);
    reducer.event_count = 1284;
    reducer.recent_events = vec![
        "#1284 ReasoningDelta".into(),
        "#1283 ModelRequestStarted".into(),
        "#1282 TurnStarted".into(),
    ];
    // The footer owns the event counter; the sidebar must NOT repeat it.
    let terminal = live_screen(
        (154, 40),
        &reducer,
        "",
        0,
        &LiveViewOptions {
            elapsed: Some(Duration::from_secs(102)),
            dropped: Some(0),
            ..LiveViewOptions::default()
        },
    );
    let rendered = symbols(&terminal);

    for section in ["TASK", "BUDGET", "NEXT REQUEST · CONTEXT", "COST", "EVENTS"] {
        assert!(
            rendered.contains(section),
            "missing {section} section: {rendered}"
        );
    }
    assert!(rendered.contains("#1284 ReasoningDelta"));
    assert_eq!(
        rendered.matches("events 1284 · dropped 0").count(),
        1,
        "the event counter must render exactly once, in the footer only"
    );
}

#[test]
fn dropped_events_turn_the_footer_into_an_incomplete_trace() {
    let mut reducer = Reducer::default();
    reducer.task.status = Some(loom_core::kernel::session::TaskStatus::Running);
    reducer.event_count = 12;
    let terminal = live_screen(
        (140, 40),
        &reducer,
        "",
        0,
        &LiveViewOptions {
            dropped: Some(3),
            ..idle_options()
        },
    );
    let rendered = symbols(&terminal);
    assert!(
        rendered.contains("events 12 · dropped 3 · trace incomplete"),
        "{rendered}"
    );
}

#[test]
fn context_bar_uses_proportional_census_categories_and_legend_colors() {
    let census: ContextCensus = serde_json::from_value(serde_json::json!({
        "system_prompt": 50,
        "repo_facts": 0,
        "user_items": 25,
        "assistant_history": 0,
        "reasoning_replay": 0,
        "tool_results": 25,
        "tool_specs": 0,
        "total": 120
    }))
    .unwrap();

    let bar = context_bar(census, 21);
    let symbols = bar
        .spans
        .iter()
        .map(|span| span.content.as_ref())
        .collect::<String>();
    let system_style = bar.spans[0].style;
    let user_style = bar.spans[1].style;
    let tools_style = bar.spans[2].style;
    let segments = context_segments(census, 30);

    assert_eq!(symbols.chars().count(), 20);
    assert_eq!(symbols.chars().filter(|symbol| *symbol == '█').count(), 20);
    assert_eq!(
        bar.spans
            .iter()
            .map(|span| span.content.chars().count())
            .collect::<Vec<_>>(),
        [10, 5, 5]
    );
    assert_eq!(segments.len(), 3);
    assert_eq!(segments[0].spans[0].style, system_style);
    assert_eq!(segments[1].spans[0].style, user_style);
    assert_eq!(segments[2].spans[0].style, tools_style);
    assert!(segments[0].to_string().contains("system + tools"));
    assert!(segments[1].to_string().contains("user"));
    assert!(segments[2].to_string().contains("tool results"));
}

#[test]
fn empty_context_census_reports_unavailable_categories_without_fake_segments() {
    let census = ContextCensus::default();
    assert!(
        context_bar(census, 12)
            .spans
            .iter()
            .all(|span| !span.content.contains('█'))
    );
    assert_eq!(
        context_segments(census, 30)[0].to_string(),
        "no categorized tokens reported"
    );
}

#[test]
fn sidebar_event_offset_reveals_older_events() {
    let mut reducer = Reducer::default();
    reducer.recent_events = (0..8)
        .rev()
        .map(|sequence| format!("#{sequence} TurnStarted"))
        .collect();
    let terminal = live_screen(
        (154, 40),
        &reducer,
        "",
        0,
        &LiveViewOptions {
            sidebar_scroll_back: 5,
            ..LiveViewOptions::default()
        },
    );
    let rendered = symbols(&terminal);
    assert!(rendered.contains("#2 TurnStarted"));
    assert!(!rendered.contains("#7 TurnStarted"));
}

#[test]
fn unbounded_context_and_budget_are_not_rendered_as_zero() {
    let mut reducer = Reducer::default();
    reducer.context_progress = Some(crate::reducer::ContextProgress {
        turn: 1,
        context_budget: ContextBudget {
            max_input_tokens: 20_000,
            reserved_output_tokens: 4_000,
        },
        census: ContextCensus::default(),
        remaining_budget: RemainingBudget::default(),
        elapsed_at_compile: None,
        tool_calls_used: 0,
    });
    let terminal = live_screen(
        (154, 60),
        &reducer,
        "",
        0,
        &LiveViewOptions {
            elapsed: Some(Duration::ZERO),
            ..LiveViewOptions::default()
        },
    );
    let rendered = symbols(&terminal);
    assert!(rendered.contains("unbounded"), "{rendered}");
    assert!(rendered.contains("total (est.) 0"));
    assert!(!rendered.contains("0 remaining"));
    assert!(
        terminal
            .backend()
            .buffer()
            .content
            .iter()
            .filter(|cell| cell.symbol() == "━")
            .count()
            >= 40,
        "unbounded tool-call and wall-time limits should still show neutral tracks"
    );
}

#[test]
fn completed_summary_is_rendered_from_engine_record() {
    let mut reducer = Reducer::default();
    let task_id = loom_core::TaskId::new();
    let mut summary = loom_core::TaskSummary::empty(task_id);
    summary.turns = 4;
    summary.model_requests = 5;
    summary.input_tokens = 600;
    summary.output_tokens = 80;
    summary.successful_tool_calls = 3;
    summary.failed_tool_calls = 1;
    summary.wall_time = Duration::from_secs(12);
    summary.events_dropped = 2;
    summary.last_context_census.total = 28;
    summary.remaining_budget.input_tokens = Some(0);
    summary.remaining_budget.total_tokens = Some(9);
    reducer.set_summary(summary);

    let terminal = live_screen(
        (154, 60),
        &reducer,
        "",
        0,
        &LiveViewOptions {
            elapsed: Some(Duration::from_secs(2)),
            ..LiveViewOptions::default()
        },
    );
    let rendered = symbols(&terminal);
    assert!(rendered.contains("COMPLETED RUN RECORD"));
    assert!(rendered.contains("turns 4 · model requests 5"));
    assert!(rendered.contains("tools 3 succeeded · 1 failed"));
    assert!(rendered.contains("wall time 12s · dropped events 2"));
    assert!(rendered.contains("final request census 28 tokens"));
    assert!(rendered.contains("input budget 0 remaining"));
    assert!(rendered.contains("unbounded"));
}

#[test]
fn static_previews_never_imply_a_ready_task_or_live_counters() {
    for scene in [Scene::Main, Scene::Cancel, Scene::Retry, Scene::Complete] {
        let buffer = render(scene);
        let rendered = buffer
            .content
            .iter()
            .map(ratatui::buffer::Cell::symbol)
            .collect::<String>();
        assert!(rendered.contains("preview · no live data"));
        assert!(!rendered.contains("· Ready"));
        assert!(!rendered.contains("events 0"));
        assert!(rendered.contains("tools   not available"));
    }
}

fn batch_event(
    sequence: u64,
    task: loom_core::TaskId,
    kind: EventKind,
) -> loom_core::EventEnvelope {
    loom_core::EventEnvelope {
        schema_version: EVENT_SCHEMA_VERSION,
        timestamp_millis: None,
        sequence,
        task_id: task,
        kind,
    }
}

fn live_rows(reducer: &Reducer, width: u16, height: u16) -> Vec<String> {
    let terminal = live_screen(
        (width, height),
        reducer,
        "",
        0,
        &LiveViewOptions {
            sidebar_visible: true,
            glyph_set: Some(GlyphSet::Unicode),
            depth: Some(theme::Depth::TrueColor),
            ..LiveViewOptions::default()
        },
    );
    let buffer = terminal.backend().buffer();
    (0..buffer.area.height)
        .map(|y| {
            (0..buffer.area.width)
                .map(|x| buffer.cell((x, y)).unwrap().symbol())
                .collect::<String>()
        })
        .collect()
}

fn call(id: &str, name: &str) -> ToolCall {
    ToolCall {
        id: ToolCallId::try_from(id.to_owned()).unwrap(),
        name: name.to_owned(),
        arguments: ToolArguments::try_from(serde_json::json!({})).unwrap(),
    }
}

#[test]
fn live_batch_reports_an_interleaved_completion_at_wide_and_narrow_widths() {
    let task = loom_core::TaskId::new();
    let mut reducer = Reducer::default();
    reducer.begin_task("inspect both paths");
    for (sequence, timestamp, kind) in [
        (0, 1_000, EventKind::TaskStarted),
        (1, 1_000, EventKind::TurnStarted { turn: 1 }),
        (
            2,
            1_100,
            EventKind::ModelCompleted {
                response: ModelResponse::from(AssistantMessage::calling(
                    "",
                    vec![call("slow", "read_file"), call("fast", "search")],
                )),
            },
        ),
        (
            3,
            2_000,
            EventKind::ToolStarted {
                name: "read_file".into(),
                call_id: ToolCallId::try_from("slow".to_owned()).unwrap(),
                arguments: "{}".into(),
            },
        ),
        (
            4,
            2_001,
            EventKind::ToolStarted {
                name: "search".into(),
                call_id: ToolCallId::try_from("fast".to_owned()).unwrap(),
                arguments: "{}".into(),
            },
        ),
        (
            5,
            2_050,
            EventKind::ToolCompleted {
                name: "search".into(),
                call_id: ToolCallId::try_from("fast".to_owned()).unwrap(),
                status: ToolStatus::Success,
                content_head: "found it".into(),
            },
        ),
    ] {
        reducer.reduce(&batch_event(sequence, task, kind), timestamp);
    }

    for (width, height) in [(140, 40), (70, 24)] {
        let text = live_rows(&reducer, width, height).join("\n");
        assert!(
            text.contains("2 read-only calls · 1 active · 1 done"),
            "live phase counts missing at {width}x{height}\n{text}"
        );
        assert!(
            !text.contains("1 queued"),
            "settled fast call queued\n{text}"
        );
    }
}

#[test]
fn cancelled_batch_settles_started_and_never_polled_calls() {
    let task = loom_core::TaskId::new();
    let mut reducer = Reducer::default();
    reducer.begin_task("inspect three paths");
    for (sequence, timestamp, kind) in [
        (0, 1_000, EventKind::TaskStarted),
        (1, 1_000, EventKind::TurnStarted { turn: 1 }),
        (
            2,
            1_100,
            EventKind::ModelCompleted {
                response: ModelResponse::from(AssistantMessage::calling(
                    "",
                    vec![
                        call("done", "read_file"),
                        call("inflight", "search"),
                        call("never", "list_dir"),
                    ],
                )),
            },
        ),
        (
            3,
            2_000,
            EventKind::ToolStarted {
                name: "read_file".into(),
                call_id: ToolCallId::try_from("done".to_owned()).unwrap(),
                arguments: "{}".into(),
            },
        ),
        (
            4,
            2_010,
            EventKind::ToolCompleted {
                name: "read_file".into(),
                call_id: ToolCallId::try_from("done".to_owned()).unwrap(),
                status: ToolStatus::Success,
                content_head: "ok".into(),
            },
        ),
        (
            5,
            2_020,
            EventKind::ToolStarted {
                name: "search".into(),
                call_id: ToolCallId::try_from("inflight".to_owned()).unwrap(),
                arguments: "{}".into(),
            },
        ),
        (
            6,
            2_100,
            EventKind::ToolCompleted {
                name: "search".into(),
                call_id: ToolCallId::try_from("inflight".to_owned()).unwrap(),
                status: ToolStatus::Cancelled { started: true },
                content_head: "cancelled during execution".into(),
            },
        ),
        (
            7,
            2_100,
            EventKind::ToolCompleted {
                name: "list_dir".into(),
                call_id: ToolCallId::try_from("never".to_owned()).unwrap(),
                status: ToolStatus::Cancelled { started: false },
                content_head: "not started".into(),
            },
        ),
        (8, 2_200, EventKind::TaskCancelled),
    ] {
        reducer.reduce(&batch_event(sequence, task, kind), timestamp);
    }

    for (width, height) in [(140, 40), (70, 24)] {
        let text = live_rows(&reducer, width, height).join("\n");
        assert!(
            text.matches("cancelled").count() >= 2,
            "both cancellation outcomes missing at {width}x{height}\n{text}"
        );
        assert!(!text.contains("1 active"), "stale active row\n{text}");
        assert!(!text.contains("1 queued"), "stale queued row\n{text}");
    }
}
