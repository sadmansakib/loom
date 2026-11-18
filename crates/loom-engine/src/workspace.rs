//! Tier-1 rewind: the session-start checkpoint snapshot and the
//! `git reset` restore to it (`docs/rewind-design.md` §4).
//!
//! Moved out of the CLI so every frontend (`loom run`, `loom chat`, the
//! TUI) records the same checkpoint and can apply it; git calls go
//! through [`crate::hostgit`]'s hardening. Tier 2 (per-boundary
//! pre-images) lives in `loom_kernel::workspace`.

use std::path::{Path, PathBuf};

use loom_kernel::store::StartCheckpoint;

use crate::hostgit;

/// Why a tier-1 restore was refused or failed.
#[non_exhaustive]
#[derive(Debug, thiserror::Error)]
pub enum StartRestoreError {
    /// The checkpoint recorded no restore point; the payload is the
    /// reason recorded at session start.
    #[error("no provable workspace state to restore: {0}")]
    NoRestorePoint(String),
    /// The recorded workspace no longer exists.
    #[error("recorded workspace {} no longer exists", .path.display())]
    WorkspaceGone {
        /// The recorded path.
        path: PathBuf,
    },
    /// The recorded workspace is no longer a git work tree.
    #[error("recorded workspace {} is no longer a git work tree", .path.display())]
    NotAWorkTree {
        /// The recorded path.
        path: PathBuf,
    },
    /// The recorded commit is no longer present locally; reset cannot
    /// invent objects.
    #[error(
        "start commit {head} is not available in {} ({reason}); it may \
         have been garbage-collected",
        .workspace.display()
    )]
    CommitUnavailable {
        /// The recorded commit.
        head: String,
        /// The recorded workspace.
        workspace: PathBuf,
        /// Git's own explanation.
        reason: String,
    },
    /// A git step failed; the message says which, and whether the
    /// recovery snapshot exists.
    #[error("{0}")]
    Git(String),
    /// A filesystem step failed.
    #[error("{context}: {source}")]
    Io {
        /// What was being attempted.
        context: String,
        /// The underlying failure.
        #[source]
        source: std::io::Error,
    },
}

/// The result of planning or applying a tier-1 restore.
pub type StartRestoreResult<T> = Result<T, StartRestoreError>;

/// Runs one hardened git command in `root`; returns trimmed stdout.
fn run_git(root: &Path, args: &[&str]) -> Result<String, String> {
    let output = std::process::Command::new("git")
        .args(hostgit::CONFIG_ARGS)
        .args(hostgit::neutralize_filters(root))
        .env(hostgit::ENV_NOSYSTEM.0, hostgit::ENV_NOSYSTEM.1)
        .arg("-C")
        .arg(root)
        .args(args)
        .output()
        .map_err(|error| format!("running git: {error}"))?;
    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        Err(if stderr.is_empty() {
            format!("git {} failed", args.first().copied().unwrap_or_default())
        } else {
            stderr
        })
    }
}

/// Captures the workspace state for a session-start checkpoint.
///
/// Clean checkout → `head` set, the exact tier-1 restore point. Dirty
/// or non-git → `head` absent with the reason; git itself being broken
/// or missing also degrades to a reason (the run proceeds, a later
/// restore refuses honestly).
#[must_use]
pub fn snapshot_start(workspace: &Path) -> StartCheckpoint {
    let canonical = std::fs::canonicalize(workspace).unwrap_or_else(|_| workspace.to_owned());
    let inside = run_git(&canonical, &["rev-parse", "--is-inside-work-tree"]);
    let inside = matches!(inside.as_deref(), Ok("true"));
    if !inside {
        return StartCheckpoint {
            workspace: canonical,
            head: None,
            reason: Some("workspace is not a git repository".to_owned()),
        };
    }
    let head = match run_git(&canonical, &["rev-parse", "--verify", "HEAD"]) {
        Ok(head) if !head.is_empty() => head,
        Ok(_) => {
            return StartCheckpoint {
                workspace: canonical,
                head: None,
                reason: Some("git repository has no commits".to_owned()),
            };
        }
        Err(error) => {
            return StartCheckpoint {
                workspace: canonical,
                head: None,
                reason: Some(format!("reading git HEAD failed: {error}")),
            };
        }
    };
    match run_git(&canonical, &["status", "--porcelain"]) {
        Ok(status) if status.is_empty() => StartCheckpoint {
            workspace: canonical,
            head: Some(head),
            reason: None,
        },
        // One line per change; the count keeps the refusal concrete
        // without dumping paths into a meta row.
        Ok(status) => StartCheckpoint {
            workspace: canonical,
            head: None,
            reason: Some(format!(
                "workspace was dirty at session start ({} changed path{})",
                status.lines().count(),
                if status.lines().count() == 1 { "" } else { "s" }
            )),
        },
        Err(error) => StartCheckpoint {
            workspace: canonical,
            head: None,
            reason: Some(format!("reading git status failed: {error}")),
        },
    }
}

/// A restore that passed every provability check.
#[derive(Debug, Clone)]
pub struct RestorePlan {
    /// The recorded workspace (from the checkpoint, not the caller's
    /// cwd — a rewind may run from anywhere).
    pub workspace: PathBuf,
    /// The commit `git reset --hard` will target.
    pub head: String,
}

/// Checks everything a tier-1 restore claims before touching anything
/// (invariant 2: refusal beats best-effort).
///
/// Refuses, with the checkpoint's own reason, when no restore point was
/// ever provable. Refuses when the recorded workspace no longer exists,
/// is no longer a git work tree, or the recorded commit is no longer
/// present locally (reset cannot invent objects).
///
/// # Errors
///
/// Returns [`StartRestoreError`] naming the first claim that failed.
pub fn plan_restore(checkpoint: &StartCheckpoint) -> StartRestoreResult<RestorePlan> {
    let Some(head) = checkpoint.head.clone() else {
        return Err(StartRestoreError::NoRestorePoint(
            checkpoint
                .reason
                .as_deref()
                .unwrap_or("no start checkpoint head")
                .to_owned(),
        ));
    };
    if !checkpoint.workspace.is_dir() {
        return Err(StartRestoreError::WorkspaceGone {
            path: checkpoint.workspace.clone(),
        });
    }
    if !matches!(
        run_git(
            &checkpoint.workspace,
            &["rev-parse", "--is-inside-work-tree"]
        )
        .as_deref(),
        Ok("true")
    ) {
        return Err(StartRestoreError::NotAWorkTree {
            path: checkpoint.workspace.clone(),
        });
    }
    if let Err(reason) = run_git(
        &checkpoint.workspace,
        &["cat-file", "-e", &format!("{head}^{{commit}}")],
    ) {
        return Err(StartRestoreError::CommitUnavailable {
            head,
            workspace: checkpoint.workspace.clone(),
            reason,
        });
    }
    Ok(RestorePlan {
        workspace: checkpoint.workspace.clone(),
        head,
    })
}

/// Writes the pre-restore recovery snapshot and applies the plan:
/// `git reset --hard <head>` + `git clean -fd`, excluding `.loom` so
/// the snapshot itself survives the clean.
///
/// The snapshot stages everything (`git add -A`) and writes `git diff
/// --cached` to `<workspace>/.loom/rewind/<millis>.patch` — the full
/// content of what the restore is about to discard, kept indefinitely
/// (never garbage-collected with run artifacts). Returns its path.
///
/// # Errors
///
/// Returns [`StartRestoreError`] when the snapshot cannot be written
/// (the index is restored first, so a refusal leaves nothing half-done)
/// or a git step fails; failures after the snapshot name its path so the
/// discarded content stays recoverable.
pub fn apply_restore(plan: &RestorePlan) -> StartRestoreResult<PathBuf> {
    let timestamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or_default(|since| since.as_millis());
    let rewind_dir = plan.workspace.join(".loom").join("rewind");
    std::fs::create_dir_all(&rewind_dir).map_err(|source| StartRestoreError::Io {
        context: format!("creating {}", rewind_dir.display()),
        source,
    })?;
    // Review item 2.8: recovery snapshots are machine-local state; a
    // blanket `git add -A` (by the model or the operator) must not
    // commit them. Local excludes only — the tracked .gitignore is
    // never touched.
    crate::worktrees::exclude_state_from_git(&plan.workspace, &[".loom/rewind/"]);
    let patch = rewind_dir.join(format!("{timestamp}.patch"));

    run_git(&plan.workspace, &["add", "-A"]).map_err(|error| {
        StartRestoreError::Git(format!("staging for the recovery snapshot: {error}"))
    })?;
    let diff = match run_git(
        &plan.workspace,
        // `--no-ext-diff --no-textconv`: the cached diff feeds the
        // rewind snapshot, and both flags can name repo-config
        // *programs* (`diff.<driver>.command`) — the one diff site
        // must not become a config-driven exec (see `hostgit`).
        &["diff", "--cached", "--no-ext-diff", "--no-textconv"],
    ) {
        Ok(diff) => diff,
        // Staging happened; undo it so a failed snapshot leaves the
        // index as it was (reset --hard would rewrite it anyway, but a
        // refusal should not leave side effects).
        Err(error) => {
            let _ = run_git(&plan.workspace, &["reset"]);
            return Err(StartRestoreError::Git(format!(
                "capturing the recovery snapshot: {error}"
            )));
        }
    };
    std::fs::write(&patch, &diff).map_err(|source| StartRestoreError::Io {
        context: format!("writing {}", patch.display()),
        source,
    })?;

    if let Err(error) = run_git(&plan.workspace, &["reset", "--hard", &plan.head]) {
        let _ = run_git(&plan.workspace, &["reset"]);
        return Err(StartRestoreError::Git(format!(
            "resetting {} to {} failed after the recovery snapshot at {} \
             was written: {error}",
            plan.workspace.display(),
            plan.head,
            patch.display()
        )));
    }
    if let Err(error) = run_git(&plan.workspace, &["clean", "-fd", "-e", ".loom"]) {
        return Err(StartRestoreError::Git(format!(
            "tree was reset to {} but cleaning untracked files failed: {error} \
             (recovery snapshot at {})",
            plan.head,
            patch.display()
        )));
    }
    Ok(patch)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A committed git repo in a temp dir with one tracked file, plus
    /// its HEAD sha.
    fn temp_repo(contents: &str) -> (tempfile::TempDir, String) {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path();
        std::fs::write(root.join("file.txt"), contents).expect("write");
        for args in [
            vec!["init".to_owned()],
            vec![
                "config".to_owned(),
                "user.email".to_owned(),
                "t@loom.test".to_owned(),
            ],
            vec![
                "config".to_owned(),
                "user.name".to_owned(),
                "loom test".to_owned(),
            ],
            vec!["add".to_owned(), "-A".to_owned()],
            vec!["commit".to_owned(), "-m".to_owned(), "base".to_owned()],
        ] {
            let refs: Vec<&str> = args.iter().map(String::as_str).collect();
            run_git(root, &refs).unwrap_or_else(|error| panic!("{}: {error}", args[0]));
        }
        let head = run_git(root, &["rev-parse", "HEAD"]).expect("head");
        (dir, head)
    }

    #[test]
    fn snapshot_start_captures_head_on_a_clean_checkout() {
        let (dir, head) = temp_repo("base\n");
        let checkpoint = snapshot_start(dir.path());
        assert_eq!(checkpoint.head.as_deref(), Some(head.as_str()));
        assert_eq!(checkpoint.reason, None);
        // Canonicalized: the checkpoint is a restore target, so it must
        // survive the caller passing a symlinked path (macOS /var).
        assert_eq!(
            checkpoint.workspace,
            std::fs::canonicalize(dir.path()).expect("canonicalize")
        );
    }

    #[test]
    fn snapshot_start_refuses_a_dirty_start_with_the_change_count() {
        let (dir, _head) = temp_repo("base\n");
        std::fs::write(dir.path().join("file.txt"), "dirty\n").expect("write");
        std::fs::write(dir.path().join("new.txt"), "untracked\n").expect("write");
        let checkpoint = snapshot_start(dir.path());
        assert_eq!(checkpoint.head, None);
        let reason = checkpoint.reason.expect("reason");
        assert!(reason.contains("dirty"), "reason said: {reason}");
        assert!(reason.contains("2 changed paths"), "reason said: {reason}");
    }

    #[test]
    fn snapshot_start_refuses_a_workspace_without_git() {
        let dir = tempfile::tempdir().expect("tempdir");
        let checkpoint = snapshot_start(dir.path());
        assert_eq!(checkpoint.head, None);
        assert!(
            checkpoint
                .reason
                .as_deref()
                .is_some_and(|reason| reason.contains("not a git repository")),
            "reason said: {:?}",
            checkpoint.reason
        );
    }

    #[test]
    fn plan_restore_refuses_everything_it_cannot_prove() {
        let (dir, head) = temp_repo("base\n");

        let dirty = StartCheckpoint {
            workspace: dir.path().to_owned(),
            head: None,
            reason: Some("workspace was dirty at session start (3 changed paths)".to_owned()),
        };
        let error = plan_restore(&dirty).expect_err("dirty checkpoint");
        assert!(
            error.to_string().contains("3 changed paths"),
            "error said: {error}"
        );

        let gone = StartCheckpoint {
            workspace: dir.path().join("gone"),
            head: Some(head),
            reason: None,
        };
        assert!(plan_restore(&gone).is_err(), "missing workspace");

        let missing_commit = StartCheckpoint {
            workspace: dir.path().to_owned(),
            head: Some("0".repeat(40)),
            reason: None,
        };
        let error = plan_restore(&missing_commit).expect_err("bogus commit");
        assert!(
            error.to_string().contains("not available"),
            "error said: {error}"
        );
    }

    #[test]
    fn apply_restore_resets_the_tree_and_keeps_a_recovery_snapshot() {
        let (dir, head) = temp_repo("base\n");
        std::fs::write(dir.path().join("file.txt"), "changed\n").expect("write");
        std::fs::write(dir.path().join("untracked.txt"), "throwaway\n").expect("write");

        let plan = plan_restore(&StartCheckpoint {
            workspace: dir.path().to_owned(),
            head: Some(head.clone()),
            reason: None,
        })
        .expect("plan");
        let patch = apply_restore(&plan).expect("restore");

        assert!(patch.is_file(), "snapshot at {}", patch.display());
        let snapshot = std::fs::read_to_string(&patch).expect("read snapshot");
        assert!(
            snapshot.contains("changed") && snapshot.contains("throwaway"),
            "snapshot should hold the discarded content"
        );
        assert_eq!(
            std::fs::read_to_string(dir.path().join("file.txt")).expect("read"),
            "base\n"
        );
        assert!(!dir.path().join("untracked.txt").exists());
        // The snapshot dir itself survives the clean (-e .loom).
        assert!(patch.exists());
        assert_eq!(
            run_git(dir.path(), &["rev-parse", "HEAD"]).expect("head"),
            head
        );
    }
}
