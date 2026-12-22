//! Parallel orchestration (roadmap item 21): worktree-per-agent isolation
//! with a deterministic merge path, above the engine.
//!
//! The orchestration is a sibling of the best-of-N seam item 24 names: N
//! child engines run the *same* task concurrently, each confined to its own
//! [`git worktree`], and a deterministic selector — never a judge model —
//! picks one rollout whose patch is applied to the parent workspace. The
//! design constraints come from `docs/subagents-design.md`: the parent
//! stays the only decision-maker, spend is visible at the point of use, and
//! every failure mode is data, not a panic.
//!
//! Guarantees:
//!
//! - **Fail-closed outside git.** A workspace without a repository is an
//!   error, not a degraded run: worktrees need one `HEAD` to branch from.
//! - **Isolation by construction.** Each child engine is a full
//!   [`Engine::open_with`] composition rooted at its worktree, so tool
//!   confinement, sandboxing, and the facts block all treat the worktree as
//!   the workspace — no shared mutable state between rollouts.
//! - **Patches even from failures.** Like the SWE-bench harness, a rollout
//!   that ran out of budget still yields its diff; partial work is evidence.
//! - **Deterministic selection.** Candidates rank by completion, then
//!   failure markers (loop nudges, failed tool calls, task failure), then
//!   turns, then model requests, then index — the Harness² fallback made
//! - **Execution-based pre-filter.** Before ranking, the fixed-table suite
//!   runs once per patched candidate (item 29): suite failures are dropped
//!   before selection, and unmeasurable candidates — no ecosystem, no
//!   verdict — stay ranked exactly as before. Deterministic spend only,
//!   never a model call.
//! - **Cancellation propagates.** One `CancellationToken` fans out to every
//!   child's `TaskControl`; in-flight turns complete per the loop's
//!   cancellation contract, worktrees are cleaned up, and nothing partial
//!   is applied.
//! - **Forensics on merge failure.** If the winning patch does not apply,
//!   worktrees are kept (not cleaned) so the run can be inspected.
//! - **Shared-prefix optionality.** With `shared_prefix_turns` set, one
//!   exploratory prefix rollout runs first in worktree 0; its session
//!   database and its patch are seeded into every sibling, and all N
//!   rollouts continue that session. The shared turns are paid once and
//!   the byte-stable projection makes them a provider prefix-cache hit
//!   in every child (item 28; SWE-Replay, arXiv 2601.22129). Default
//!   off — forked rollouts trade diversity for the shared spend.

mod best_of_n;
mod config;
mod exclude;
mod git;
mod prefix;
mod rollout;
mod select;

pub use best_of_n::{best_of_n, provider_factory};
pub use config::{BestOfNConfig, BestOfNReport, ProviderFactory, RolloutReport, WorktreeError};
pub use exclude::exclude_state_from_git;

#[cfg(test)]
use crate::engine::EngineConfig;
#[cfg(test)]
use git::{git, git_raw};
#[cfg(test)]
use loom_providers::ReasoningEffort;
#[cfg(test)]
use rollout::vary_child_config;
#[cfg(test)]
use select::winner_index;
#[cfg(test)]
use std::path::{Path, PathBuf};
#[cfg(test)]
use std::sync::Arc;

#[cfg(test)]
mod tests;
