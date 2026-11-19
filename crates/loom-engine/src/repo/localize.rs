//! Task-text localization (evidence-first): one bounded pass that ranks
//! workspace files by overlap with the task text, so the facts block can
//! name the likely files instead of making the model discover them.
//!
//! Deterministic for a given tree and task: the walk is filtered and
//! sorted by (score, path), and the result is capped. Failure degrades to
//! an empty list, like the rest of the scan.

use std::collections::BTreeSet;
use std::path::Path;

use ignore::WalkBuilder;

/// Files considered before the walk stops.
const MAX_FILES: usize = 5000;
/// Largest file read for content scoring.
const MAX_FILE_BYTES: u64 = 512 * 1024;
/// Total bytes read across the walk; keeps one task's localization bounded.
const MAX_TOTAL_BYTES: u64 = 32 * 1024 * 1024;
/// Distinct query tokens considered.
const MAX_QUERY_TOKENS: usize = 32;
/// Shortest token worth matching (skips `the`, `def`, punctuation).
const MIN_TOKEN_LEN: usize = 4;
/// Fewer tokens than this is not enough signal to rank anything.
const MIN_QUERY_TOKENS: usize = 2;
/// Ranked files returned.
const MAX_RESULTS: usize = 8;
/// Occurrences counted per query token per file.
const CONTENT_HITS_PER_TOKEN: usize = 4;

const STOPWORDS: &[&str] = &[
    "about", "after", "also", "because", "been", "before", "being", "between", "both", "cannot",
    "could", "does", "doing", "done", "from", "have", "into", "itself", "just", "like", "make",
    "many", "more", "most", "much", "must", "need", "only", "other", "over", "same", "should",
    "some", "such", "than", "that", "their", "them", "then", "there", "these", "they", "this",
    "those", "through", "under", "until", "very", "what", "when", "where", "which", "while",
    "will", "with", "would", "your",
];

const TEXT_EXTENSIONS: &[&str] = &[
    "rs", "py", "js", "jsx", "ts", "tsx", "go", "java", "kt", "kts", "c", "h", "cc", "cpp", "hpp",
    "rb", "php", "swift", "cs", "scala", "m", "mm", "lua", "ex", "exs", "ml", "hs", "clj", "sh",
    "sql", "toml", "yaml", "yml", "md",
];

const SKIP_DIRS: &[&str] = &[
    ".git",
    "__pycache__",
    "build",
    "dist",
    "node_modules",
    "target",
    "vendor",
    "venv",
    ".venv",
];

/// Returns workspace-relative paths most relevant to `task`, best first.
#[must_use]
pub fn localize(root: &Path, task: &str) -> Vec<String> {
    let query = query_tokens(task);
    if query.len() < MIN_QUERY_TOKENS {
        return Vec::new();
    }
    let mut scored: Vec<(u64, String)> = Vec::new();
    let mut bytes_left = MAX_TOTAL_BYTES;
    let walker = WalkBuilder::new(root)
        .hidden(true)
        .parents(false)
        .git_ignore(true)
        .git_global(false)
        .git_exclude(true)
        .filter_entry(|entry| {
            entry
                .file_name()
                .to_str()
                .is_none_or(|name| !SKIP_DIRS.contains(&name))
        })
        .build();

    for entry in walker.filter_map(Result::ok).take(MAX_FILES) {
        let path = entry.path();
        if !entry.file_type().is_some_and(|kind| kind.is_file()) {
            continue;
        }
        let Some(extension) = path.extension().and_then(|ext| ext.to_str()) else {
            continue;
        };
        if !TEXT_EXTENSIONS.contains(&extension) {
            continue;
        }
        let Ok(relative) = path.strip_prefix(root) else {
            continue;
        };
        let relative = relative.to_string_lossy().replace('\\', "/");
        let relative_lc = relative.to_ascii_lowercase();
        let mut score: u64 = query
            .iter()
            .filter(|token| relative_lc.contains(token.as_str()))
            .count() as u64
            * 3;
        if entry
            .metadata()
            .is_ok_and(|meta| meta.len() <= MAX_FILE_BYTES)
            && bytes_left > 0
            && let Ok(body) = std::fs::read_to_string(path)
        {
            bytes_left = bytes_left.saturating_sub(body.len() as u64);
            let body = body.to_ascii_lowercase();
            for token in &query {
                score += body
                    .matches(token.as_str())
                    .count()
                    .min(CONTENT_HITS_PER_TOKEN) as u64;
            }
        }
        if score > 0 {
            scored.push((score, relative));
        }
    }

    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    scored.truncate(MAX_RESULTS);
    scored.into_iter().map(|(_, path)| path).collect()
}

fn query_tokens(task: &str) -> Vec<String> {
    let mut seen = BTreeSet::new();
    let mut tokens = Vec::new();
    for raw in task.split(|c: char| !(c.is_alphanumeric() || c == '_')) {
        let token = raw.to_ascii_lowercase();
        if token.len() < MIN_TOKEN_LEN || STOPWORDS.contains(&token.as_str()) {
            continue;
        }
        if seen.insert(token.clone()) {
            tokens.push(token);
        }
        if tokens.len() == MAX_QUERY_TOKENS {
            break;
        }
    }
    tokens
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranks_the_file_that_contains_the_task_identifier() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("src")).unwrap();
        std::fs::write(
            dir.path().join("src/widget.py"),
            "def foo_widget():\n    return None\n",
        )
        .unwrap();
        std::fs::write(
            dir.path().join("src/other.py"),
            "def bar_widget():\n    return 1\n",
        )
        .unwrap();
        let ranked = localize(dir.path(), "foo_widget returns None when called");
        assert_eq!(ranked.first().map(String::as_str), Some("src/widget.py"));
    }

    #[test]
    fn a_prompt_without_signal_ranks_nothing() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("a.py"), "x = 1\n").unwrap();
        assert_eq!(localize(dir.path(), "fix the bug"), Vec::<String>::new());
    }
}
