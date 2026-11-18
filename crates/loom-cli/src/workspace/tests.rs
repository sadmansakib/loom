use super::*;
use loom_core::kernel::store::StartCheckpoint;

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
