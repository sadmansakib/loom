use super::*;

fn account(provider: &str, label: &str, active: bool) -> Account {
    Account {
        id: loom_core::engine::auth::AccountId::new(),
        provider: provider.into(),
        label: label.into(),
        method: loom_core::engine::auth::Method::Key,
        active,
        created_at_millis: 0,
        expires_at_millis: None,
        command: None,
        last4: Some("3f9a".into()),
    }
}

#[test]
fn list_keys_switch_test_and_remove() {
    let mut screen = AccountScreen::new(vec![
        account("deepseek", "work", true),
        account("deepseek", "personal", false),
    ]);
    assert_eq!(
        screen.key(KeyEvent::from(KeyCode::Enter)),
        Some(AccountAction::Activate {
            provider: "deepseek".into(),
            label: "work".into()
        })
    );
    screen.selected = 1;
    assert_eq!(
        screen.key(KeyEvent::from(KeyCode::Char('t'))),
        Some(AccountAction::Test {
            provider: "deepseek".into()
        })
    );
    assert_eq!(
        screen.key(KeyEvent::from(KeyCode::Char('d'))),
        Some(AccountAction::Remove {
            provider: "deepseek".into(),
            label: "personal".into()
        })
    );
    assert_eq!(screen.key(KeyCode::Esc.into()), Some(AccountAction::Close));
}

#[test]
fn add_wizard_walks_type_then_credentials() {
    let mut screen = AccountScreen::new(vec![]);
    screen.key(KeyEvent::from(KeyCode::Char('a')));
    assert_eq!(screen.stage, Stage::Type);
    screen.key(KeyCode::Enter.into()); // deepseek
    assert_eq!(screen.stage, Stage::Credentials);
    for ch in "mykey".chars() {
        screen.key(KeyEvent::from(KeyCode::Char(ch)));
    }
    screen.key(KeyCode::Tab.into()); // to key field
    for ch in "sk-test".chars() {
        screen.key(KeyEvent::from(KeyCode::Char(ch)));
    }
    screen.key_source = 1; // paste a key instead of the default env source
    assert_eq!(
        screen.key(KeyCode::Enter.into()),
        Some(AccountAction::Add {
            provider: "deepseek".into(),
            label: "mykey".into(),
            base_url: String::new(),
            key: "sk-test".into(),
            method: Method::Key,
            command: None,
        })
    );
    assert_eq!(screen.stage, Stage::Verify);
    screen.verify = Some((false, "nope".into()));
    assert_eq!(
        screen.key(KeyEvent::from(KeyCode::Enter)),
        Some(AccountAction::Consumed)
    );
    assert_eq!(
        screen.key(KeyEvent::from(KeyCode::Char('r'))),
        Some(AccountAction::Add {
            provider: "deepseek".into(),
            label: "mykey".into(),
            base_url: String::new(),
            key: "sk-test".into(),
            method: Method::Key,
            command: None,
        })
    );
    screen.verify = Some((true, "deepseek · mykey".into()));
    assert_eq!(
        screen.key(KeyEvent::from(KeyCode::Enter)),
        Some(AccountAction::Consumed)
    );
    assert_eq!(screen.stage, Stage::Model);
    assert_eq!(
        screen.key(KeyEvent::from(KeyCode::Enter)),
        Some(AccountAction::Continue {
            provider: "deepseek".into(),
            account: Some("mykey".into()),
            model: "deepseek-flash".into(),
        })
    );
}

#[test]
fn draw_lists_accounts_and_the_note() {
    let backend = ratatui::backend::TestBackend::new(130, 30);
    let mut terminal = ratatui::Terminal::new(backend).expect("test terminal");
    let screen = AccountScreen::new(vec![account("deepseek", "work", true)]);
    terminal
        .draw(|frame| draw(frame, Rect::new(0, 0, 130, 30), &screen))
        .expect("draw");
    let buffer = terminal.backend().buffer().clone();
    let text: String = buffer
        .content
        .iter()
        .map(ratatui::buffer::Cell::symbol)
        .collect();
    for needle in [
        "/account",
        "ACCOUNTS",
        "deepseek · work",
        "active",
        "keychain key",
        "•••• 3f9a",
        "A task keeps the account it started with",
    ] {
        assert!(text.contains(needle), "missing {needle}");
    }
}

#[test]
fn j3_shows_key_sources_and_masks_the_pasted_key() {
    let mut screen = AccountScreen::new(vec![]);
    screen.stage = Stage::Credentials;
    screen.type_selected = 0;
    screen.key_source = 1;
    screen.key = "sk-1234567890abcdef".into();
    let backend = ratatui::backend::TestBackend::new(130, 30);
    let mut terminal = ratatui::Terminal::new(backend).expect("test terminal");
    terminal
        .draw(|frame| draw(frame, frame.area(), &screen))
        .expect("draw");
    let text: String = terminal
        .backend()
        .buffer()
        .content
        .iter()
        .map(ratatui::buffer::Cell::symbol)
        .collect();
    for needle in [
        "KEY SOURCE",
        "environment variable",
        "paste a key",
        "command",
        "•••• cdef",
    ] {
        assert!(text.contains(needle), "missing {needle}");
    }
}

#[test]
fn j5_shows_discovered_models_defaults_and_switch_later() {
    let mut screen = AccountScreen::new(vec![]);
    screen.stage = Stage::Model;
    screen.label = "work".into();
    let backend = ratatui::backend::TestBackend::new(130, 30);
    let mut terminal = ratatui::Terminal::new(backend).expect("test terminal");
    terminal
        .draw(|frame| draw(frame, frame.area(), &screen))
        .expect("draw");
    let text: String = terminal
        .backend()
        .buffer()
        .content
        .iter()
        .map(ratatui::buffer::Cell::symbol)
        .collect();
    for needle in [
        "DISCOVERED",
        "deepseek-flash",
        "deepseek-v4-pro",
        "DEFAULTS",
        "thinking",
        "SAVED AS",
        "SWITCH LATER",
        "loom auth use",
        "ready. Enter starts a task",
    ] {
        assert!(text.contains(needle), "missing {needle}");
    }
}
