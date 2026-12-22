//! SWE-bench Multilingual — the Rust slice, as a parallel eval path.
//!
//! Roadmap item 35. Where the Verified sweep runs Python repos, this
//! module runs the 43 Rust tasks of `SWE-bench/SWE-bench_Multilingual`
//! (300 tasks, 9 languages, 41 repos; Rust across 7 of them) with the
//! same isolation model: one container per (instance, run), the frozen
//! v5 prompt byte-identical, the patch extracted from the git tree, and
//! grading only through the official scorer
//! (`swebench eval multilingual -p <predictions> --run-id …`).
//!
//! Two facts shape the design, both verified against the live dataset
//! on 2026-11-06:
//!
//! * the dataset has **no language column** — language is a property of
//!   the repo, so the slice is defined by an explicit repo set
//!   ([`RUST_REPOS`]) and gated by integrity checks that abort before
//!   any spend;
//! * every row carries its **own `image` field naming the prebuilt
//!   testbed on Docker Hub** (`swebench/sweb.eval.x86_64.<id>:latest`),
//!   so the runner pulls exactly what the row says — no image-name
//!   derivation, no retag step (in Verified the runner must fold and
//!   dunder-rewrite the id; here the dataset does it for us, and the
//!   shape check exists only to refuse anything unexpected).
//!
//! The container script is the Verified [`crate::swebench::CONTAINER_SCRIPT`]
//! plus the Rust toolchain in the seeded manifest; it is frozen as an
//! explicit constant, never spliced at runtime, and both scripts are
//! pinned by sha256 in the tests below.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::swebench::{self, prompt_text};

/// Dataset id as the scorer's `multilingual` alias resolves it.
pub const MULTILINGUAL_DATASET_ID: &str = "SWE-bench/SWE-bench_Multilingual";

/// Row count of the full dataset. The fetch aborts on drift — a
/// half-loaded corpus would silently shrink the slice.
pub const EXPECTED_ROWS: usize = 300;

/// Expected size of the Rust slice; the integrity gate refuses to run
/// on any other count.
pub const EXPECTED_RUST_ROWS: usize = 43;

/// The seven Rust repositories of the dataset, sorted. Measured
/// 2026-11-06 (matches the official appendix table): tokio 9, bat 8,
/// axum 7, ruff 7, nushell 5, coreutils 5, ripgrep 2.
pub const RUST_REPOS: [&str; 7] = [
    "astral-sh/ruff",
    "burntsushi/ripgrep",
    "nushell/nushell",
    "sharkdp/bat",
    "tokio-rs/axum",
    "tokio-rs/tokio",
    "uutils/coreutils",
];

/// Provenance tag for the selection rule: "the seven Rust repos, first
/// N per repo in dataset order".
pub const SELECTION_RULE: &str = "rust-repos-v1";

/// Every prebuilt image name observed in the dataset has this shape;
/// rows carrying anything else are refused rather than guessed at.
const IMAGE_PREFIX: &str = "swebench/sweb.eval.x86_64.";
const IMAGE_SUFFIX: &str = ":latest";

/// One Multilingual row: the classic SWE-bench fields plus the columns
/// the Multilingual release adds. `created_at`, `eval_type`, and
/// `eval_script` arrive too but are scorer-side only; serde skips them.
/// The test lists use the same string-or-array shapes as Verified, so
/// the deserializer is shared.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MultilingualInstance {
    /// `org__repo-number`, same convention as Verified.
    pub instance_id: String,
    /// `org/repo` on GitHub.
    pub repo: String,
    /// The commit the testbed image has checked out.
    pub base_commit: String,
    /// The prebuilt testbed image on Docker Hub, straight from the
    /// dataset row. This is already the scorer's lookup name.
    pub image: String,
    /// Scorer-side log parser; every Rust row is `parse_log_cargo`.
    pub log_parser: String,
    /// Language version the testbed pins (provenance only).
    #[serde(default)]
    pub version: String,
    /// Gold patch — provenance only; the agent never sees it.
    #[serde(default)]
    pub patch: String,
    /// Test patch — the scorer applies it, not us.
    #[serde(default)]
    pub test_patch: String,
    /// The issue text the agent is given.
    pub problem_statement: String,
    /// Optional maintainer hints appended to the prompt.
    #[serde(default)]
    pub hints_text: String,
    /// Tests the gold patch flips from red to green (scorer-side).
    #[serde(
        rename = "FAIL_TO_PASS",
        default,
        deserialize_with = "swebench::string_or_vec"
    )]
    pub fail_to_pass: Vec<String>,
    /// Tests that must stay green (scorer-side).
    #[serde(
        rename = "PASS_TO_PASS",
        default,
        deserialize_with = "swebench::string_or_vec"
    )]
    pub pass_to_pass: Vec<String>,
}

/// Parses Multilingual dataset JSONL. A malformed line panics with its
/// number, same contract as [`swebench::parse_dataset`]: a half-loaded
/// corpus must fail loudly.
///
/// # Panics
///
/// Panics when any non-empty line is not a valid [`MultilingualInstance`]
/// JSON object; the message names the 1-based line number.
#[must_use]
#[allow(clippy::panic)] // documented fail-loudly contract, exercised by #[should_panic]
pub fn parse_multilingual(body: &str) -> Vec<MultilingualInstance> {
    body.lines()
        .enumerate()
        .filter(|(_, line)| !line.trim().is_empty())
        .map(|(index, line)| {
            serde_json::from_str(line)
                .unwrap_or_else(|error| panic!("dataset line {}: {error}", index + 1))
        })
        .collect()
}

/// Dataset cache location: `<eval_dir>/swebench/multilingual.jsonl`,
/// beside the Verified cache.
#[must_use]
pub fn dataset_cache_path(eval_dir: &Path) -> PathBuf {
    eval_dir.join("swebench").join("multilingual.jsonl")
}

/// Loads the dataset without touching the network: the explicit
/// `LOOM_EVAL_MULTILINGUAL_JSONL` file wins (manual/offline mode), then
/// the cache. `None` means the caller must fetch.
///
/// # Panics
///
/// Panics when `LOOM_EVAL_MULTILINGUAL_JSONL` is set but unreadable, when
/// the cache file is unreadable, or when a line fails to parse (see
/// [`parse_multilingual`]): manual/offline modes must fail loudly rather
/// than silently fall back to a network fetch.
#[must_use]
#[allow(clippy::panic)] // fail-loudly contract: no silent refetch over the network
pub fn load_dataset_cached(eval_dir: &Path) -> Option<Vec<MultilingualInstance>> {
    if let Ok(path) = std::env::var("LOOM_EVAL_MULTILINGUAL_JSONL") {
        return Some(parse_multilingual(
            &std::fs::read_to_string(&path)
                .unwrap_or_else(|error| panic!("LOOM_EVAL_MULTILINGUAL_JSONL ({path}): {error}")),
        ));
    }
    let cache = dataset_cache_path(eval_dir);
    if cache.exists() {
        let body = std::fs::read_to_string(&cache)
            .unwrap_or_else(|error| panic!("{}: {error}", cache.display()));
        return Some(parse_multilingual(&body));
    }
    None
}

/// Fetches the Multilingual split through the HF datasets-server rows
/// API and returns the canonical JSONL, mirroring the Verified fetch
/// (including its drift checks). Live-only: called by the runner when
/// no cache exists.
///
/// # Errors
///
/// Returns the error as a `String` when the HTTP client cannot be built,
/// a page request or JSON decode fails, a page lacks a `rows` array or
/// `num_rows_total`, a row fails to deserialize, or the fetched shape
/// drifts from the expected row count.
pub async fn fetch_dataset_multilingual() -> Result<String, String> {
    let instances: Vec<MultilingualInstance> =
        crate::swebench::fetch_rows("SWE-bench%2FSWE-bench_Multilingual", EXPECTED_ROWS).await?;
    Ok(instances
        .iter()
        .map(|instance| {
            serde_json::to_string(instance)
                .map_err(|error| format!("re-serializing a dataset row: {error}"))
        })
        .collect::<Result<Vec<_>, _>>()?
        .join("\n")
        + "\n")
}

/// True when the row's image has the shape every Multilingual prebuilt
/// observed so far shares: `swebench/sweb.eval.x86_64.<slug>:latest`
/// with the slug limited to the characters the harness's own rewrite
/// produces (`a-z`, digits, `.`, `-`, `_`).
#[must_use]
pub fn image_is_wellformed(image: &str) -> bool {
    let Some(slug) = image
        .strip_prefix(IMAGE_PREFIX)
        .and_then(|rest| rest.strip_suffix(IMAGE_SUFFIX))
    else {
        return false;
    };
    !slug.is_empty()
        && slug.bytes().all(|byte| {
            byte.is_ascii_lowercase() || byte.is_ascii_digit() || matches!(byte, b'.' | b'-' | b'_')
        })
}

/// Selects the Rust slice: rows whose repo is in [`RUST_REPOS`], in
/// dataset order. Deterministic and independent of row counts, so a
/// cached and a fresh fetch select the same tasks.
#[must_use]
pub fn select_rust_rows(rows: &[MultilingualInstance]) -> Vec<MultilingualInstance> {
    rows.iter()
        .filter(|row| RUST_REPOS.contains(&row.repo.as_str()))
        .cloned()
        .collect()
}

/// Integrity gate for the slice; every check that must hold before any
/// spend. Aborts (Err) rather than degrades: a 42-task "Rust slice" of
/// a drifted dataset is a silent headline change, not an inconvenience.
///
/// # Errors
///
/// Returns the reason as a `String` when the dataset row count, the Rust
/// slice count, a slice row's log parser, or a slice row's image name
/// fails its integrity check.
pub fn check_slice_integrity(
    all: &[MultilingualInstance],
    rust: &[MultilingualInstance],
) -> Result<(), String> {
    if all.len() != EXPECTED_ROWS {
        return Err(format!(
            "dataset drifted: {} rows, expected {EXPECTED_ROWS}",
            all.len()
        ));
    }
    if rust.len() != EXPECTED_RUST_ROWS {
        return Err(format!(
            "rust slice drifted: {} tasks, expected {EXPECTED_RUST_ROWS} (repos: {})",
            rust.len(),
            RUST_REPOS.join(", ")
        ));
    }
    for row in rust {
        if row.log_parser != "parse_log_cargo" {
            return Err(format!(
                "{}: log parser {} is not parse_log_cargo — not a Rust task",
                row.instance_id, row.log_parser
            ));
        }
        if !image_is_wellformed(&row.image) {
            return Err(format!(
                "{}: unexpected image name {} — refusing to guess",
                row.instance_id, row.image
            ));
        }
    }
    Ok(())
}

/// The prompt for a Multilingual row: the frozen v5 text, byte-identical
/// to the Verified prompt for the same (repo, issue, hints) — the
/// contract is language-neutral on purpose, and sharing it means a
/// Multilingual score is comparable to a Verified one down to the
/// instruction the model actually saw.
#[must_use]
pub fn build_prompt_ml(instance: &MultilingualInstance) -> String {
    prompt_text(
        &instance.repo,
        &instance.problem_statement,
        &instance.hints_text,
    )
}

/// The container script for the Rust slice: the Verified
/// [`swebench::CONTAINER_SCRIPT`] with the Rust toolchain added to the
/// seeded manifest. Dependencies are prefetched with registry access before
/// isolation, then Cargo runs offline during agent execution. The official
/// Rust task image lacks bubblewrap and
/// denies namespace creation unless the task container grants the needed
/// capabilities. The script installs bubblewrap; only Rust task containers
/// receive those extra Docker grants. Written as an explicit frozen
/// constant — never spliced at runtime — so the exact bytes the sweep ran
/// are pin-able in provenance and tests. The core tail preserves the Loom
/// invocation and patch extraction as the Python script. Python/pip entries
/// stay — inert where absent, and ruff's testbed uses Python-side tooling.
pub const RUST_CONTAINER_SCRIPT: &str = r#"command -v bwrap >/dev/null 2>&1 || { apt-get update -qq && DEBIAN_FRONTEND=noninteractive apt-get install -y -qq bubblewrap; }
if [ -f /testbed/Cargo.lock ]; then had_lock=1; cp /testbed/Cargo.lock "/tmp/loom-cargo-lock.$$"; else had_lock=0; fi
(cd /testbed && cargo fetch)
fetch_status=$?
if [ "$fetch_status" -ne 0 ]; then
    if [ "$had_lock" -eq 1 ]; then cp "/tmp/loom-cargo-lock.$$" /testbed/Cargo.lock; else rm -f /testbed/Cargo.lock; fi
    rm -f "/tmp/loom-cargo-lock.$$"
    exit "$fetch_status"
fi
if [ -f /testbed/Cargo.lock ]; then cp /testbed/Cargo.lock "/tmp/loom-cargo-prefetched-lock.$$"; else rm -f "/tmp/loom-cargo-prefetched-lock.$$"; fi
export CARGO_NET_OFFLINE=true
mkdir -p /testbed/.loom && cat > /testbed/.loom/commands.toml <<'EOF'
[[command]]
program = "bash"
network = false

[[command]]
program = "sh"
network = false

[[command]]
program = "cargo-fmt"
network = false

[[command]]
program = "rustc"
network = false

[[command]]
program = "rustup"
network = false

[[command]]
program = "python"
network = false

[[command]]
program = "python3"
network = false

[[command]]
program = "pip"
network = false

[[command]]
program = "pip3"
network = false

[[command]]
program = "git"
network = false
EOF
git -C /testbed for-each-ref --format='%(refname)' | grep -v '^HEAD$' | grep -v '^refs/heads/master$' | while read -r ref; do git -C /testbed update-ref -d "$ref" 2>/dev/null || true; done; git -C /testbed reflog expire --expire=now --all 2>/dev/null || true; git -C /testbed gc --prune=now --quiet 2>/dev/null || true
if [ -n "${LOOM_BASE_URL:-}" ]; then set -- --base-url "$LOOM_BASE_URL"; else set --; fi; timeout "$LOOM_TIMEOUT_SECS" /loom/loom run --json --no-save --provider "$LOOM_PROVIDER" --model "$LOOM_MODEL" "$@" --max-turns "$LOOM_MAX_TURNS" --workspace /testbed "$(cat /prompt.txt)" > /out/run.json 2> /out/run.err; status=$?; if [ -f "/tmp/loom-cargo-prefetched-lock.$$" ] && cmp -s /testbed/Cargo.lock "/tmp/loom-cargo-prefetched-lock.$$"; then if [ "$had_lock" -eq 1 ]; then cp "/tmp/loom-cargo-lock.$$" /testbed/Cargo.lock; else rm -f /testbed/Cargo.lock; fi; fi; rm -f "/tmp/loom-cargo-lock.$$" "/tmp/loom-cargo-prefetched-lock.$$"; rm -rf /testbed/.loom; cd /testbed && git add -A && git diff --cached > /out/patch.diff 2> /out/patch.err; exit $status"#;

/// The slice's provenance block, appended to the sweep report: what was
/// run, from where, selected how, with which script. Everything an
/// auditor needs to reproduce the task list without the report body.
#[derive(Debug, Clone, Serialize)]
pub struct SliceProvenance {
    /// Dataset id (`SWE-bench/SWE-bench_Multilingual`).
    pub dataset: &'static str,
    /// sha256 of the cached dataset JSONL the slice was read from.
    pub dataset_sha256: String,
    /// Selection rule id + the repo list it is defined by.
    pub selection_rule: &'static str,
    /// The seven Rust repos the rule selects by.
    pub repos: [&'static str; 7],
    /// Rows in the full dataset / rows selected.
    pub rows_total: usize,
    /// Rows in the full dataset / rows selected.
    pub rows_selected: usize,
    /// The frozen script the containers ran.
    pub container_script_sha256: String,
    /// The prompt contract both datasets share.
    pub prompt_version: &'static str,
}

/// Assembles the slice provenance from the canonical JSONL text (the
/// same bytes the cache holds) and the selected rows.
#[must_use]
pub fn slice_provenance(dataset_jsonl: &str, rust_rows: usize) -> SliceProvenance {
    SliceProvenance {
        dataset: MULTILINGUAL_DATASET_ID,
        dataset_sha256: swebench::sha256_hex(dataset_jsonl.as_bytes()),
        selection_rule: SELECTION_RULE,
        repos: RUST_REPOS,
        rows_total: EXPECTED_ROWS,
        rows_selected: rust_rows,
        container_script_sha256: swebench::sha256_hex(RUST_CONTAINER_SCRIPT.as_bytes()),
        prompt_version: swebench::PROMPT_VERSION,
    }
}

#[cfg(test)]
mod tests;
