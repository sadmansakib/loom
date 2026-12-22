use super::*;
use loom_kernel::tool::ToolContext;

fn ctx_at(root: &Path) -> ToolContext {
    ToolContext::new(
        root.to_owned(),
        tokio_util::sync::CancellationToken::new(),
        std::time::Duration::from_secs(30),
    )
}

fn write_skill(dir: &Path, name: &str, body: &str) {
    let skills = dir.join(".agents").join("skills");
    std::fs::create_dir_all(&skills).unwrap();
    std::fs::write(skills.join(format!("{name}.md")), body).unwrap();
}

fn write_dir_skill(dir: &Path, name: &str, body: &str) {
    let skill_dir = dir.join(".agents").join("skills").join(name);
    std::fs::create_dir_all(&skill_dir).unwrap();
    std::fs::write(skill_dir.join("SKILL.md"), body).unwrap();
}

fn temp_root(tag: &str) -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().expect("tempdir");
    let _ = tag;
    let path = dir.path().to_owned();
    (dir, path)
}

#[tokio::test]
async fn serves_a_skill_body_under_a_header() {
    let (_dir, root) = temp_root("body");
    write_skill(&root, "release", "# Release checklist\n1. run cargo test\n");
    let out = LoadSkillTool::default()
        .call(serde_json::json!({ "name": "release" }), &ctx_at(&root))
        .await
        .unwrap();
    assert!(out.content.starts_with("# skill: release\n"));
    assert!(out.content.contains("# Release checklist"));
    assert!(!out.content.contains("cut to budget"));
}

#[tokio::test]
async fn cuts_runaway_bodies_with_the_omission_marker() {
    let (_dir, root) = temp_root("cut");
    let body = "x".repeat(crate::budget::SKILL_BODY_HEAD_BYTES + 10_000);
    write_skill(&root, "big", &body);
    let out = LoadSkillTool::default()
        .call(serde_json::json!({ "name": "big" }), &ctx_at(&root))
        .await
        .unwrap();
    assert!(out.content.contains("cut to budget"));
    assert!(out.content.contains("bytes omitted"));
}

#[tokio::test]
async fn serves_a_dir_shaped_skill_md() {
    let (_dir, root) = temp_root("dirshape");
    write_dir_skill(
        &root,
        "triage",
        "---\nname: triage\ndescription: sort incoming issues\n---\nSort issues by severity.\n",
    );
    let out = LoadSkillTool::default()
        .call(serde_json::json!({ "name": "triage" }), &ctx_at(&root))
        .await
        .unwrap();
    assert!(out.content.starts_with("# skill: triage\n"));
    // Frontmatter is metadata for the menu, not body for the model.
    assert!(!out.content.contains("description: sort incoming issues"));
    assert!(out.content.contains("Sort issues by severity."));
}

#[tokio::test]
async fn flat_shape_wins_over_dir_shape() {
    let (_dir, root) = temp_root("both");
    write_skill(&root, "both", "flat body");
    write_dir_skill(&root, "both", "dir body");
    let out = LoadSkillTool::default()
        .call(serde_json::json!({ "name": "both" }), &ctx_at(&root))
        .await
        .unwrap();
    assert!(out.content.contains("flat body"));
    assert!(!out.content.contains("dir body"));
}

#[tokio::test]
async fn frontmatter_from_a_flat_file_is_stripped() {
    let (_dir, root) = temp_root("fmflat");
    write_skill(
        &root,
        "fm",
        "---\nname: fm\ndescription: does things\n---\n# Real body\n",
    );
    let out = LoadSkillTool::default()
        .call(serde_json::json!({ "name": "fm" }), &ctx_at(&root))
        .await
        .unwrap();
    assert!(out.content.contains("# Real body"));
    assert!(!out.content.contains("does things"));
}

#[test]
fn split_frontmatter_parses_and_fails_open() {
    let (fm, body) = split_frontmatter("---\nname: a\ndescription: b\n---\nrest");
    assert_eq!(fm.name.as_deref(), Some("a"));
    assert_eq!(fm.description.as_deref(), Some("b"));
    assert_eq!(body, "rest");

    // Unterminated block: full text is the body.
    let (fm, body) = split_frontmatter("---\nname: a\nno close");
    assert!(fm.name.is_none());
    assert_eq!(body, "---\nname: a\nno close");

    // No fence: untouched.
    let (fm, body) = split_frontmatter("plain");
    assert!(fm.name.is_none());
    assert_eq!(body, "plain");
}

#[tokio::test]
async fn unknown_name_lists_the_menu() {
    let (_dir, root) = temp_root("unknown");
    write_skill(&root, "alpha", "a");
    write_skill(&root, "beta", "b");
    let err = LoadSkillTool::default()
        .call(serde_json::json!({ "name": "gamma" }), &ctx_at(&root))
        .await
        .unwrap_err();
    // ToolError is #[non_exhaustive]: the wildcard arm is required.
    #[allow(clippy::wildcard_enum_match_arm)]
    match err {
        ToolError::InvalidInput(message) => {
            assert!(message.contains("no skill named `gamma`"));
            assert!(message.contains("available skills: alpha, beta"));
        }
        other => panic!("expected InvalidInput, got {other:?}"),
    }
}

#[tokio::test]
async fn missing_directory_says_so() {
    let (_dir, root) = temp_root("missing");
    let err = LoadSkillTool::default()
        .call(serde_json::json!({ "name": "any" }), &ctx_at(&root))
        .await
        .unwrap_err();
    // ToolError is #[non_exhaustive]: the wildcard arm is required.
    #[allow(clippy::wildcard_enum_match_arm)]
    match err {
        ToolError::InvalidInput(message) => {
            assert!(message.contains("missing or empty"), "{message}");
        }
        other => panic!("expected InvalidInput, got {other:?}"),
    }
}

#[tokio::test]
async fn native_dir_skill_wins_over_workspace_same_name() {
    let (_dir, root) = temp_root("native");
    write_skill(&root, "deploy", "workspace body");
    let native = tempfile::tempdir().expect("tempdir");
    std::fs::write(native.path().join("deploy.md"), "personal body").unwrap();
    let out = LoadSkillTool::default()
        .with_native_dir(Some(native.path().to_owned()))
        .call(serde_json::json!({ "name": "deploy" }), &ctx_at(&root))
        .await
        .unwrap();
    assert!(out.content.contains("personal body"));
    assert!(!out.content.contains("workspace body"));
}

#[tokio::test]
async fn native_dir_serves_dir_shape_and_bundled_resource() {
    let (_dir, root) = temp_root("nativeres");
    let native = tempfile::tempdir().expect("tempdir");
    let skill_dir = native.path().join("deploy");
    std::fs::create_dir_all(&skill_dir).unwrap();
    std::fs::write(skill_dir.join("SKILL.md"), "personal steps").unwrap();
    std::fs::write(skill_dir.join("notes.md"), "port 9090").unwrap();
    let tool = LoadSkillTool::default().with_native_dir(Some(native.path().to_owned()));
    let out = tool
        .call(serde_json::json!({ "name": "deploy" }), &ctx_at(&root))
        .await
        .unwrap();
    assert!(out.content.contains("personal steps"));
    assert!(out.content.contains("bundled files"));
    let out = tool
        .call(
            serde_json::json!({ "name": "deploy", "resource": "notes.md" }),
            &ctx_at(&root),
        )
        .await
        .unwrap();
    assert!(out.content.contains("port 9090"));
}

#[test]
fn menu_names_covers_both_sources() {
    let (_dir, root) = temp_root("menunames");
    write_skill(&root, "ws", "b");
    let native = tempfile::tempdir().expect("tempdir");
    std::fs::write(native.path().join("personal.md"), "b").unwrap();
    assert_eq!(menu_names(Some(native.path()), &root), ["personal", "ws"]);
    assert_eq!(menu_names(None, &root), ["ws"]);
}

#[tokio::test]
async fn rejects_traversal_and_path_shapes() {
    let (_dir, root) = temp_root("traversal");
    write_skill(&root, "real", "body");
    for bad in ["../real", ".agents/skills/real", "a/b", "..", ""] {
        let err = LoadSkillTool::default()
            .call(serde_json::json!({ "name": bad }), &ctx_at(&root))
            .await
            .unwrap_err();
        assert!(
            matches!(err, ToolError::InvalidInput(_)),
            "name {bad:?} must be rejected as InvalidInput"
        );
    }
}

#[test]
fn touched_paths_reports_the_skill_file() {
    let touches = LoadSkillTool::default()
        .touched_paths(&serde_json::json!({ "name": "release" }))
        .unwrap();
    // Both candidate shapes are declared: which one exists on disk
    // is only known at read time.
    assert_eq!(touches.len(), 2);
}

#[test]
fn spec_name_is_load_skill() {
    assert_eq!(LoadSkillTool::default().spec().name, "load_skill");
}

#[tokio::test]
async fn dir_body_lists_bundled_files() {
    let (_dir, root) = temp_root("bundled");
    let skill_dir = root.join(".agents").join("skills").join("deploy");
    std::fs::create_dir_all(skill_dir.join("scripts")).unwrap();
    std::fs::write(skill_dir.join("SKILL.md"), "Deploy steps.\n").unwrap();
    std::fs::write(skill_dir.join("notes.md"), "extra").unwrap();
    std::fs::write(skill_dir.join("scripts").join("run.sh"), "#!/bin/sh").unwrap();

    let out = LoadSkillTool::default()
        .call(serde_json::json!({ "name": "deploy" }), &ctx_at(&root))
        .await
        .unwrap();
    assert!(out.content.contains("bundled files"), "{}", out.content);
    assert!(out.content.contains("notes.md"));
    assert!(out.content.contains("scripts/run.sh"));
    // The body file itself never appears as a bundled entry.
    let listing = out.content.split("bundled files").nth(1).unwrap();
    assert!(!listing.contains("SKILL.md"), "{}", listing);
}

#[tokio::test]
async fn resource_load_returns_bundled_content() {
    let (_dir, root) = temp_root("resload");
    let skill_dir = root.join(".agents").join("skills").join("deploy");
    std::fs::create_dir_all(&skill_dir).unwrap();
    std::fs::write(skill_dir.join("SKILL.md"), "Deploy steps.\n").unwrap();
    std::fs::write(skill_dir.join("notes.md"), "port 8080").unwrap();

    let out = LoadSkillTool::default()
        .call(
            serde_json::json!({ "name": "deploy", "resource": "notes.md" }),
            &ctx_at(&root),
        )
        .await
        .unwrap();
    assert!(
        out.content
            .starts_with("# skill resource: deploy/notes.md\n"),
        "{}",
        out.content
    );
    assert!(out.content.contains("port 8080"));
}

#[tokio::test]
async fn resource_traversal_is_rejected() {
    let (_dir, root) = temp_root("restrav");
    write_skill(&root, "real", "body");
    for bad in ["../real.md", "a/../../evil", "/abs", "back\\slash", ""] {
        let err = LoadSkillTool::default()
            .call(
                serde_json::json!({ "name": "real", "resource": bad }),
                &ctx_at(&root),
            )
            .await
            .unwrap_err();
        assert!(
            matches!(err, ToolError::InvalidInput(_)),
            "resource {bad:?} must be rejected as InvalidInput"
        );
    }
}

#[tokio::test]
async fn flat_shape_gets_no_bundled_listing() {
    let (_dir, root) = temp_root("flatlist");
    write_skill(&root, "solo", "just a body");
    let out = LoadSkillTool::default()
        .call(serde_json::json!({ "name": "solo" }), &ctx_at(&root))
        .await
        .unwrap();
    assert!(!out.content.contains("bundled files"));
}

#[test]
fn touched_paths_reports_the_resource_when_given() {
    let touches = LoadSkillTool::default()
        .touched_paths(&serde_json::json!({
            "name": "deploy",
            "resource": "notes.md"
        }))
        .unwrap();
    assert_eq!(touches.len(), 1);
}
