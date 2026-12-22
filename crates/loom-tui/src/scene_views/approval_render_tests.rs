use super::tests::symbols;
use crate::approval::Request;
use loom_core::tools::WriteProposal;
use ratatui::{Terminal, backend::TestBackend};
use tokio::sync::oneshot;

#[test]
fn approval_box_names_the_path_and_all_four_keys() {
    let (reply, _rx) = oneshot::channel();
    let request = Request::Write {
        proposal: WriteProposal {
            path: "notes.md".to_owned(),
            content: "hello".to_owned(),
            ..WriteProposal::default()
        },
        reply,
    };
    let mut terminal = Terminal::new(TestBackend::new(100, 10)).unwrap();
    terminal
        .draw(|frame| {
            let area = frame.area();
            super::draw_approval_box(frame, area, &request);
        })
        .unwrap();
    let text = symbols(&terminal);
    assert!(text.contains("Allow this write?"), "prompt missing");
    assert!(text.contains("notes.md"), "path missing");
    for key in ["[y] once", "[a] session", "[n] deny", "[e] edit first"] {
        assert!(text.contains(key), "key hint `{key}` missing");
    }
}

#[test]
fn stats_panel_lists_turns_and_sorted_tools() {
    use loom_core::kernel::analytics::{SessionStats, ToolCounts};
    let mut stats = SessionStats::default();
    stats.turns = 12;
    stats.malformed_calls = 1;
    stats.totals.calls = 9;
    stats.totals.failed = 2;
    stats.identical_repeats = 3;
    let mut search = ToolCounts::default();
    search.calls = 5;
    search.success = 5;
    let mut edit = ToolCounts::default();
    edit.calls = 4;
    edit.success = 2;
    edit.failed = 2;
    stats.tools.insert("edit_file".to_owned(), edit);
    stats.tools.insert("search".to_owned(), search);
    let panel = super::stats_panel(&stats);
    assert_eq!(panel.title, "Session stats");
    let text = panel
        .lines
        .iter()
        .map(|line| {
            line.spans
                .iter()
                .map(|span| span.content.as_ref())
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        text.contains("12 turns · 9 tool calls (2 failed, 1 malformed)"),
        "headline missing: {text}"
    );
    assert!(text.contains("identical repeats 3"), "repeats missing");
    let search_at = text.find("search").expect("search row");
    let edit_at = text.find("edit_file").expect("edit row");
    assert!(search_at < edit_at, "busiest tool must list first");
    assert!(text.contains("5 ok"), "success count missing");
    assert!(text.contains("2 failed"), "failure count missing");
}

#[test]
fn ask_box_shows_the_command_line_and_two_keys() {
    let (reply, _rx) = oneshot::channel();
    let request = Request::Ask {
        line: "cargo \"test -- --exact\"".to_owned(),
        sandboxed: true,
        network: false,
        reply,
    };
    let mut terminal = Terminal::new(TestBackend::new(100, 10)).unwrap();
    terminal
        .draw(|frame| {
            let area = frame.area();
            super::draw_approval_box(frame, area, &request);
        })
        .unwrap();
    let text = symbols(&terminal);
    assert!(text.contains("Allow this command?"), "prompt missing");
    assert!(
        text.contains("cargo \"test -- --exact\""),
        "rendered command line missing"
    );
    assert!(text.contains("sandboxed: yes"), "sandbox flag missing");
    assert!(text.contains("network: no"), "network flag missing");
    assert!(text.contains("[y] allow once"), "allow key missing");
    assert!(text.contains("[n] deny"), "deny key missing");
    // The write-only keys must not appear on a command prompt.
    assert!(
        !text.contains("[e] edit"),
        "edit key leaked into the ask box"
    );
}

#[test]
fn approval_box_shows_the_wireframe_diff_preview() {
    let (reply, _rx) = oneshot::channel();
    let content = "alpha\n\nbeta\ngamma\ndelta\n".to_owned();
    let request = Request::Write {
        proposal: WriteProposal {
            path: "notes.md".to_owned(),
            content,
            ..WriteProposal::default()
        },
        reply,
    };
    let mut terminal = Terminal::new(TestBackend::new(100, 20)).unwrap();
    terminal
        .draw(|frame| {
            let area = frame.area();
            super::draw_approval_box(frame, area, &request);
        })
        .unwrap();
    let text = symbols(&terminal);
    // Whole-file insert: +N −0 stats, @@ header, two preview lines,
    // then the more-lines trailer pointing at ^O.
    assert!(text.contains("+5 −0"), "line stats missing: {text}");
    assert!(
        text.contains("@@ notes.md · 5 lines"),
        "diff header missing"
    );
    assert!(text.contains("+ alpha"), "first preview line missing");
    assert!(text.contains("+ beta"), "second preview line missing");
    assert!(
        text.contains("2 more lines · ^O expand"),
        "trailer missing: {text}"
    );
}

#[test]
fn edit_box_shows_removed_and_added_lines_without_the_context() {
    let (reply, _rx) = oneshot::channel();
    let request = Request::Write {
        proposal: WriteProposal {
            path: "src/lib.rs".to_owned(),
            content: "the whole file".to_owned(),
            replacements: vec![(
                "fn a() {\n    one();\n}".to_owned(),
                "fn a() {\n    two();\n    three();\n}".to_owned(),
            )],
            ..WriteProposal::default()
        },
        reply,
    };
    let mut terminal = Terminal::new(TestBackend::new(100, 20)).unwrap();
    terminal
        .draw(|frame| {
            let area = frame.area();
            super::draw_approval_box(frame, area, &request);
        })
        .unwrap();
    let text = symbols(&terminal);
    for shown in [
        "Allow this edit?",
        "src/lib.rs   +2 −1",
        "−     one();",
        "+     two();",
        "+     three();",
        "[e] edit first",
    ] {
        assert!(text.contains(shown), "`{shown}` missing: {text}");
    }
    assert!(!text.contains("fn a()"), "unchanged context shown: {text}");
}

#[test]
fn a_sweep_prompt_lists_every_file_and_offers_no_edit_key() {
    // The short pane squeezes the preview out but keeps the right keys.
    for height in [20, 9, 5] {
        let (reply, _rx) = oneshot::channel();
        let request = Request::Write {
            proposal: WriteProposal {
                path: "src/a.rs".to_owned(),
                content: String::new(),
                replacements: vec![("alpha".to_owned(), "omega".to_owned())],
                other_files: vec!["src/b.rs".to_owned(), "src/c.rs".to_owned()],
                file_operations: vec!["move src/c.rs → src/d.rs".to_owned()],
            },
            reply,
        };
        let mut terminal = Terminal::new(TestBackend::new(100, height)).unwrap();
        terminal
            .draw(|frame| {
                let area = frame.area();
                super::draw_approval_box(frame, area, &request);
            })
            .unwrap();
        let text = symbols(&terminal);
        assert!(text.contains("Allow this edit to 3 files?"), "{text}");
        assert!(text.contains("[n] deny"), "{text}");
        assert!(!text.contains("[e]"), "{text}");
        // What moves or disappears outlives the changed lines.
        assert_eq!(text.contains("+ omega"), height == 20, "{text}");
        if height > 5 {
            assert!(text.contains("also src/b.rs, src/c.rs"), "{text}");
            assert!(text.contains("move src/c.rs → src/d.rs"), "{text}");
        }
    }
}
