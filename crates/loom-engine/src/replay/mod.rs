//! Offline counterfactual context replay (`loom replay-context`).
//!
//! Re-compiles a recorded session through the *real* compilers —
//! [`DefaultContextCompiler`] inside [`PruningContextCompiler`] — turn by
//! turn, carrying the pruning checkpoint exactly like the live loop, under
//! a baseline `PruneConfig` and optional `--set` overlays. Zero model
//! calls, zero I/O beyond reading the recorded input.
//!
//! What this measures: estimated input tokens per turn (the same census
//! and estimator family the live run used), checkpoint freezes and
//! reclaimed tokens, and cache-prefix stability (the common byte prefix
//! between consecutive compiled requests — a drop is a cache-bust proxy).
//! What it cannot measure: task success — the transcript is fixed, so a
//! counterfactual stub that would have changed the model's behavior is
//! invisible. Callers must say so wherever these numbers are shown.
//!
//! Design: `docs/replay-context-design.md`.

mod options;
mod overlay;
mod session;
mod trace;
mod validity;

pub use options::{
    DEFAULT_RESERVED_OUTPUT_TOKENS, DEFAULT_WINDOW_TOKENS, ReplayError, ReplayOptions,
    ReplaySummary, TurnReplay,
};
pub use overlay::{
    median, overlay_affects_projection, overlay_config, projected_improvement_percent,
};
pub use session::replay_session;
pub use trace::TraceInput;
pub use validity::ValidityReport;

#[cfg(test)]
use crate::estimate;
#[cfg(test)]
use loom_kernel::context::{
    AgentConfig, DefaultContextCompiler, PruneConfig, PruningContextCompiler,
};
#[cfg(test)]
use loom_kernel::model::ModelCapabilities;
#[cfg(test)]
use loom_kernel::session::{Session, TaskRecord};
#[cfg(test)]
use loom_kernel::transcript::Item;
#[cfg(test)]
use std::path::{Path, PathBuf};
#[cfg(test)]
mod tests;
