use super::*;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use loom_core::kernel::model::Usage;
use loom_core::kernel::session::TaskRecord;
use ratatui::{Terminal, backend::TestBackend};

fn plain(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::NONE)
}

fn row(id: &str, status: Option<TaskStatus>) -> Row {
    Row {
        id: id.to_owned(),
        status,
        prompt: format!("prompt {id}"),
        turns: 3,
        wall_millis: Some(65_000),
        cost_usd: Some(0.0034),
        started_millis: 1_730_000_000_000,
    }
}

#[test]
fn rapid_selection_spam_over_a_fat_session_stays_fast() {
    // Simulates arrow-key spam over multi-day-scale sessions: every
    // selection change loads a full preview, every list open rebuilds
    // every session. The budget is generous (10x typical debug timings)
    // so it only fails on algorithmic regressions.
    let path = std::env::temp_dir().join(format!("loom-sessions-rapid-{}.db", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let id = {
        let store = loom_core::store::SqliteStore::open(&path).unwrap();
        let id = loom_core::SessionId::new();
        store.ensure_session(&id).unwrap();
        let text = "x".repeat(2_000);
        for index in 0..800u32 {
            store
                .append_item(
                    &id,
                    loom_core::kernel::transcript::ItemIndex::from(index),
                    &loom_core::kernel::transcript::Item::User { text: text.clone() },
                )
                .unwrap();
        }
        id
    };
    let raw = id.to_string();
    let started = std::time::Instant::now();
    for _ in 0..10 {
        assert!(
            SessionsScreen::load_preview(&path, &raw).is_some(),
            "preview must load for the selected row"
        );
    }
    let screen = SessionsScreen::load(&path);
    let elapsed = started.elapsed();
    assert_eq!(screen.rows.len(), 1);
    assert!(
        elapsed.as_millis() < 2_000,
        "rapid browse of one fat session took {elapsed:?}"
    );
    let _ = std::fs::remove_file(&path);
}

#[test]
fn load_reads_rows_and_preview_from_a_real_store() {
    let path = std::env::temp_dir().join(format!("loom-sessions-{}.db", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let id = {
        let store = loom_core::store::SqliteStore::open(&path).unwrap();
        let id = loom_core::SessionId::new();
        store.ensure_session(&id).unwrap();
        store
            .append_item(
                &id,
                loom_core::kernel::transcript::ItemIndex::from(0),
                &loom_core::kernel::transcript::Item::User {
                    text: "Fix the parser\nthen the tests".to_owned(),
                },
            )
            .unwrap();
        store
            .upsert_task(
                &id,
                &TaskRecord {
                    id: loom_core::TaskId::new(),
                    status: TaskStatus::Completed,
                    turns: 4,
                    usage: Usage::default(),
                    started_at_millis: 1_000,
                    completed_at_millis: Some(61_000),
                    effort: None,
                    end_reason: None,
                },
            )
            .unwrap();
        id
    };
    let mut screen = SessionsScreen::load(&path);
    assert_eq!(screen.rows.len(), 1);
    assert_eq!(screen.rows[0].id, id.to_string());
    assert_eq!(screen.rows[0].prompt, "Fix the parser");
    assert_eq!(screen.rows[0].turns, 4);
    assert_eq!(screen.rows[0].wall_millis, Some(60_000));
    assert_eq!(screen.rows[0].status, Some(TaskStatus::Completed));
    screen.selected = 0;
    screen.refresh_preview(&path);
    let _ = std::fs::remove_file(&path);
    let preview = screen.preview.expect("preview loads for the row");
    assert_eq!(preview.tool_calls, 0);
    assert_eq!(preview.model, "unknown");
}

#[test]
fn filter_narrows_and_keys_return_actions() {
    let mut screen = SessionsScreen {
        rows: vec![
            row("aaa", Some(TaskStatus::Completed)),
            row("bbb", Some(TaskStatus::Failed)),
        ],
        ..SessionsScreen::default()
    };
    assert_eq!(screen.filtered().len(), 2);
    screen.filter = "bbb".into();
    assert_eq!(screen.filtered(), vec![1]);

    screen.filter.clear();
    assert_eq!(
        screen.key(plain(KeyCode::Down)),
        Some(SessionsAction::Consumed)
    );
    assert_eq!(screen.selected, 1);
    assert_eq!(
        screen.key(plain(KeyCode::Enter)),
        Some(SessionsAction::Resume("bbb".into()))
    );
    assert_eq!(
        screen.key(plain(KeyCode::Char('e'))),
        Some(SessionsAction::Export("bbb".into()))
    );
    assert_eq!(
        screen.key(plain(KeyCode::Char('d'))),
        Some(SessionsAction::Delete("bbb".into()))
    );
    assert_eq!(
        screen.key(KeyEvent::new(KeyCode::Char('n'), KeyModifiers::CONTROL)),
        Some(SessionsAction::NewSession)
    );
    assert_eq!(screen.key(plain(KeyCode::Esc)), Some(SessionsAction::Close));
    // Typing edits the filter and resets the selection.
    screen.selected = 1;
    assert_eq!(
        screen.key(plain(KeyCode::Char('a'))),
        Some(SessionsAction::Consumed)
    );
    assert_eq!(screen.filter, "a");
    assert_eq!(screen.selected, 0);
}

#[test]
fn draw_shows_filter_list_preview_and_keys() {
    let screen = SessionsScreen {
        rows: vec![
            row("cccc", Some(TaskStatus::Completed)),
            row("dddd", Some(TaskStatus::Failed)),
        ],
        selected: 0,
        preview: Some(Preview {
            model: "deepseek-flash".into(),
            events: 12,
            tool_calls: 5,
            cached_pct: Some(40),
            last_answer: "done in three turns".into(),
            files: vec!["src/main.rs".into()],
        }),
        ..SessionsScreen::default()
    };
    let mut terminal = Terminal::new(TestBackend::new(130, 30)).unwrap();
    terminal
        .draw(|frame| draw(frame, frame.area(), &screen))
        .unwrap();
    let text: String = terminal
        .backend()
        .buffer()
        .content
        .iter()
        .map(ratatui::buffer::Cell::symbol)
        .collect();
    assert!(text.contains("sessions"));
    assert!(text.contains("FILTER"));
    assert!(text.contains("prompt cccc"));
    assert!(text.contains("PREVIEW"));
    assert!(text.contains("deepseek-flash"));
    assert!(text.contains("done in three turns"));
    assert!(text.contains("src/main.rs"));
    assert!(text.contains("Enter resume"));
    // Wireframe elements: status words, start label, footnote, headings.
    for needle in [
        "✓ completed",
        "✗ failed",
        "00:00".replace("00:00", "01:05").as_str(),
        "LAST ANSWER",
        "FILES",
        "Resume opens the transcript",
        "/delete delete",
    ] {
        assert!(text.contains(needle), "missing {needle}");
    }
}
