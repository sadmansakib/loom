use super::*;
use std::fs;
use std::os::unix::fs::symlink;

fn temp_root() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = dir.path().canonicalize().expect("canonical root");
    (dir, root)
}

#[test]
fn relative_path_inside_resolves() {
    let (_guard, root) = temp_root();
    let resolved = resolve_within(&root, "src/main.rs").expect("inside");
    assert!(resolved.starts_with(&root));
    assert!(resolved.ends_with("src/main.rs"));
}

#[test]
fn absolute_path_inside_resolves() {
    let (_guard, root) = temp_root();
    let abs = root.join("a.txt");
    let resolved = resolve_within(&root, abs.to_str().expect("utf8")).expect("inside");
    assert_eq!(resolved, abs);
}

#[test]
fn absolute_path_outside_rejected() {
    let (_guard, root) = temp_root();
    let err = resolve_within(&root, "/etc/passwd").expect_err("outside");
    assert!(matches!(err, ToolError::InvalidInput(msg) if msg.contains("escapes")));
}

#[test]
fn parent_dot_dot_escape_rejected() {
    let (_guard, root) = temp_root();
    let err = resolve_within(&root, "../../etc/passwd").expect_err("escape");
    assert!(matches!(err, ToolError::InvalidInput(msg) if msg.contains("escapes")));
}

#[test]
fn dot_dot_staying_inside_resolves() {
    let (_guard, root) = temp_root();
    let resolved = resolve_within(&root, "a/../b.txt").expect("inside");
    assert!(resolved.ends_with("b.txt"));
    assert!(!resolved.to_string_lossy().contains(".."));
}

#[test]
fn symlink_inside_root_allowed() {
    let (guard, root) = temp_root();
    let target_dir = root.join("real");
    fs::create_dir(&target_dir).expect("mkdir");
    // The final component must exist: canonicalisation (and with
    // it symlink resolution) applies to existing paths only.
    fs::write(target_dir.join("x.txt"), b"x").expect("write");
    symlink(&target_dir, guard.path().join("link")).expect("symlink");
    let resolved = resolve_within(&root, "link/x.txt").expect("inside");
    assert!(resolved.starts_with(&root));
    assert!(resolved.starts_with(&target_dir));
}

#[test]
fn symlink_escaping_root_rejected() {
    let (guard, root) = temp_root();
    let outside = tempfile::tempdir().expect("outside tempdir");
    fs::write(outside.path().join("x.txt"), b"x").expect("write");
    symlink(outside.path(), guard.path().join("escape")).expect("symlink");
    let err = resolve_within(&root, "escape/x.txt").expect_err("escape");
    assert!(matches!(err, ToolError::InvalidInput(msg) if msg.contains("escapes")));
}

#[test]
fn missing_path_inside_root_resolves_lexically() {
    let (_guard, root) = temp_root();
    let resolved = resolve_within(&root, "no/such/file.txt").expect("inside");
    assert_eq!(resolved, root.join("no/such/file.txt"));
}

#[test]
fn missing_path_with_dot_dot_escape_rejected() {
    let (_guard, root) = temp_root();
    let err = resolve_within(&root, "no/../../outside.txt").expect_err("escape");
    assert!(matches!(err, ToolError::InvalidInput(msg) if msg.contains("escapes")));
}

#[test]
fn symlink_escape_with_missing_final_rejected() {
    // The symlink target exists but the final file does not: the
    // component walk must still catch the escape.
    let (guard, root) = temp_root();
    let outside = tempfile::tempdir().expect("outside tempdir");
    fs::write(outside.path().join("existing.txt"), b"x").expect("write");
    symlink(outside.path(), guard.path().join("escape")).expect("symlink");
    let err = resolve_within(&root, "escape/new.txt").expect_err("escape");
    assert!(matches!(err, ToolError::InvalidInput(msg) if msg.contains("escapes")));
}

#[test]
fn dot_dot_after_missing_through_symlink_rejected() {
    // High-severity regression: `link` points outside, `missing`
    // does not exist, and `..` walks back out of it. A purely
    // textual collapse of `missing/..` would land on `link/x`,
    // which the OS resolves *through* the symlink.
    let (guard, root) = temp_root();
    let outside = tempfile::tempdir().expect("outside tempdir");
    fs::write(outside.path().join("x"), b"secret").expect("write");
    symlink(outside.path(), guard.path().join("link")).expect("symlink");
    let err = resolve_within(&root, "link/missing/../x").expect_err("escape");
    assert!(matches!(err, ToolError::InvalidInput(msg) if msg.contains("escapes")));
}

#[test]
fn dangling_symlink_pointing_outside_rejected() {
    // lstat succeeds on a dangling link but the target is gone:
    // read_link still names where it would lead, and that is
    // outside the root. Relevant before write tools land.
    let (guard, root) = temp_root();
    symlink("/nonexistent-outside", guard.path().join("dangling")).expect("symlink");
    let err = resolve_within(&root, "dangling/new.txt").expect_err("escape");
    assert!(matches!(err, ToolError::InvalidInput(msg) if msg.contains("escapes")));
}

#[test]
fn dangling_symlink_pointing_inside_resolves() {
    let (guard, root) = temp_root();
    symlink("gone", guard.path().join("dangling")).expect("symlink");
    let resolved = resolve_within(&root, "dangling/new.txt").expect("inside");
    assert_eq!(resolved, root.join("gone").join("new.txt"));
}

#[test]
fn trailing_slash_introduces_no_separator() {
    let (_guard, root) = temp_root();
    let resolved = resolve_within(&root, "a.txt/").expect("inside");
    assert_eq!(resolved, root.join("a.txt"));
}

#[test]
fn dangling_link_dot_dot_escape_rejected() {
    // Round-3 probe: the dangling target resolves through a
    // symlink (`inlink`) nobody followed, and `..` pops back onto
    // an existing path. Without re-canonicalisation the walk used
    // to return `root/inlink/secret`, which the OS resolves
    // *through* `inlink` to a file outside the root.
    let (guard, root) = temp_root();
    let outside = tempfile::tempdir().expect("outside tempdir");
    fs::write(outside.path().join("secret"), b"s").expect("write");
    symlink(outside.path(), guard.path().join("inlink")).expect("symlink inlink");
    symlink("inlink/gone", guard.path().join("dangling")).expect("symlink dangling");
    let err = resolve_within(&root, "dangling/../secret").expect_err("escape");
    assert!(matches!(err, ToolError::InvalidInput(msg) if msg.contains("escapes")));
}

#[test]
fn broken_link_to_existing_dir_keeps_symlink_checks() {
    // Round-4 probe: `d -> "x/.."` is a broken link whose target
    // resolves back to the *existing* root. Hardcoding
    // `missing = true` after the recursive walk let the later
    // `link2` symlink bypass its lstat check and be appended as
    // plain text; the OS then followed it on open. The kernel
    // itself would ENOENT on `d/link2/secret`.
    let (guard, root) = temp_root();
    let outside = tempfile::tempdir().expect("outside tempdir");
    fs::write(outside.path().join("secret"), b"SECRET\n").expect("write");
    symlink("x/..", guard.path().join("d")).expect("symlink d");
    symlink(outside.path(), guard.path().join("link2")).expect("symlink link2");
    let err = resolve_within(&root, "d/link2/secret").expect_err("escape");
    assert!(matches!(err, ToolError::InvalidInput(msg) if msg.contains("escapes")));
}

#[test]
fn dangling_target_dot_dot_through_symlink_rejected() {
    // The dangling link's target itself contains `..` across a
    // symlink: textual normalisation would collapse it in-root,
    // the kernel would resolve it outside.
    let (guard, root) = temp_root();
    let outside = tempfile::tempdir().expect("outside tempdir");
    symlink(outside.path(), guard.path().join("inlink")).expect("symlink inlink");
    symlink("inlink/../zz_no_such_root", guard.path().join("d2")).expect("symlink d2");
    let err = resolve_within(&root, "d2/new.txt").expect_err("escape");
    assert!(matches!(err, ToolError::InvalidInput(msg) if msg.contains("escapes")));
}

#[test]
fn dangling_symlink_cycle_errors_loudly() {
    // Two dangling links pointing at each other: the recursive
    // target resolution must hit the depth limit instead of
    // recursing forever.
    let (guard, root) = temp_root();
    symlink("d2/x", guard.path().join("d1")).expect("symlink d1");
    symlink("d1/y", guard.path().join("d2")).expect("symlink d2");
    let err = resolve_within(&root, "d1/f.txt").expect_err("cycle");
    assert!(matches!(err, ToolError::InvalidInput(msg) if msg.contains("symbolic links")));
}

#[test]
fn empty_workspace_root_is_rejected() {
    // An empty root cannot be canonicalized and must not silently
    // fall back to a lexical base that `starts_with` accepts
    // everything against.
    let err = resolve_within(Path::new(""), "any/path").expect_err("empty root");
    assert!(matches!(err, ToolError::InvalidInput(msg) if msg.contains("workspace root")));
}

#[test]
fn verify_within_accepts_an_unswapped_path() {
    let (guard, root) = temp_root();
    fs::write(root.join("x.txt"), b"x").expect("write");
    verify_within(&root, &root.join("x.txt")).expect("still inside");
    let _ = guard;
}

#[test]
fn verify_within_refuses_a_swapped_component() {
    // Review item 2.2: resolution approved `sub/x.txt` while
    // `sub` was a real directory; by use time it is a symlink to
    // outside. The re-check must fail closed.
    let (guard, root) = temp_root();
    fs::create_dir(root.join("sub")).expect("mkdir");
    fs::write(root.join("sub/x.txt"), b"x").expect("write");
    let resolved = resolve_within(&root, "sub/x.txt").expect("resolved");
    let outside = tempfile::tempdir().expect("outside tempdir");
    fs::remove_file(root.join("sub/x.txt")).expect("rm");
    fs::remove_dir(guard.path().join("sub")).expect("rmdir");
    symlink(outside.path(), guard.path().join("sub")).expect("swapped");
    let err = verify_within(&root, &resolved).expect_err("swapped");
    assert!(matches!(err, ToolError::InvalidInput(msg) if msg.contains("escapes")));
}

#[test]
fn verify_parent_within_accepts_missing_parents() {
    // The parents of a brand-new file do not exist yet; the climb
    // must settle on the deepest existing ancestor (the root).
    let (_guard, root) = temp_root();
    verify_parent_within(&root, &root.join("new/dir/file.txt")).expect("parents pending");
}

#[test]
fn verify_parent_within_refuses_a_swapped_parent() {
    let (guard, root) = temp_root();
    fs::create_dir(root.join("sub")).expect("mkdir");
    let resolved = resolve_within(&root, "sub/new.txt").expect("resolved");
    let outside = tempfile::tempdir().expect("outside tempdir");
    fs::remove_dir(guard.path().join("sub")).expect("rmdir");
    symlink(outside.path(), guard.path().join("sub")).expect("swapped");
    let err = verify_parent_within(&root, &resolved).expect_err("swapped");
    assert!(matches!(err, ToolError::InvalidInput(msg) if msg.contains("escapes")));
}

#[test]
fn ensure_mutable_refuses_workspace_control_state() {
    // The F-02/F-03/F-04 gate: a model-written manifest, git hook,
    // or cargo config is escalation wearing the operator's
    // signature, so every protected prefix is refused — case-folded
    // (`.GIT/config` is the same file as `.git/config` on
    // case-insensitive filesystems), and only at the workspace
    // root (a nested `sub/.git` is ordinary content).
    let (_guard, root) = temp_root();
    for display in [
        ".loom/verify.toml",
        ".loom/commands.toml",
        ".git/config",
        ".git/hooks/pre-commit",
        ".cargo/config.toml",
        ".LOOM/commands.toml",
        ".Git/hooks/pre-commit",
    ] {
        let resolved = resolve_within(&root, display).expect("resolved");
        let err = ensure_mutable(&root, &resolved).expect_err(display);
        assert!(
            matches!(&err, ToolError::InvalidInput(msg) if msg.contains(display)),
            "{display}: {err:?}"
        );
    }
    let nested = resolve_within(&root, "sub/.git/config").expect("resolved");
    ensure_mutable(&root, &nested).expect("nested control state is ordinary content");
    let plain = resolve_within(&root, "src/main.rs").expect("resolved");
    ensure_mutable(&root, &plain).expect("ordinary paths stay writable");
}
