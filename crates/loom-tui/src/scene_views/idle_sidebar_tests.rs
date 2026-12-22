use super::tests::symbols;
use crate::scene_views::{LiveViewOptions, draw_live};
use ratatui::{Terminal, backend::TestBackend};

#[test]
fn idle_sidebar_shows_session_and_tool_permissions() {
    let reducer = crate::reducer::Reducer::default();
    let options = LiveViewOptions {
        sidebar_visible: true,
        model: Some("deepseek-chat"),
        effort: Some("medium"),
        thinking: Some("on"),
        ..LiveViewOptions::default()
    };
    let mut terminal = Terminal::new(TestBackend::new(154, 80)).unwrap();
    terminal
        .draw(|frame| draw_live(frame, &reducer, "", 0, options))
        .unwrap();
    let text = symbols(&terminal);
    assert!(text.contains("deepseek-chat"), "session model missing");
    assert!(text.contains("effort / thinking"), "session effort missing");
    assert!(text.contains("TOOLS"), "tool permissions missing");
    assert!(text.contains("ask"), "tool permission missing");
}
