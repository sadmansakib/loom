use super::*;
use crate::approval::WriteDecision;
use loom_kernel::tool::Tool;
use serde_json::json;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;
use tokio_util::sync::CancellationToken;

fn temp_root() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = dir.path().canonicalize().expect("canonical root");
    (dir, root)
}

fn ctx(root: &Path) -> ToolContext {
    ToolContext::new(
        root.to_path_buf(),
        CancellationToken::new(),
        Duration::from_secs(10),
    )
}

async fn write(root: &Path, args: Value) -> Result<ToolOutput, ToolError> {
    WriteFileTool::default().call(args, &ctx(root)).await
}

/// A tool whose approval hook always answers `decision`.
fn gated(decision: WriteDecision) -> WriteFileTool {
    let approval: WriteApproval = std::sync::Arc::new(move |_proposal| {
        let decision = decision.clone();
        Box::pin(async move { decision })
    });
    WriteFileTool::default().with_approval(approval)
}

#[tokio::test]
async fn approved_write_lands_as_proposed() {
    let (_guard, root) = temp_root();
    let args = json!({"path": "a.txt", "content": "as proposed"});
    gated(WriteDecision::Allow)
        .call(args, &ctx(&root))
        .await
        .expect("allowed");
    assert_eq!(
        std::fs::read_to_string(root.join("a.txt")).expect("read"),
        "as proposed"
    );
}

#[tokio::test]
async fn declined_write_touches_nothing() {
    let (_guard, root) = temp_root();
    let args = json!({"path": "a.txt", "content": "nope"});
    let err = gated(WriteDecision::Decline)
        .call(args, &ctx(&root))
        .await
        .expect_err("declined");
    assert!(err.to_string().contains("declined by the operator"));
    assert!(!root.join("a.txt").exists());
}

#[tokio::test]
async fn edited_write_lands_the_operator_text() {
    let (_guard, root) = temp_root();
    let args = json!({"path": "a.txt", "content": "model draft"});
    gated(WriteDecision::Edit("operator edit".to_string()))
        .call(args, &ctx(&root))
        .await
        .expect("edited");
    assert_eq!(
        std::fs::read_to_string(root.join("a.txt")).expect("read"),
        "operator edit"
    );
}

#[tokio::test]
async fn creates_file_and_parent_directories() {
    let (guard, root) = temp_root();
    let output = write(
        &root,
        json!({"path": "nested/dir/note.txt", "content": "hello loom"}),
    )
    .await
    .expect("ok");
    assert_eq!(output.content, "wrote 10 bytes to nested/dir/note.txt");
    assert!(!output.truncated);
    assert_eq!(
        output.effects.files_written,
        vec!["nested/dir/note.txt".to_string()]
    );
    assert_eq!(output.effects.files_deleted.len(), 0);
    assert_eq!(output.effects.commands_run.len(), 0);
    assert_eq!(
        std::fs::read_to_string(guard.path().join("nested/dir/note.txt")).expect("read"),
        "hello loom"
    );
}

#[test]
fn a_parent_swapped_after_resolution_refuses_the_write() {
    // Review item 2.2: `resolve_within` approved `sub/x.txt` while
    // `sub` was a real directory; the write happens later, by
    // which time `sub` is a symlink to outside. The use-time
    // re-check must fail closed and nothing may land outside.
    let (guard, root) = temp_root();
    std::fs::create_dir(root.join("sub")).expect("mkdir");
    let resolved = resolve_within(&root, "sub/x.txt").expect("resolved");
    let outside = tempfile::tempdir().expect("outside tempdir");
    std::fs::remove_dir(guard.path().join("sub")).expect("rmdir");
    std::os::unix::fs::symlink(outside.path(), guard.path().join("sub")).expect("swapped");
    let err = write_file(&root, &resolved, b"escape").expect_err("refused");
    assert!(matches!(err, ToolError::InvalidInput(msg) if msg.contains("escapes")));
    assert!(!outside.path().join("x.txt").exists());
}

#[tokio::test]
async fn overwrites_existing_file() {
    let (guard, root) = temp_root();
    std::fs::write(guard.path().join("f.txt"), b"old").expect("seed");
    write(&root, json!({"path": "f.txt", "content": "new"}))
        .await
        .expect("ok");
    assert_eq!(
        std::fs::read_to_string(guard.path().join("f.txt")).expect("read"),
        "new"
    );
}

#[tokio::test]
async fn writes_unicode_exactly() {
    let (guard, root) = temp_root();
    let text = "héllo — ✀ ✀";
    write(&root, json!({"path": "u.txt", "content": text}))
        .await
        .expect("ok");
    assert_eq!(
        std::fs::read_to_string(guard.path().join("u.txt")).expect("read"),
        text
    );
}

// env_lock serializes guard state; holding it across the awaited call is the point.
#[tokio::test]
#[allow(clippy::await_holding_lock)]
async fn broken_rust_is_refused_before_anything_reaches_disk() {
    let _lock = crate::syntax::testing::env_lock();
    let (guard, root) = temp_root();
    let err = write(
        &root,
        json!({"path": "src/lib.rs", "content": "pub fn one() -> u32 { 1 "}),
    )
    .await
    .expect_err("guard refuses unparsable Rust");
    assert!(
        matches!(&err, ToolError::InvalidInput(msg) if msg.contains("syntax error at line")),
        "{err:?}"
    );
    // Refused before the write: not even the parent directory was
    // created.
    assert!(!guard.path().join("src").exists());
}

#[tokio::test]
#[allow(clippy::await_holding_lock)]
async fn valid_rust_write_passes_the_guard() {
    let _lock = crate::syntax::testing::env_lock();
    let (guard, root) = temp_root();
    let output = write(
        &root,
        json!({"path": "src/lib.rs", "content": "pub fn one() -> u32 { 1 }\n"}),
    )
    .await
    .expect("clean parse passes");
    assert!(output.content.starts_with("wrote "), "{}", output.content);
    assert_eq!(
        std::fs::read_to_string(guard.path().join("src/lib.rs")).expect("read"),
        "pub fn one() -> u32 { 1 }\n"
    );
}

#[tokio::test]
#[allow(clippy::await_holding_lock)]
async fn overwriting_a_legacy_try_macro_file_is_allowed() {
    let _lock = crate::syntax::testing::env_lock();
    let (guard, root) = temp_root();
    // The previous text already fails this grammar, so the guard has
    // nothing to protect: refusing here would only lock the model out.
    std::fs::write(
        guard.path().join("a.rs"),
        b"fn a() {\n    let mmap = try!(self.mmap(&paths));\n}\n",
    )
    .expect("seed");
    write(
        &root,
        json!({"path": "a.rs", "content": "fn b() {\n    let mmap = try!(self.mmap(&paths));\n}\n"}),
    )
    .await
    .expect("a file the grammar cannot read must stay writable");
    assert_eq!(
        std::fs::read_to_string(guard.path().join("a.rs")).expect("read"),
        "fn b() {\n    let mmap = try!(self.mmap(&paths));\n}\n"
    );
}

#[tokio::test]
async fn a_disabled_guard_allows_broken_rust() {
    let _disabled = crate::syntax::testing::disable_guard();
    let (guard, root) = temp_root();
    let broken = "pub fn one() -> u32 { 1 ";
    let output = write(&root, json!({"path": "src/lib.rs", "content": broken}))
        .await
        .expect("disabled guard allows the write");
    assert!(output.content.starts_with("wrote "), "{}", output.content);
    assert_eq!(
        std::fs::read_to_string(guard.path().join("src/lib.rs")).expect("read"),
        broken
    );
}

#[tokio::test]
async fn escape_is_invalid_input() {
    let (_guard, root) = temp_root();
    let err = write(&root, json!({"path": "../escape.txt", "content": "x"}))
        .await
        .expect_err("escape");
    assert!(matches!(err, ToolError::InvalidInput(msg) if msg.contains("escapes")));
}

#[test]
fn the_schema_and_the_parser_agree() {
    crate::schema::agreement::check::<WriteInput>(
        json!({"path": "note.txt", "content": "", "verify": "check"}),
    );
}

#[tokio::test]
async fn missing_content_argument_is_invalid_input() {
    let (_guard, root) = temp_root();
    let err = write(&root, json!({"path": "f.txt"}))
        .await
        .expect_err("missing field");
    assert!(matches!(err, ToolError::InvalidInput(msg) if msg.contains("arguments")));
}

/// A workspace that is a tiny cargo crate, so fused verification has
/// something real to compile.
fn crate_root() -> (tempfile::TempDir, PathBuf) {
    // Give each invocation its own crate name: cargo's fingerprint
    // database is keyed by unit (name+version+target+profile), not by
    // source path, so two concurrent tests compiling same-named crates
    // into a shared CARGO_TARGET_DIR race — the second one finds the
    // first one's fingerprint and skips compiling its own (possibly
    // broken) content. A unique name per test makes the units distinct.
    static SEQ: AtomicUsize = AtomicUsize::new(0);
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = tempfile::tempdir().expect("tempdir");
    let root = dir.path().canonicalize().expect("canonical root");
    std::fs::create_dir(root.join("src")).expect("src");
    std::fs::write(
        root.join("Cargo.toml"),
        format!(
            "[package]\nname = \"fusion-fixture-{seq}\"\nversion = \"0.0.0\"\nedition = \"2021\"\n\
                 [lib]\npath = \"src/lib.rs\"\n"
        ),
    )
    .expect("Cargo.toml");
    std::fs::write(root.join("src/lib.rs"), "pub fn one() -> u32 { 1 }\n").expect("lib.rs");
    (dir, root)
}

fn crate_ctx(root: &Path) -> ToolContext {
    ToolContext::new(
        root.to_path_buf(),
        CancellationToken::new(),
        Duration::from_secs(120),
    )
}

#[tokio::test]
async fn fused_check_reports_diagnostics_in_the_same_call() {
    // This test deliberately writes unparsable Rust so the fused
    // cargo check has diagnostics to report; the syntax guard
    // would refuse the write, so it is disabled here only.
    let _disabled = crate::syntax::testing::disable_guard();
    let (_guard, root) = crate_root();
    // A syntax error: the fused check must fail while still reporting
    // the write itself as done.
    let output = WriteFileTool::default()
        .call(
            json!({
                "path": "src/lib.rs",
                "content": "pub fn one() -> u32 { 1 ",
                "verify": "check"
            }),
            &crate_ctx(&root),
        )
        .await
        .expect("ok");
    assert!(output.content.starts_with("wrote "), "{}", output.content);
    assert!(
        output.content.contains("--- verify ---"),
        "{}",
        output.content
    );
    assert!(
        output.content.contains("unclosed delimiter"),
        "{}",
        output.content
    );
    assert_eq!(output.effects.files_written, vec!["src/lib.rs".to_string()]);
    assert_eq!(output.effects.commands_run.len(), 1);
}

#[tokio::test]
async fn a_policy_deny_skips_the_fused_verify() {
    // Item 2.6: an explicit operator deny on the fixed-table
    // program blocks the fused verification; the write itself
    // stands and no command effect is recorded. (Cargo is always
    // ruled Allow by the shipped table — parse rejects denying a
    // ruled program — so `make` is the representable deny.)
    let (_guard, root) = temp_root();
    std::fs::write(root.join("Makefile"), "check:\n\t@exit 0\n").expect("Makefile");
    let policy = crate::policy::CommandPolicy::parse("[[deny]]\nprogram = \"make\"\n")
        .expect("policy parses");
    let output = WriteFileTool::default()
        .with_policy(policy)
        .call(
            json!({
                "path": "note.txt",
                "content": "hello",
                "verify": "check"
            }),
            &crate_ctx(&root),
        )
        .await
        .expect("ok");
    assert!(output.content.starts_with("wrote "), "{}", output.content);
    assert!(
        output
            .content
            .contains("verify skipped: program \"make\" is denied by workspace policy"),
        "{}",
        output.content
    );
    assert_eq!(output.effects.commands_run.len(), 0);
}

#[tokio::test]
async fn fused_check_pass_reports_exit_zero() {
    let (_guard, root) = crate_root();
    let output = WriteFileTool::default()
        .call(
            json!({
                "path": "src/new.rs",
                "content": "pub fn two() -> u32 { 2 }\n",
                "verify": "check"
            }),
            &crate_ctx(&root),
        )
        .await
        .expect("ok");
    // A file cargo never compiles still verifies green (exit 0).
    assert!(
        output.content.contains("exit status: 0"),
        "{}",
        output.content
    );
    assert!(!output.truncated);
}
