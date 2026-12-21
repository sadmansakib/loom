use super::*;

impl App {
    pub(super) async fn picker_frame(
        &mut self,
        terminal: &mut Terminal<CrosstermBackend<io::Stdout>>,
    ) -> Result<Flow> {
        tokio::task::yield_now().await;
        terminal.draw(|frame| {
            if self.help {
                scene_views::draw(frame, Scene::Help);
            } else {
                scene_views::draw_picker(frame, &self.picker_state);
            }
        })?;
        if self.should_quit {
            return Ok(Flow::Quit);
        }
        if event::poll(FRAME_TICK)? {
            match event::read()? {
                Event::Paste(text) if self.picker_state.searching => {
                    self.picker_state
                        .search_query
                        .extend(text.chars().filter(|ch| !ch.is_control()));
                    self.picker_state.refresh_filter_selection();
                }
                Event::Key(key) => match handle_picker_key(
                    &mut self.picker_state,
                    key.code,
                    key.modifiers,
                    self.active.is_some(),
                ) {
                    PickerAction::None | PickerAction::LeaveSearch => {}
                    PickerAction::CloseToSession => self.picker = false,
                    PickerAction::Quit => return Ok(Flow::Quit),
                    PickerAction::ToggleHelp => self.help = !self.help,
                    PickerAction::Refresh => {
                        let discover_config = self.config.clone();
                        self.discovery = Some(tokio::spawn(async move {
                            PickerState::discover(&discover_config).await
                        }));
                        self.picker_state = PickerState::empty();
                        self.picker_state.notice = Some("discovering models…".into());
                        self.picker_loaded = false;
                    }
                    PickerAction::Select => {
                        self.picker_state.searching = false;
                        let rollback = self.config.clone();
                        self.picker_state.apply(&mut self.config);
                        let previous_session = self.active.take().map(|(_, session)| session);
                        if let Some(catalog) = self.picker_state.catalogs.get(&self.config.provider)
                        {
                            self.config.catalog = Some(catalog.clone());
                        }
                        let mut engine_overrides = self.overrides.take().unwrap_or_default();
                        if let Some(credential) =
                            self.picker_state.credentials.get(&self.config.provider)
                        {
                            engine_overrides = engine_overrides.with_credential(credential.clone());
                        }
                        // Opening the engine can block on credential lookup (the OS
                        // keychain may be waiting on an unlock or approval prompt), and
                        // the loop cannot redraw meanwhile. Paint the status first so the
                        // frozen-looking screen says what it is waiting for.
                        self.picker_state.notice = Some(opening_notice(&self.config.model));
                        terminal
                            .draw(|frame| scene_views::draw_picker(frame, &self.picker_state))?;
                        match open_engine(
                            &self.config,
                            engine_overrides,
                            &self.approval_tx,
                            &self.session_allow,
                        )
                        .await
                        {
                            Ok((engine, session)) => {
                                self.active = Some((engine, previous_session.unwrap_or(session)));
                                self.picker = false;
                                save_prefs(&self.config);
                            }
                            Err(error) => {
                                // A model that cannot authenticate is a picker
                                // problem: keep the choice open instead of exiting.
                                self.config = rollback;
                                self.picker_state.notice = Some(format!("{error:#}"));
                            }
                        }
                    }
                },
                Event::Paste(_)
                | Event::Mouse(_)
                | Event::FocusGained
                | Event::FocusLost
                | Event::Resize(..) => {}
            }
        }

        Ok(Flow::Continue)
    }
}
