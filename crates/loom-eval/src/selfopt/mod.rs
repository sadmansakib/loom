//! The offline self-optimization outer loop (roadmap item 20.3).
//!
//! Reads the artifacts a `swebench-run` sweep already produced — the
//! sweep report plus each run's NDJSON event stream — and treats the
//! harness itself as the search space: every `LOOM_*` override seam
//! from item 20.2 (`loom_core::engine::BUDGET_ENV_VARS` /
//! [`PRUNE_ENV_VARS`]) is a knob, and a *proposal* is an env overlay
//! the in-container engine consumes with zero script or binary change.
//!
//! The loop is the contrastive shape Harness² (arXiv 2610.14224)
//! describes — *propose, probe, compose* — restricted to what an
//! offline harness can measure honestly:
//!
//! 1. **Propose** — a deterministic rule proposer walks every knob
//!    (halve/double, clamped), and optionally a model proposer reads
//!    the baseline traces plus retained lessons and returns
//!    hypothesis-driven overlays, each tagged `invariant` (a
//!    context-management change that should hold across domains) or
//!    `domain` (task-class-specific), mirroring Harness²'s two
//!    candidate classes.
//! 2. **Probe** — re-run the *same* instances with one overlay per
//!    probe (`--jobs` containers at a time), the same model and image
//!    the baseline used. Paired by instance, so the signal is the
//!    per-instance delta, never a cross-run average.
//! 3. **Compose** — adopt a proposal only on evidence (median input
//!    tokens down ≥ [`ADOPT_MIN_TOKEN_IMPROVEMENT_PERCENT`], events
//!    not regressed beyond [`EVENTS_REGRESSION_MAX_PERCENT`], no new
//!    failures), then merge the adopted overlays — Harness²'s
//!    selective composition — and re-probe the merged overlay before
//!    it wins anything.
//!
//! GEPA (arXiv 2507.19457) supplies the lesson discipline: the model
//! proposer reads *full traces* (here: the per-run usage and failure
//! reductions, not raw transcripts), and a lesson enters the ledger
//! only when a probe contrast supports it — never on vibes.
//!
//! Everything here is offline-testable: the docker probes live in the
//! `selfopt` binary; this module owns the pure parts (knob table,
//! validation, proposals, paired comparison, composition, ledger).
//!
//! The replay pre-probe ([`pre_probe_proposal`]) sits between propose
//! and probe: a projection-affecting overlay is replayed offline
//! through `loom_core::engine::replay` against locally recorded trace
//! directories, and a proposal whose projected median input-token
//! improvement is below the adoption gate is rejected before any
//! docker probes are spent. Same gate constants as the real probe —
//! the pre-probe only ever tightens, never loosens.

// Harness internals: panicking on a malformed fixture is the intended
// behavior in tests.
#![allow(clippy::unwrap_used, clippy::expect_used)]

#[cfg(test)]
use crate::swebench::RunUsage;

mod baseline;
mod compare;
mod compose;
mod knobs;
mod ledger;
mod preprobe;
mod proposals;
mod proposer;

pub use baseline::{Baseline, RunStat, load_baseline};
pub use compare::{
    ADOPT_MIN_TOKEN_IMPROVEMENT_PERCENT, Comparison, Decision, EVENTS_REGRESSION_MAX_PERCENT,
    InstanceDelta, InstanceStat, compare, decide, median, order_instances, pareto_frontier,
    per_instance,
};
pub use compose::merge_overlays;
pub use knobs::{KNOBS, Knob, Overlay, knob_by_env, overlay_label, validate_overlay};
pub use ledger::{LedgerEntry, Lesson, append_ledger, load_ledger};
pub use preprobe::{PreProbeOutcome, pre_probe_proposal};
pub use proposals::{Proposal, ProposalClass, rule_proposals};
pub use proposer::{PROPOSER_SYSTEM_PROMPT, build_proposal_prompt, parse_proposal_response};
// ------------------------------------------------------------ tests ---

#[cfg(test)]
mod tests;
