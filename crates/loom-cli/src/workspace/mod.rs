//! The rewind surface's restore halves, re-exported for the CLI.
//!
//! Tier 1 (git snapshot at session start, `git reset` restore) lives in
//! `loom_engine::workspace`; tier 2 (per-boundary pre-images) lives in
//! `loom_kernel::workspace`. Both are shared with the TUI and
//! `loom chat` so no frontend can drift on fork-validity or
//! restore-safety rules.

pub use loom_core::engine::workspace::{
    RestorePlan, apply_recovery, apply_restore, list_recoveries, plan_recovery, plan_restore,
    snapshot_start,
};
pub use loom_core::kernel::workspace::{
    BoundaryRestorePlan, apply_boundary_restore, boundary_restore_summary, plan_boundary_restore,
};
