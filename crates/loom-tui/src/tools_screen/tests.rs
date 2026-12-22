use super::*;
use ratatui::backend::TestBackend;

fn screen() -> ToolsScreen {
    ToolsScreen {
        mcp: vec![McpRow {
            name: "github".into(),
            command: "npx -y @modelcontextprotocol/server-github".into(),
            connected: Some(true),
        }],
        selected: 5,
        calls: BTreeMap::from([("write_file".to_owned(), 3)]),
        deferred: None,
        loaded: None,
        writes_allowed: false,
        command: crate::command_line::CommandLine::default(),
    }
}

#[test]
fn draw_lists_deferred_count_and_loaded_surface() {
    let text_of = |tools: &ToolsScreen| {
        let backend = TestBackend::new(130, 60);
        let mut terminal = ratatui::Terminal::new(backend).expect("test terminal");
        terminal
            .draw(|frame| draw(frame, Rect::new(0, 0, 130, 60), tools))
            .expect("draw");
        terminal
            .backend()
            .buffer()
            .content
            .iter()
            .map(ratatui::buffer::Cell::symbol)
            .collect::<String>()
    };
    let loaded: Vec<String> = (1..=9).map(|n| format!("mcp_mock_tool_{n}")).collect();
    let full = text_of(&screen().with_mcp_surface(57, loaded));
    assert!(full.contains("57 deferred tools"));
    assert!(full.contains("LOADED ON THE SURFACE"));
    assert!(full.contains("mcp_mock_tool_1"));
    assert!(full.contains("+1 more"));
    assert!(full.contains("9 loaded"));
    // Some(empty) is a live engine with nothing loaded yet: the
    // block shows the empty-state line, the footer says 0.
    let empty = text_of(&screen().with_mcp_surface(0, Vec::new()));
    assert!(empty.contains("LOADED ON THE SURFACE"));
    assert!(empty.contains("none — the model loads tools per job"));
    assert!(empty.contains("0 loaded"));
    assert!(!empty.contains("deferred tools"));
    // No engine attached: the block hides rather than guess.
    let bare = text_of(&screen());
    assert!(!bare.contains("LOADED ON THE SURFACE"));
    assert!(!bare.contains("loaded"));
}

#[test]
fn keys_move_toggle_retry_and_close() {
    let mut tools = ToolsScreen::load(Path::new("/nonexistent"), &[]);
    assert!(tools.mcp.is_empty());
    assert_eq!(tools.key(KeyCode::Up.into()), Some(ToolsAction::Consumed)); // clamps at top
    tools.selected = 5;
    assert_eq!(tools.key(KeyCode::Up.into()), Some(ToolsAction::Consumed));
    assert_eq!(tools.key(KeyCode::Down.into()), Some(ToolsAction::Consumed));
    assert_eq!(
        tools.key(KeyEvent::from(KeyCode::Char(' '))),
        Some(ToolsAction::ToggleWrites)
    );
    assert_eq!(
        tools.key(KeyEvent::from(KeyCode::Char('r'))),
        Some(ToolsAction::Retry)
    );
    assert_eq!(tools.key(KeyCode::Esc.into()), Some(ToolsAction::Close));
}

#[test]
fn draw_lists_builtin_classes_and_mcp_servers() {
    let backend = TestBackend::new(130, 30);
    let mut terminal = ratatui::Terminal::new(backend).expect("test terminal");
    let tools = screen();
    terminal
        .draw(|frame| draw(frame, Rect::new(0, 0, 130, 30), &tools))
        .expect("draw");
    let buffer = terminal.backend().buffer().clone();
    let text: String = buffer
        .content
        .iter()
        .map(ratatui::buffer::Cell::symbol)
        .collect();
    for needle in [
        "/tools",
        "BUILT-IN",
        "read_file",
        "write_file",
        "ask never",
        "manifest policy",
        "MCP SERVERS",
        "github",
        "connected",
        "10 built-in · 1 MCP",
        "[/permission]",
        "class",
        "timeout",
        "ARGS",
    ] {
        assert!(text.contains(needle), "missing {needle}");
    }
}

#[test]
fn idle_sidebar_read_count_matches_the_built_in_read_tools() {
    let reads = BUILT_IN
        .iter()
        .filter(|(_, class)| matches!(class, Class::Read))
        .count();
    assert_eq!(
        crate::scene_views::IdleFacts::default().read_permission,
        format!("{reads} on")
    );
}

#[test]
fn failed_server_shows_the_failure_and_unattempted_the_open_hint() {
    let mut tools = screen();
    tools.mcp[0].connected = Some(false);
    let backend = TestBackend::new(130, 30);
    let mut terminal = ratatui::Terminal::new(backend).expect("test terminal");
    terminal
        .draw(|frame| draw(frame, Rect::new(0, 0, 130, 30), &tools))
        .expect("draw");
    let text: String = terminal
        .backend()
        .buffer()
        .content
        .iter()
        .map(ratatui::buffer::Cell::symbol)
        .collect();
    assert!(text.contains("failed to attach"));
    tools.mcp[0].connected = None;
    let backend = TestBackend::new(130, 30);
    let mut terminal = ratatui::Terminal::new(backend).expect("test terminal");
    terminal
        .draw(|frame| draw(frame, Rect::new(0, 0, 130, 30), &tools))
        .expect("draw");
    let text: String = terminal
        .backend()
        .buffer()
        .content
        .iter()
        .map(ratatui::buffer::Cell::symbol)
        .collect();
    assert!(text.contains("attaches when a session opens"));
}

#[test]
fn narrow_terminal_keeps_the_attach_status_visible() {
    // At 80 columns the command can be clipped; the status may not,
    // because it is the only thing that says whether the server's
    // tools exist in this session.
    let mut tools = screen();
    tools.mcp[0].connected = Some(true);
    tools.mcp.push(crate::tools_screen::McpRow {
        name: "broken".to_owned(),
        command: "some-very-long-command-name-that-will-not-fit-anywhere".to_owned(),
        connected: Some(false),
    });
    let backend = TestBackend::new(80, 30);
    let mut terminal = ratatui::Terminal::new(backend).expect("test terminal");
    terminal
        .draw(|frame| draw(frame, Rect::new(0, 0, 80, 30), &tools))
        .expect("draw");
    let text: String = terminal
        .backend()
        .buffer()
        .content
        .iter()
        .map(ratatui::buffer::Cell::symbol)
        .collect();
    assert!(text.contains("connected"), "missing connected at 80 cols");
    assert!(
        text.contains("failed to attach"),
        "missing failed to attach at 80 cols"
    );
}

#[test]
fn every_file_writing_tool_follows_the_writes_choice() {
    for name in ["write_file", "edit_file", "replace_all"] {
        assert_eq!(permission(name, false), "ask");
        assert_eq!(permission(name, true), "allowed (saved)");
    }
    assert_eq!(permission("read_file", false), "ask never");
}
