//! Workspace choices for the stall-escalation retry (roadmap item 36):
//! where the fork is cut, which files are put back first, and how the
//! stalled state returns when the retry fails.

use std::path::Path;

use loom_kernel::session::Session;
use loom_kernel::store::{ArtifactStore, StartCheckpoint};
use loom_kernel::transcript::Item;
use loom_kernel::workspace::{
    apply_boundary_restore, boundary_restore_summary, plan_boundary_restore,
};

use super::EscalationWorkspace;
use crate::workspace::{
    RecoveryPlan, apply_recovery, apply_restore, capture_recovery, head_commit, ignored_files,
    plan_restore,
};

/// The state a retry starts from.
pub(super) struct RetryStart {
    /// Transcript items the fork keeps.
    pub(super) boundary: usize,
    /// What was done to the workspace, for the `escalation` notice.
    pub(super) note: String,
    /// The stalled state, to put back if the retry fails. `None` when the
    /// workspace was not touched.
    pub(super) stalled: Option<RecoveryPlan>,
}

impl RetryStart {
    /// Retry on the workspace and transcript exactly as the stall left them.
    pub(super) fn as_is(session: &Session, note: String) -> Self {
        Self {
            boundary: session.transcript.len(),
            note,
            stalled: None,
        }
    }
}

/// Puts the workspace into the state `mode` asks for. `task_start` is the
/// transcript length when the stalled task began.
///
/// Blocking (git and file I/O). An error means the workspace is as the
/// stall left it, unless the message says otherwise.
pub(super) fn prepare(
    mode: EscalationWorkspace,
    session: &Session,
    task_start: usize,
    workspace: &Path,
    checkpoint: Option<&StartCheckpoint>,
    artifacts: &dyn ArtifactStore,
) -> Result<RetryStart, String> {
    match mode {
        EscalationWorkspace::Continue => Ok(RetryStart::as_is(session, String::new())),
        EscalationWorkspace::SessionStart => {
            if task_start != 0 {
                return Err("earlier tasks in this session would lose their work".to_owned());
            }
            let checkpoint = checkpoint.ok_or("no session-start checkpoint was recorded")?;
            let plan = plan_restore(checkpoint).map_err(|error| error.to_string())?;
            if plan.workspace != workspace {
                return Err("the start checkpoint belongs to another workspace".to_owned());
            }
            if head_commit(workspace).map_err(|error| error.to_string())? != plan.head {
                return Err("commits were made since the session started".to_owned());
            }
            restore(session, 0, workspace, "reset to the session start", || {
                apply_restore(&plan)
                    .map(drop)
                    .map_err(|error| error.to_string())
            })
        }
        EscalationWorkspace::BeforeLastEdit => {
            let boundary = last_editing_turn(session, task_start)
                .ok_or("the stalled task changed no files")?;
            let cut = u32::try_from(boundary).map_err(|error| error.to_string())?;
            let plan = plan_boundary_restore(session, cut, workspace)
                .map_err(|error| error.to_string())?;
            let paths: Vec<String> = plan
                .entries
                .iter()
                .map(|entry| entry.path.clone())
                .collect();
            let ignored = ignored_files(workspace, &paths).map_err(|error| error.to_string())?;
            if !ignored.is_empty() {
                return Err(format!(
                    "git ignores {}, so a failed retry could not put it back",
                    ignored.replace('\n', ", ")
                ));
            }
            restore(session, boundary, workspace, "undid the last edit", || {
                apply_boundary_restore(&plan, artifacts)
                    .map(drop)
                    .map_err(|error| error.to_string())
            })
        }
    }
}

/// Saves the stalled state, runs `apply`, and puts the state back if
/// `apply` fails halfway.
fn restore(
    session: &Session,
    boundary: usize,
    workspace: &Path,
    done: &str,
    apply: impl FnOnce() -> Result<(), String>,
) -> Result<RetryStart, String> {
    let point = capture_recovery(workspace).map_err(|error| error.to_string())?;
    let stalled = RecoveryPlan {
        workspace: workspace.to_owned(),
        point,
    };
    if let Err(error) = apply() {
        return Err(match apply_recovery(&stalled) {
            Ok(_) => error,
            Err(undo) => format!(
                "{error}; putting the files back also failed ({undo}), \
                 use recovery point {}",
                stalled.point.id
            ),
        });
    }
    // Commands act outside what a restore can prove, so name them rather
    // than imply a clean slate.
    let commands =
        u32::try_from(boundary).map_or(0, |cut| boundary_restore_summary(session, cut).commands);
    let commands = if commands == 0 {
        String::new()
    } else {
        format!("; {commands} command(s) it ran may have had other effects")
    };
    Ok(RetryStart {
        boundary,
        note: format!(
            " after it {done} (stalled files saved as recovery point {}{commands})",
            stalled.point.id
        ),
        stalled: Some(stalled),
    })
}

/// Index of the assistant message that opened the last turn, at or after
/// `task_start`, whose tools wrote or deleted a file.
fn last_editing_turn(session: &Session, task_start: usize) -> Option<usize> {
    let mut turn = None;
    let mut last = None;
    for (index, item) in session.transcript.iter().enumerate().skip(task_start) {
        if let Item::Assistant(_) = item {
            turn = Some(index);
        } else if let Item::ToolResult(result) = item
            && !(result.effects.files_written.is_empty() && result.effects.files_deleted.is_empty())
        {
            last = turn;
        }
    }
    last
}
