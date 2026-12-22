use super::*;

use loom_core::TaskSummary;
use loom_core::kernel::agent::TaskError;

/// Per-task values the running view paints.
struct RunView {
    started_at: std::time::Instant,
    workspace: String,
    session_id: String,
    effort: String,
}

/// Repaint pacing: paint only what changed. `dirty` is set by events, input
/// and visible clock movement; `urgent` (a keystroke) skips the frame-rate
/// cap so typing never waits on coalescing.
struct Pacing {
    dirty: bool,
    urgent: bool,
    last_paint: std::time::Instant,
    last_secs: u64,
}

impl Pacing {
    fn new(view: &RunView) -> Self {
        Self {
            dirty: true,
            urgent: true,
            last_paint: std::time::Instant::now(),
            last_secs: view.started_at.elapsed().as_secs(),
        }
    }

    /// Whether a frame should be painted now.
    fn due(&self, input_queued: bool) -> bool {
        self.dirty && !input_queued && (self.urgent || self.last_paint.elapsed() >= MIN_FRAME)
    }

    fn painted(&mut self) {
        self.dirty = false;
        self.urgent = false;
        self.last_paint = std::time::Instant::now();
    }

    /// A deferred frame wakes the loop when the cap lifts, not at the next tick.
    fn wait(&self) -> Duration {
        if self.dirty {
            MIN_FRAME.saturating_sub(self.last_paint.elapsed())
        } else {
            FRAME_TICK
        }
    }

    /// A clock tick repaints only when a visible readout moved.
    fn tick(&mut self, view: &RunView, live_clock: bool) {
        let secs = view.started_at.elapsed().as_secs();
        if secs != self.last_secs || (live_clock && self.last_paint.elapsed() >= CLOCK_FRAME) {
            self.last_secs = secs;
            self.dirty = true;
        }
    }

    fn input(&mut self) {
        self.dirty = true;
        self.urgent = true;
    }
}

impl App {
    pub(super) async fn run_task(
        &mut self,
        terminal: &mut Terminal<CrosstermBackend<io::Stdout>>,
        task: String,
    ) -> Result<Flow> {
        if self.active.is_none() {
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
        // The running task owns the session slot until it ends.
        let Some((engine, mut session)) = self.active.take() else {
            return Ok(Flow::Continue);
        };
        if let Some(note) = record_start_checkpoint(&self.config, &session) {
            self.notice = Some(note);
        }
        let (sink, mut events) = ChannelEventSink::new();
        let control = TaskControl::new();
        self.begin_task_view(&task, &control);
        let view = RunView {
            started_at: std::time::Instant::now(),
            workspace: workspace_label(&self.config.workspace),
            session_id: session.id.to_string(),
            effort: format!("{:?}", self.config.reasoning_effort).to_lowercase(),
        };
        let mut run = Box::pin(engine.run_task(&mut session, task, &sink, &control));
        let result = self
            .drive_task(terminal, &mut run, &mut events, &sink, &control, &view)
            .await?;
        drop(run);
        if result.is_none() {
            return Ok(Flow::Quit);
        }
        self.finish_task(&mut events, result, &sink, &view);
        self.reducer.reconcile_session(&session);
        self.active = Some((engine, session));
        self.refresh_idle_facts();
        self.need_draw = true;
        Ok(Flow::Continue)
    }

    /// Reset the live view for a new task and attach `@file` mentions.
    fn begin_task_view(&mut self, task: &str, control: &TaskControl) {
        if std::mem::take(&mut self.compact_next) {
            control.request_compaction();
        }
        self.reducer = Reducer::default();
        self.event_log.clear();
        let prompt = self
            .pending_display_prompt
            .take()
            .unwrap_or_else(|| task.to_owned());
        self.reducer.begin_task(prompt);
        let mentioned = mentioned_file_attachments(
            self.reducer
                .task
                .display_prompts
                .first()
                .map_or(task, String::as_str),
            &self.config.workspace,
        );
        self.reducer.set_attachments(mentioned);
        self.reducer.restore_display_prompt();
    }

    /// Paint, stream events and read input until the task ends (`Some`) or
    /// the user quits (`None`).
    async fn drive_task(
        &mut self,
        terminal: &mut Terminal<CrosstermBackend<io::Stdout>>,
        run: &mut (impl std::future::Future<Output = Result<TaskSummary, TaskError>> + Unpin),
        events: &mut tokio::sync::mpsc::UnboundedReceiver<loom_core::EventEnvelope>,
        sink: &ChannelEventSink,
        control: &TaskControl,
        view: &RunView,
    ) -> Result<Option<Result<TaskSummary, TaskError>>> {
        let mut last_ctrl_c: Option<std::time::Instant> = None;
        // Input is awaited by a blocking poll the select can race, so a
        // key wakes the loop at once instead of waiting for the next tick.
        // While one is in flight it owns the terminal's input reader, so
        // nothing else polls; it is `None` whenever the loop body may
        // read, run an editor, or poll directly.
        let mut input_poll: Option<InputPoll> = None;
        let mut pacing = Pacing::new(view);
        loop {
            if self.should_quit {
                return Ok(None);
            }
            let had_notice = self.notice.is_some();
            tick_notice(&mut self.notice, &mut self.notice_clock, false);
            pacing.dirty |= had_notice && self.notice.is_none();
            if self
                .pending_approval
                .as_ref()
                .is_some_and(approval::Request::is_abandoned)
            {
                self.pending_approval = None;
                pacing.dirty = true;
            }
            // Skip the draw while input is queued: the select below drains
            // the burst, then one draw catches up.
            let input_queued = input_poll.is_none() && event::poll(Duration::ZERO)?;
            if input_poll.is_none() {
                input_poll = Some(spawn_input_poll());
            }
            if pacing.due(input_queued) {
                pacing.painted();
                self.draw_running(terminal, view, sink.dropped())?;
            }
            tokio::select! {
                event = events.recv() => {
                    pacing.dirty = true;
                    if let Some(event) = event {
                        self.apply_task_event(&event);
                    }
                }
                request = self.approval_rx.recv(), if self.pending_approval.is_none() => {
                    pacing.input();
                    if let Some(request) = request {
                        self.reducer.note_event(format!("ApprovalRequested {}", request.label()));
                        self.pending_approval = Some(request);
                        self.approval_shown_at = std::time::Instant::now();
                    }
                }
                result = &mut *run => return Ok(Some(result)),
                () = tokio::time::sleep(pacing.wait()) => {
                    self.reducer.tick(epoch_millis());
                    pacing.tick(view, self.reducer.has_live_clock());
                }
                ready = async {
                    match input_poll.as_mut() {
                        Some(handle) => handle.await,
                        None => std::future::pending().await,
                    }
                }, if input_poll.is_some() => {
                    input_poll = None;
                    // A timed-out poll (or dead thread) has nothing to read
                    // and nothing to repaint.
                    if matches!(ready, Ok(Ok(true))) {
                        pacing.input();
                        let event = event::read()?;
                        self.on_running_input(terminal, event, control, &mut last_ctrl_c)?;
                    }
                }
            }
            if self.should_quit {
                control.cancel();
            }
        }
    }

    fn apply_task_event(&mut self, event: &loom_core::EventEnvelope) {
        if let loom_core::EventKind::ContextHandoff { turn, chars } = &event.kind {
            self.notice = Some(format!(
                "✓ compacted turn {turn} into a handoff summary · {chars} chars"
            ));
        }
        self.event_log.push(event.clone());
        let timestamp = event.timestamp_millis.unwrap_or_else(epoch_millis);
        self.reducer.reduce(event, timestamp);
    }

    fn draw_running(
        &self,
        terminal: &mut Terminal<CrosstermBackend<io::Stdout>>,
        view: &RunView,
        dropped: u64,
    ) -> Result<()> {
        terminal.draw(|frame| {
            draw_live(
                frame,
                &LiveFrame {
                    reducer: &self.reducer,
                    input: &self.input.text,
                    cursor: self.input.cursor,
                    help: self.help,
                    picker: self.picker,
                    sidebar: self.sidebar,
                    elapsed: Some(view.started_at.elapsed()),
                    dropped: Some(dropped),
                    thread_scroll_back: self.thread_scroll_back,
                    sidebar_scroll_back: self.sidebar_scroll_back,
                    pricing: self.picker_state.selected().pricing,
                    input_editor: &self.input,
                    file_index: &self.file_index,
                    recent: &self.recent,
                    approval: self.pending_approval.as_ref(),
                    notice: self.notice.as_deref(),
                    palette_selected: 0,
                    sessions: None,
                    overlay: None,
                    tools: None,
                    compare: None,
                    accounts: None,
                    info: None,
                    context_items: &[],
                    context_selected: 0,
                    context_command: None,
                    config: &self.config,
                    idle: self.idle,
                    session_id: Some(view.session_id.as_str()),
                    capabilities: self.picker_state.selected().capabilities,
                    workspace: &view.workspace,
                    effort: &view.effort,
                },
            );
        })?;
        Ok(())
    }

    /// One key while a task runs: cancel chords, slash commands, approval
    /// answers, then the composer and scrolling.
    fn on_running_input(
        &mut self,
        terminal: &mut Terminal<CrosstermBackend<io::Stdout>>,
        event: Event,
        control: &TaskControl,
        last_ctrl_c: &mut Option<std::time::Instant>,
    ) -> Result<()> {
        // Esc and ^C cancel through the token. A second ^C within two
        // seconds leaves the TUI at once.
        if let Event::Key(crossterm::event::KeyEvent {
            code: KeyCode::Char('c'),
            modifiers: crossterm::event::KeyModifiers::CONTROL,
            ..
        }) = &event
        {
            self.on_ctrl_c(control, last_ctrl_c);
            return Ok(());
        }
        // While a task runs, Enter on a slash command must run it instead of
        // queueing the command as a follow-up for the model.
        if let Event::Key(crossterm::event::KeyEvent {
            code: KeyCode::Enter,
            ..
        }) = &event
            && self.input.text.starts_with('/')
        {
            self.run_slash_command(control);
            return Ok(());
        }
        if self.answer_approval(terminal, &event)? {
            return Ok(());
        }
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
                control: Some(control),
                reducer: &mut self.reducer,
                redraw: &mut self.redraw,
            },
        )?;
        Ok(())
    }

    fn on_ctrl_c(&mut self, control: &TaskControl, last: &mut Option<std::time::Instant>) {
        control.cancel();
        let now = std::time::Instant::now();
        if last.is_some_and(|prev| now.duration_since(prev) <= Duration::from_secs(2)) {
            self.should_quit = true;
        } else {
            *last = Some(now);
            self.notice = Some("cancelling… · ^C again to force quit".into());
        }
    }

    fn run_slash_command(&mut self, control: &TaskControl) {
        match self.input.text.trim() {
            "/help" => self.help = true,
            "/cancel" => {
                control.cancel();
                self.notice = Some("cancelling…".into());
            }
            "/reasoning" => self.reducer.toggle_reasoning(),
            "/sidebar" => self.sidebar = !self.sidebar,
            "/retry" => {
                if self.reducer.is_retrying() {
                    control.retry_now();
                    self.notice = Some("retrying now…".into());
                } else {
                    self.notice = Some("nothing is waiting to retry · Esc cancels".into());
                }
            }
            "/quit" => self.should_quit = true,
            other => {
                self.notice = Some(format!(
                    "{other} is not available while a task runs · Esc cancels"
                ));
            }
        }
        self.input.text.clear();
        self.input.cursor = 0;
    }

    /// Route a key to the pending approval prompt. True when it answered it.
    fn answer_approval(
        &mut self,
        terminal: &mut Terminal<CrosstermBackend<io::Stdout>>,
        event: &Event,
    ) -> Result<bool> {
        // `e` edits a write proposal; commands have no proposal to edit, so
        // the key is not theirs.
        let pending_is_write =
            matches!(self.pending_approval, Some(approval::Request::Write { .. }));
        // An answer that covers several files has no single text to edit.
        let editable = matches!(
            &self.pending_approval,
            Some(approval::Request::Write { proposal, .. }) if proposal.is_editable()
        );
        let pending_is_ask = matches!(self.pending_approval, Some(approval::Request::Ask { .. }));
        // Keys that land in the first moments after the prompt appears were
        // almost certainly meant for the composer (the user was mid-word).
        let answer = approval::answer_key(
            event,
            self.input.text.is_empty()
                && self.approval_shown_at.elapsed() >= approval::ANSWER_GRACE,
        );
        if editable
            && answer == Some('e')
            && let Some(approval::Request::Write { proposal, reply }) = self.pending_approval.take()
        {
            let decision = match approval::edit_proposal(&proposal.content) {
                Some(edited) => loom_core::tools::WriteDecision::Edit(edited),
                None => loom_core::tools::WriteDecision::Decline,
            };
            // The editor owned the screen; our buffer no longer
            // matches it, so repaint everything on return.
            terminal.clear()?;
            self.reducer
                .note_event(format!("ApprovalDecided {} edited", proposal.path));
            let _ = reply.send(decision);
            return Ok(true);
        }
        if (pending_is_write || pending_is_ask)
            && let Some(answer) = &answer
        {
            if pending_is_write
                && let Some(decision) = approval::decision_for_key(*answer)
                && let Some(approval::Request::Write { proposal, reply }) =
                    self.pending_approval.take()
            {
                if *answer == 'a' {
                    self.session_allow
                        .store(true, std::sync::atomic::Ordering::Relaxed);
                }
                self.reducer.note_event(format!(
                    "ApprovalDecided {} {}",
                    proposal.path,
                    if decision == loom_core::tools::WriteDecision::Decline {
                        "declined"
                    } else {
                        "allowed"
                    }
                ));
                let _ = reply.send(decision);
                return Ok(true);
            }
            if pending_is_ask
                && let Some(allow) = approval::ask_decision_for_key(*answer)
                && let Some(approval::Request::Ask { line, reply, .. }) =
                    self.pending_approval.take()
            {
                self.reducer.note_event(format!(
                    "ApprovalDecided {line} {}",
                    if allow { "allowed" } else { "denied" }
                ));
                let _ = reply.send(allow);
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Settle the run: decline a stranded prompt, drain buffered events and
    /// record the outcome.
    fn finish_task(
        &mut self,
        events: &mut tokio::sync::mpsc::UnboundedReceiver<loom_core::EventEnvelope>,
        result: Option<Result<TaskSummary, TaskError>>,
        sink: &ChannelEventSink,
        view: &RunView,
    ) {
        // A request left unanswered by an abandoned or retried call must
        // not outlive the run: decline it so the box cannot linger.
        match self.pending_approval.take() {
            Some(approval::Request::Write { reply, .. }) => {
                let _ = reply.send(loom_core::tools::WriteDecision::Decline);
            }
            Some(approval::Request::Ask { reply, .. }) => {
                let _ = reply.send(false);
            }
            None => {}
        }
        while let Ok(event) = events.try_recv() {
            let timestamp = event.timestamp_millis.unwrap_or_else(epoch_millis);
            self.reducer.reduce(&event, timestamp);
        }
        match result {
            Some(Ok(summary)) => self.reducer.set_summary(summary),
            Some(Err(error)) => tracing::warn!(%error, "task finished with an error"),
            None => unreachable!("returned above"),
        }
        self.last_elapsed = Some(view.started_at.elapsed());
        self.last_dropped = Some(sink.dropped());
    }
}
