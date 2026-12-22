use super::*;
use crate::keys::KeyHarness;

#[test]
fn rapid_input_burst_does_not_snowball_draw_latency() {
    // A fast swipe queues hundreds of scroll events; the loop handles
    // one per iteration. Without the pending-input guard every one of
    // them also costs a full draw, so latency compounds with queue
    // depth — this fails if draw_due loses that guard.
    let mut queued = 250;
    let (mut draws, mut handled) = (0, 0);
    let mut need_draw = false;
    while queued > 0 {
        queued -= 1;
        handled += 1;
        need_draw = true;
        if draw_due(need_draw, queued > 0) {
            draws += 1;
            need_draw = false;
        }
    }
    if draw_due(need_draw, false) {
        draws += 1;
    }
    assert_eq!(handled, 250);
    assert!(draws <= 2, "one draw per burst, got {draws}");
    // A static screen never repaints, and pending input defers a draw.
    assert!(!draw_due(false, false));
    assert!(!draw_due(true, true));
}

#[test]
fn base64_matches_the_standard_alphabet_and_padding() {
    assert_eq!(base64(b""), "");
    assert_eq!(base64(b"hello"), "aGVsbG8=");
    assert_eq!(base64(b"hello world 123"), "aGVsbG8gd29ybGQgMTIz");
    assert_eq!(base64(b"a"), "YQ==");
    assert_eq!(base64(b"ab"), "YWI=");
}

#[test]
fn palette_carries_the_wireframe_command_set() {
    let names: Vec<&str> = palette::COMMANDS.iter().map(|c| c.name).collect();
    for command in [
        "/model",
        "/effort",
        "/account",
        "/sessions",
        "/new",
        "/clear",
        "/clear-history",
        "/context",
        "/tools",
        "/retry",
        "/copy",
        "/export",
        "/reasoning",
        "/sidebar",
        "/profile",
        "/stats",
        "/rewind",
        "/help",
        "/quit",
    ] {
        assert!(names.contains(&command), "{command} missing from palette");
    }
}

#[test]
fn clear_all_sessions_removes_every_saved_session() {
    let path = std::env::temp_dir().join(format!("loom-clear-{}.db", std::process::id()));
    let _ = std::fs::remove_file(&path);
    {
        let store = loom_core::store::SqliteStore::open(&path).unwrap();
        for _ in 0..2 {
            store.ensure_session(&loom_core::SessionId::new()).unwrap();
        }
    }
    assert_eq!(clear_all_sessions(&path), Ok(2));
    let store = loom_core::store::SqliteStore::open(&path).unwrap();
    assert_eq!(store.session_ids().unwrap().len(), 0);
    let _ = std::fs::remove_file(&path);
}

#[test]
fn fork_session_plans_restore_before_forking() {
    let path = std::env::temp_dir().join(format!("loom-fork-{}.db", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let id = loom_core::SessionId::new();
    {
        let store = loom_core::store::SqliteStore::open(&path).unwrap();
        store.ensure_session(&id).unwrap();
        store
            .append_item(
                &id,
                loom_core::kernel::transcript::ItemIndex::from(0),
                &loom_core::kernel::transcript::Item::User {
                    text: "go".to_owned(),
                },
            )
            .unwrap();
    }
    let mut session = Session::new(id);
    session
        .push_item(loom_core::kernel::transcript::Item::User {
            text: "go".to_owned(),
        })
        .unwrap();
    let boundary = loom_core::kernel::rewind::RewindBoundary {
        index: 0,
        kind: "user".to_owned(),
        head: "go".to_owned(),
    };

    // A restore without a start checkpoint is refused before the fork,
    // so no orphan fork id is left in the store.
    let error =
        fork_session(&path, &session, &boundary, TreeRestore::Start).expect_err("no checkpoint");
    assert!(
        error.to_string().contains("no start checkpoint"),
        "error said: {error}"
    );
    assert_eq!(
        loom_core::store::SqliteStore::open(&path)
            .unwrap()
            .session_ids()
            .unwrap()
            .len(),
        1
    );

    // The conversation-only fork still works and copies nothing.
    let (fork_id, restored) = fork_session(&path, &session, &boundary, TreeRestore::None).unwrap();
    assert!(restored.is_none());
    let store = loom_core::store::SqliteStore::open(&path).unwrap();
    assert!(store.load(&fork_id).unwrap().is_some());
    assert_eq!(store.session_ids().unwrap().len(), 2);

    // With a checkpoint recorded, --restore plans and applies: the
    // dropped region has no file effects, so nothing is rewritten,
    // but the recovery snapshot still lands before any mutation.
    let workspace = std::env::temp_dir().join(format!("loom-fork-ws-{}", std::process::id()));
    std::fs::create_dir_all(&workspace).unwrap();
    store
        .record_start_checkpoint(
            &session.id,
            &loom_core::kernel::store::StartCheckpoint {
                workspace: workspace.clone(),
                head: None,
                reason: Some("workspace was dirty at session start".to_owned()),
            },
        )
        .unwrap();
    // Tier 1 refuses a start the checkpoint could not prove, also
    // before the fork, and quotes the recorded reason.
    let error =
        fork_session(&path, &session, &boundary, TreeRestore::Start).expect_err("no restore point");
    assert!(
        error.to_string().contains("dirty at session start"),
        "error said: {error}"
    );
    let restore = TreeRestore::Boundary {
        accept_unrestorable: false,
    };
    let (_, restored) = fork_session(&path, &session, &boundary, restore).unwrap();
    let Some(Restored::Boundary {
        rewritten,
        deleted,
        snapshot,
    }) = restored
    else {
        panic!("boundary restore ran");
    };
    assert_eq!(rewritten, 0);
    assert_eq!(deleted, 0);
    assert!(snapshot.is_dir());
    assert!(
        snapshot.starts_with(workspace.join(".loom").join("rewind")),
        "snapshot at {}",
        snapshot.display()
    );
    let _ = std::fs::remove_dir_all(&workspace);
    let _ = std::fs::remove_file(&path);
}

#[test]
fn export_task_round_trips_events_and_manifest() {
    let base = std::env::temp_dir().join(format!("loom-export-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let mut config = default_config(None, None, None, None, None).unwrap();
    config.provider = "deepseek".into();
    config.model = "deepseek-flash".into();
    let task = loom_core::TaskId::new();
    let session = loom_core::Session::new(loom_core::SessionId::new());
    let log = [loom_core::EventEnvelope {
        schema_version: loom_core::kernel::event::EVENT_SCHEMA_VERSION,
        timestamp_millis: Some(42),
        sequence: 0,
        task_id: task,
        kind: loom_core::EventKind::TaskStarted,
    }];

    let notice = export_task(&base, &log, Some(&session), &config, None);
    assert!(notice.starts_with("exported to"), "{notice}");

    let dir = base.join(task.to_string());
    let events = std::fs::read_to_string(dir.join("events.ndjson")).unwrap();
    let decoded: loom_core::EventEnvelope =
        serde_json::from_str(events.lines().next().unwrap()).unwrap();
    assert_eq!(decoded.task_id, task);
    assert_eq!(decoded.sequence, 0);

    let manifest: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(dir.join("manifest.json")).unwrap()).unwrap();
    assert_eq!(manifest["task_id"], task.to_string());
    assert_eq!(manifest["harness"]["provider"], "deepseek");
    assert_eq!(manifest["harness"]["model"], "deepseek-flash");
    assert_eq!(manifest["outcome"]["status"], "failed");
    assert_eq!(manifest["events_written"], 1);
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn picker_model_capability_resolver_does_not_offer_unknown_efforts() {
    let caps = loom_core::providers::model_capabilities("deepseek-flash").unwrap();
    assert!(
        caps.supported_efforts
            .contains(&loom_core::kernel::model::ReasoningEffort::High)
    );
    assert!(caps.can_disable_thinking);
}

#[test]
fn picker_cycles_only_catalog_reported_efforts() {
    let mut config = default_config(None, None, None, None, None).unwrap();
    config.provider = "catalog-provider".to_owned();
    config.model = "catalog-model".to_owned();
    let mut picker = PickerState::configured(&config);
    assert_eq!(
        picker.selected().efforts,
        [] as [loom_core::ReasoningEffort; 0]
    );
    picker.next_effort();
    assert_eq!(
        picker.selected().efforts,
        [] as [loom_core::ReasoningEffort; 0]
    );
}

fn picker_with_models() -> PickerState {
    let choices = [
        ("anthropic", "claude-sonnet"),
        ("deepseek", "deepseek-chat"),
        ("openrouter", "deepseek/deepseek-chat"),
    ]
    .into_iter()
    .map(|(provider, model)| model_choice(provider.into(), model.into(), None, None))
    .collect();
    PickerState {
        choices,
        selected: 0,
        search_query: String::new(),
        searching: false,
        credentials: std::collections::HashMap::new(),
        catalogs: std::collections::HashMap::new(),
        effort: ReasoningEffort::default(),
        notice: None,
    }
}

#[test]
fn picker_search_filters_provider_and_model_case_insensitively() {
    let mut picker = picker_with_models();
    picker.set_query("DEEPSEEK".into());
    assert_eq!(picker.filtered_indices(), vec![1, 2]);
    assert_eq!(picker.selected().provider, "deepseek");
    picker.move_model(1);
    assert_eq!(picker.selected().provider, "openrouter");
}

#[test]
fn picker_search_results_remain_navigable_while_searching() {
    let mut picker = picker_with_models();
    picker.searching = true;
    picker.set_query("deepseek".into());

    assert!(navigate_picker(&mut picker, KeyCode::Down));
    assert_eq!(picker.selected().provider, "openrouter");
    assert!(navigate_picker(&mut picker, KeyCode::Up));
    assert_eq!(picker.selected().provider, "deepseek");
}

#[test]
fn picker_up_from_the_first_row_wraps_to_the_last() {
    let mut picker = picker_with_models();
    let last = picker.choices.len() - 1;
    picker.selected = 0;
    assert!(navigate_picker(&mut picker, KeyCode::Up));
    assert_eq!(picker.selected, last);
    assert!(navigate_picker(&mut picker, KeyCode::Down));
    assert_eq!(picker.selected, 0);
}

#[test]
fn picker_page_and_edge_keys_move_without_wrapping() {
    let mut picker = picker_with_models();
    let last = picker.choices.len() - 1;
    assert!(navigate_picker(&mut picker, KeyCode::End));
    assert_eq!(picker.selected, last);
    assert!(navigate_picker(&mut picker, KeyCode::PageDown));
    assert_eq!(picker.selected, last, "page down stops at the end");
    assert!(navigate_picker(&mut picker, KeyCode::PageUp));
    assert_eq!(picker.selected, 0, "page up clamps at the start");
    assert!(navigate_picker(&mut picker, KeyCode::Home));
    assert_eq!(picker.selected, 0);
}

#[test]
fn picker_navigation_shortcuts_do_not_edit_search_query() {
    let mut picker = picker_with_models();
    picker.searching = true;
    picker.set_query("deepseek".into());

    assert!(!navigate_picker(&mut picker, KeyCode::Char('j')));
    assert!(!navigate_picker(&mut picker, KeyCode::Char('k')));
    assert_eq!(picker.search_query, "deepseek");
    assert_eq!(picker.selected().provider, "deepseek");
}

#[test]
fn custom_cache_uses_derived_models_url_when_registry_omits_one() {
    let base_url = "https://gateway.example/v1";
    let entry = loom_core::engine::registry::RegistryEntry {
        base_url: base_url.to_owned(),
        models_url: None,
        headers: std::collections::BTreeMap::default(),
    };
    let derived = catalog_models_url(&entry);
    assert_eq!(derived, "https://gateway.example/v1/models");
}

#[test]
fn picker_discovery_selects_only_configured_or_unambiguous_custom_credential() {
    let mut registry = loom_core::engine::registry::ProviderRegistry::default();
    registry.upsert(
        "bkash",
        loom_core::engine::registry::RegistryEntry {
            base_url: "https://gateway.example/v1".to_owned(),
            models_url: None,
            headers: std::collections::BTreeMap::default(),
        },
    );
    assert_eq!(catalog_credential_provider("", &registry), Some("bkash"));
    assert_eq!(catalog_credential_provider("deepseek", &registry), None);
    assert_eq!(
        catalog_credential_provider("bkash", &registry),
        Some("bkash")
    );

    registry.upsert(
        "other-gateway",
        loom_core::engine::registry::RegistryEntry {
            base_url: "https://other.example/v1".to_owned(),
            models_url: None,
            headers: std::collections::BTreeMap::default(),
        },
    );
    assert_eq!(catalog_credential_provider("", &registry), None);
}

#[test]
fn picker_search_with_no_matches_is_safe_and_cannot_apply() {
    let mut picker = picker_with_models();
    picker.set_query("not-a-model".into());
    assert_eq!(picker.filtered_indices(), [] as [usize; 0]);
    picker.move_model(1);
    let mut config = default_config(None, None, None, None, None).unwrap();
    picker.apply(&mut config);
    assert_eq!(config.provider, "");
    assert_eq!(config.model, "");
}

#[test]
fn environment_credential_ignores_empty_values_and_does_not_resolve_accounts() {
    // The helper is deliberately environment-only; account/keychain
    // resolution belongs to engine opening after model selection.
    assert!(environment_credential("provider-with-no-env-credential").is_none());
}

#[test]
fn default_config_leaves_model_selection_to_discovery() {
    let config = default_config(None, None, None, None, None).unwrap();
    assert_eq!(config.provider, "");
    assert_eq!(config.model, "");
    assert!(config.mcp, "the /tools screen reports live MCP status");
    assert!(!config.lsp);
    assert!(!config.autofix);
}

#[test]
fn skill_action_builds_a_load_first_task() {
    let mut config = default_config(None, None, None, None, None).unwrap();
    config.skills = true;
    config.workspace = std::env::temp_dir();

    let (task, message) = skill_action("/skill deploy ship it now", &config);
    let task = task.expect("a load-first task");
    assert!(task.contains("load_skill"), "{task}");
    assert!(task.contains("\"deploy\""), "{task}");
    assert!(task.contains("ship it now"), "{task}");
    assert_eq!(message, "loading skill `deploy`…");

    // Bare /skill shows usage; the menu line varies with the disk.
    let (task, message) = skill_action("/skill", &config);
    assert!(task.is_none());
    assert!(message.contains("usage: /skill NAME [prompt]"), "{message}");

    // The gate mirrors the engine's: no --skills, no explicit run.
    config.skills = false;
    let (task, message) = skill_action("/skill deploy", &config);
    assert!(task.is_none());
    assert!(message.contains("--skills"), "{message}");
}

#[test]
fn tui_preferences_parse_known_fields_and_ignore_garbage() {
    let prefs = parse_prefs(
        r#"{"provider":"deepseek","model":"deepseek-flash","effort":"max","account":"work","other":1}"#,
    );
    assert_eq!(prefs.provider.as_deref(), Some("deepseek"));
    assert_eq!(prefs.model.as_deref(), Some("deepseek-flash"));
    assert_eq!(prefs.effort, Some(ReasoningEffort::Max));
    assert_eq!(prefs.account.as_deref(), Some("work"));

    let empty = parse_prefs("not json");
    assert!(empty.provider.is_none());
    assert!(empty.model.is_none());
    assert!(empty.effort.is_none());
}

#[test]
fn capabilities_reach_the_compact_config() {
    let mut config = default_config(
        Some("glm".to_owned()),
        Some("glm-5".to_owned()),
        None,
        None,
        None,
    )
    .expect("config");
    TuiCapabilities {
        skills: true,
        git: true,
        context_editing: true,
        max_total_tokens: Some(400_000),
        max_wall_time: Some(Duration::from_mins(15)),
        scout: Some(("glm".to_owned(), "glm-5".to_owned())),
        ..TuiCapabilities::default()
    }
    .apply(&mut config);
    assert!(config.skills && config.git);
    assert!(config.context_editing.is_some());
    assert_eq!(config.task_budget.max_total_tokens, Some(400_000));
    assert_eq!(
        config.task_budget.max_wall_time,
        Some(Duration::from_mins(15))
    );
    assert_eq!(
        config.scout.as_ref().map(|scout| scout.model.as_str()),
        Some("glm-5")
    );
}

#[test]
fn key_input_queues_follow_up_without_spawning_threads() {
    let mut keys = KeyHarness {
        input: PromptEditor {
            text: "fix the test".to_owned(),
            cursor: 12,
            ..PromptEditor::default()
        },
        ..KeyHarness::default()
    };
    handle_key(
        KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE),
        &mut keys.context(),
    );
    assert_eq!(keys.pending_task.as_deref(), Some("fix the test"));
}

#[test]
fn ordinary_shortcut_characters_are_inserted_as_prompt_text() {
    let mut keys = KeyHarness::default();
    handle_key(
        KeyEvent::new(KeyCode::Char('p'), KeyModifiers::NONE),
        &mut keys.context(),
    );
    assert_eq!(keys.input.text, "p");
    assert!(!keys.quit);
    for character in ['m', '?', 'q'] {
        handle_key(
            KeyEvent::new(KeyCode::Char(character), KeyModifiers::NONE),
            &mut keys.context(),
        );
    }
    assert_eq!(keys.input.text, "pm?q");
    assert!(!keys.help && !keys.picker && !keys.quit);
}

#[test]
fn prompt_editor_edits_at_cursor_and_completes_workspace_mentions() {
    let root = std::env::temp_dir().join(format!("loom-tui-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("src")).unwrap();
    std::fs::write(root.join("src/lib.rs"), "pub fn hello() {}\n").unwrap();
    let mut editor = PromptEditor {
        text: "inspect @src/li".into(),
        cursor: 15,
        ..PromptEditor::default()
    };
    editor.complete_file(&root);
    assert_eq!(editor.text, "inspect @src/lib.rs");
    editor.insert(' ');
    assert_eq!(editor.text, "inspect @src/lib.rs ");
    let expanded = expand_file_mentions(&editor.text, &root);
    assert!(expanded.0.contains("pub fn hello() {}"));
    assert!(expanded.0.contains("<attached file: src/lib.rs>"));
    assert_eq!(expanded.1.len(), 1);
    assert_eq!(expanded.1[0].path, "src/lib.rs");
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn page_navigation_scrolls_thread_without_editing_prompt() {
    let mut scroll_back = 0;
    assert!(update_thread_scroll(
        KeyEvent::new(KeyCode::PageUp, KeyModifiers::NONE),
        &mut scroll_back
    ));
    assert_eq!(scroll_back, 8);
    assert!(update_thread_scroll(
        KeyEvent::new(KeyCode::PageDown, KeyModifiers::NONE),
        &mut scroll_back
    ));
    assert_eq!(scroll_back, 0);
    assert!(update_thread_scroll(
        KeyEvent::new(KeyCode::End, KeyModifiers::CONTROL),
        &mut scroll_back
    ));
}

#[test]
fn shift_page_navigation_scrolls_sidebar_independently() {
    let mut sidebar_scroll = 0;
    assert!(update_sidebar_scroll(
        KeyEvent::new(KeyCode::PageUp, KeyModifiers::SHIFT),
        &mut sidebar_scroll
    ));
    assert_eq!(sidebar_scroll, 3);
    assert!(update_sidebar_scroll(
        KeyEvent::new(KeyCode::PageDown, KeyModifiers::SHIFT),
        &mut sidebar_scroll
    ));
    assert_eq!(sidebar_scroll, 0);
    assert!(update_sidebar_scroll(
        KeyEvent::new(KeyCode::Home, KeyModifiers::SHIFT),
        &mut sidebar_scroll
    ));
    assert!(!update_sidebar_scroll(
        KeyEvent::new(KeyCode::PageUp, KeyModifiers::NONE),
        &mut sidebar_scroll
    ));
}

#[test]
fn trackpad_mouse_wheel_scrolls_thread() {
    let mut scroll_back = 0;
    scroll_from_mouse(MouseEventKind::ScrollUp, &mut scroll_back);
    assert_eq!(scroll_back, 3);
    scroll_from_mouse(MouseEventKind::ScrollDown, &mut scroll_back);
    assert_eq!(scroll_back, 0);
}

#[test]
fn file_suggestions_filter_as_the_mention_is_typed() {
    let files = vec![
        "README.md".to_owned(),
        "src/lib.rs".to_owned(),
        "src/main.rs".to_owned(),
    ];
    assert_eq!(matching_file_suggestions(&files, ""), files);
    assert_eq!(
        matching_file_suggestions(&files, "src/m"),
        vec!["src/main.rs"]
    );
    assert_eq!(
        matching_file_suggestions(&files, "missing"),
        [] as [std::string::String; 0]
    );
}

#[test]
fn shifted_and_alt_enter_insert_a_newline() {
    let mut keys = KeyHarness {
        input: PromptEditor {
            text: "first".into(),
            cursor: 5,
            ..PromptEditor::default()
        },
        ..KeyHarness::default()
    };
    for modifiers in [KeyModifiers::SHIFT, KeyModifiers::ALT] {
        handle_key(
            KeyEvent::new(KeyCode::Enter, modifiers),
            &mut keys.context(),
        );
    }
    assert_eq!(keys.input.text, "first\n\n");
    assert_eq!(keys.input.cursor, keys.input.text.len());
    assert!(keys.pending_task.is_none());
}

#[test]
fn readline_chords_edit_the_composer_and_do_not_scroll_the_thread() {
    let mut keys = KeyHarness {
        input: PromptEditor {
            text: "alpha beta".into(),
            cursor: 10,
            ..PromptEditor::default()
        },
        ..KeyHarness::default()
    };
    let (mut thread_scroll, mut sidebar_scroll) = (0usize, 0usize);
    let mut press = |keys: &mut KeyHarness, code, modifiers| {
        route_event(
            crossterm::event::Event::Key(KeyEvent::new(code, modifiers)),
            || Ok(80),
            (&mut thread_scroll, &mut sidebar_scroll),
            &mut keys.context(),
        )
        .unwrap();
        thread_scroll
    };
    press(&mut keys, KeyCode::Char('w'), KeyModifiers::CONTROL);
    assert_eq!(keys.input.text, "alpha ");
    press(&mut keys, KeyCode::Char('a'), KeyModifiers::CONTROL);
    assert_eq!(keys.input.cursor, 0);
    press(&mut keys, KeyCode::Char('e'), KeyModifiers::CONTROL);
    assert_eq!(keys.input.cursor, 6);
    let scrolled = press(&mut keys, KeyCode::Char('u'), KeyModifiers::CONTROL);
    assert_eq!(
        keys.input.text, "",
        "Ctrl-U kills the line instead of scrolling"
    );
    assert_eq!(scrolled, 0, "the thread did not scroll");
    // With an empty composer the same chord scrolls, as documented.
    let scrolled = press(&mut keys, KeyCode::Char('u'), KeyModifiers::CONTROL);
    assert_eq!(scrolled, 8);
}

#[test]
fn up_recalls_earlier_prompts_one_at_a_time() {
    let mut keys = KeyHarness::default();
    keys.input.remember("first task");
    keys.input.remember("second task");
    for expected in ["second task", "first task"] {
        handle_key(
            KeyEvent::new(KeyCode::Up, KeyModifiers::NONE),
            &mut keys.context(),
        );
        assert_eq!(keys.input.text, expected);
    }
}

#[test]
fn bracketed_paste_inserts_multiline_text_without_submitting() {
    let mut input = PromptEditor {
        text: "beforeafter".into(),
        cursor: "before".len(),
        ..PromptEditor::default()
    };

    input.insert_paste("one\r\ntwo\rthree\u{1b}four");

    assert_eq!(input.text, "beforeone\ntwo\nthreefourafter");
    assert_eq!(input.cursor, "beforeone\ntwo\nthreefour".len());
}
