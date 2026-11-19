//! Evidence-first loop support: harness-invoked repository checks.
//!
//! The loop never runs a process itself (ADR-001). It asks an injected
//! [`DiagnosticsSource`] for the workspace's current check result — a
//! compile or test run the engine implements over its own tools — and
//! pushes the answer into the transcript as a loop nudge. Off by default:
//! [`NoDiagnostics`] returns no evidence, so the frozen baseline is
//! byte-identical.

use std::path::Path;

use futures::future::BoxFuture;
use tokio_util::sync::CancellationToken;

/// Upper bound on harness checks per task (baseline included). A model
/// that edits forever still hears the evidence a bounded number of
/// times instead of turning every turn into a suite run.
pub const AUTO_CHECK_CAP: u32 = 3;

/// Turns between harness checks: the workspace needs time to settle
/// after an edit, and a check per turn would cost more than it teaches.
pub const AUTO_CHECK_COOLDOWN_TURNS: u32 = 2;

/// One deterministic check result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diagnostic {
    /// Whether the check passed.
    pub passed: bool,
    /// The tool-rendered output (command, diagnostics, tail).
    pub summary: String,
}

/// A source of repository checks the loop can invoke without a model call.
pub trait DiagnosticsSource: Send + Sync {
    /// Runs the check for `anchors` — workspace-relative files the
    /// evidence should target (task-relevant files at the baseline,
    /// files changed so far after edits). Implementations resolve them
    /// to the package roots worth checking; empty anchors mean the
    /// whole workspace. `None` = no evidence (no supported ecosystem, a
    /// policy refusal, or an execution failure).
    fn check<'a>(
        &'a self,
        workspace: &'a Path,
        anchors: &'a [String],
        cancellation: &'a CancellationToken,
    ) -> BoxFuture<'a, Option<Diagnostic>>;
}

/// A [`DiagnosticsSource`] that observes nothing — the default.
#[derive(Debug, Default, Clone, Copy)]
pub struct NoDiagnostics;

impl DiagnosticsSource for NoDiagnostics {
    fn check<'a>(
        &'a self,
        _workspace: &'a Path,
        _anchors: &'a [String],
        _cancellation: &'a CancellationToken,
    ) -> BoxFuture<'a, Option<Diagnostic>> {
        Box::pin(async { None })
    }
}

/// Whether the loop should run a harness check before the next turn.
///
/// Evidence is worth fetching only when this turn changed files, nothing
/// green covers them, the per-task cap is not spent, and the cooldown
/// since the last check has elapsed.
#[must_use]
pub fn auto_check_due(
    turn: u32,
    mutated: bool,
    verified: bool,
    checks: u32,
    last_check_turn: u32,
) -> bool {
    mutated
        && !verified
        && checks < AUTO_CHECK_CAP
        && turn >= last_check_turn.saturating_add(AUTO_CHECK_COOLDOWN_TURNS)
}

/// Renders one check result for the transcript.
#[must_use]
pub fn evidence_message(when: &str, diagnostic: &Diagnostic, changed: &[String]) -> String {
    let status = if diagnostic.passed {
        "PASSED"
    } else {
        "FAILED"
    };
    let mut text = format!(
        "Harness check {when}: {status}.\n\
         This is deterministic evidence from the repository, not a suggestion:\n{}",
        diagnostic.summary
    );
    if !changed.is_empty() {
        text.push_str("\nFiles changed so far: ");
        text.push_str(&changed.join(", "));
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn check_is_due_only_after_a_mutation_with_cooldown_and_cap() {
        // Turn 1 is inside the cooldown after the pre-turn baseline.
        assert!(!auto_check_due(1, true, false, 0, 0));
        assert!(!auto_check_due(1, false, false, 0, 0));
        assert!(auto_check_due(2, true, false, 0, 0));
        assert!(!auto_check_due(2, true, true, 0, 0));
        assert!(!auto_check_due(2, true, false, AUTO_CHECK_CAP, 0));
        assert!(!auto_check_due(3, true, false, 1, 2));
        assert!(auto_check_due(4, true, false, 1, 2));
    }

    #[test]
    fn evidence_message_names_status_and_changed_files() {
        let diagnostic = Diagnostic {
            passed: false,
            summary: "error[E0308]: mismatched types".to_owned(),
        };
        let text = evidence_message(
            "after turn 2's edits",
            &diagnostic,
            &["src/a.rs".to_owned()],
        );
        assert!(text.contains("FAILED"));
        assert!(text.contains("error[E0308]"));
        assert!(text.contains("src/a.rs"));
        assert!(!evidence_message("before any edit", &diagnostic, &[]).contains("Files changed"));
    }
}
