use super::*;

impl App {
    pub(super) async fn run_palette_action(&mut self, action: palette::Action) {
        match action {
            palette::Action::Model | palette::Action::Effort => {
                self.picker = true;
            }
            palette::Action::Stats => self.palette_stats(),
            palette::Action::Skill => self.palette_skill(),
            palette::Action::Rewind => self.palette_rewind().await,
            palette::Action::Help => self.help = true,
            palette::Action::Sessions => {
                self.notice = Some("loading sessions…".into());
                spawn_sessions_reload(&mut self.sessions_bg, &self.config);
            }
            palette::Action::Context => self.palette_context(),
            palette::Action::Tools => self.palette_tools(),
            palette::Action::Account => {
                let list = loom_core::engine::auth::Auth::open(&self.config.db_path)
                    .and_then(|auth| auth.list(None))
                    .unwrap_or_default();
                self.accounts = Some(account_screen::AccountScreen::new(list));
            }
            palette::Action::Compare => self.palette_compare(),
            palette::Action::New => {
                self.reset_live_view();
                self.notice = Some("started a new session".into());
            }
            palette::Action::Clear => self.palette_clear(),
            palette::Action::ClearHistory => self.palette_clear_history(),
            palette::Action::Compact => {
                self.compact_next = true;
                self.notice = Some("context will be compacted before the next task".into());
            }
            palette::Action::Export => self.palette_export(),
            palette::Action::Retry => self.palette_retry(),
            palette::Action::Copy => self.palette_copy(),
            palette::Action::Reasoning => self.reducer.toggle_reasoning(),
            palette::Action::Sidebar => self.sidebar = !self.sidebar,
            palette::Action::Profile => self.palette_profile(),
            palette::Action::Quit => self.should_quit = true,
        }
    }

    fn palette_stats(&mut self) {
        match self.active.as_ref() {
            Some((_, session)) => {
                self.info = Some(scene_views::stats_panel(
                    &loom_core::kernel::analytics::session_stats(session),
                ));
            }
            None => {
                self.notice = Some("no session yet · send a task first".into());
            }
        }
    }

    fn palette_skill(&mut self) {
        // Unreachable in practice — the
        // `/skill` intercept above clears
        // the composer first — but the
        // dispatch must stay total.
        let (_, message) = skill_action("/skill", &self.config);
        self.notice = Some(message);
    }

    async fn palette_rewind(&mut self) {
        let (panel, message) = rewind_action(
            "/rewind",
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
    }

    fn palette_context(&mut self) {
        self.context_open = true;
        self.context_selected = 0;
        self.context_items = self
            .active
            .as_ref()
            .map_or_else(Vec::new, |(engine, session)| {
                let ops = engine.context_ops().unwrap_or_default();
                context_screen::items(session, &ops, &self.reducer, 6)
            });
    }

    fn palette_tools(&mut self) {
        let mut screen = tools_screen::ToolsScreen::load(
            &self.config.workspace,
            self.active
                .as_ref()
                .map_or(&[][..], |(engine, _)| engine.mcp_servers()),
        )
        .with_calls(&self.event_log);
        if let Some((engine, _)) = self.active.as_ref() {
            screen =
                screen.with_mcp_surface(engine.mcp_deferred_count(), engine.mcp_loaded_tools());
        }
        self.tools = Some(screen);
    }

    fn palette_compare(&mut self) {
        let path = self.config.db_path.clone();
        self.compare_bg = Some(tokio::task::spawn_blocking(move || {
            compare_screen::CompareScreen::load(&path)
        }));
        self.notice = Some("loading compare…".into());
    }

    fn palette_clear(&mut self) {
        let failure = self.active.as_ref().and_then(|(_, session)| {
            delete_session(&self.config.db_path, &session.id.to_string()).err()
        });
        if let Some(error) = failure {
            self.notice = Some(error);
        } else {
            self.reset_live_view();
            self.notice = Some("cleared the current session".into());
        }
    }

    fn palette_clear_history(&mut self) {
        match clear_all_sessions(&self.config.db_path) {
            Ok(count) => {
                self.reset_live_view();
                self.notice = Some(match count {
                    0 => "no saved sessions to clear".into(),
                    1 => "cleared 1 saved session".into(),
                    count => {
                        format!("cleared {count} saved sessions")
                    }
                });
            }
            Err(error) => self.notice = Some(error),
        }
    }

    fn palette_export(&mut self) {
        self.notice = Some(export_task(
            &self.config.workspace.join(".loom").join("exports"),
            &self.event_log,
            self.active.as_ref().map(|(_, s)| s),
            &self.config,
            self.reducer.summary.as_ref(),
        ));
    }

    fn palette_retry(&mut self) {
        if self.reducer.failure.is_some() {
            if let Some(task) = self.reducer.original_instruction.clone() {
                self.pending_display_prompt = Some(task.clone());
                self.pending_task = Some(task);
                self.notice = Some("re-running the task…".into());
            }
        } else {
            self.notice = Some("no failed task to retry".to_owned());
        }
    }

    fn palette_copy(&mut self) {
        self.notice = Some(
            match self
                .reducer
                .final_answer()
                .filter(|answer| !answer.trim().is_empty())
            {
                Some(answer) => {
                    if copy_answer(&answer).is_ok() {
                        "answer copied to clipboard".to_owned()
                    } else {
                        "clipboard unavailable in this terminal".to_owned()
                    }
                }
                None => "no answer to copy yet".to_owned(),
            },
        );
    }

    fn palette_profile(&mut self) {
        // The engine's registry is fixed once
        // opened. Reset an empty session so the
        // toggle works from the launch screen;
        // a session with history needs /new.
        if self.active.is_some() && !self.event_log.is_empty() {
            self.notice = Some("start a new session with /new to switch profile".into());
        } else {
            if self.active.is_some() {
                self.reset_live_view();
            }
            self.config.read_only = !self.config.read_only;
            self.notice = Some(if self.config.read_only {
                "read-only profile · writes and shell disabled".into()
            } else {
                "full profile".into()
            });
        }
    }

    /// Drop the live thread and reload the recent-sessions hint.
    fn reset_live_view(&mut self) {
        clear_live_view(
            &mut self.active,
            &mut self.reducer,
            &mut self.event_log,
            &mut self.last_elapsed,
            &mut self.last_dropped,
        );
        refresh_recent(&mut self.recent_bg, &self.config.db_path);
    }
}
