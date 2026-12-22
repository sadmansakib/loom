//! Provider-neutral model abstractions.
//!
//! This module owns everything that describes a conversation with a language
//! model: the request shape ([`ModelRequest`], [`Message`]), the streaming
//! seam ([`ModelProvider`], [`ModelStream`], [`ModelEvent`]), the
//! authoritative result ([`ModelResponse`]), a model's descriptive
//! capabilities ([`ModelCapabilities`]), and error classification
//! ([`ModelError`], [`ModelErrorKind`]).
//!
//! Nothing here mentions a concrete provider: wire formats
//! (OpenAI-compatible, Anthropic, …) are translated by adapters in
//! `loom-providers` before values of these types exist.

use crate::transcript::AssistantMessage;
use serde::{Deserialize, Serialize};

mod request;
pub use request::*;

/// Token accounting for one model request, or accumulated over a task.
///
/// Provider adapters fill this from the wire response; the agent loop sums
/// it per task. `cached_input_tokens` is `Option` because not every
/// provider reports cache hits. `cost_usd` is `Option` for the same reason:
/// only providers that price per request report it (`OpenRouter` returns the
/// actual charge for both free — `0.0` — and paid models).
///
/// Part of the event wire format (via `ModelCompleted`): adding a field
/// bumps `EVENT_SCHEMA_VERSION` in `crate::event`.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct Usage {
    /// Tokens in the request prompt — the *full* prompt, whether or
    /// not part of it was served from a provider-side cache.
    /// Invariant: `cached_input_tokens ⊆ input_tokens` (and on the
    /// Anthropic wire, `cache_creation_input_tokens ⊆ input_tokens`
    /// as well). The `OpenAI` family's `prompt_tokens` already includes
    /// the cached share; the Anthropic wire sums its three input
    /// counters to the same meaning.
    pub input_tokens: u64,
    /// Tokens the model generated.
    pub output_tokens: u64,
    /// Prompt tokens served from a provider-side cache, if reported.
    pub cached_input_tokens: Option<u64>,
    /// Tokens the model spent on reasoning/thinking, if the provider
    /// reports them separately (Anthropic
    /// `usage.output_tokens_details.thinking_tokens`, OpenAI-family
    /// `completion_tokens_details.reasoning_tokens`).
    ///
    /// These are already counted in [`Usage::output_tokens`]; the field
    /// is an attribution split, not an addition.
    #[serde(default)]
    pub thinking_tokens: Option<u64>,
    /// Prompt tokens written to a provider-side cache on this request,
    /// if reported (Anthropic `cache_creation_input_tokens`). Providers
    /// typically bill cache writes above the base input rate, so cost
    /// realism needs this alongside [`Usage::cached_input_tokens`].
    #[serde(default)]
    pub cache_creation_input_tokens: Option<u64>,
    /// The provider-reported charge for this request in US dollars, if
    /// reported. Absent means "not reported", not "free".
    ///
    /// `serde(default)` keeps pre-cost persisted events deserializable.
    #[serde(default)]
    pub cost_usd: Option<f64>,
}

impl std::ops::Add for Usage {
    type Output = Usage;

    /// Sums two usage records. Cache hits merge per the accumulation
    /// rules: `Some(a) + Some(b) = Some(a + b)`, and a single `Some` wins
    /// over `None`. Note this means a total built from a mix of
    /// providers that do and don't report cache hits shows a partial
    /// count; consumers comparing cache ratios must account for that.
    /// `cost_usd` merges the same way (a task mixing a cost-reporting
    /// provider with one that reports nothing shows a partial total).
    fn add(self, rhs: Usage) -> Usage {
        Usage {
            input_tokens: self.input_tokens + rhs.input_tokens,
            output_tokens: self.output_tokens + rhs.output_tokens,
            cached_input_tokens: match (self.cached_input_tokens, rhs.cached_input_tokens) {
                (Some(a), Some(b)) => Some(a + b),
                (Some(a), None) | (None, Some(a)) => Some(a),
                (None, None) => None,
            },
            thinking_tokens: match (self.thinking_tokens, rhs.thinking_tokens) {
                (Some(a), Some(b)) => Some(a + b),
                (Some(a), None) | (None, Some(a)) => Some(a),
                (None, None) => None,
            },
            cache_creation_input_tokens: match (
                self.cache_creation_input_tokens,
                rhs.cache_creation_input_tokens,
            ) {
                (Some(a), Some(b)) => Some(a + b),
                (Some(a), None) | (None, Some(a)) => Some(a),
                (None, None) => None,
            },
            cost_usd: match (self.cost_usd, rhs.cost_usd) {
                (Some(a), Some(b)) => Some(a + b),
                (Some(a), None) | (None, Some(a)) => Some(a),
                (None, None) => None,
            },
        }
    }
}

/// Why the model stopped generating in a response that completed
/// successfully.
///
/// A stop reason describes *only* the model's own stopping condition. It is
/// deliberately distinct from failure modes that are not the model's
/// decision at all:
///
/// - cancellation is signalled by a `CancellationToken`, not a stop reason;
/// - protocol / transport failures are `ModelError`s (e.g. `DeepSeek`'s
///   `finish_reason: "aborted"` is a transport error and
///   `"insufficient_system_resource"` an overload, not stop reasons).
///
/// Semantics (iteration 1):
///
/// | Variant | Loop behaviour |
/// |---|---|
/// | [`StopReason::EndTurn`] | terminal success |
/// | [`StopReason::ToolCalls`] | continue the loop, execute the calls |
/// | [`StopReason::PauseTurn`] | continue the paused response, within the continuation cap |
/// | [`StopReason::MaxTokens`] | task failure (continuation recovery later) |
/// | [`StopReason::ContextLimit`] | task failure (compaction recovery later) |
/// | [`StopReason::ContentFilter`] | task failure |
///
/// Normalization from raw wire `finish_reason` values (e.g. `"stop"` emitted
/// alongside tool calls) is the **adapter's** duty; core only ever sees
/// structurally consistent values: `ToolCalls` without calls or `EndTurn`
/// with calls is a protocol error.
///
/// "No tool calls" is *not* synonymous with success — completion is decided
/// from this value and task state.
///
/// Part of the event wire format (via `ModelCompleted`): adding a variant
/// bumps `EVENT_SCHEMA_VERSION`.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StopReason {
    /// The model finished its answer; no further work was requested.
    EndTurn,
    /// The model requested tool executions before continuing.
    ToolCalls,
    /// The provider paused a long-running assistant response and expects it
    /// to be continued in a subsequent request.
    PauseTurn,
    /// Generation hit the output token limit.
    ///
    /// Partial tool-call arguments are discarded by the adapter and never
    /// executed when this is the stop reason.
    MaxTokens,
    /// The request exceeded the model's context window.
    ContextLimit,
    /// The model's output was blocked by a content filter.
    ///
    /// Persisted in the transcript (inspectable) but excluded from context
    /// compilation for later requests.
    ContentFilter,
}

/// One event from a streaming model request.
///
/// Streamed deltas are **provisional** (§6.3): they exist for live display
/// only and are never committed to the transcript. The single
/// [`ModelEvent::Completed`] at the end of a successful stream is the only
/// authoritative output. A successful stream yields exactly one
/// `Completed` as its final item — anything after it, or end-of-stream
/// without it, is an error.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
// `Completed` is the authoritative payload and dominates the enum's
// size; boxing it is a public API change (every provider matches on
// this variant) with no measured win. Allowed after clippy 1.98 began
// flagging it (only under workspace feature unification).
#[allow(clippy::large_enum_variant)]
pub enum ModelEvent {
    /// A fragment of visible assistant text, for display only.
    TextDelta(String),
    /// A fragment of reasoning text, for display only.
    ReasoningDelta(String),
    /// The authoritative end of a successful request: complete content,
    /// fully-assembled tool calls, stop reason, and usage. Consumers never
    /// reconstruct this from deltas.
    Completed(ModelResponse),
}

/// The authoritative result of one successful model request (§6.2).
///
/// Carried as the final [`ModelEvent::Completed`]. The stop reason is
/// reachable as `message.stop_reason` — it is part of the assistant message
/// because the transcript persists it there (§4).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModelResponse {
    /// The complete assistant message, exactly as it will be offered to the
    /// transcript.
    pub message: AssistantMessage,
    /// Token accounting for this request, as reported by the provider.
    pub usage: Usage,
}

impl From<AssistantMessage> for ModelResponse {
    /// A response with no reported usage.
    fn from(message: AssistantMessage) -> Self {
        Self {
            message,
            usage: Usage::default(),
        }
    }
}

/// Stable classification of a model request failure (§6.2).
///
/// Retry decisions are made on this classification (plus provider metadata
/// like `retry_after`), never by matching error strings. Classification is
/// set by the provider adapter when the error is built.
///
/// Part of the event wire format (via `ModelRetry`): adding a variant
/// bumps `EVENT_SCHEMA_VERSION` in `crate::event`.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelErrorKind {
    /// Authentication failed (bad or expired credentials).
    Auth,
    /// The request itself was malformed or unsupported. Never retried.
    InvalidRequest,
    /// The request exceeded the model's context window. Never retried
    /// (future: compaction recovery).
    ContextOverflow,
    /// Rate limited by the provider. Retryable, honouring `retry_after`.
    RateLimited,
    /// The provider reports overload. Retryable.
    Overloaded,
    /// The account's quota is exhausted. Never retried.
    QuotaExhausted,
    /// Network / connection failure, including liveness timeouts
    /// (§6.3). Retryable.
    Transport,
    /// The provider returned a server-side error. Retryable.
    Server,
    /// The provider's response violated the protocol contract (e.g.
    /// `finish_reason: "tool_calls"` with zero calls). Never retried.
    Protocol,
    /// The request was cancelled. Never retried — a cancelled request is
    /// not a failure to recover from.
    ///
    /// Built **only by the core**, after the task's cancellation token
    /// wins the `select!` against the stream (§6.6). Adapters never emit
    /// this kind: their cancellation path is the stream being dropped,
    /// and a dropped stream can no longer yield items.
    Cancelled,
}

impl ModelErrorKind {
    /// Whether the retry policy may retry a failure of this kind (§6.3):
    /// `rate_limited`, `overloaded`, `transport`, `server` are retryable;
    /// every other kind is terminal for the request.
    #[must_use]
    pub fn is_retryable(self) -> bool {
        matches!(
            self,
            ModelErrorKind::RateLimited
                | ModelErrorKind::Overloaded
                | ModelErrorKind::Transport
                | ModelErrorKind::Server
        )
    }
}

impl std::fmt::Display for ModelErrorKind {
    /// Renders the stable `snake_case` name, matching the serde form, so
    /// `ModelError`'s Display (e.g. `[rate_limited] …`) lines up with
    /// serialized values.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let name = match self {
            ModelErrorKind::Auth => "auth",
            ModelErrorKind::InvalidRequest => "invalid_request",
            ModelErrorKind::ContextOverflow => "context_overflow",
            ModelErrorKind::RateLimited => "rate_limited",
            ModelErrorKind::Overloaded => "overloaded",
            ModelErrorKind::QuotaExhausted => "quota_exhausted",
            ModelErrorKind::Transport => "transport",
            ModelErrorKind::Server => "server",
            ModelErrorKind::Protocol => "protocol",
            ModelErrorKind::Cancelled => "cancelled",
        };
        write!(f, "{name}")
    }
}

/// A model request failure with its stable classification (§6.2).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("[{kind}] {message}")]
pub struct ModelError {
    /// Stable classification; the retry policy reads only this (plus
    /// `retry_after`).
    pub kind: ModelErrorKind,
    /// Human-readable detail from the provider, for logs and the CLI.
    pub message: String,
    /// Provider-supplied hint for when a retry may proceed, overriding the
    /// policy's computed backoff (§6.3).
    pub retry_after: Option<std::time::Duration>,
    /// HTTP status that produced this failure, when it came from a response.
    ///
    /// Adapters must set this through [`ModelError::with_http_status`] rather
    /// than leaving the status only in [`ModelError::message`]: the TUI and
    /// other consumers render it as structured metadata.
    pub http_status: Option<u16>,
}

impl ModelError {
    /// Builds an error of the given kind with a detail message.
    pub fn new(kind: ModelErrorKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
            retry_after: None,
            http_status: None,
        }
    }

    /// Attaches a `retry_after` hint (builder style).
    #[must_use]
    pub fn with_retry_after(mut self, retry_after: std::time::Duration) -> Self {
        self.retry_after = Some(retry_after);
        self
    }

    /// Attaches the HTTP status that produced this failure (builder style).
    #[must_use]
    pub fn with_http_status(mut self, http_status: u16) -> Self {
        self.http_status = Some(http_status);
        self
    }

    /// Convenience: whether the retry policy may retry this failure.
    #[must_use]
    pub fn is_retryable(&self) -> bool {
        self.kind.is_retryable()
    }
}

/// A lazily-streaming model response (§2).
///
/// `BoxStream` is the async seam: providers return this from
/// [`ModelProvider::stream`] and callers poll it with ordinary stream
/// combinators. Nothing is sent until the first poll; dropping the stream
/// cancels the underlying request (§6.6) — that drop is the only
/// cancellation path for model requests.
pub type ModelStream<'a> = futures::stream::BoxStream<'a, Result<ModelEvent, ModelError>>;

/// The provider seam (§2): everything the agent loop knows about a model
/// backend.
///
/// Implementations live in `loom-providers` (e.g. the `DeepSeek` adapter); the
/// core depends only on this trait. Cancellation is by *dropping* the
/// returned stream — no token is passed in (§6.6), so the trait carries no
/// redundant cancellation path.
pub trait ModelProvider: Send + Sync {
    /// Short provider identifier (e.g. `"deepseek"`), used in tracing and
    /// config.
    fn name(&self) -> &str;

    /// Capabilities of one model served by this provider.
    /// `None` = model unknown to the provider; the agent then uses the
    /// configured fallback or fails before the first request (§6.4).
    fn capabilities(&self, model: &str) -> Option<ModelCapabilities>;

    /// The authority `capabilities` answers from, for the trace's
    /// `CapabilitiesResolved` event (v8): the static provider table by
    /// default; an adapter whose rows come from elsewhere (replay
    /// derives them from the recording) says so here.
    fn capability_source(&self) -> &'static str {
        "provider-table"
    }

    /// Longest silent gap the adapter tolerates on an open stream, in
    /// milliseconds; `None` when the adapter enforces no liveness window.
    ///
    /// Display metadata for the retry screen, not a retry knob: the
    /// adapter turns the window's expiry into a retryable
    /// [`ModelErrorKind::Transport`] failure on its own.
    fn idle_timeout_millis(&self) -> Option<u64> {
        None
    }

    /// Starts a request and returns its event stream.
    ///
    /// Lazy: nothing is sent until first poll. Dropping the stream cancels
    /// the request (§6.6). A successful stream ends with exactly one
    /// [`ModelEvent::Completed`] as its final item.
    fn stream<'a>(&'a self, request: &'a ModelRequest) -> ModelStream<'a>;
}

#[cfg(test)]
mod tests;
