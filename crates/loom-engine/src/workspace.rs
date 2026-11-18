//! Tier-1 rewind: the session-start checkpoint snapshot and the
//! `git reset` restore to it (`docs/rewind-design.md` §4), plus the
//! recovery points that make every restore undoable.
//!
//! Moved out of the CLI so every frontend (`loom run`, `loom chat`, the
//! TUI) records the same checkpoint and can apply it; git calls go
//! through [`crate::hostgit`]'s hardening. Tier 2 (per-boundary
//! pre-images) lives in `loom_kernel::workspace`.

use std::path::{Path, PathBuf};

use loom_kernel::store::StartCheckpoint;

use crate::hostgit;

/// Private ref namespace holding one commit per recovery point.
const RECOVERY_PREFIX: &str = "refs/loom/recovery/";

/// Identity for loom's own snapshot commits: never depend on the
/// user's `user.*` config (it may be unset) and never sign.
const RECOVERY_IDENTITY: [&str; 6] = [
    "-c",
    "user.name=Loom",
    "-c",
    "user.email=loom@loom.invalid",
    "-c",
    "commit.gpgsign=false",
];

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
    /// A git step failed; the message says which, and names the
    /// recovery point that holds what the step was about to discard.
    #[error("{0}")]
    Git(String),
    /// The requested recovery point does not exist in this workspace.
    #[error("no recovery point {id:?} in this workspace (list them with --recover)")]
    RecoveryUnknown {
        /// The id the caller asked for.
        id: String,
    },
    /// The requested id matches more than one recovery point.
    #[error("recovery id {id:?} is ambiguous; pass more of the timestamp")]
    RecoveryAmbiguous {
        /// The id the caller asked for.
        id: String,
    },
}

/// The result of planning or applying a tier-1 restore or recovery.
pub type StartRestoreResult<T> = Result<T, StartRestoreError>;

/// Runs one hardened git command in `root`; returns trimmed stdout.
fn run_git(root: &Path, args: &[&str]) -> Result<String, String> {
    run_git_at(root, &[], &[], args)
}

/// [`run_git`] with extra `-c` config and environment entries, so the
/// recovery snapshot can use a detached index and a fixed identity.
fn run_git_at(
    root: &Path,
    config: &[&str],
    env: &[(&str, &str)],
    args: &[&str],
) -> Result<String, String> {
    let mut command = std::process::Command::new("git");
    command
        .args(hostgit::CONFIG_ARGS)
        .args(config)
        .args(hostgit::neutralize_filters(root))
        .env(hostgit::ENV_NOSYSTEM.0, hostgit::ENV_NOSYSTEM.1);
    for (key, value) in env {
        command.env(key, value);
    }
    let output = command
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

/// Refuses a workspace that is not a git work tree, with the same
/// refusal the restore paths use.
fn ensure_work_tree(workspace: &Path) -> StartRestoreResult<()> {
    if !workspace.is_dir() {
        return Err(StartRestoreError::WorkspaceGone {
            path: workspace.to_owned(),
        });
    }
    if !matches!(
        run_git(workspace, &["rev-parse", "--is-inside-work-tree"]).as_deref(),
        Ok("true")
    ) {
        return Err(StartRestoreError::NotAWorkTree {
            path: workspace.to_owned(),
        });
    }
    Ok(())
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
    ensure_work_tree(&checkpoint.workspace)?;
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

/// A workspace state captured before a destructive restore.
#[derive(Debug, Clone)]
pub struct RecoveryPoint {
    /// The short id users pass to `--recover`: the final ref segment
    /// of `refs/loom/recovery/<id>`.
    pub id: String,
    /// The commit the ref resolves to (a full tree, not a text diff).
    pub commit: String,
    /// Committer date, ISO-8601, for listings.
    pub when: String,
}

/// Snapshots the work tree into a commit on a private ref, without
/// touching the user's index.
///
/// The snapshot is a real tree object, so binaries, file modes, and
/// symlinks survive exactly — a text patch cannot represent them. The
/// index is a detached temporary file (`GIT_INDEX_FILE`), so staging
/// for the snapshot never stages the user's own work; a failure leaves
/// their index exactly as it was.
///
/// # Errors
///
/// Returns [`StartRestoreError`] when the workspace is not a git work
/// tree with a commit, or a git step fails. Every failure happens
/// before the ref is written, so a partial snapshot is never listed.
pub fn capture_recovery(workspace: &Path) -> StartRestoreResult<RecoveryPoint> {
    let canonical = std::fs::canonicalize(workspace).unwrap_or_else(|_| workspace.to_owned());
    ensure_work_tree(&canonical)?;
    // Machine-local snapshot data must not ride into the snapshot (or a
    // later operator commit): the same local-only exclude the restore
    // path always wrote.
    crate::worktrees::exclude_state_from_git(&canonical, &[".loom/rewind/"]);
    let head = run_git(&canonical, &["rev-parse", "--verify", "HEAD"])
        .map_err(|error| StartRestoreError::Git(format!("reading HEAD: {error}")))?;

    let timestamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or_default(|since| since.as_millis());
    let index = std::env::temp_dir().join(format!(
        "loom-recovery-{}-{timestamp}.index",
        std::process::id()
    ));
    let index_path = index.to_string_lossy().into_owned();
    let env = [("GIT_INDEX_FILE", index_path.as_str())];
    let tree = (|| {
        run_git_at(&canonical, &[], &env, &["read-tree", "HEAD"])?;
        run_git_at(&canonical, &[], &env, &["add", "-A"])?;
        run_git_at(&canonical, &[], &env, &["write-tree"])
    })();
    let _ = std::fs::remove_file(&index);
    let tree = tree.map_err(|error| {
        StartRestoreError::Git(format!("staging for the recovery point: {error}"))
    })?;

    let commit = run_git_at(
        &canonical,
        &RECOVERY_IDENTITY,
        &[],
        &[
            "commit-tree",
            &tree,
            "-p",
            &head,
            "-m",
            "loom recovery point",
        ],
    )
    .map_err(|error| StartRestoreError::Git(format!("writing the recovery commit: {error}")))?;

    // Ids are unix milliseconds, so listings and typing stay short; a
    // second capture in the same millisecond gets a suffix.
    let mut id = timestamp.to_string();
    let mut suffix = 1;
    let reference = loop {
        let candidate = format!("{RECOVERY_PREFIX}{id}");
        if run_git(&canonical, &["show-ref", "--verify", "--quiet", &candidate]).is_err() {
            break candidate;
        }
        suffix += 1;
        id = format!("{timestamp}-{suffix}");
    };
    run_git(&canonical, &["update-ref", &reference, &commit])
        .map_err(|error| StartRestoreError::Git(format!("recording {reference}: {error}")))?;
    let when = run_git(&canonical, &["show", "-s", "--format=%cI", &commit]).unwrap_or_default();
    Ok(RecoveryPoint { id, commit, when })
}

/// Lists the workspace's recovery points, newest first.
///
/// # Errors
///
/// Returns [`StartRestoreError`] when the workspace is not a git work
/// tree or git cannot read the refs.
pub fn list_recoveries(workspace: &Path) -> StartRestoreResult<Vec<RecoveryPoint>> {
    let canonical = std::fs::canonicalize(workspace).unwrap_or_else(|_| workspace.to_owned());
    ensure_work_tree(&canonical)?;
    let output = run_git(
        &canonical,
        &[
            "for-each-ref",
            "--format=%(refname)%09%(objectname)%09%(committerdate:iso-strict)",
            RECOVERY_PREFIX,
        ],
    )
    .map_err(|error| StartRestoreError::Git(format!("listing recovery points: {error}")))?;
    let mut points = Vec::new();
    for line in output.lines() {
        let mut fields = line.splitn(3, '\t');
        let (Some(reference), Some(commit), Some(when)) =
            (fields.next(), fields.next(), fields.next())
        else {
            continue;
        };
        let Some(id) = reference.strip_prefix(RECOVERY_PREFIX) else {
            continue;
        };
        points.push(RecoveryPoint {
            id: id.to_owned(),
            commit: commit.to_owned(),
            when: when.to_owned(),
        });
    }
    // Millisecond ids sort chronologically; same-ms suffixes sort next
    // to their base. Newest first.
    points.sort_by(|a, b| b.id.cmp(&a.id));
    Ok(points)
}

/// A recovery that passed every check, held until the caller applies it.
#[derive(Debug, Clone)]
pub struct RecoveryPlan {
    /// The workspace the point belongs to.
    pub workspace: PathBuf,
    /// The point to restore.
    pub point: RecoveryPoint,
}

/// Resolves `id` (or a unique tail of it) to a recovery point, refusing
/// anything that does not name exactly one (invariant 2).
///
/// # Errors
///
/// Returns [`StartRestoreError::RecoveryUnknown`] or
/// [`StartRestoreError::RecoveryAmbiguous`] when no single point
/// matches, and the usual workspace/work-tree errors otherwise.
pub fn plan_recovery(workspace: &Path, id: &str) -> StartRestoreResult<RecoveryPlan> {
    let canonical = std::fs::canonicalize(workspace).unwrap_or_else(|_| workspace.to_owned());
    ensure_work_tree(&canonical)?;
    let points = list_recoveries(&canonical)?;
    let point = if let Some(point) = points.iter().find(|point| point.id == id) {
        point.clone()
    } else {
        let matches: Vec<&RecoveryPoint> = points
            .iter()
            .filter(|point| !id.is_empty() && point.id.ends_with(id))
            .collect();
        match matches.as_slice() {
            [point] => (*point).clone(),
            [] => return Err(StartRestoreError::RecoveryUnknown { id: id.to_owned() }),
            _ => {
                return Err(StartRestoreError::RecoveryAmbiguous { id: id.to_owned() });
            }
        }
    };
    Ok(RecoveryPlan {
        workspace: canonical,
        point,
    })
}

/// Restores the work tree and index to `plan.point`, leaving HEAD where
/// it is (the recovered state shows as uncommitted changes).
///
/// The current state is captured first (invariant 2), so a recovery is
/// itself undoable. `read-tree --reset -u` — not `reset --hard` —
/// updates the index and work tree without moving the branch.
///
/// # Errors
///
/// Returns [`StartRestoreError`] if the current state cannot be saved
/// (nothing changes then) or the tree update fails; the message names
/// the recovery point holding the pre-recovery state.
pub fn apply_recovery(plan: &RecoveryPlan) -> StartRestoreResult<RecoveryPoint> {
    let saved = capture_recovery(&plan.workspace)?;
    if let Err(error) = run_git(
        &plan.workspace,
        &["read-tree", "--reset", "-u", &plan.point.commit],
    ) {
        return Err(StartRestoreError::Git(format!(
            "restoring {} to recovery point {} failed after the current \
             state was saved as {}: {error}",
            plan.workspace.display(),
            plan.point.id,
            saved.id
        )));
    }
    if let Err(error) = run_git(&plan.workspace, &["clean", "-fd", "-e", ".loom"]) {
        return Err(StartRestoreError::Git(format!(
            "recovery point {} was applied but cleaning untracked files \
             failed: {error} (current state saved as {})",
            plan.point.id, saved.id
        )));
    }
    Ok(saved)
}

/// Captures the pre-restore recovery point and applies the plan:
/// `git reset --hard <head>` + `git clean -fd`, excluding `.loom` so
/// tier-2 snapshots survive the clean.
///
/// Returns the recovery point; it is listed by [`list_recoveries`], so
/// the discarded state can be put back with [`apply_recovery`].
///
/// # Errors
///
/// Returns [`StartRestoreError`] when the recovery point cannot be
/// written (nothing is mutated then) or a git step fails; failures
/// after the snapshot name the point that holds the discarded state.
pub fn apply_restore(plan: &RestorePlan) -> StartRestoreResult<RecoveryPoint> {
    let saved = capture_recovery(&plan.workspace)?;
    if let Err(error) = run_git(&plan.workspace, &["reset", "--hard", &plan.head]) {
        return Err(StartRestoreError::Git(format!(
            "resetting {} to {} failed after the recovery point {} was \
             written: {error}",
            plan.workspace.display(),
            plan.head,
            saved.id
        )));
    }
    if let Err(error) = run_git(&plan.workspace, &["clean", "-fd", "-e", ".loom"]) {
        return Err(StartRestoreError::Git(format!(
            "tree was reset to {} but cleaning untracked files failed: {error} \
             (recovery point: {})",
            plan.head, saved.id
        )));
    }
    Ok(saved)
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
    fn apply_restore_keeps_a_recovery_point_with_binaries() {
        let (dir, head) = temp_repo("base\n");
        let binary = vec![0u8, 1, 2, 0xff];
        std::fs::write(dir.path().join("blob.bin"), &binary).expect("write");
        std::fs::write(dir.path().join("file.txt"), "changed\n").expect("write");
        std::fs::write(dir.path().join("untracked.txt"), "throwaway\n").expect("write");

        let plan = plan_restore(&StartCheckpoint {
            workspace: dir.path().to_owned(),
            head: Some(head.clone()),
            reason: None,
        })
        .expect("plan");
        let saved = apply_restore(&plan).expect("restore");

        // The recovery point is a real tree: the binary is byte-exact,
        // not a "Binary files differ" placeholder. Read it with raw git
        // output because run_git is lossy UTF-8.
        let blob = std::process::Command::new("git")
            .arg("-C")
            .arg(dir.path())
            .args(["cat-file", "blob"])
            .arg(format!("{}:blob.bin", saved.commit))
            .output()
            .expect("cat-file");
        assert!(blob.status.success(), "cat-file failed");
        assert_eq!(blob.stdout, binary);

        assert_eq!(
            std::fs::read_to_string(dir.path().join("file.txt")).expect("read"),
            "base\n"
        );
        assert!(!dir.path().join("blob.bin").exists());
        assert!(!dir.path().join("untracked.txt").exists());
        assert_eq!(
            run_git(dir.path(), &["rev-parse", "HEAD"]).expect("head"),
            head
        );

        // The point is listed and resolves by a unique tail.
        let listed = list_recoveries(dir.path()).expect("list");
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].id, saved.id);
        let tail = &saved.id[saved.id.len() - 6..];
        let plan = plan_recovery(dir.path(), tail).expect("unique tail");
        let previous = apply_recovery(&plan).expect("recover");

        // The discarded tree is back as uncommitted state; HEAD did not
        // move, and the pre-recovery tree is itself saved.
        assert_eq!(
            std::fs::read(dir.path().join("blob.bin")).expect("blob"),
            binary
        );
        assert_eq!(
            std::fs::read_to_string(dir.path().join("file.txt")).expect("read"),
            "changed\n"
        );
        assert_eq!(
            std::fs::read_to_string(dir.path().join("untracked.txt")).expect("read"),
            "throwaway\n"
        );
        assert_eq!(
            run_git(dir.path(), &["rev-parse", "HEAD"]).expect("head"),
            head
        );
        assert_eq!(list_recoveries(dir.path()).expect("list").len(), 2);
        assert_ne!(previous.id, saved.id);
        assert!(plan_recovery(dir.path(), "unknown-id").is_err());
    }
}
