//! Stage-1 repository intelligence (Iteration 2 step 2E; ADR-015).
//!
//! [`scan`] produces a bounded, deterministic [`KnownFacts`] snapshot of a
//! workspace: repository structure (languages, build systems, source and test
//! directories, configuration files) plus git state (branch, changed files).
//! It is the **I/O half** of the facts layer — the pure [`KnownFacts`] value
//! and the [`FactsSource`] seam live in `loom-kernel` — so the kernel stays
//! free of filesystem and process dependencies (ADR-001, ADR-021).
//!
//! The scan is deliberately bounded (depth, entry count, rendered list
//! lengths) and sorted, so it is deterministic for a given tree and cheap
//! enough to run once per task. It never fails: an unreadable directory or a
//! missing `git` degrades to fewer facts rather than failing task setup.

mod consts;
mod git;
mod index;
mod localize;
mod scan;
mod source;

pub use localize::localize;
pub use scan::scan;
pub use source::FsFactsSource;

#[cfg(test)]
use consts::{INSTRUCTIONS_MAX_BYTES, LESSONS_MAX_ENTRIES, TREE_MAX_LINES};
#[cfg(test)]
use git::{git_state, parse_porcelain, run_git};
#[cfg(test)]
use loom_kernel::context::FactsSource;
#[cfg(test)]
use scan::{ranked_languages, truncate_utf8_head};
#[cfg(test)]
use std::collections::BTreeMap;
#[cfg(test)]
use std::process::Command;
#[cfg(test)]
mod tests;
