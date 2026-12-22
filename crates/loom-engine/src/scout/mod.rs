//! The read-only scout (roadmap item 19, iteration 3).
//!
//! One delegation level, bounded hard: a cheap model answers a capsule
//! question over the workspace with read-only tools and returns a
//! ≤1 KB finding. The parent's context pays only the capsule and the
//! answer — the exploration the scout performed never enters it.
//!
//! Multi-model collaboration is layered on that spine
//! (docs/subagents-design.md): a deterministic weak-answer gate
//! escalates once to a stronger model (FrugalGPT-shaped cascade, code
//! heuristics instead of a learned scorer); `cross_check` runs both
//! models and reports citation agreement; `questions` fans out up to
//! three capsules in parallel. Every answer carries a model/turns
//! provenance footer — delegation spend stays visible. Depth stays at
//! one level: nested subagents compound lossy compression (Cognition
//! 2025; Anthropic's research system keeps one level too).
//!
//! The runtime ships the seam and the bounds; the delegation economics
//! (when answering locally would cost more parent context than the
//! child spend) are measured offline by the eval, per the roadmap.
//! Recursion is structurally impossible: the child registry is the
//! read-only subset of the parent's, and `scout` itself is not
//! read-only-exempt — it is simply never registered for the child.

mod capsule;
mod config;
mod gate;
mod run;
mod tool;

pub use capsule::{capsule, final_answer};
pub use config::{ANSWER_BUDGET_BYTES, SCOUT_CONCURRENCY, ScoutConfig, ScoutEscalation};
pub use tool::ScoutTool;

#[cfg(test)]
use capsule::truncate_answer;
#[cfg(test)]
use gate::{agreement_note, cited_pointers, has_file_line_pointer, weak_reason};
#[cfg(test)]
use loom_kernel::agent::Agent;
#[cfg(test)]
use loom_kernel::tool::Tool;
#[cfg(test)]
use loom_kernel::tool::ToolContext;
#[cfg(test)]
use run::{ScoutOutcome, Status};
#[cfg(test)]
mod tests;
