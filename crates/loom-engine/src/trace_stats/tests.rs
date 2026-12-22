use super::*;
use serde_json::json;
use std::fs;
use std::path::PathBuf;

fn temp_base(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("loom-trace-stats-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn write_task(base: &Path, dir: &str, manifest: &serde_json::Value, events: &str) {
    let task = base.join(dir);
    fs::create_dir_all(&task).unwrap();
    fs::write(
        task.join(MANIFEST_FILE_NAME),
        serde_json::to_string_pretty(manifest).unwrap(),
    )
    .unwrap();
    fs::write(task.join(EVENTS_FILE_NAME), events).unwrap();
}

fn completed_manifest() -> serde_json::Value {
    json!({
        "loom_version": "0.1.0",
        "event_schema_version": 3,
        "exported_at_millis": 0,
        "session_id": "s1",
        "task_id": "task-a",
        "harness": {
            "provider": "deepseek",
            "model": "deepseek-v4-pro",
            "reasoning_effort": "high",
            "max_turns": 40,
            "persisted": true,
        },
        "outcome": {"status": "completed", "end_reason": "end_turn"},
        "events_written": 5,
        "events_write_failures": 1,
        "summary": {
            "turns": 3,
            "model_requests": 3,
            "input_tokens": 100,
            "output_tokens": 50,
            "cached_input_tokens": 40,
            "thinking_tokens": 20,
            "cache_creation_input_tokens": 10,
            "wall_time_millis": 1000,
            "events_dropped": 0,
        },
    })
}

fn cancelled_manifest() -> serde_json::Value {
    json!({
        "loom_version": "0.1.0",
        "event_schema_version": 3,
        "exported_at_millis": 0,
        "session_id": "s2",
        "task_id": "task-b",
        "harness": {
            "provider": "nvidia",
            "model": "z-ai/glm-5.3",
            "reasoning_effort": "high",
            "max_turns": 40,
            "persisted": false,
        },
        "outcome": {"status": "cancelled", "end_reason": "user_cancelled"},
        "events_written": 2,
        "events_write_failures": 0,
    })
}

const TASK_A_EVENTS: &str = concat!(
    r#"{"schema_version":3,"sequence":0,"task_id":"task-a","type":"task_started"}"#,
    "\n",
    r#"{"schema_version":3,"sequence":1,"task_id":"task-a","type":"context_pruned","report":{"trigger":"age_mask","calls":[{"call_id":"c1","reason":"TurnAge","reclaimed_tokens":120},{"call_id":"c2","reason":"TurnAge","reclaimed_tokens":80}],"reclaimed_tokens":200}}"#,
    "\n",
    "not json at all\n",
    r#"{"schema_version":3,"sequence":2,"task_id":"task-a","type":"text_delta","text":"hi"}"#,
    "\n",
    r#"{"schema_version":8,"sequence":3,"task_id":"task-a","type":"capabilities_resolved","model":"deepseek-v4-pro","source":"catalog"}"#,
    "\n",
    r#"{"schema_version":8,"sequence":4,"task_id":"task-a","type":"fast_path_declined","reason":"no-intent-match"}"#,
    "\n",
    r#"{"schema_version":8,"sequence":5,"task_id":"task-a","type":"harness_notice","category":"sandbox.passthrough","detail":"\"cargo\" ran unconfined"}"#,
    "\n",
    r#"{"schema_version":8,"sequence":6,"task_id":"task-a","type":"harness_notice","category":"stream.truncated","detail":"descendant held the pipe"}"#,
    "\n",
);

const TASK_B_EVENTS: &str = concat!(
    r#"{"schema_version":3,"sequence":0,"task_id":"task-b","type":"context_pruned","report":{"trigger":"window","calls":[{"call_id":"c1","reason":"SizeLimit","reclaimed_tokens":300}],"reclaimed_tokens":300}}"#,
    "\n",
    r#"{"schema_version":8,"sequence":1,"task_id":"task-b","type":"fast_path_declined","reason":"no-intent-match"}"#,
    "\n",
);

fn fixture(name: &str) -> PathBuf {
    let base = temp_base(name);
    write_task(&base, "task-a", &completed_manifest(), TASK_A_EVENTS);
    write_task(&base, "task-b", &cancelled_manifest(), TASK_B_EVENTS);
    // A directory without a manifest is not a trace and is skipped.
    fs::create_dir_all(base.join("not-a-trace")).unwrap();
    // A manifest that will not parse counts as corrupt.
    let corrupt = base.join("corrupt-one");
    fs::create_dir_all(&corrupt).unwrap();
    fs::write(corrupt.join(MANIFEST_FILE_NAME), "{ not json").unwrap();
    base
}

#[test]
fn aggregates_outcomes_usage_and_prune_attribution() {
    let base = fixture("aggregate");
    let rows = collect(&base).unwrap();
    assert_eq!(rows.len(), 3, "non-trace dirs skipped");
    assert!(
        rows.iter()
            .all(|row| !row.corrupt || row.dir_name == "corrupt-one")
    );

    let totals = fold_totals(&rows);
    assert_eq!(totals.tasks, 3);
    assert_eq!(totals.corrupt, 1);
    assert_eq!(totals.by_status.get("completed"), Some(&1));
    assert_eq!(totals.by_status.get("cancelled"), Some(&1));
    assert_eq!(totals.summaries_present, 1);
    assert_eq!(totals.turns, 3);
    assert_eq!(totals.input_tokens, 100);
    assert_eq!(totals.output_tokens, 50);
    assert_eq!(totals.cached_input_tokens, 40);
    assert_eq!(totals.thinking_tokens, 20);
    assert_eq!(totals.cache_creation_input_tokens, 10);
    assert_eq!(totals.wall_time_millis, 1000);
    assert_eq!(totals.events_written, 7);
    assert_eq!(totals.events_write_failures, 1);
    assert_eq!(totals.malformed_event_lines, 1);

    let age_mask = &totals.by_trigger["age_mask"];
    assert_eq!(age_mask.events, 1);
    assert_eq!(age_mask.calls, 2);
    assert_eq!(age_mask.reclaimed_tokens, 200);
    let window = &totals.by_trigger["window"];
    assert_eq!(window.reclaimed_tokens, 300);
    let turn_age = &totals.by_reason["TurnAge"];
    assert_eq!(turn_age.calls, 2);
    assert_eq!(turn_age.reclaimed_tokens, 200);
    let size = &totals.by_reason["SizeLimit"];
    assert_eq!(size.reclaimed_tokens, 300);

    let report = totals_json(&totals);
    assert_eq!(report["tasks"], 3);
    assert_eq!(report["corrupt"], 1);
    assert_eq!(report["prunes_by_trigger"]["age_mask"]["calls"], 2);
    assert_eq!(
        report["prunes_by_reason"]["TurnAge"]["reclaimed_tokens"],
        200
    );

    // Surfaced decisions (v8): one capability resolution, declines
    // summed across tasks, notices keyed by category.
    assert_eq!(totals.decisions.capabilities_resolved, 1);
    assert_eq!(totals.decisions.fast_path_declined["no-intent-match"], 2);
    assert_eq!(totals.decisions.harness_notices["sandbox.passthrough"], 1);
    assert_eq!(totals.decisions.harness_notices["stream.truncated"], 1);
    assert_eq!(
        report["decisions"]["fast_path_declined"]["no-intent-match"],
        2
    );
    assert_eq!(
        report["decisions"]["harness_notices"]["sandbox.passthrough"],
        1
    );

    let task_a = rows
        .iter()
        .find(|row| row.dir_name == "task-a")
        .expect("task-a present");
    let body = task_json(task_a);
    assert_eq!(body["task_id"], "task-a");
    assert_eq!(body["corrupt"], false);
    assert_eq!(body["prunes"]["by_trigger"]["age_mask"]["events"], 1);
    assert_eq!(body["prunes"]["malformed_lines"], 1);
    assert_eq!(body["decisions"]["capabilities_resolved"], 1);
    assert_eq!(body["decisions"]["harness_notices"]["stream.truncated"], 1);

    let _ = fs::remove_dir_all(&base);
}

#[test]
fn rows_sort_by_directory_name() {
    let base = fixture("sort");
    let rows = collect(&base).unwrap();
    let names: Vec<_> = rows.iter().map(|row| row.dir_name.as_str()).collect();
    assert_eq!(names, ["corrupt-one", "task-a", "task-b"]);
    let _ = fs::remove_dir_all(&base);
}

#[test]
fn a_missing_base_directory_is_an_error() {
    let base = temp_base("missing");
    let _ = fs::remove_dir_all(&base);
    assert!(collect(&base).is_err());
}

#[test]
fn human_lines_mention_the_estimates() {
    let base = fixture("human");
    let rows = collect(&base).unwrap();
    let totals = fold_totals(&rows);
    assert!(attribution_line(&totals).contains("age_mask"));
    assert!(human_totals(&totals).contains("malformed lines"));
    let task_a = rows.iter().find(|row| row.dir_name == "task-a").unwrap();
    assert!(human_task(task_a).contains("deepseek-v4-pro via deepseek"));
    assert!(human_task(task_a).contains("completed (end_turn)"));
    let _ = fs::remove_dir_all(&base);
}
