//! The durable conversation transcript.
//!
//! The transcript is an append-only list of [`Item`]s and the **source of
//! truth** for session state (ADR-004): rebuilding a session means replaying
//! its items, never replaying the event stream. Items are addressed by
//! [`ItemIndex`]; because the list only grows, an index is stable for the
//! life of the session and doubles as the persistence key.
//!
//! Two invariants from the architecture govern this module:
//!
//! 1. **Only committed model output enters the transcript.** Streaming
//!    deltas are provisional; exactly one authoritative
//!    [`AssistantMessage`] per model response is appended, after the
//!    provider reports completion.
//! 2. **Turn commit is atomic (§6.1).** A turn's assistant item and one
//!    result per tool call are appended together or not at all — a turn
//!    containing tool calls is committed only after all tool results exist,
//!    in original tool-call order (§10.1).
//!
//! [`Item`] is intentionally *not* a model `Message`: future items
//! (compaction summaries, task markers, artifacts) will not necessarily be
//! model messages. The `ContextCompiler` owns the projection from items to
//! provider-neutral messages.

use crate::model::StopReason;
#[cfg(test)]
use crate::tool_call::MALFORMED_ARGUMENTS_EXCERPT;
pub use crate::tool_call::{
    MALFORMED_ARGUMENTS_KEY, ToolArguments, ToolArgumentsError, ToolCall, ToolCallId,
    ToolCallIdError, ToolFailure, ToolResult, ToolStatus,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Position of an [`Item`] inside the session transcript.
///
/// Indices are assigned by append order (`0, 1, 2, …`), never reused, and
/// stable for the life of the session — which makes them safe to use as
/// persistence keys and pruning checkpoints.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ItemIndex(u32);

impl ItemIndex {
    /// Returns the index as a `u32` (the persistence `idx` column).
    #[must_use]
    pub fn as_u32(self) -> u32 {
        self.0
    }
}

impl From<u32> for ItemIndex {
    fn from(value: u32) -> Self {
        Self(value)
    }
}

impl std::fmt::Display for ItemIndex {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// One durable entry in the conversation transcript.
///
/// The set of kinds is deliberately small for iteration 1. The enum is
/// `#[non_exhaustive]` so adding entries later (compaction summaries, task
/// markers, artifacts) stays source-compatible for downstream `match`es.
///
/// Stored-transcript compatibility is **forward-only**, matching the
/// store's migration policy: rows written by older code load in newer code,
/// but a newer kind in an older binary fails deserialization loudly rather
/// than being silently dropped.
///
/// Serialized with an internal `kind` tag matching the persistence `kind`
/// column (`user | assistant | tool_result`).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Item {
    /// Input from the user (or a resumed conversation's stored input).
    User {
        /// The raw user text, exactly as received.
        text: String,
    },
    /// A complete, authoritative assistant response.
    ///
    /// Only committed model output becomes an `Assistant` item — streaming
    /// deltas are provisional and never persisted.
    Assistant(AssistantMessage),
    /// The outcome of one tool call, model-visible and persisted even on
    /// failure.
    ToolResult(ToolResult),
}

/// A complete assistant response as committed to the transcript.
///
/// Built by the provider adapter from a finished model response; nothing in
/// here is provisional.
///
/// Part of the event wire format (via `ModelCompleted`): adding a field
/// bumps `EVENT_SCHEMA_VERSION` in `crate::event`. The event form is
/// full-fidelity — including reasoning `provider_data` — so traces carry
/// the same data as the saved session.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AssistantMessage {
    /// The assistant's visible text output.
    pub content: String,
    /// Chain-of-thought text, if the provider emitted any.
    ///
    /// Stored byte-exact as received (no trimming or whitespace
    /// normalisation): replaying reasoning verbatim is a provider contract
    /// once tools are involved, not an optimisation.
    pub reasoning: Option<ReasoningTrace>,
    /// Tool executions the model requested, in the order the model issued
    /// them. Results come back as separate [`Item::ToolResult`] items, one
    /// per call, in the same order.
    pub tool_calls: Vec<ToolCall>,
    /// Why the model stopped generating. Persisted here (not re-derived)
    /// because the context compiler projects on it — e.g.
    /// [`StopReason::ContentFilter`] output stays inspectable in the
    /// transcript but is excluded from later requests.
    pub stop_reason: StopReason,
}

impl AssistantMessage {
    /// A final text answer: no reasoning, no tool calls, ends the turn.
    #[must_use]
    pub fn text(content: impl Into<String>) -> Self {
        Self {
            content: content.into(),
            reasoning: None,
            tool_calls: Vec::new(),
            stop_reason: StopReason::EndTurn,
        }
    }

    /// A message requesting `tool_calls`, without reasoning.
    #[must_use]
    pub fn calling(content: impl Into<String>, tool_calls: Vec<ToolCall>) -> Self {
        Self {
            tool_calls,
            stop_reason: StopReason::ToolCalls,
            ..Self::text(content)
        }
    }
}

/// Provider-neutral reasoning ("thinking") trace attached to an assistant
/// message.
///
/// `text` is human-readable reasoning stored byte-exact. `provider_data`
/// carries opaque provider payloads that must be returned verbatim on
/// replay (e.g. signed thinking blocks); core never interprets it — the
/// context compiler only replays it to the provider that produced it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReasoningTrace {
    /// The reasoning text, exactly as received — no trimming, no
    /// normalisation.
    pub text: String,
    /// Opaque round-trip payload owned by the producing provider.
    pub provider_data: Option<ProviderData>,
}

/// The provider-owned half of a [`ReasoningTrace`].
///
/// `data` is opaque JSON: preserving *value* equality is required,
/// byte-identical re-serialization is not (JSON object key order may
/// differ). Providers that need stricter fidelity must encode it inside
/// the value themselves.
///
/// Part of the event wire format (via `ModelCompleted`): adding a field
/// bumps `EVENT_SCHEMA_VERSION` in `crate::event`. Appears verbatim in
/// `--json` traces — treat shared traces with the same care as session
/// files.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProviderData {
    /// Identifies the provider that owns `data` (e.g. `"deepseek"`).
    pub provider: String,
    /// The opaque payload, replayed verbatim to the same provider.
    pub data: Value,
}

#[cfg(test)]
mod tests;
