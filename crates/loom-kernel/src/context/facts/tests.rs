use super::*;

fn facts() -> KnownFacts {
    KnownFacts {
        root: PathBuf::from("/ws"),
        languages: vec!["Rust".into(), "Python".into()],
        build_systems: vec!["Cargo".into()],
        source_dirs: vec!["crates/loom-kernel/src".into(), "src".into()],
        test_dirs: vec!["tests".into()],
        config_files: vec!["Cargo.toml".into()],
        toolchains: vec!["cargo 1.89.0".into(), "rustc 1.89.0".into()],
        tree: vec!["Cargo.toml".into(), "src/".into(), "  lib.rs".into()],
        suspect_files: Vec::new(),
        instructions: Some(InstructionFile::new(
            "AGENTS.md",
            21,
            "Run cargo test first.".into(),
        )),
        skills: Vec::new(),
        lessons: Vec::new(),
        mcp_menu: None,
        lsp_menu: None,
        git: GitState {
            branch: Some("main".into()),
            changed_files: vec!["src/lib.rs".into()],
        },
    }
}

#[test]
fn empty_facts_render_nothing() {
    assert!(KnownFacts::default().is_empty());
    assert_eq!(KnownFacts::default().render(), "");
}

#[test]
fn suspect_files_render_as_task_evidence() {
    let facts = KnownFacts {
        suspect_files: vec!["src/query.py".into()],
        ..KnownFacts::default()
    };
    assert!(!facts.is_empty());
    assert!(facts.render().contains("task-relevant files: src/query.py"));
}

#[test]
fn render_is_deterministic() {
    let facts = facts();
    assert_eq!(facts.render(), facts.render());
}

#[test]
fn skills_index_renders_as_a_menu_with_load_hint() {
    let mut facts = facts();
    facts.skills = vec![
        SkillIndexEntry::new("commit-review", "conventional commits for this repo"),
        SkillIndexEntry::new("deploy", ""),
    ];
    let rendered = facts.render();
    assert!(rendered.contains("skills (call load_skill <name> for the body):"));
    assert!(rendered.contains("- commit-review: conventional commits for this repo"));
    assert!(rendered.contains("- deploy\n"));
    // Determinism holds with skills present.
    assert_eq!(facts.render(), rendered);
}

#[test]
fn lessons_render_as_rules_with_evidence() {
    let mut facts = facts();
    facts.lessons = vec![LessonIndexEntry::new(
        "For edit_file invalid-input failures: correct the arguments and reissue.",
        "3 failures, 3 recovered, 3 sessions",
    )];
    let rendered = facts.render();
    assert!(rendered.contains("lessons (evidence-gated rules from past sessions):"));
    assert!(rendered.contains("- For edit_file invalid-input failures:"));
    assert!(rendered.contains("(3 failures, 3 recovered, 3 sessions)"));
    assert_eq!(facts.render(), rendered);
}

#[test]
fn lessons_index_is_capped_like_other_lists() {
    let mut facts = facts();
    facts.lessons = (0..20)
        .map(|i| LessonIndexEntry::new(format!("Rule {i}."), "3 failures, 3 recovered, 3 sessions"))
        .collect();
    let rendered = facts.render();
    assert!(rendered.contains("- Rule 15."));
    assert!(!rendered.contains("- Rule 16."));
    assert!(rendered.contains("- (+4 more)"));
}

#[test]
fn facts_without_lessons_field_deserialize_from_old_json() {
    // Schema evolution: events written before item 20.4 carry no
    // `lessons` key; `#[serde(default)]` must accept them.
    let old = r#"{
            "root": "/ws",
            "languages": [],
            "build_systems": [],
            "source_dirs": [],
            "test_dirs": [],
            "config_files": [],
            "toolchains": [],
            "tree": [],
            "instructions": null,
            "git": {"branch": null, "changed_files": []}
        }"#;
    let facts: KnownFacts = serde_json::from_str(old).expect("old facts must deserialize");
    assert_eq!(facts.lessons, Vec::new());
    assert_eq!(facts.skills, Vec::new());
    assert!(facts.is_empty());
}

#[test]
fn skills_index_is_capped_like_other_lists() {
    let mut facts = facts();
    facts.skills = (0..20)
        .map(|i| SkillIndexEntry::new(format!("s{i}"), "d"))
        .collect();
    let rendered = facts.render();
    assert!(rendered.contains("- s15: d"));
    assert!(!rendered.contains("- s16: d"));
    assert!(rendered.contains("- (+4 more)"));
}

#[test]
fn facts_without_skills_field_deserialize_from_old_json() {
    // Schema evolution: events written before iteration 5 carry no
    // `skills` key; `#[serde(default)]` must accept them.
    let old = r#"{
            "root": "/ws",
            "languages": [],
            "build_systems": [],
            "source_dirs": [],
            "test_dirs": [],
            "config_files": [],
            "toolchains": [],
            "tree": [],
            "instructions": null,
            "git": {"branch": null, "changed_files": []}
        }"#;
    let facts: KnownFacts = serde_json::from_str(old).expect("old facts must deserialize");
    assert_eq!(facts.skills, Vec::new());
    assert!(facts.is_empty());
}

#[test]
fn render_includes_structure_and_git_state() {
    let rendered = facts().render();
    assert!(rendered.starts_with("Repository facts"));
    assert!(rendered.contains("root: /ws"));
    assert!(rendered.contains("languages: Rust, Python"));
    assert!(rendered.contains("build systems: Cargo"));
    assert!(rendered.contains("source dirs: crates/loom-kernel/src, src"));
    assert!(rendered.contains("test dirs: tests"));
    assert!(rendered.contains("config files: Cargo.toml"));
    assert!(rendered.contains("toolchains: cargo 1.89.0, rustc 1.89.0"));
    assert!(rendered.contains("project instructions (AGENTS.md):"));
    assert!(rendered.contains("Run cargo test first."));
    assert!(rendered.contains("(end of project instructions)"));
    assert!(rendered.contains("file tree:"));
    assert!(rendered.contains("src/"));
    assert!(rendered.contains("  lib.rs"));
    assert!(rendered.contains("git branch: main"));
    assert!(rendered.contains("changed files: src/lib.rs"));
    assert!(!rendered.ends_with('\n'), "no trailing newline");
}

#[test]
fn clean_tree_reports_no_changes() {
    let mut f = facts();
    f.git.changed_files.clear();
    let rendered = f.render();
    assert!(rendered.contains("changed files: none"));
}

#[test]
fn missing_repository_is_stated() {
    let mut f = facts();
    f.git = GitState::default();
    let rendered = f.render();
    assert!(rendered.contains("git: no repository detected"));
    assert!(!rendered.contains("changed files"));
}

#[test]
fn long_lists_are_capped_with_a_marker() {
    let mut f = facts();
    f.git.changed_files = (0..20).map(|i| format!("file{i}.rs")).collect();
    let rendered = f.render();
    assert!(rendered.contains("(+4 more)"), "{rendered}");
    // The first sixteen are shown, none beyond.
    assert!(rendered.contains("file15.rs"));
    assert!(!rendered.contains("file16.rs"));
}

#[test]
fn static_source_returns_its_snapshot() {
    let source = StaticFacts::new(facts());
    assert_eq!(source.scan(), facts());
}

#[test]
fn default_source_observes_nothing() {
    assert!(NoFacts.scan().is_empty());
}

#[test]
fn truncated_instructions_report_their_size() {
    let mut f = facts();
    f.instructions = Some(InstructionFile::new(
        "AGENTS.md",
        10_000,
        "first 4096 bytes".into(),
    ));
    let rendered = f.render();
    assert!(
        rendered.contains("project instructions (AGENTS.md; first 16 of 10000 bytes):"),
        "{rendered}"
    );
}

#[test]
fn tree_only_facts_still_render() {
    let f = KnownFacts {
        tree: vec!["src/".into(), "  main.rs".into()],
        ..KnownFacts::default()
    };
    assert!(!f.is_empty());
    let rendered = f.render();
    assert!(rendered.starts_with("Repository facts"));
    assert!(rendered.contains("file tree:"));
    assert!(!rendered.contains("languages:"));
}
