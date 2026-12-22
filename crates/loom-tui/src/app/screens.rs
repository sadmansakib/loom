use super::*;

impl App {
    pub(super) async fn handle_sessions_key(&mut self, event: &Event) -> bool {
        let sessions_action = match (&event, self.sessions.as_mut()) {
            (Event::Key(key), Some(screen)) => screen.key(*key),
            _ => None,
        };
        if let Some(action) = sessions_action {
            use sessions_screen::SessionsAction;
            match action {
                SessionsAction::Consumed => {
                    if let Some(id) = self
                        .sessions
                        .as_ref()
                        .and_then(sessions_screen::SessionsScreen::selected_id)
                    {
                        let path = self.config.db_path.clone();
                        self.sessions_bg =
                            Some(tokio::task::spawn_blocking(move || SessionsBg::Preview {
                                preview: sessions_screen::SessionsScreen::load_preview(&path, &id),
                                id,
                            }));
                    }
                    true
                }
                SessionsAction::Close => {
                    self.sessions = None;
                    true
                }
                SessionsAction::Resume(raw) => {
                    self.sessions = None;
                    self.notice = Some(
                        resume_session(
                            &self.config,
                            self.overrides.take().unwrap_or_default(),
                            &self.approval_tx,
                            &self.session_allow,
                            &mut self.active,
                            &mut self.resuming,
                            &raw,
                        )
                        .await,
                    );
                    true
                }
                SessionsAction::Export(raw) => {
                    let cfg = self.config.clone();
                    self.sessions_bg = Some(tokio::task::spawn_blocking(move || {
                        SessionsBg::Notice(export_session_events(&cfg, &raw))
                    }));
                    true
                }
                SessionsAction::Delete(raw) => {
                    self.notice = Some(match delete_session(&self.config.db_path, &raw) {
                        Ok(()) => format!("deleted {raw}"),
                        Err(error) => error,
                    });
                    spawn_sessions_reload(&mut self.sessions_bg, &self.config);
                    true
                }
                SessionsAction::NewSession => {
                    self.active = None;
                    self.sessions = None;
                    self.notice = Some("started a new session".into());
                    true
                }
            }
        } else {
            false
        }
    }
    pub(super) fn handle_context_key(&mut self, event: &Event) -> bool {
        if self.context_open
            && let Event::Key(key) = &event
        {
            use crossterm::event::KeyCode;
            match self.context_command.key(*key) {
                command_line::CommandKey::Consumed | command_line::CommandKey::Cancel => true,
                command_line::CommandKey::Run(command) => {
                    let selected_call = self
                        .context_items
                        .get(self.context_selected)
                        .map(|item| item.call_id.clone());
                    match command.split_whitespace().collect::<Vec<_>>().as_slice() {
                        ["compact"] => {
                            self.compact_next = true;
                            self.notice =
                                Some("context will be compacted before the next task".into());
                        }
                        ["pin"] => {
                            if let (Some(call_id), Some((engine, _))) =
                                (selected_call, self.active.as_ref())
                            {
                                engine.pin_context_call(&call_id);
                                self.notice = Some(format!("pinned {call_id} to the prefix"));
                                let ops = engine.context_ops().unwrap_or_default();
                                for item in &mut self.context_items {
                                    item.pinned = ops.pinned.contains(&item.call_id);
                                    item.dropped = ops.dropped.contains(&item.call_id);
                                }
                            }
                        }
                        ["drop"] => {
                            if let (Some(call_id), Some((engine, _))) =
                                (selected_call, self.active.as_ref())
                            {
                                engine.drop_context_call(&call_id);
                                self.notice =
                                    Some(format!("dropped {call_id} from the next request"));
                                let ops = engine.context_ops().unwrap_or_default();
                                for item in &mut self.context_items {
                                    item.pinned = ops.pinned.contains(&item.call_id);
                                    item.dropped = ops.dropped.contains(&item.call_id);
                                }
                            }
                        }
                        ["close"] => self.context_open = false,
                        _ => {}
                    }
                    true
                }
                command_line::CommandKey::Ignore => {
                    match (key.code, key.modifiers) {
                        (KeyCode::Esc, _) => self.context_open = false,
                        (KeyCode::Up, _) => {
                            self.context_selected = self.context_selected.saturating_sub(1);
                        }
                        (KeyCode::Down, _) => {
                            self.context_selected = (self.context_selected + 1)
                                .min(self.context_items.len().saturating_sub(1));
                        }
                        _ => {}
                    }
                    true
                }
            }
        } else {
            false
        }
    }
    pub(super) fn handle_tools_key(&mut self, event: &Event) -> bool {
        let tools_action = self.tools.as_mut().and_then(|screen| {
            let Event::Key(key) = &event else {
                return None;
            };
            screen.key(*key)
        });
        match tools_action {
            Some(tools_screen::ToolsAction::Consumed) => true,
            Some(tools_screen::ToolsAction::Close) => {
                self.tools = None;
                true
            }
            Some(tools_screen::ToolsAction::ToggleWrites) => {
                match self.tools.as_mut() {
                    Some(screen) if screen.writes_allowed => {
                        self.notice =
                            Some("writes are already always allowed for this folder".into());
                    }
                    Some(screen) => {
                        if let Err(error) =
                            loom_core::tools::trust::allow_writes(&self.config.workspace)
                        {
                            self.notice =
                                Some(format!("could not save the writes choice: {error}"));
                        } else {
                            screen.writes_allowed = true;
                            self.notice =
                                Some("writes are now always allowed for this folder".into());
                        }
                    }
                    None => {}
                }
                self.refresh_idle_facts();
                true
            }
            Some(tools_screen::ToolsAction::Retry) => {
                let mut screen = tools_screen::ToolsScreen::load(
                    &self.config.workspace,
                    self.active
                        .as_ref()
                        .map_or(&[][..], |(engine, _)| engine.mcp_servers()),
                )
                .with_calls(&self.event_log);
                if let Some((engine, _)) = self.active.as_ref() {
                    screen = screen
                        .with_mcp_surface(engine.mcp_deferred_count(), engine.mcp_loaded_tools());
                }
                self.tools = Some(screen);
                self.notice = Some("MCP servers attach when a session opens".into());
                true
            }
            None => false,
        }
    }
    pub(super) async fn handle_accounts_key(&mut self, event: &Event) -> bool {
        use account_screen::AccountAction as Action;
        let account_action = self.accounts.as_mut().and_then(|screen| {
            let Event::Key(key) = &event else {
                return None;
            };
            screen.key(*key)
        });
        let Some(action) = account_action else {
            return false;
        };
        match action {
            Action::Consumed => {}
            Action::Close => self.accounts = None,
            Action::Activate { provider, label } => self.account_activate(&provider, &label),
            Action::Remove { provider, label } => self.account_remove(&provider, &label),
            Action::Test { provider } => {
                self.accounts = None;
                self.config.provider = provider;
                self.picker = true;
            }
            Action::Add {
                provider,
                label,
                base_url,
                key,
                method,
                command,
            } => {
                self.account_add(provider, label, base_url, key, method, command)
                    .await;
            }
            Action::Continue {
                provider,
                account,
                model,
            } => self.account_continue(&provider, account, &model),
        }
        true
    }
    pub(super) async fn handle_compare_key(&mut self, event: &Event) -> bool {
        let compare_action = self.compare.as_mut().and_then(|screen| {
            let Event::Key(key) = &event else {
                return None;
            };
            screen.key(*key)
        });
        match compare_action {
            Some(compare_screen::CompareAction::Consumed) => true,
            Some(compare_screen::CompareAction::Close) => {
                self.compare = None;
                true
            }
            Some(compare_screen::CompareAction::Open(session)) => {
                self.compare = None;
                self.notice = Some(
                    resume_session(
                        &self.config,
                        self.overrides.take().unwrap_or_default(),
                        &self.approval_tx,
                        &self.session_allow,
                        &mut self.active,
                        &mut self.resuming,
                        &session,
                    )
                    .await,
                );
                true
            }
            Some(compare_screen::CompareAction::ExportNdjson) => {
                if let Some(screen) = self.compare.as_ref() {
                    self.notice = Some(export_runs_ndjson(&self.config, screen));
                }
                true
            }
            Some(compare_screen::CompareAction::ExportCsv) => {
                if let Some(screen) = self.compare.as_ref() {
                    self.notice = Some(export_runs_csv(&self.config, screen));
                }
                true
            }
            None => false,
        }
    }
    #[allow(clippy::wildcard_enum_match_arm)] // Event is non_exhaustive: only keys matter
    pub(super) fn handle_help_key(&mut self, event: &Event) -> bool {
        if self.help {
            match &event {
                Event::Key(key) => {
                    if matches!(key.code, KeyCode::Esc | KeyCode::F(1)) {
                        self.help = false;
                    }
                    true
                }
                _ => false,
            }
        } else {
            false
        }
    }
    pub(super) fn handle_info_key(&mut self, event: &Event) -> bool {
        if self.info.is_some() {
            match &event {
                Event::Key(_) => {
                    self.info = None;
                    true
                }
                Event::FocusGained
                | Event::FocusLost
                | Event::Mouse(_)
                | Event::Paste(_)
                | Event::Resize(..) => false,
            }
        } else {
            false
        }
    }
    pub(super) async fn handle_rewind_enter(&mut self, event: &Event) -> bool {
        if matches!(
            &event,
            Event::Key(key) if key.code == KeyCode::Enter && self.input.text.trim().starts_with("/rewind")
        ) {
            let (panel, message) = rewind_action(
                &self.input.text,
                &self.config,
                &self.approval_tx,
                &self.session_allow,
                &mut self.active,
                &mut self.resuming,
            )
            .await;
            if let Some(panel) = panel {
                self.info = Some(panel);
            }
            self.notice = Some(message);
            self.input.text.clear();
            self.input.cursor = 0;
            self.palette_selected = 0;
            true
        } else {
            false
        }
    }
    pub(super) fn handle_skill_enter(&mut self, event: &Event) -> bool {
        if matches!(
            &event,
            Event::Key(key) if key.code == KeyCode::Enter
                && self.input.text.trim().starts_with("/skill")
        ) {
            let (task, message) = skill_action(&self.input.text, &self.config);
            if let Some(task) = task {
                // The transcript shows what the user typed; the
                // expanded instruction is what the model receives.
                self.pending_display_prompt = Some(self.input.text.trim().to_owned());
                self.pending_task = Some(task);
            }
            self.notice = Some(message);
            self.input.text.clear();
            self.input.cursor = 0;
            self.palette_selected = 0;
            true
        } else {
            false
        }
    }
    pub(super) async fn handle_palette_key(&mut self, event: &Event) -> bool {
        if let (Event::Key(key), true) = (&event, palette::is_open(&self.input.text)) {
            let matches = palette::matching(&self.input.text);
            match palette::key(*key, &mut self.palette_selected, matches.len()) {
                Some(palette::PaletteAction::Run) => {
                    if let Some(command) = matches.get(self.palette_selected) {
                        if let Some(action) = palette::action_for(command.name) {
                            self.run_palette_action(action).await;
                        } else {
                            // An unknown future command is a notice, never
                            // a silent no-op and never a task.
                            self.notice = Some(format!("{} is not implemented yet", command.name));
                        }
                    }
                    self.input.text.clear();
                    self.input.cursor = 0;
                    self.palette_selected = 0;
                    true
                }
                Some(palette::PaletteAction::Close) => {
                    self.input.text.clear();
                    self.input.cursor = 0;
                    self.palette_selected = 0;
                    true
                }
                Some(palette::PaletteAction::Complete) => {
                    if let Some(command) = matches.get(self.palette_selected) {
                        command.name.clone_into(&mut self.input.text);
                        self.input.cursor = self.input.text.len();
                    }
                    true
                }
                Some(palette::PaletteAction::Consumed) => true,
                None => false,
            }
        } else {
            false
        }
    }
}
