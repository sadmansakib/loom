//! Tier-2 boundary restore from recorded per-turn pre-images.
//!
//! Shared by `loom rewind`, `loom chat`'s `/rewind`, and the TUI; the
//! git-based tier-1 restore lives in `loom_engine::workspace`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::artifact::ArtifactRef;
use crate::session::Session;
use crate::store::{ArtifactStore, StoreError};
use crate::tool::{BeforeImage, CommandEffect};
use crate::transcript::Item;

/// Why a tier-2 boundary restore was refused or failed.
#[non_exhaustive]
#[derive(Debug, thiserror::Error)]
pub enum WorkspaceRestoreError {
    /// The cut point is past the transcript tip.
    #[error("boundary {boundary} is past the session tip {tip}")]
    PastTip {
        /// The requested cut point.
        boundary: u32,
        /// The transcript's item count.
        tip: u32,
    },
    /// The workspace recorded at run start no longer exists.
    #[error("recorded workspace {} no longer exists", .workspace.display())]
    WorkspaceGone {
        /// The recorded path.
        workspace: PathBuf,
    },
    /// An effect recorded an empty path.
    #[error("an effect recorded an empty path")]
    EmptyPath,
    /// An effect recorded an absolute path.
    #[error("an effect recorded an absolute path: {path}")]
    AbsolutePath {
        /// The recorded path.
        path: String,
    },
    /// An effect recorded a path with a `..` segment.
    #[error("an effect recorded a path that escapes the workspace: {path}")]
    EscapesWorkspace {
        /// The recorded path.
        path: String,
    },
    /// A restore target sits inside the recovery-snapshot directory: a
    /// restore must never destroy its own undo data.
    #[error("restoring \"{path}\" would write inside the recovery-snapshot directory")]
    SnapshotDir {
        /// The recorded path.
        path: String,
    },
    /// A target component is a symlink (review S1): a planted link would
    /// carry the restored bytes outside the workspace.
    #[error(
        "\"{path}\" passes through the symlink {target} — refusing to \
         restore through it; delete the link if it is not yours"
    )]
    SymlinkTraversal {
        /// The recorded path.
        path: String,
        /// The link that was found on the way.
        target: String,
    },
    /// The first touch after the boundary recorded no pre-image.
    #[error(
        "no pre-image was captured for \"{path}\" (its first touch after \
         the boundary predates tier-2 capture or ran without an artifact \
         store); restoring it is not provable"
    )]
    NoPreImage {
        /// The recorded path.
        path: String,
    },
    /// The artifact store no longer has the referenced body.
    #[error(
        "the pre-image body for \"{path}\" is missing from the artifact \
         store (collected, or a foreign store); refusing to guess"
    )]
    MissingPreImage {
        /// The recorded path.
        path: String,
    },
    /// The stored body no longer hashes to the recorded reference.
    #[error(
        "the pre-image body for \"{path}\" failed its content check \
         (recorded {recorded}, stored {stored}); refusing to write it"
    )]
    PreImageMismatch {
        /// The recorded path.
        path: String,
        /// The hash the effect recorded.
        recorded: String,
        /// The hash the store returned.
        stored: String,
    },
    /// The path is a directory now but was absent at the boundary.
    #[error(
        "\"{path}\" is a directory now but was absent at the boundary; \
         refusing to remove it (recovery snapshot: {snapshot})"
    )]
    DirectoryAtAbsentPath {
        /// The recorded path.
        path: String,
        /// Where the discarded state was copied.
        snapshot: String,
    },
    /// An artifact-store read failed.
    #[error("reading the pre-image for \"{path}\": {source}")]
    Artifact {
        /// The recorded path.
        path: String,
        /// The store failure.
        #[source]
        source: StoreError,
    },
    /// A filesystem step failed.
    #[error("{context}: {source}")]
    Io {
        /// What was being attempted.
        context: String,
        /// The underlying failure.
        #[source]
        source: std::io::Error,
    },
    /// The snapshot manifest could not be encoded.
    #[error("encoding the snapshot manifest: {0}")]
    Encode(#[source] serde_json::Error),
}

/// The result of planning or applying a boundary restore.
pub type RestoreResult<T> = Result<T, WorkspaceRestoreError>;

/// One path's restore action at a boundary: write the captured
/// pre-image body back, or delete the file because it did not exist
/// there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoundaryEntry {
    /// Workspace-relative, exactly as the recording effect spelled it.
    pub path: String,
    /// The captured pre-image, or `None` when the path did not exist
    /// at the boundary — the restore then deletes it.
    pub content: Option<ArtifactRef>,
}

/// A tier-2 boundary restore that passed every provability check.
///
/// Built read-only from recorded effects; the mutation happens only in
/// [`apply_boundary_restore`], after a recovery snapshot. `commands`
/// carries every command the dropped region ran — effects Loom cannot
/// undo — for the caller to surface and gate on (invariant 6: never
/// silently absorbed).
#[derive(Debug, Clone)]
pub struct BoundaryRestorePlan {
    /// The recorded workspace (from the checkpoint, not the cwd — a
    /// rewind may run from anywhere).
    pub workspace: PathBuf,
    /// One entry per path first touched after the boundary, sorted by
    /// path so output and snapshots are stable.
    pub entries: Vec<BoundaryEntry>,
    /// Commands the dropped region ran; unrestorable by construction.
    pub commands: Vec<CommandEffect>,
}

/// The dropped region's effects reduced to what a boundary restore
/// needs: for each path, the pre-image recorded by its FIRST touch
/// after `boundary` (first-touch-wins), plus every command run.
///
/// Why the first touch is the proof: nothing in `[boundary, i)` touched
/// the path (it is the first touch), so the bytes that tool read off
/// disk are exactly the path's content at the boundary — including
/// content from before the session or from out-of-band edits. A
/// pre-image from a later item would describe a newer state; one from
/// an earlier item, an older one. Only the first touch's image is the
/// boundary's state.
fn dropped_region_effects(
    session: &Session,
    boundary: u32,
) -> (BTreeMap<String, Option<BeforeImage>>, Vec<CommandEffect>) {
    let mut first_touch: BTreeMap<String, Option<BeforeImage>> = BTreeMap::new();
    let mut commands = Vec::new();
    for item in &session.transcript[boundary as usize..] {
        let Item::ToolResult(result) = item else {
            continue;
        };
        commands.extend(result.effects.commands_run.iter().cloned());
        for path in result
            .effects
            .files_written
            .iter()
            .chain(&result.effects.files_deleted)
        {
            if first_touch.contains_key(path) {
                continue;
            }
            let image = result
                .effects
                .before_images
                .iter()
                .find(|image| &image.path == path)
                .cloned();
            first_touch.insert(path.clone(), image);
        }
    }
    (first_touch, commands)
}

/// What the boundary listing shows per row: whether a tier-2 restore of
/// that row is provable, and how many unrestorable commands the dropped
/// region ran. Advisory only; the plan built at fork time is the
/// authority.
pub struct BoundaryRestoreSummary {
    /// Every first-touched path has a recorded pre-image.
    pub provable: bool,
    /// `commands_run` entries in the dropped region; unrestorable.
    pub commands: usize,
}

/// Reduces the dropped region of `session.transcript[from..]` to the
/// advisory summary the listing prints.
pub fn boundary_restore_summary(session: &Session, from: u32) -> BoundaryRestoreSummary {
    let (first_touch, commands) = dropped_region_effects(session, from);
    let provable = first_touch.values().all(std::option::Option::is_some);
    BoundaryRestoreSummary {
        provable,
        commands: commands.len(),
    }
}

/// A path a restore may act on: workspace-relative, no traversal, and
/// outside the recovery-snapshot directory itself.
fn ensure_safe_restore_path(path: &str) -> RestoreResult<()> {
    if path.is_empty() {
        return Err(WorkspaceRestoreError::EmptyPath);
    }
    if path.starts_with('/') {
        return Err(WorkspaceRestoreError::AbsolutePath {
            path: path.to_owned(),
        });
    }
    if path.split('/').any(|segment| segment == "..") {
        return Err(WorkspaceRestoreError::EscapesWorkspace {
            path: path.to_owned(),
        });
    }
    if path == ".loom/rewind" || path.starts_with(".loom/rewind/") {
        return Err(WorkspaceRestoreError::SnapshotDir {
            path: path.to_owned(),
        });
    }
    Ok(())
}

/// A restore must not write *through* a symlink (review S1): a
/// sandboxed model can plant `ln -s ~/.ssh/authorized_keys victim.txt`
/// inside the workspace and let a later rewind "restore" a pre-image
/// straight out of it. Every component of the target — intermediate
/// directories and the final entry alike — must be a real path, not a
/// link. Components below a missing one cannot exist, so the walk
/// stops at the first miss.
fn ensure_no_symlink_traversal(workspace: &Path, relative: &str) -> RestoreResult<()> {
    let mut cursor = workspace.to_path_buf();
    for segment in relative.split('/').filter(|segment| !segment.is_empty()) {
        cursor.push(segment);
        match std::fs::symlink_metadata(&cursor) {
            Ok(meta) if meta.file_type().is_symlink() => {
                return Err(WorkspaceRestoreError::SymlinkTraversal {
                    path: relative.to_owned(),
                    target: cursor.display().to_string(),
                });
            }
            Ok(_) => {}
            Err(_) => break,
        }
    }
    Ok(())
}

/// Writes a restored pre-image through a temp file in the target's
/// own directory, then renames it into place. A rename replaces the
/// target's directory entry itself, so even a link planted in the
/// race window between the traversal check and the write is
/// *replaced*, never followed out of the workspace (review S1).
fn restore_via_rename(target: &Path, bytes: &[u8]) -> std::io::Result<()> {
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let parent = target
        .parent()
        .ok_or_else(|| std::io::Error::other("restore target has no parent directory"))?;
    let temp = parent.join(format!(
        ".loom-restore-{}-{}",
        std::process::id(),
        SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    std::fs::write(&temp, bytes)?;
    match std::fs::rename(&temp, target) {
        Ok(()) => Ok(()),
        Err(error) => {
            let _ = std::fs::remove_file(&temp);
            Err(error)
        }
    }
}

/// Checks everything a tier-2 boundary restore claims, read-only, and
/// returns the plan. Invariant 2 — refusal beats best-effort — wants
/// refusals BEFORE the fork runs, so the caller plans first and applies
/// only after the fork succeeded.
///
/// Refuses when the recorded workspace is gone; when a first-touched
/// path has no pre-image entry (its touch predates tier-2 capture or
/// ran without an artifact store — a missing entry is an honest "not
/// provable", never a guess); when a path would escape the
/// workspace or land inside `.loom/rewind` (a restore must never
/// destroy its own recovery snapshots); and when any component of a
/// target path is a symlink (a planted link would otherwise carry the
/// restored bytes outside the workspace — review S1).
///
/// # Errors
///
/// Returns [`WorkspaceRestoreError`] when the cut point or the
/// workspace is invalid, or when a recorded effect cannot be proven:
/// no pre-image, an escaping path, a symlink on the way, or a target
/// inside the recovery-snapshot directory.
pub fn plan_boundary_restore(
    session: &Session,
    boundary: u32,
    workspace: &Path,
) -> RestoreResult<BoundaryRestorePlan> {
    let tip = u32::try_from(session.transcript.len()).unwrap_or(u32::MAX);
    if boundary > tip {
        return Err(WorkspaceRestoreError::PastTip { boundary, tip });
    }
    if !workspace.is_dir() {
        return Err(WorkspaceRestoreError::WorkspaceGone {
            workspace: workspace.to_owned(),
        });
    }
    let (first_touch, commands) = dropped_region_effects(session, boundary);
    let mut entries = Vec::with_capacity(first_touch.len());
    for (path, image) in &first_touch {
        ensure_safe_restore_path(path)?;
        ensure_no_symlink_traversal(workspace, path)?;
        let Some(image) = image else {
            return Err(WorkspaceRestoreError::NoPreImage { path: path.clone() });
        };
        entries.push(BoundaryEntry {
            path: path.clone(),
            content: image.content.clone(),
        });
    }
    Ok(BoundaryRestorePlan {
        workspace: workspace.to_owned(),
        entries,
        commands,
    })
}

/// Copies each plan path's current bytes (if any) into a timestamped
/// recovery snapshot, plus a manifest naming what existed, so the
/// restore can be undone by hand even though it is itself exact.
fn write_recovery_snapshot(plan: &BoundaryRestorePlan, timestamp: u128) -> RestoreResult<PathBuf> {
    // `.files` directories hold per-file copies; `.patch` files (tier 1)
    // never collide with them.
    let snapshot_dir = plan
        .workspace
        .join(".loom")
        .join("rewind")
        .join(format!("{timestamp}.files"));
    std::fs::create_dir_all(&snapshot_dir).map_err(|source| WorkspaceRestoreError::Io {
        context: format!("creating {}", snapshot_dir.display()),
        source,
    })?;
    let mut manifest: Vec<serde_json::Value> = Vec::new();
    for entry in &plan.entries {
        let target = plan.workspace.join(&entry.path);
        if target.is_file() {
            let copy = snapshot_dir.join(&entry.path);
            if let Some(parent) = copy.parent() {
                std::fs::create_dir_all(parent).map_err(|source| WorkspaceRestoreError::Io {
                    context: format!("creating {}", parent.display()),
                    source,
                })?;
            }
            std::fs::copy(&target, &copy).map_err(|source| WorkspaceRestoreError::Io {
                context: format!("snapshotting {} to {}", target.display(), copy.display()),
                source,
            })?;
            manifest.push(serde_json::json!({
                "path": entry.path,
                "existed": true,
            }));
        } else {
            manifest.push(serde_json::json!({
                "path": entry.path,
                "existed": false,
            }));
        }
    }
    let manifest_value = serde_json::json!({
        "kind": "boundary-restore-snapshot",
        "created_at_unix_ms": timestamp,
        "workspace": plan.workspace,
        "entries": manifest,
    });
    let manifest_bytes =
        serde_json::to_vec_pretty(&manifest_value).map_err(WorkspaceRestoreError::Encode)?;
    std::fs::write(snapshot_dir.join("manifest.json"), manifest_bytes).map_err(|source| {
        WorkspaceRestoreError::Io {
            context: "writing the snapshot manifest".to_owned(),
            source,
        }
    })?;
    Ok(snapshot_dir)
}

/// Applies a tier-2 boundary restore: recovery snapshot first (§5),
/// then one mutation per entry. The snapshot is per-file copies — not a
/// git diff — because tier-2 claims come from recorded effects, not
/// from git, and must recover on a dirty checkout or a workspace with
/// no repository at all. Returns the snapshot directory.
///
/// Every write is proven: the pre-image body comes from the artifact
/// store, and its sha256 must match the recorded reference — a body
/// that drifted (foreign store, bit rot) refuses rather than writes.
/// No path is written through a symlink: each entry's components are
/// re-checked at apply time (the plan ran before the fork), and the
/// write itself is a directory-entry rename that replaces a link
/// instead of following it (review S1).
///
/// # Errors
///
/// Returns [`WorkspaceRestoreError`] when the recovery snapshot cannot
/// be written, a re-check fails, or a pre-image body is missing from
/// the store or no longer hashes to its recorded reference.
pub fn apply_boundary_restore(
    plan: &BoundaryRestorePlan,
    artifacts: &dyn ArtifactStore,
) -> RestoreResult<PathBuf> {
    let timestamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or_default(|since| since.as_millis());
    let snapshot_dir = write_recovery_snapshot(plan, timestamp)?;

    for entry in &plan.entries {
        // Re-checked here because the plan ran before the fork: a link
        // planted in that window must still refuse (review S1).
        ensure_no_symlink_traversal(&plan.workspace, &entry.path)?;
        let target = plan.workspace.join(&entry.path);
        match &entry.content {
            // Absent at the boundary: the entry positively claims the
            // path did not exist. Delete what is there now — the
            // snapshot above holds its bytes.
            None => {
                if target.is_dir() {
                    return Err(WorkspaceRestoreError::DirectoryAtAbsentPath {
                        path: entry.path.clone(),
                        snapshot: snapshot_dir.display().to_string(),
                    });
                }
                if target.exists() {
                    std::fs::remove_file(&target).map_err(|source| WorkspaceRestoreError::Io {
                        context: format!("deleting {} (absent at the boundary)", target.display()),
                        source,
                    })?;
                }
            }
            Some(reference) => {
                let stored = artifacts
                    .get(&reference.id)
                    .map_err(|source| WorkspaceRestoreError::Artifact {
                        path: entry.path.clone(),
                        source,
                    })?
                    .ok_or_else(|| WorkspaceRestoreError::MissingPreImage {
                        path: entry.path.clone(),
                    })?;
                if stored.sha256 != reference.sha256 {
                    return Err(WorkspaceRestoreError::PreImageMismatch {
                        path: entry.path.clone(),
                        recorded: reference.sha256.clone(),
                        stored: stored.sha256,
                    });
                }
                if let Some(parent) = target.parent().filter(|p| !p.exists()) {
                    std::fs::create_dir_all(parent).map_err(|source| {
                        WorkspaceRestoreError::Io {
                            context: format!("creating {}", parent.display()),
                            source,
                        }
                    })?;
                }
                restore_via_rename(&target, &stored.body).map_err(|source| {
                    WorkspaceRestoreError::Io {
                        context: format!("restoring {} from its pre-image", target.display()),
                        source,
                    }
                })?;
            }
        }
    }
    Ok(snapshot_dir)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::artifact::store_artifact;
    use crate::id::SessionId;
    use crate::model::StopReason;
    use crate::store::MemoryArtifactStore;
    use crate::transcript::{AssistantMessage, ToolCallId, ToolResult, ToolStatus};

    /// A session whose one tool result rewrote `src/lib.rs` (pre-image
    /// captured) and created `notes.txt` (absent at the boundary), and
    /// which optionally ran one command. Transcript: user, assistant,
    /// result — boundary 2 drops the whole turn.
    fn boundary_session(artifacts: &MemoryArtifactStore, with_command: bool) -> Session {
        let lib_ref =
            store_artifact(artifacts, "pre_image", b"old lib\n").expect("store pre-image");
        let mut result = ToolResult::new(
            ToolCallId::try_from("call_edit_1".to_owned()).expect("call id"),
            ToolStatus::Success,
            "wrote",
            false,
        );
        result.effects = result
            .effects
            .with_file_written("src/lib.rs")
            .with_file_written("notes.txt")
            .with_before_image(BeforeImage::captured("src/lib.rs", lib_ref))
            .with_before_image(BeforeImage::absent("notes.txt"));
        if with_command {
            result.effects = result.effects.with_command(CommandEffect::new(
                "cargo",
                vec!["test".to_owned(), "--all".to_owned()],
                Some(0),
            ));
        }
        let mut session = Session::new(SessionId::new());
        session
            .push_item(Item::User {
                text: "go".to_owned(),
            })
            .expect("push user");
        session
            .push_item(Item::Assistant(AssistantMessage {
                content: "editing".to_owned(),
                reasoning: None,
                tool_calls: Vec::new(),
                stop_reason: StopReason::EndTurn,
            }))
            .expect("push assistant");
        session
            .push_item(Item::ToolResult(result))
            .expect("push result");
        session
    }

    #[test]
    fn boundary_plan_refuses_paths_it_cannot_prove_or_trust() {
        let artifacts = MemoryArtifactStore::new();
        let session = boundary_session(&artifacts, false);
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::create_dir_all(dir.path().join("src")).expect("dirs");

        // Provable: entries in path order, absent-vs-captured preserved.
        // Artifact ids are fresh per store write even for identical
        // bytes — the sha is the content identity, so compare that.
        let plan = plan_boundary_restore(&session, 2, dir.path()).expect("provable plan");
        let lib_sha = store_artifact(&artifacts, "pre_image", b"old lib\n")
            .expect("same content, same sha")
            .sha256;
        assert_eq!(
            plan.entries
                .iter()
                .map(|entry| (
                    entry.path.as_str(),
                    entry.content.as_ref().map(|r| r.sha256.as_str())
                ))
                .collect::<Vec<_>>(),
            vec![("notes.txt", None), ("src/lib.rs", Some(lib_sha.as_str())),]
        );
        assert_eq!(plan.commands.len(), 0);

        // The summary agrees with the plan.
        let summary = boundary_restore_summary(&session, 2);
        assert!(summary.provable);
        assert_eq!(summary.commands, 0);

        // No pre-image on the first touch: honest refusal, no guess.
        let mut bare = boundary_session(&artifacts, false);
        if let Item::ToolResult(result) = bare.transcript.last_mut().expect("result item") {
            result.effects.before_images.clear();
        }
        let error = plan_boundary_restore(&bare, 2, dir.path()).expect_err("no pre-image");
        assert!(
            error.to_string().contains("no pre-image was captured"),
            "error said: {error}"
        );

        // Escaping paths and the snapshot dir are never written.
        let mut escape = boundary_session(&artifacts, false);
        if let Item::ToolResult(result) = escape.transcript.last_mut().expect("result item") {
            result
                .effects
                .files_written
                .push("../outside.txt".to_owned());
        }
        let error = plan_boundary_restore(&escape, 2, dir.path()).expect_err("escape");
        assert!(
            error.to_string().contains("escapes the workspace"),
            "error said: {error}"
        );

        let mut into_snapshots = boundary_session(&artifacts, false);
        if let Item::ToolResult(result) = into_snapshots.transcript.last_mut().expect("result item")
        {
            result
                .effects
                .files_written
                .push(".loom/rewind/evil.txt".to_owned());
        }
        let error =
            plan_boundary_restore(&into_snapshots, 2, dir.path()).expect_err("snapshot dir");
        assert!(
            error.to_string().contains("recovery-snapshot directory"),
            "error said: {error}"
        );

        // A gone workspace refuses, and so does a past-tip boundary.
        let missing = dir.path().join("missing");
        let error = plan_boundary_restore(&session, 2, &missing).expect_err("gone workspace");
        assert!(
            error.to_string().contains("no longer exists"),
            "error said: {error}"
        );
        let error = plan_boundary_restore(&session, 99, dir.path()).expect_err("past tip");
        assert!(
            error.to_string().contains("past the session tip"),
            "error said: {error}"
        );
    }

    #[test]
    fn boundary_apply_restores_bytes_deletes_absent_and_snapshots() {
        let artifacts = MemoryArtifactStore::new();
        let session = boundary_session(&artifacts, false);
        let dir = tempfile::tempdir().expect("tempdir");
        // The workspace as the dropped turn left it: lib.rs rewritten,
        // notes.txt created. No git anywhere — tier 2 never needs it.
        std::fs::create_dir_all(dir.path().join("src")).expect("dirs");
        std::fs::write(dir.path().join("src/lib.rs"), "new lib\n").expect("write");
        std::fs::write(dir.path().join("notes.txt"), "late notes\n").expect("write");

        let plan = plan_boundary_restore(&session, 2, dir.path()).expect("provable plan");
        let snapshot = apply_boundary_restore(&plan, &artifacts).expect("apply");

        // Exactly the boundary state: old bytes back, created file gone.
        assert_eq!(
            std::fs::read_to_string(dir.path().join("src/lib.rs")).expect("read"),
            "old lib\n"
        );
        assert!(!dir.path().join("notes.txt").exists());

        // The recovery snapshot holds what was discarded (§5), with a
        // manifest naming it.
        let discarded_lib = snapshot.join("src").join("lib.rs");
        assert_eq!(
            std::fs::read_to_string(&discarded_lib).expect("read"),
            "new lib\n"
        );
        assert_eq!(
            std::fs::read_to_string(snapshot.join("notes.txt")).expect("read"),
            "late notes\n"
        );
        let manifest = std::fs::read_to_string(snapshot.join("manifest.json")).expect("read");
        assert!(
            manifest.contains("\"existed\": true") && manifest.contains("notes.txt"),
            "manifest should record what existed: {manifest}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn boundary_plan_refuses_a_planted_intermediate_symlink() {
        // Review S1: a sandboxed model can plant a symlink inside the
        // workspace (`ln -s` is a plain command); restoring "through"
        // it would carry the pre-image's bytes to the link's victim
        // outside the workspace. Here `src` itself is the link.
        let artifacts = MemoryArtifactStore::new();
        let session = boundary_session(&artifacts, false);
        let dir = tempfile::tempdir().expect("tempdir");
        let victim = dir.path().join("victim.txt");
        std::fs::write(&victim, "precious\n").expect("victim");
        std::os::unix::fs::symlink("victim.txt", dir.path().join("src")).expect("link");

        let error =
            plan_boundary_restore(&session, 2, dir.path()).expect_err("intermediate symlink");
        assert!(
            error.to_string().contains("passes through the symlink"),
            "error said: {error}"
        );
        assert_eq!(
            std::fs::read_to_string(&victim).expect("read"),
            "precious\n"
        );
    }

    #[cfg(unix)]
    #[test]
    fn boundary_apply_rechecks_a_symlink_planted_after_the_plan() {
        // The plan runs before the fork; the model can plant the link
        // in that window. Apply re-checks each entry before writing
        // and refuses — the victim keeps its bytes (review S1's race
        // window), and the write itself is a rename that would
        // replace a link rather than follow it.
        let artifacts = MemoryArtifactStore::new();
        let session = boundary_session(&artifacts, false);
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::create_dir_all(dir.path().join("src")).expect("dirs");
        std::fs::write(dir.path().join("src/lib.rs"), "new lib\n").expect("write");
        std::fs::write(dir.path().join("notes.txt"), "late notes\n").expect("write");

        let plan = plan_boundary_restore(&session, 2, dir.path()).expect("provable plan");

        // The window: swap lib.rs for a link to the victim.
        let victim = dir.path().join("victim.txt");
        std::fs::write(&victim, "precious\n").expect("victim");
        std::fs::remove_file(dir.path().join("src/lib.rs")).expect("clear");
        std::os::unix::fs::symlink("../victim.txt", dir.path().join("src/lib.rs")).expect("link");

        let error = apply_boundary_restore(&plan, &artifacts).expect_err("recheck");
        assert!(
            error.to_string().contains("passes through the symlink"),
            "error said: {error}"
        );
        assert_eq!(
            std::fs::read_to_string(&victim).expect("read"),
            "precious\n"
        );
    }

    #[test]
    fn boundary_apply_refuses_a_body_that_cannot_be_proven() {
        let artifacts = MemoryArtifactStore::new();
        let session = boundary_session(&artifacts, false);
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::create_dir_all(dir.path().join("src")).expect("dirs");
        std::fs::write(dir.path().join("src/lib.rs"), "new lib\n").expect("write");

        // A foreign store: same transcript, but the bodies never made
        // it there. The plan still builds (effects claim an image); the
        // apply must refuse instead of guessing.
        let foreign = MemoryArtifactStore::new();
        let plan = plan_boundary_restore(&session, 2, dir.path()).expect("provable plan");
        let error = apply_boundary_restore(&plan, &foreign).expect_err("missing body");
        assert!(
            error
                .to_string()
                .contains("missing from the artifact store"),
            "error said: {error}"
        );

        // Commands surface on the plan for the caller to gate on; the
        // file restore itself stays provable.
        let with_commands = boundary_session(&artifacts, true);
        let plan = plan_boundary_restore(&with_commands, 2, dir.path()).expect("plan");
        assert_eq!(plan.commands.len(), 1);
        let summary = boundary_restore_summary(&with_commands, 2);
        assert!(summary.provable);
        assert_eq!(summary.commands, 1);
    }
}
