use super::*;
use crate::tool::ToolSpec;
use crate::transcript::{ToolCallId, ToolResult, ToolStatus};

#[test]
fn serde_uses_snake_case_names() {
    assert_eq!(
        serde_json::to_string(&StopReason::EndTurn).unwrap(),
        "\"end_turn\""
    );
    assert_eq!(
        serde_json::to_string(&StopReason::ToolCalls).unwrap(),
        "\"tool_calls\""
    );
    assert_eq!(
        serde_json::to_string(&StopReason::ContentFilter).unwrap(),
        "\"content_filter\""
    );
}

#[test]
fn round_trips_every_variant() {
    let all = [
        StopReason::EndTurn,
        StopReason::ToolCalls,
        StopReason::PauseTurn,
        StopReason::MaxTokens,
        StopReason::ContextLimit,
        StopReason::ContentFilter,
    ];
    for reason in all {
        let json = serde_json::to_string(&reason).unwrap();
        let back: StopReason = serde_json::from_str(&json).unwrap();
        assert_eq!(reason, back);
    }
}

/// A stub provider proving the trait is object-safe and matches the
/// architecture's signatures.
struct StubProvider;

impl ModelProvider for StubProvider {
    fn name(&self) -> &'static str {
        "stub"
    }

    fn capabilities(&self, model: &str) -> Option<ModelCapabilities> {
        if model == "known" {
            Some(ModelCapabilities {
                max_context_tokens: 200_000,
                max_output_tokens: Some(8_192),
                tool_calls: true,
                parallel_tool_calls: true,
                reasoning: true,
                supported_efforts: &[],
                can_disable_thinking: false,
            })
        } else {
            None
        }
    }

    fn stream<'a>(&'a self, _request: &'a ModelRequest) -> ModelStream<'a> {
        Box::pin(futures::stream::empty())
    }
}

#[test]
fn provider_trait_is_object_safe() {
    let provider: Box<dyn ModelProvider> = Box::new(StubProvider);
    assert_eq!(provider.name(), "stub");
    assert!(provider.capabilities("known").is_some());
    // Unknown model -> None (agent fails before the first request).
    assert!(provider.capabilities("nope").is_none());
}

#[test]
fn model_capabilities_effort_metadata_defaults_conservatively_and_builds() {
    const EFFORTS: &[ReasoningEffort] = &[
        ReasoningEffort::None,
        ReasoningEffort::Low,
        ReasoningEffort::High,
        ReasoningEffort::Max,
    ];
    let defaults = ModelCapabilities::new(32_000);
    assert_eq!(defaults.supported_efforts, []);
    assert!(!defaults.can_disable_thinking);

    let capabilities = defaults
        .with_supported_efforts(EFFORTS)
        .with_can_disable_thinking(true);
    assert_eq!(capabilities.supported_efforts, EFFORTS);
    assert!(capabilities.can_disable_thinking);
}

#[test]
fn reasoning_effort_strings_cover_picker_values() {
    assert_eq!(ReasoningEffort::None.as_str(), "none");
    assert_eq!(ReasoningEffort::Low.as_str(), "low");
    assert_eq!(ReasoningEffort::High.as_str(), "high");
    assert_eq!(ReasoningEffort::Max.as_str(), "max");
}

#[test]
fn message_roles_and_round_trip() {
    let messages = vec![
        Message::System {
            text: "You are loom.".into(),
        },
        Message::User {
            text: "read Cargo.toml".into(),
        },
        Message::Assistant(AssistantMessage::text("Reading it.")),
        Message::ToolResult(ToolResult::new(
            ToolCallId::try_from("call_1".to_owned()).unwrap(),
            ToolStatus::Success,
            "[package]",
            false,
        )),
    ];
    let expected_roles = ["system", "user", "assistant", "tool_result"];
    for (msg, role) in messages.iter().zip(expected_roles) {
        assert_eq!(msg.role(), role);
    }

    let json = serde_json::to_string(&messages).unwrap();
    let back: Vec<Message> = serde_json::from_str(&json).unwrap();
    assert_eq!(messages, back);

    // The serde role tag matches the role() names.
    assert!(json.contains(r#""role":"system""#));
}

#[test]
fn model_request_round_trips() {
    let request = ModelRequest {
        tools: vec![ToolSpec {
            name: "read_file".into(),
            description: "Read a file.".into(),
            parameters: serde_json::json!({"type": "object"}),
        }],
        max_tokens: Some(1_024),
        reasoning_effort: Some(ReasoningEffort::High),
        ..ModelRequest::new("deepseek-flash", vec![Message::User { text: "hi".into() }])
    };
    let json = serde_json::to_string(&request).unwrap();
    let back: ModelRequest = serde_json::from_str(&json).unwrap();
    assert_eq!(request, back);
}

#[test]
fn old_requests_without_the_prefix_hint_deserialize_to_none() {
    let legacy = r#"{
            "model": "deepseek-flash",
            "messages": [{"role": "user", "text": "hi"}],
            "tools": [],
            "max_tokens": 1024,
            "temperature": null
        }"#;
    let back: ModelRequest = serde_json::from_str(legacy).unwrap();
    assert_eq!(back.stable_prefix_messages, None);
    assert_eq!(back.reasoning_effort, None);
}

#[test]
fn context_editing_hint_round_trips() {
    let request = ModelRequest {
        context_editing: Some(ContextEditingHint {
            trigger_tokens: 30_000,
            keep_tool_uses: 3,
            clear_at_least_tokens: Some(5_000),
            exclude_tools: vec![String::from("scout")],
        }),
        reasoning_effort: Some(ReasoningEffort::Medium),
        ..ModelRequest::new(
            "claude-sonnet-4-5",
            vec![Message::User { text: "hi".into() }],
        )
    };
    let json = serde_json::to_string(&request).unwrap();
    let back: ModelRequest = serde_json::from_str(&json).unwrap();
    assert_eq!(request, back);
}

#[test]
fn absent_context_editing_keeps_serialized_bytes_unchanged() {
    // Default-off must be byte-off: a request without the hint
    // serializes without the key, so every stored artifact and the
    // frozen protocol stay identical until an operator opts in.
    let request = ModelRequest {
        max_tokens: Some(1_024),
        stable_prefix_messages: Some(2),
        ..ModelRequest::new("deepseek-flash", vec![Message::User { text: "hi".into() }])
    };
    let json = serde_json::to_string(&request).unwrap();
    assert!(!json.contains("context_editing"));
    assert!(!json.contains("reasoning_effort"));
    // Legacy bytes (pre-hint) deserialize with the hint off.
    let legacy = r#"{
            "model": "deepseek-flash",
            "messages": [{"role": "user", "text": "hi"}],
            "tools": [],
            "max_tokens": 1024,
            "temperature": null,
            "stable_prefix_messages": 2
        }"#;
    let back: ModelRequest = serde_json::from_str(legacy).unwrap();
    assert_eq!(back.context_editing, None);
}

#[test]
fn retryability_table_matches_architecture() {
    // Retryable (§6.3): rate_limited, overloaded, transport, server.
    assert!(ModelErrorKind::RateLimited.is_retryable());
    assert!(ModelErrorKind::Overloaded.is_retryable());
    assert!(ModelErrorKind::Transport.is_retryable());
    assert!(ModelErrorKind::Server.is_retryable());

    // Never retried: everything else.
    assert!(!ModelErrorKind::Auth.is_retryable());
    assert!(!ModelErrorKind::InvalidRequest.is_retryable());
    assert!(!ModelErrorKind::ContextOverflow.is_retryable());
    assert!(!ModelErrorKind::QuotaExhausted.is_retryable());
    assert!(!ModelErrorKind::Protocol.is_retryable());
    assert!(!ModelErrorKind::Cancelled.is_retryable());
}

#[test]
fn model_error_carries_kind_message_and_retry_after() {
    let err = ModelError::new(ModelErrorKind::RateLimited, "slow down")
        .with_retry_after(std::time::Duration::from_secs(7));
    assert!(err.is_retryable());
    assert_eq!(err.retry_after, Some(std::time::Duration::from_secs(7)));
    assert_eq!(err.to_string(), "[rate_limited] slow down");

    let fatal = ModelError::new(ModelErrorKind::Auth, "bad key");
    assert!(!fatal.is_retryable());
    assert!(fatal.retry_after.is_none());
}

#[test]
fn display_always_matches_serde_name() {
    // The hand-written Display table and #[serde(rename_all)] must
    // agree for every kind. `_assert_listed` below makes this list
    // exhaustive by construction: adding a variant without extending
    // it fails to compile (the enum is #[non_exhaustive], which only
    // affects other crates).
    let all = [
        ModelErrorKind::Auth,
        ModelErrorKind::InvalidRequest,
        ModelErrorKind::ContextOverflow,
        ModelErrorKind::RateLimited,
        ModelErrorKind::Overloaded,
        ModelErrorKind::QuotaExhausted,
        ModelErrorKind::Transport,
        ModelErrorKind::Server,
        ModelErrorKind::Protocol,
        ModelErrorKind::Cancelled,
    ];
    for kind in all {
        let serde_name = serde_json::to_value(kind).unwrap();
        assert_eq!(
            serde_name.as_str().unwrap(),
            kind.to_string(),
            "Display and serde disagree for {kind:?}"
        );
    }
}

// Compile error here if a variant is added but not listed above.
fn _assert_listed(kind: ModelErrorKind) {
    match kind {
        ModelErrorKind::Auth
        | ModelErrorKind::InvalidRequest
        | ModelErrorKind::ContextOverflow
        | ModelErrorKind::RateLimited
        | ModelErrorKind::Overloaded
        | ModelErrorKind::QuotaExhausted
        | ModelErrorKind::Transport
        | ModelErrorKind::Server
        | ModelErrorKind::Protocol
        | ModelErrorKind::Cancelled => {}
    }
}

#[test]
fn completed_event_carries_authoritative_response() {
    let response = ModelResponse {
        message: AssistantMessage::text("done"),
        usage: Usage {
            input_tokens: 10,
            output_tokens: 5,
            cached_input_tokens: Some(2),
            thinking_tokens: None,
            cache_creation_input_tokens: None,
            cost_usd: None,
        },
    };
    // Stop reason is reachable through the message, where the
    // transcript persists it.
    assert_eq!(response.message.stop_reason, StopReason::EndTurn);

    let event = ModelEvent::Completed(response);
    let ModelEvent::Completed(back) = event else {
        panic!("must be Completed");
    };
    assert_eq!(back.usage.input_tokens, 10);
}

#[test]
fn a_request_extends_another_only_when_the_whole_prefix_is_intact() {
    let user = |text: &str| Message::User {
        text: text.to_owned(),
    };
    let first = ModelRequest::new("m", vec![user("a"), user("b")]);
    let grown = ModelRequest::new("m", vec![user("a"), user("b"), user("c")]);
    assert!(grown.extends(&first));
    assert!(
        !first.extends(&grown),
        "a dropped message breaks the prefix"
    );

    // Same length as `b`, so a token count could not tell them apart.
    let rewritten = ModelRequest::new("m", vec![user("a"), user("x"), user("c")]);
    assert!(!rewritten.extends(&first));

    let retooled = ModelRequest {
        tools: vec![ToolSpec {
            name: "t".to_owned(),
            description: String::new(),
            parameters: serde_json::json!({}),
        }],
        ..grown
    };
    assert!(!retooled.extends(&first));
}
