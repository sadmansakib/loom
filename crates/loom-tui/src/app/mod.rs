//! The interactive TUI: application state and its event loop, split by
//! phase (picker, running task, background results, modal screens).
#![allow(clippy::wildcard_imports)]

use super::*;

mod account_actions;
mod background;
mod palette_actions;
mod picker_phase;
mod running;
mod screens;

/// What a phase tells the main loop to do next.
pub(super) enum Flow {
    Continue,
    Quit,
}

/// Every piece of interactive state the event loop owns.
// Independent UI flags (help, picker, sidebar, quit, redraw): a state machine would add nothing.
#[allow(clippy::struct_excessive_bools)]
pub(super) struct App {
    pub(super) reducer: Reducer,
    pub(super) input: PromptEditor,
    pub(super) file_index: Vec<String>,
    pub(super) recent: Vec<recent::RecentSession>,
    pub(super) recent_bg: Option<tokio::task::JoinHandle<Vec<recent::RecentSession>>>,
    pub(super) thread_scroll_back: usize,
    pub(super) sidebar_scroll_back: usize,
    pub(super) pending_display_prompt: Option<String>,
    pub(super) help: bool,
    pub(super) picker: bool,
    pub(super) sidebar: bool,
    pub(super) should_quit: bool,
    pub(super) last_elapsed: Option<Duration>,
    /// Draw only when state changed; a static screen costs no draws.
    pub(super) need_draw: bool,
    pub(super) resuming: Option<tokio::task::JoinHandle<ResumeOutcome>>,
    pub(super) sessions_bg: Option<tokio::task::JoinHandle<SessionsBg>>,
    pub(super) compare_bg: Option<tokio::task::JoinHandle<compare_screen::CompareScreen>>,
    pub(super) picker_state: PickerState,
    pub(super) picker_loaded: bool,
    pub(super) last_dropped: Option<u64>,
    pub(super) approval_tx: tokio::sync::mpsc::UnboundedSender<approval::Request>,
    pub(super) approval_rx: tokio::sync::mpsc::UnboundedReceiver<approval::Request>,
    /// `a` at the approval prompt allows writes until this TUI exits.
    pub(super) session_allow: std::sync::Arc<std::sync::atomic::AtomicBool>,
    pub(super) pending_approval: Option<approval::Request>,
    /// When the pending prompt appeared; answers wait out a short grace.
    pub(super) approval_shown_at: std::time::Instant,
    pub(super) palette_selected: usize,
    pub(super) redraw: bool,
    pub(super) notice: Option<String>,
    /// (last seen text, when the status bar first showed it uncovered)
    pub(super) notice_clock: Option<(String, Option<std::time::Instant>)>,
    /// Armed by `/compact`: the next task compacts before its first compile.
    pub(super) compact_next: bool,
    pub(super) sessions: Option<sessions_screen::SessionsScreen>,
    pub(super) context_open: bool,
    pub(super) context_items: Vec<context_screen::ContextItem>,
    pub(super) context_selected: usize,
    pub(super) context_command: command_line::CommandLine,
    pub(super) tools: Option<tools_screen::ToolsScreen>,
    pub(super) compare: Option<compare_screen::CompareScreen>,
    pub(super) accounts: Option<account_screen::AccountScreen>,
    pub(super) info: Option<scene_views::InfoPanel>,
    pub(super) event_log: Vec<loom_core::EventEnvelope>,
    /// Catalog discovery walks every provider with long network timeouts; it
    /// runs as a task so the picker keeps drawing and reading keys.
    pub(super) discovery: Option<tokio::task::JoinHandle<Result<PickerState>>>,
    pub(super) active: Option<(Engine, Session)>,
    pub(super) config: EngineConfig,
    /// Cached for the idle sidebar; see [`App::refresh_idle_facts`].
    pub(super) idle: scene_views::IdleFacts,
    pub(super) overrides: Option<loom_core::EngineOverrides>,
    pub(super) pending_task: Option<String>,
}

impl App {
    pub(super) fn new(
        config: EngineConfig,
        overrides: Option<loom_core::EngineOverrides>,
        pending_task: Option<String>,
    ) -> Self {
        let (approval_tx, approval_rx) = tokio::sync::mpsc::unbounded_channel();
        let recent_bg = None;
        let mut app = Self {
            reducer: Reducer::default(),
            input: PromptEditor::with_persistent_history(&prompt_history_path()),
            file_index: workspace_files(&config.workspace),
            recent: Vec::new(),
            recent_bg,
            thread_scroll_back: 0,
            sidebar_scroll_back: 0,
            pending_display_prompt: None,
            help: false,
            picker: config.model.is_empty(),
            // Wide terminals own a permanent sidebar; medium ones open it with Tab.
            sidebar: matches!(crossterm::terminal::size(), Ok((width, _)) if width >= 120),
            should_quit: false,
            last_elapsed: None,
            need_draw: true,
            resuming: None,
            sessions_bg: None,
            compare_bg: None,
            picker_state: PickerState::configured(&config),
            picker_loaded: false,
            last_dropped: None,
            approval_tx,
            approval_rx,
            session_allow: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
            pending_approval: None,
            approval_shown_at: std::time::Instant::now(),
            palette_selected: 0,
            redraw: false,
            notice: None,
            notice_clock: None,
            compact_next: false,
            sessions: None,
            context_open: false,
            context_items: Vec::new(),
            context_selected: 0,
            context_command: command_line::CommandLine::default(),
            tools: None,
            compare: None,
            accounts: None,
            info: None,
            event_log: Vec::new(),
            discovery: None,
            active: None,
            idle: scene_views::IdleFacts::resolve(&config, false),
            config,
            overrides,
            pending_task,
        };
        // The recent hint full-loads sessions; keep that off the render loop,
        // including this first load (it delayed first paint).
        refresh_recent(&mut app.recent_bg, &app.config.db_path);
        app
    }

    /// Re-reads the idle sidebar's permissions after something that can
    /// change them: a saved writes choice, an approval answer, or a manifest
    /// edited during a task.
    pub(super) fn refresh_idle_facts(&mut self) {
        let session_allow = self
            .session_allow
            .load(std::sync::atomic::Ordering::Relaxed);
        self.idle = scene_views::IdleFacts::resolve(&self.config, session_allow);
    }

    /// First paint before any blocking work: discovery as a task for the
    /// picker, or a "starting task…" frame ahead of the engine open.
    async fn start(&mut self, terminal: &mut Terminal<CrosstermBackend<io::Stdout>>) -> Result<()> {
        if self.picker {
            let discover_config = self.config.clone();
            self.discovery = Some(tokio::spawn(async move {
                PickerState::discover(&discover_config).await
            }));
            self.picker_state.notice = Some("discovering models…".into());
        }
        if !self.picker {
            // Same rule for `loom run --tui`: show a frame before engine open.
            terminal.draw(|frame| {
                scene_views::draw_live(
                    frame,
                    &Reducer::default(),
                    "",
                    0,
                    scene_views::LiveViewOptions {
                        notice: Some("starting task…"),
                        workspace: Some(&workspace_label(&self.config.workspace)),
                        model: Some(&self.config.model),
                        idle: self.idle,
                        ..scene_views::LiveViewOptions::default()
                    },
                );
            })?;
            self.active = Some(
                open_engine(
                    &self.config,
                    self.overrides.take().unwrap_or_default(),
                    &self.approval_tx,
                    &self.session_allow,
                )
                .await?,
            );
        }
        Ok(())
    }

    pub(super) async fn run(
        &mut self,
        terminal: &mut Terminal<CrosstermBackend<io::Stdout>>,
    ) -> Result<()> {
        self.start(terminal).await?;
        loop {
            self.poll_discovery().await?;
            if self.picker {
                // Yield so the discovery task can progress between frames;
                // the current-thread runtime would starve it otherwise.
                tokio::task::yield_now().await;
                if matches!(self.picker_frame(terminal).await?, Flow::Quit) {
                    return Ok(());
                }
                continue;
            }
            if let Some(task) = self.pending_task.take()
                && matches!(self.run_task(terminal, task).await?, Flow::Quit)
            {
                return Ok(());
            }
            self.apply_background().await;
            self.draw_idle(terminal)?;
            if self.should_quit {
                return Ok(());
            }
            if event::poll(FRAME_TICK)? {
                self.need_draw = true;
                self.handle_event(terminal, event::read()?).await?;
            }
            self.finish_iteration(terminal)?;
        }
    }

    /// Adopt the model catalog once the discovery task has finished.
    async fn poll_discovery(&mut self) -> Result<()> {
        if self.picker && !self.picker_loaded && self.discovery.is_none() {
            self.spawn_discovery();
        }
        if self.picker
            && !self.picker_loaded
            && self
                .discovery
                .as_ref()
                .is_some_and(tokio::task::JoinHandle::is_finished)
            && let Some(task) = self.discovery.take()
        {
            let discovered = task.await.context("join model discovery")??;
            self.picker_state = discovered;
            self.picker_state.apply(&mut self.config);
            self.picker_loaded = true;
        }
        Ok(())
    }

    /// Start catalog discovery in the background.
    pub(super) fn spawn_discovery(&mut self) {
        let discover_config = self.config.clone();
        self.discovery = Some(tokio::spawn(async move {
            PickerState::discover(&discover_config).await
        }));
        self.picker_state.notice = Some("discovering models…".into());
    }

    fn draw_idle(&mut self, terminal: &mut Terminal<CrosstermBackend<io::Stdout>>) -> Result<()> {
        // With input still queued, skip this draw: handling one event +
        // one draw per iteration lets fast scrolling snowball latency.
        if draw_due(self.need_draw, event::poll(Duration::ZERO)?) {
            terminal.draw(|frame| {
                let session_label = self
                    .active
                    .as_ref()
                    .map(|(_, session)| session.id.to_string());
                draw_live(
                    frame,
                    &LiveFrame {
                        reducer: &self.reducer,
                        input: &self.input.text,
                        cursor: self.input.cursor,
                        help: self.help,
                        picker: self.picker,
                        sidebar: self.sidebar,
                        elapsed: self.last_elapsed,
                        dropped: self.last_dropped,
                        thread_scroll_back: self.thread_scroll_back,
                        sidebar_scroll_back: self.sidebar_scroll_back,
                        pricing: self.picker_state.selected().pricing,
                        input_editor: &self.input,
                        file_index: &self.file_index,
                        recent: &self.recent,
                        approval: self.pending_approval.as_ref(),
                        notice: self.notice.as_deref(),
                        palette_selected: self.palette_selected,
                        sessions: self.sessions.as_ref(),
                        overlay: self
                            .context_open
                            .then_some(crate::terminal::Overlay::Context),
                        tools: self.tools.as_ref(),
                        compare: self.compare.as_ref(),
                        accounts: self.accounts.as_ref(),
                        info: self.info.as_ref(),
                        context_items: &self.context_items,
                        context_selected: self.context_selected,
                        context_command: self.context_command.line(),
                        config: &self.config,
                        idle: self.idle,
                        session_id: session_label.as_deref(),
                        capabilities: self.picker_state.selected().capabilities,
                        workspace: &workspace_label(&self.config.workspace),
                        effort: &format!("{:?}", self.config.reasoning_effort).to_lowercase(),
                    },
                );
            })?;
            self.need_draw = false;
        }
        Ok(())
    }

    /// Repaint fully after an external editor, and re-arm a pending task.
    fn finish_iteration(
        &mut self,
        terminal: &mut Terminal<CrosstermBackend<io::Stdout>>,
    ) -> Result<()> {
        if self.redraw {
            terminal.clear()?;
            self.redraw = false;
            self.need_draw = true;
        }
        if self.pending_task.is_some() {
            self.picker = false;
        }
        Ok(())
    }

    /// One terminal event while idle: modal screens first, in priority
    /// order, then the composer and global keys.
    async fn handle_event(
        &mut self,
        terminal: &mut Terminal<CrosstermBackend<io::Stdout>>,
        event: Event,
    ) -> Result<()> {
        let key_pressed = matches!(event, Event::Key(_));
        // Every screen sees the event; each acts only while it is open.
        let sessions = self.handle_sessions_key(&event).await;
        let context = self.handle_context_key(&event);
        let tools = self.handle_tools_key(&event);
        let accounts = self.handle_accounts_key(&event).await;
        let compare = self.handle_compare_key(&event).await;
        let help = self.handle_help_key(&event);
        let info = self.handle_info_key(&event);
        let rewind = self.handle_rewind_enter(&event).await;
        let skill = self.handle_skill_enter(&event);
        let palette = self.handle_palette_key(&event).await;
        if !(help
            || info
            || rewind
            || skill
            || palette
            || sessions
            || context
            || tools
            || compare
            || accounts)
        {
            self.notice = None;
            route_event(
                event,
                || {
                    terminal
                        .size()
                        .map(|size| size.width.saturating_sub(scene_views::SIDEBAR_WIDTH))
                },
                (&mut self.thread_scroll_back, &mut self.sidebar_scroll_back),
                &mut KeyContext {
                    input: &mut self.input,
                    workspace: &self.config.workspace,
                    help: &mut self.help,
                    picker: &mut self.picker,
                    sidebar: &mut self.sidebar,
                    quit: &mut self.should_quit,
                    pending_task: &mut self.pending_task,
                    pending_display_prompt: &mut self.pending_display_prompt,
                    control: None,
                    reducer: &mut self.reducer,
                    redraw: &mut self.redraw,
                },
            )?;
        }
        if key_pressed && self.picker {
            self.picker_loaded = false;
        }
        Ok(())
    }
}
