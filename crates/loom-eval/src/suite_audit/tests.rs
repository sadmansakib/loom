use super::*;

const TWO_FILE_PATCH: &str = "diff --git a/src/lib.rs b/src/lib.rs
index 111..222 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -1,3 +1,4 @@
 fn a() {}
+fn added() {}
 fn b() {}
@@ -10,2 +11,3 @@
 fn c() {}
+fn also_added() {}
diff --git a/src/main.rs b/src/main.rs
index 333..444 100644
--- a/src/main.rs
+++ b/src/main.rs
@@ -5,2 +5,3 @@
 fn main() {
+    println!(\"hi\");
";

#[test]
fn count_hunks_reads_across_files() {
    assert_eq!(count_hunks(TWO_FILE_PATCH), 3);
    assert_eq!(count_hunks(""), 0);
}

#[test]
fn drop_hunk_removes_one_hunk_and_keeps_the_rest() {
    let first = drop_hunk(TWO_FILE_PATCH, 0).expect("mutant 0");
    assert!(!first.contains("fn added"), "hunk 0's added line is gone");
    assert!(first.contains("also_added"));
    assert!(first.contains("src/main.rs"));
    let last = drop_hunk(TWO_FILE_PATCH, 2).expect("mutant 2");
    assert!(!last.contains("hi"));
    assert!(last.contains("fn a() {}"));
}

#[test]
fn drop_hunk_drops_a_file_left_without_hunks() {
    // Hunk 2 is main.rs's only hunk: the whole section must go.
    let mutant = drop_hunk(TWO_FILE_PATCH, 2).expect("mutant 2");
    assert!(!mutant.contains("main.rs"));
}

#[test]
fn drop_hunk_out_of_range_is_none() {
    assert!(drop_hunk(TWO_FILE_PATCH, 3).is_none());
}

#[test]
fn mutant_patches_emits_one_per_hunk() {
    let mutants = mutant_patches(TWO_FILE_PATCH);
    assert_eq!(mutants.len(), 3);
    assert!(mutants.iter().all(|m| count_hunks(m) == 2));
    assert_eq!(
        mutant_patches("@@ -1,1 +1,2 @@\n+x\n"),
        [] as [std::string::String; 0]
    );
}

#[test]
fn audit_dataset_flags_small_and_testless_suites() {
    let instance = |id: &str, f2p: usize, p2p: usize, patch: &str, test_patch: &str| SweInstance {
        instance_id: id.to_owned(),
        repo: "org/repo".to_owned(),
        base_commit: "0".repeat(40),
        patch: patch.to_owned(),
        test_patch: test_patch.to_owned(),
        problem_statement: String::new(),
        hints_text: String::new(),
        fail_to_pass: vec!["t".to_owned(); f2p],
        pass_to_pass: vec!["t".to_owned(); p2p],
    };
    let hunk2 = "@@ -1,2 +1,3 @@\n a\n b\n+c\n@@ -9,2 +10,3 @@\n d\n e\n+f\n";
    let provenance =
        suite_audit_provenance(b"dataset-bytes", 500, "--per-repo 20 --repos org/repo");
    let all = [
        // Small suite, no new tests: both flags.
        instance("small", 1, 0, hunk2, ""),
        // Healthy: 3 tests, tests added, multi-hunk.
        instance("ok", 1, 2, hunk2, "+def test_new():\n+    assert True\n"),
        // Single-hunk gold: unmutable, not weak by itself.
        instance("single", 3, 3, "@@ -1,1 +1,2 @@\n+z\n", ""),
    ];
    let rows: Vec<&SweInstance> = all.iter().collect();
    let audit = audit_dataset(&rows, provenance);
    assert_eq!(
        audit.weak_ids,
        vec!["small".to_owned(), "single".to_owned()]
    );
    assert_eq!(audit.mutant_runs, 2);
    assert_eq!(audit.unmutable_ids, vec!["single".to_owned()]);
    let small = &audit.rows[0];
    assert!(small.suite_small && small.no_new_tests);
    assert!(!audit.rows[1].weak());
    assert_eq!(audit.provenance.dataset_rows, 500);
    assert_eq!(audit.provenance.method_version, SUITE_AUDIT_METHOD_VERSION);
    assert_eq!(
        audit.provenance.dataset_sha256,
        crate::swebench::sha256_hex(b"dataset-bytes")
    );
}

/// A serialized `SuiteAudit` artifact with three rows: one weak and
/// in the sweep, one healthy, one weak but outside the sweep.
fn audit_artifact_json() -> String {
    let row = |id: &str, suite_small: bool, no_new_tests: bool, single_hunk: bool| {
        serde_json::json!({
            "instance_id": id,
            "repo": "org/repo",
            "f2p": if suite_small { 1 } else { 3 },
            "p2p": if suite_small { 0 } else { 5 },
            "gold_hunks": if single_hunk { 1 } else { 2 },
            "added_test_lines": if no_new_tests { 0 } else { 4 },
            "suite_small": suite_small,
            "no_new_tests": no_new_tests,
            "single_hunk": single_hunk,
        })
    };
    serde_json::json!({
        "provenance": {
            "method_version": "1",
            "dataset_sha256": "0".repeat(64),
            "dataset_rows": 500,
            "selection": "--per-repo 20",
            "runner_version": "0.1.0",
        },
        "rows": [
            row("org/one-1", true, true, false),
            row("org/two-2", false, false, false),
            row("org/three-3", false, true, true),
        ],
        "weak_ids": ["org/one-1", "org/three-3"],
        "mutant_runs": 1,
        "unmutable_ids": ["org/three-3"],
    })
    .to_string()
}

fn audit_results_json() -> String {
    serde_json::json!({
        "audit_provenance": {
            "method_version": "1",
            "dataset_sha256": "0".repeat(64),
        },
        "mutant_files_expected": 1,
        "mutant_reports_found": 1,
        "multihunk_instances_expected": 1,
        "multihunk_instances_scored": 1,
        "structural_weak_ids": ["org/one-1", "org/three-3"],
        "problems": [],
        "structural_weak_confirmed_ids": [],
        "structural_weak_refuted_ids": ["org/one-1"],
        "structural_weak_inconclusive_ids": [],
    })
    .to_string()
}

#[test]
fn sweep_weak_suite_intersects_reasons_and_labels() {
    // Roadmap item 1 remainder: a sweep report's provenance carries
    // the audit's weak flags for exactly its own instances, hashed
    // to the artifact; without re-grade results it remains unconfirmed.
    let bytes = audit_artifact_json();
    let sweep_ids = vec!["org/one-1".to_owned(), "org/two-2".to_owned()];
    let weak = sweep_weak_suite(bytes.as_bytes(), &sweep_ids).expect("audit artifact readable");
    assert_eq!(weak.weak_total, 2, "the artifact's whole-dataset count");
    assert_eq!(weak.weak_ids, vec!["org/one-1".to_owned()]);
    assert_eq!(
        weak.weak_reasons.get("org/one-1").map(Vec::as_slice),
        Some(["suite_small", "no_new_tests"].as_slice()),
    );
    assert!(!weak.weak_reasons.contains_key("org/two-2"));
    assert!(weak.unconfirmed, "no official mutant verdict supplied");
    assert_eq!(weak.weak_unassessed_ids, vec!["org/one-1".to_owned()]);
    assert_eq!(weak.weak_confirmed_ids, [] as [std::string::String; 0]);
    assert_eq!(weak.weak_refuted_ids, [] as [std::string::String; 0]);
    assert_eq!(weak.method_version, "1");
    assert_eq!(weak.dataset_sha256, "0".repeat(64));
    assert_eq!(
        weak.audit_sha256,
        crate::swebench::sha256_hex(bytes.as_bytes())
    );
}

#[test]
fn sweep_weak_suite_embeds_matching_official_results() {
    let audit = audit_artifact_json();
    let results = audit_results_json();
    let ids = vec!["org/one-1".to_owned(), "org/three-3".to_owned()];
    let weak = sweep_weak_suite_with_results(audit.as_bytes(), Some(results.as_bytes()), &ids)
        .expect("matching complete re-grade");
    assert_eq!(weak.weak_refuted_ids, vec!["org/one-1".to_owned()]);
    assert_eq!(weak.weak_confirmed_ids, [] as [std::string::String; 0]);
    assert_eq!(weak.weak_inconclusive_ids, [] as [std::string::String; 0]);
    assert_eq!(weak.weak_unassessed_ids, vec!["org/three-3".to_owned()]);
    assert!(weak.unconfirmed, "single-hunk hypotheses are unassessed");
    assert_eq!(
        weak.results_sha256,
        Some(crate::swebench::sha256_hex(results.as_bytes()))
    );
}

#[test]
fn sweep_weak_suite_rejects_mismatched_or_incomplete_results() {
    let audit = audit_artifact_json();
    let ids = vec!["org/one-1".to_owned()];
    let mut results: serde_json::Value =
        serde_json::from_str(&audit_results_json()).expect("valid fixture");
    results["audit_provenance"]["dataset_sha256"] = serde_json::json!("f".repeat(64));
    assert!(
        sweep_weak_suite_with_results(
            audit.as_bytes(),
            Some(results.to_string().as_bytes()),
            &ids,
        )
        .is_err()
    );

    results["audit_provenance"]["dataset_sha256"] = serde_json::json!("0".repeat(64));
    results["mutant_reports_found"] = serde_json::json!(0);
    assert!(
        sweep_weak_suite_with_results(
            audit.as_bytes(),
            Some(results.to_string().as_bytes()),
            &ids,
        )
        .is_err()
    );

    results["mutant_reports_found"] = serde_json::json!(1);
    results["problems"] = serde_json::json!(["incomplete scorer outcome"]);
    assert!(
        sweep_weak_suite_with_results(
            audit.as_bytes(),
            Some(results.to_string().as_bytes()),
            &ids,
        )
        .is_err()
    );

    results["problems"] = serde_json::json!([]);
    results["structural_weak_refuted_ids"] = serde_json::json!(["org/not-weak-4"]);
    assert!(
        sweep_weak_suite_with_results(
            audit.as_bytes(),
            Some(results.to_string().as_bytes()),
            &ids,
        )
        .is_err()
    );
}

#[test]
fn sweep_weak_suite_empty_intersection_still_records_the_total() {
    // A disjoint sweep (operator pointed at the wrong audit): no
    // intersecting flags, but the artifact counts stay honest for
    // the caller's warning.
    let bytes = audit_artifact_json();
    let weak = sweep_weak_suite(bytes.as_bytes(), &["org/other-9".to_owned()])
        .expect("audit artifact readable");
    assert_eq!(weak.weak_ids, [] as [std::string::String; 0]);
    assert!(weak.weak_reasons.is_empty());
    assert_eq!(weak.weak_total, 2);
}

#[test]
fn sweep_weak_suite_rejects_unreadable_artifacts() {
    assert!(sweep_weak_suite(b"not json", &[]).is_err());
    assert!(sweep_weak_suite(b"{}", &[]).is_err(), "missing every field");
}
