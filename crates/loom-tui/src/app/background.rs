use super::*;

impl App {
    /// Adopt finished background loads and expire the footer notice.
    pub(super) async fn apply_background(&mut self) {
        self.apply_resume().await;
        self.apply_sessions().await;
        self.apply_compare().await;
        self.apply_recent().await;
        self.expire_notice();
    }

    async fn apply_resume(&mut self) {
        // Apply a finished background resume between tasks, never under a
        // running one — the task owns the session slot until it ends.
        if self.pending_task.is_none()
            && self
                .resuming
                .as_ref()
                .is_some_and(tokio::task::JoinHandle::is_finished)
            && let Some(handle) = self.resuming.take()
        {
            match handle.await {
                Ok((id, Ok(Some((session, fresh))))) => match self.active.as_mut() {
                    Some((_engine, slot)) => {
                        *slot = session;
                        self.reducer = fresh;
                        self.notice = Some(format!("resumed session {id}"));
                    }
                    None => {
                        self.notice =
                            Some(format!("resume failed: engine closed before {id} loaded"));
                    }
                },
                Ok((id, Ok(None))) => {
                    self.notice = Some(format!("resume failed: unknown session {id}"));
                }
                Ok((_id, Err(error))) => {
                    self.notice = Some(format!("resume failed: {error}"));
                }
                Err(_) => self.notice = Some("resume failed: load task panicked".into()),
            }
            self.need_draw = true;
        }
    }

    async fn apply_sessions(&mut self) {
        if self
            .sessions_bg
            .as_ref()
            .is_some_and(tokio::task::JoinHandle::is_finished)
            && let Some(handle) = self.sessions_bg.take()
        {
            match handle.await {
                Ok(SessionsBg::Screen(screen)) => {
                    self.sessions = Some(screen);
                    // The "loading" status is moot once the list is on screen.
                    if self.notice.as_deref() == Some("loading sessions…") {
                        self.notice = None;
                    }
                }
                Ok(SessionsBg::Preview { id, preview }) => {
                    if let Some(screen) = self.sessions.as_mut()
                        && screen.selected_id().as_deref() == Some(id.as_str())
                    {
                        screen.preview = preview;
                    }
                }
                Ok(SessionsBg::Notice(message)) => self.notice = Some(message),
                Err(_) => self.notice = Some("sessions task panicked".into()),
            }
            self.need_draw = true;
        }
    }

    async fn apply_compare(&mut self) {
        if self
            .compare_bg
            .as_ref()
            .is_some_and(tokio::task::JoinHandle::is_finished)
            && let Some(handle) = self.compare_bg.take()
        {
            match handle.await {
                Ok(screen) => self.compare = Some(screen),
                Err(_) => self.notice = Some("compare load failed".into()),
            }
            self.need_draw = true;
        }
    }

    async fn apply_recent(&mut self) {
        if self
            .recent_bg
            .as_ref()
            .is_some_and(tokio::task::JoinHandle::is_finished)
            && let Some(handle) = self.recent_bg.take()
            && let Ok(list) = handle.await
        {
            self.recent = list;
            self.need_draw = true;
        }
    }

    fn expire_notice(&mut self) {
        let covered = self.help
            || self.sessions.is_some()
            || self.context_open
            || self.tools.is_some()
            || self.compare.is_some()
            || self.accounts.is_some()
            || self.info.is_some();
        let had_notice = self.notice.is_some();
        tick_notice(&mut self.notice, &mut self.notice_clock, covered);
        if had_notice && self.notice.is_none() {
            self.need_draw = true;
        }
    }
}
