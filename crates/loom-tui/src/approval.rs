//! Operator approvals: the engine asks, the operator answers on `y/a/n/e`.
//!
//! Tools call a hook from their own task. The hook sends a [`Request`] to
//! the live loop and waits on a oneshot reply. The loop holds at most one
//! pending request and resolves it from a key press.

use loom_core::tools::policy::{AskRequest, AskResolver};
use loom_core::tools::{WriteApproval, WriteDecision, WriteProposal};
use std::sync::Arc;
use tokio::sync::{mpsc, oneshot};

/// One prompt waiting for the operator.
#[derive(Debug)]
pub enum Request {
    /// A file write the policy did not pre-approve.
    Write {
        /// What would be written, and what the preview shows.
        proposal: WriteProposal,
        /// Where the operator's answer goes.
        reply: oneshot::Sender<WriteDecision>,
    },
    /// A command the sandbox policy could not pre-approve (`Ask` verdict).
    Ask {
        /// Rendered command line, argument boundaries made visible.
        line: String,
        /// Whether the call runs inside the OS sandbox.
        sandboxed: bool,
        /// Whether the call holds the network grant.
        network: bool,
        /// Where the operator's answer goes.
        reply: oneshot::Sender<bool>,
    },
}

impl Request {
    /// Short identity for event lines and the status strip.
    pub fn label(&self) -> &str {
        match self {
            Request::Write { proposal, .. } => &proposal.path,
            Request::Ask { line, .. } => line,
        }
    }

    /// Whether the call that asked is gone (timed out or cancelled), so an
    /// answer would do nothing.
    pub fn is_abandoned(&self) -> bool {
        match self {
            Request::Write { reply, .. } => reply.is_closed(),
            Request::Ask { reply, .. } => reply.is_closed(),
        }
    }
}

/// Builds the engine hook that forwards each write to the live loop.
///
/// `session_allow` is the operator's `a` answer: it lasts until this TUI
/// exits and is never written to the trust store.
pub fn hook(
    workspace: std::path::PathBuf,
    requests: mpsc::UnboundedSender<Request>,
    session_allow: Arc<std::sync::atomic::AtomicBool>,
) -> WriteApproval {
    Arc::new(move |proposal: WriteProposal| {
        let requests = requests.clone();
        let workspace = workspace.clone();
        let session_allow = session_allow.clone();
        Box::pin(async move {
            // "Never ask again" was recorded in the trust store by an earlier answer.
            if session_allow.load(std::sync::atomic::Ordering::Relaxed)
                || loom_core::tools::trust::writes_allowed(&workspace)
            {
                return WriteDecision::Allow;
            }
            let (reply, answer) = oneshot::channel();
            if requests.send(Request::Write { proposal, reply }).is_err() {
                return WriteDecision::Decline;
            }
            // A dropped reply (loop gone) fails closed to a decline.
            answer.await.unwrap_or(WriteDecision::Decline)
        })
    })
}

/// Builds the engine hook that forwards each `Ask` policy verdict to the
/// live loop. Unlike writes there is no session-wide `a` grant: commands
/// are pre-approved through the trusted `.loom/commands.toml`, not here.
pub fn ask_hook(requests: mpsc::UnboundedSender<Request>) -> AskResolver {
    Arc::new(move |ask: AskRequest| {
        let requests = requests.clone();
        Box::pin(async move {
            let line = ask.render();
            let (reply, answer) = oneshot::channel();
            if requests
                .send(Request::Ask {
                    line,
                    sandboxed: ask.sandboxed,
                    network: ask.network,
                    reply,
                })
                .is_err()
            {
                return false;
            }
            // A dropped reply (loop gone) fails closed to a deny.
            answer.await.unwrap_or(false)
        })
    })
}

/// Maps a key to the operator's decision, if the key is an approval answer.
pub fn decision_for_key(key: char) -> Option<WriteDecision> {
    match key {
        'y' | 'a' => Some(WriteDecision::Allow),
        'n' => Some(WriteDecision::Decline),
        _ => None,
    }
}

/// The `Ask` counterpart of [`decision_for_key`]: `y` allows, `n` denies.
pub fn ask_decision_for_key(key: char) -> Option<bool> {
    match key {
        'y' => Some(true),
        'n' => Some(false),
        _ => None,
    }
}

/// Keys pressed this soon after a prompt appears are not answers: the user
/// was most likely typing a message when it popped up.
pub const ANSWER_GRACE: std::time::Duration = std::time::Duration::from_millis(500);

/// The approval answer a terminal event carries, if it may carry one.
///
/// Answers are single plain keys, so they only count while the composer is
/// empty: once the user has started typing (a prompt queued for the next
/// turn), every letter is text, never `y`, `a`, `n` or `e`. Chorded keys
/// (Ctrl/Alt) are never answers.
pub fn answer_key(event: &crossterm::event::Event, composer_empty: bool) -> Option<char> {
    use crossterm::event::{Event, KeyCode, KeyModifiers};
    if !composer_empty {
        return None;
    }
    if let Event::Key(key) = event
        && !key
            .modifiers
            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT | KeyModifiers::SUPER)
        && let KeyCode::Char(answer) = key.code
    {
        return Some(answer);
    }
    None
}

/// Opens the proposed body in `$EDITOR` and returns the saved text.
///
/// The terminal leaves raw mode and the alternate screen for the editor, then
/// returns to them. Any failure returns `None`, so the caller declines.
pub fn edit_proposal(content: &str) -> Option<String> {
    let path = std::env::temp_dir().join(format!("loom-proposal-{}", std::process::id()));
    std::fs::write(&path, content).ok()?;
    let editor = std::env::var("EDITOR").unwrap_or_else(|_| "vi".to_string());

    let _ = crossterm::terminal::disable_raw_mode();
    let _ = crossterm::execute!(std::io::stdout(), crossterm::terminal::LeaveAlternateScreen);
    let status = std::process::Command::new(&editor).arg(&path).status();
    let _ = crossterm::execute!(std::io::stdout(), crossterm::terminal::EnterAlternateScreen);
    let _ = crossterm::terminal::enable_raw_mode();

    let edited = match status {
        Ok(status) if status.success() => std::fs::read_to_string(&path).ok(),
        _ => None,
    };
    let _ = std::fs::remove_file(&path);
    edited
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answer_keys_only_count_while_the_composer_is_empty_and_unchorded() {
        use crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers};
        let key = |code, modifiers| Event::Key(KeyEvent::new(code, modifiers));
        let y = key(KeyCode::Char('y'), KeyModifiers::NONE);
        assert_eq!(answer_key(&y, true), Some('y'));
        assert_eq!(
            answer_key(&y, false),
            None,
            "typing a prompt is not an answer"
        );
        let ctrl_y = key(KeyCode::Char('y'), KeyModifiers::CONTROL);
        assert_eq!(answer_key(&ctrl_y, true), None);
        assert_eq!(
            answer_key(&key(KeyCode::Enter, KeyModifiers::NONE), true),
            None
        );
    }

    #[test]
    fn keys_map_to_decisions() {
        assert_eq!(decision_for_key('y'), Some(WriteDecision::Allow));
        assert_eq!(decision_for_key('n'), Some(WriteDecision::Decline));
        assert_eq!(decision_for_key('x'), None);
    }

    fn proposal() -> WriteProposal {
        WriteProposal {
            path: "a.txt".to_owned(),
            content: "body".to_owned(),
            ..WriteProposal::default()
        }
    }

    #[test]
    fn a_request_is_abandoned_once_its_call_is_gone() {
        let (reply, answer) = oneshot::channel();
        let request = Request::Write {
            proposal: proposal(),
            reply,
        };
        assert!(!request.is_abandoned());
        drop(answer);
        assert!(request.is_abandoned());
    }

    #[tokio::test]
    async fn dropped_loop_declines_instead_of_hanging() {
        let (tx, rx) = mpsc::unbounded_channel();
        drop(rx);
        let decision = hook(
            std::env::temp_dir().join("loom-approval-test-ws"),
            tx,
            Arc::new(std::sync::atomic::AtomicBool::new(false)),
        )(proposal())
        .await;
        assert_eq!(decision, WriteDecision::Decline);
    }

    #[tokio::test]
    async fn session_grant_skips_the_prompt() {
        let (tx, _rx) = mpsc::unbounded_channel();
        let allow = Arc::new(std::sync::atomic::AtomicBool::new(true));
        let decision = hook(
            std::env::temp_dir().join("loom-approval-test-ws"),
            tx,
            allow,
        )(proposal())
        .await;
        assert_eq!(decision, WriteDecision::Allow);
    }

    #[test]
    fn ask_keys_map_to_decisions() {
        assert_eq!(ask_decision_for_key('y'), Some(true));
        assert_eq!(ask_decision_for_key('n'), Some(false));
        assert_eq!(ask_decision_for_key('a'), None);
    }

    #[tokio::test]
    async fn a_dropped_loop_denies_the_ask_instead_of_hanging() {
        let (tx, rx) = mpsc::unbounded_channel();
        drop(rx);
        let allowed = ask_hook(tx)(AskRequest {
            program: "cargo".to_owned(),
            args: vec!["test".to_owned()],
            sandboxed: true,
            network: false,
        })
        .await;
        assert!(!allowed);
    }

    #[tokio::test]
    async fn an_answered_ask_round_trips_the_operator_decision() {
        let (tx, mut rx) = mpsc::unbounded_channel();
        let resolver = ask_hook(tx);
        let pending = tokio::spawn(async move {
            resolver(AskRequest {
                program: "cargo".to_owned(),
                args: vec!["test".to_owned()],
                sandboxed: true,
                network: false,
            })
            .await
        });
        match rx.recv().await {
            Some(Request::Ask { reply, .. }) => {
                let _ = reply.send(true);
            }
            other => panic!("expected an Ask request, got {other:?}"),
        }
        assert!(pending.await.unwrap());
    }
}
