//! `loom rewind`: fork a stored session at a chosen transcript boundary
//! (`docs/rewind-design.md`, rollout steps 1–2).
//!
//! Rewind never deletes: it copies items `[0, boundary)` into a fresh
//! session id and leaves the original intact — the transcript is
//! append-only and indices are stable for the session's life (ADR-004),
//! so a fork that truncated its source would break both promises. The
//! fork is pure conversation state: task records, todos, and events
//! belong to the run that produced them.
//!
//! Code restore is tiered by what is provable (§4). Tier 1
//! (`--restore-workspace --to-start`) resets the tree to the commit
//! recorded when the run started, which is exact only because the
//! checkpoint was taken on a clean checkout before the task ran. Tier
//! 2 (`--restore-workspace --at IDX`) restores to any boundary from
//! the pre-images tools captured as they wrote — git not required,
//! dirty starts included. Anything neither can prove is refused with
//! its reason (tier 0). Every restore writes a recovery point first and
//! never garbage-collects it (§5); `--recover` lists and applies those
//! points, making the destructive flags reversible. `commands_run`
//! effects are never silently absorbed: they surface and gate the
//! restore behind `--accept-unrestorable`.
//!
//! Without `--at`, the command lists the boundaries where a fork is
//! conversation-valid — before a user message or an assistant turn,
//! never mid-turn — plus the files the dropped region touched, taken
//! from recorded tool effects. With `--at`, it forks and prints the
//! continuation line. Like `loom sessions`, it reads the store
//! directly: no engine open, no provider, no credentials. A session
//! with a live single-writer lease is refused by the store rather than
//! raced.

use std::process::ExitCode;

use anyhow::Context;
use loom_core::kernel::id::SessionId;
use loom_core::kernel::session::Session;
use loom_core::kernel::store::{SessionStore, StartCheckpoint};
use loom_core::kernel::transcript::{Item, ItemIndex};

use crate::args::RewindArgs;
use loom_core::kernel::rewind::{self, RewindBoundary};

/// Lists rewind boundaries for `args.session`, or forks it at `--at`.
pub fn run(args: &RewindArgs) -> anyhow::Result<ExitCode> {
    rewind(args)?;
    Ok(ExitCode::SUCCESS)
}

/// The body of [`run`], shared with `loom chat`'s `/rewind`: returns the
/// fork's new session id when a fork happened (`--at` given), `None`
/// when the call only listed boundaries.
pub(crate) fn rewind(args: &RewindArgs) -> anyhow::Result<Option<SessionId>> {
    let id: SessionId = args.session.parse().with_context(|| {
        format!(
            "parsing SESSION {:?} (expected an id from `loom sessions`)",
            args.session
        )
    })?;
    let store = loom_core::store::SqliteStore::open(loom_core::paths::db_path())
        .context("opening the session store")?;
    let session = store
        .load(&id)
        .context("loading the session")?
        .with_context(|| format!("unknown session {id} (see `loom sessions`)"))?;
    let boundaries = rewind::boundaries(&session);
    let tip = u32::try_from(session.transcript.len()).unwrap_or(u32::MAX);
    let checkpoint = store
        .start_checkpoint(&id)
        .context("reading the start checkpoint")?;

    // Recovery is the inverse of the destructive flags, so it is its
    // own early path (clap already rejects combining them).
    if let Some(recovery) = args.recover.as_deref() {
        recover(&id, recovery, checkpoint.as_ref())?;
        return Ok(None);
    }

    // A boundary restore needs a boundary: catch the flag before the
    // listing path below returns, so --restore-workspace is never
    // accepted and silently ignored.
    if args.restore_workspace && !args.to_start && args.at.is_none() {
        anyhow::bail!(
            "--restore-workspace restores to a boundary: pass --at IDX, or \
             use --to-start for the session-start reset"
        );
    }

    let Some(at) = args.at else {
        print_boundaries(&id, tip, &boundaries, &session, checkpoint.as_ref());
        return Ok(None);
    };

    // A mid-turn cut would strand tool calls without results; the store
    // would accept it, but the conversation would be malformed. Only
    // listed boundaries and the tip are valid.
    if at != tip && !boundaries.iter().any(|row| row.index == at) {
        anyhow::bail!(
            "index {at} is not a rewind boundary (it would cut a turn in \
             half); choose an IDX from: loom rewind {id}"
        );
    }
    // Refusal beats best-effort (invariant 2): every tree claim is
    // checked read-only BEFORE the fork runs, so a refused restore
    // leaves nothing half-done. The workspace comes from the
    // checkpoint, not the cwd — a rewind may run from anywhere.
    let restore = plan_workspace_restore(args, &id, &session, checkpoint.as_ref())?;
    let new_id = SessionId::new();
    store
        .fork(&id, ItemIndex::from(at), &new_id)
        .context("forking the session")?;
    println!(
        "forked {new_id} from {id}: kept [0, {at}), dropped {} item(s)",
        tip - at
    );
    apply_workspace_restore(&restore, at, &id, &store)?;
    println!("resume with: loom run --session {new_id} TASK");
    Ok(Some(new_id))
}

/// `--recover`: list the workspace's recovery points, or put one back.
fn recover(
    id: &SessionId,
    recovery: &str,
    checkpoint: Option<&StartCheckpoint>,
) -> anyhow::Result<()> {
    let checkpoint = checkpoint.with_context(|| {
        format!(
            "--recover refused: session {id} has no start checkpoint, so \
             the workspace it ran in is unknown"
        )
    })?;
    let workspace = &checkpoint.workspace;
    if recovery.is_empty() {
        let points = crate::workspace::list_recoveries(workspace)?;
        if points.is_empty() {
            println!("no recovery points for {}", workspace.display());
            return Ok(());
        }
        println!(
            "recovery points for {} (newest first):",
            workspace.display()
        );
        for point in &points {
            println!(
                "  {:<16} {}  {}",
                point.id,
                point.when,
                point.commit.get(..8).unwrap_or(&point.commit)
            );
        }
        println!("restore one with: loom rewind {id} --recover ID");
        return Ok(());
    }
    let plan = crate::workspace::plan_recovery(workspace, recovery)?;
    let saved = crate::workspace::apply_recovery(&plan)?;
    println!(
        "recovered {} to {} (previous state saved as {})",
        plan.workspace.display(),
        plan.point.id,
        saved.id
    );
    Ok(())
}

/// Read-only pre-flight for `--restore-workspace`: resolves which tier
/// of restore the flags select and verifies every tree claim before the
/// fork runs, so a refusal here leaves nothing half-done.
fn plan_workspace_restore(
    args: &RewindArgs,
    id: &SessionId,
    session: &Session,
    checkpoint: Option<&StartCheckpoint>,
) -> anyhow::Result<Restore> {
    if !args.restore_workspace {
        return Ok(Restore::None);
    }
    if args.to_start {
        let checkpoint = checkpoint.with_context(|| {
            format!(
                "--restore-workspace refused: session {id} has no start \
                 checkpoint (it predates the feature or was run with \
                 --no-save); the conversation fork alone is available"
            )
        })?;
        Ok(Restore::Start(crate::workspace::plan_restore(checkpoint)?))
    } else {
        // Tier 2: restore to the fork boundary itself. Only the
        // checkpoint's workspace location is needed — the claims
        // come from recorded effects, so a dirty or non-git
        // workspace restores exactly like a clean one.
        let at = args.at.with_context(|| {
            "--restore-workspace restores to a boundary: pass --at IDX \
             from this listing (or --to-start for the session-start \
             reset)"
        })?;
        let checkpoint = checkpoint.with_context(|| {
            format!(
                "--restore-workspace refused: session {id} has no start \
                 checkpoint (it predates the feature or was run with \
                 --no-save), so the workspace it ran in is unknown; the \
                 conversation fork alone is available"
            )
        })?;
        let plan = crate::workspace::plan_boundary_restore(session, at, &checkpoint.workspace)?;
        // Commands are effects Loom cannot undo; they gate rather
        // than silently absorb (invariant 6).
        if !plan.commands.is_empty() && !args.accept_unrestorable {
            anyhow::bail!(
                "the dropped region ran {} command(s) Loom cannot undo \
                 ({}); pass --accept-unrestorable to restore the provable \
                 file changes anyway",
                plan.commands.len(),
                summarize_commands(&plan.commands)
            );
        }
        Ok(Restore::Boundary(plan))
    }
}

/// Applies the selected restore after a successful fork and prints what
/// the user keeps: nothing, the start reset, or the boundary pre-images.
fn apply_workspace_restore(
    restore: &Restore,
    at: u32,
    session: &SessionId,
    store: &loom_core::store::SqliteStore,
) -> anyhow::Result<()> {
    match restore {
        Restore::None => {}
        Restore::Start(plan) => {
            let saved = crate::workspace::apply_restore(plan)?;
            println!(
                "restored workspace {} to start {} (previous state saved as {}; \
                 recover with: loom rewind {session} --recover {})",
                plan.workspace.display(),
                plan.head.get(..8).unwrap_or(&plan.head),
                saved.id,
                saved.id
            );
        }
        Restore::Boundary(plan) => {
            let snapshot = crate::workspace::apply_boundary_restore(plan, store)?;
            let restored = plan
                .entries
                .iter()
                .filter(|entry| entry.content.is_some())
                .count();
            let deleted = plan.entries.len() - restored;
            println!(
                "restored workspace {} to boundary {at}: {restored} file(s) \
                 rewritten, {deleted} deleted (recovery snapshot: {})",
                plan.workspace.display(),
                snapshot.display()
            );
            if !plan.commands.is_empty() {
                // Accepted, not absorbed: the user sees what stays.
                println!(
                    "accepted as unrestorable: {}",
                    summarize_commands(&plan.commands)
                );
            }
        }
    }
    Ok(())
}

/// A workspace restore this rewind will apply after the fork.
enum Restore {
    None,
    /// Tier 1: git reset to the session's start commit.
    Start(crate::workspace::RestorePlan),
    /// Tier 2: per-path pre-images at the fork boundary.
    Boundary(crate::workspace::BoundaryRestorePlan),
}

/// Up to three commands, `program args` joined, for refusal and
/// acceptance lines. Bounded like `files_dropped` keeps its column.
fn summarize_commands(commands: &[loom_core::kernel::tool::CommandEffect]) -> String {
    fn render(command: &loom_core::kernel::tool::CommandEffect) -> String {
        if command.args.is_empty() {
            command.program.clone()
        } else {
            format!("{} {}", command.program, command.args.join(" "))
        }
    }
    match commands.len() {
        0 => "none".to_owned(),
        n if n <= 3 => {
            let parts: Vec<String> = commands.iter().map(render).collect();
            parts.join("; ")
        }
        n => {
            let parts: Vec<String> = commands.iter().take(3).map(render).collect();
            format!("{} (+{} more)", parts.join("; "), n - 3)
        }
    }
}

// Walks the transcript, collecting the indices a fork may cut at:
// every user message (drop that attempt entirely) and every assistant
// turn (drop from that turn on). Tool results never start a boundary.
// Shared with the TUI and `loom chat` via
// `loom_core::kernel::rewind::boundaries`.

/// The distinct files the items from `from` to the tip touched, from
/// recorded effects only — never inferred (ADR-012).
fn files_dropped(session: &Session, from: u32) -> String {
    let mut files: Vec<&str> = Vec::new();
    for item in &session.transcript[from as usize..] {
        if let Item::ToolResult(result) = item {
            for path in result
                .effects
                .files_written
                .iter()
                .chain(&result.effects.files_deleted)
            {
                if !files.contains(&path.as_str()) {
                    files.push(path);
                }
            }
        }
    }
    match files.len() {
        0 => "none".to_owned(),
        n if n <= 3 => files.join(", "),
        n => format!("{} (+{} more)", files[..3].join(", "), n - 3),
    }
}

fn print_boundaries(
    id: &SessionId,
    tip: u32,
    rows: &[RewindBoundary],
    session: &Session,
    checkpoint: Option<&StartCheckpoint>,
) {
    println!("session {id}: {tip} item(s)");
    // The restore line says what is provable for THIS session's tree,
    // so the user picks a boundary knowing what --restore-workspace
    // can and cannot do (tier 0 names the reason).
    let restore = match checkpoint {
        None => "unavailable: no start checkpoint recorded".to_owned(),
        Some(checkpoint) => match &checkpoint.head {
            Some(head) => format!(
                "to-start {} ({}); to a boundary: --at IDX (pre-images)",
                head.get(..8).unwrap_or(head),
                checkpoint.workspace.display()
            ),
            None => format!(
                "to-start unavailable ({}); to a boundary: --at IDX \
                 (pre-images, git not required)",
                checkpoint.reason.as_deref().unwrap_or("no checkpoint head")
            ),
        },
    };
    println!("workspace restore: {restore}");
    println!(
        "{:<5} {:<7} {:<34} {:>5}  {:<8}  FILES DROPPED",
        "IDX", "KIND", "HEAD", "DROPS", "RESTORE"
    );
    for row in rows {
        println!(
            "{:<5} {:<7} {:<34} {:>5}  {:<8}  {}",
            row.index,
            row.kind,
            row.head,
            tip - row.index,
            restore_note(session, row.index),
            files_dropped(session, row.index),
        );
    }
    println!(
        "{:<5} {:<7} {:<34} {:>5}  {:<8}",
        tip, "tip", "(fork without dropping)", 0, "-"
    );
    println!("fork with: loom rewind {id} --at <IDX>");
    println!("fork + restore the tree: add --restore-workspace");
}

/// The RESTORE column: what a tier-2 restore of this boundary can
/// prove from effects alone. `yes` means every first-touched path has
/// a pre-image; commands are unrestorable and gate the restore (they
/// name themselves when present, and `--accept-unrestorable` is the
/// escape hatch).
fn restore_note(session: &Session, from: u32) -> String {
    let summary = crate::workspace::boundary_restore_summary(session, from);
    if summary.commands > 0 {
        return format!("cmds({})", summary.commands);
    }
    if summary.provable {
        "yes".to_owned()
    } else {
        "no".to_owned()
    }
}
