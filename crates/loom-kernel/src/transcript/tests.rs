use super::*;
use crate::tool::{CommandEffect, ToolEffects};

/// Builds a representative assistant message exercising every nested
/// type at once.
fn sample_assistant() -> AssistantMessage {
    AssistantMessage {
        content: "Reading the file now.".into(),
        reasoning: Some(ReasoningTrace {
            text: "  user wants config …\n\todd whitespace + ünicode ✓ ".into(),
            provider_data: Some(ProviderData {
                provider: "deepseek".into(),
                data: serde_json::json!({"signature": "abc123", "nested": {"b": 1, "a": 2}}),
            }),
        }),
        tool_calls: vec![ToolCall {
            id: ToolCallId::try_from("call_1".to_string()).unwrap(),
            name: "read_file".into(),
            arguments: ToolArguments::try_from(serde_json::json!({"path": "Cargo.toml"})).unwrap(),
        }],
        stop_reason: StopReason::ToolCalls,
    }
}

#[test]
fn assistant_item_round_trips_losslessly() {
    let item = Item::Assistant(sample_assistant());
    let json = serde_json::to_string(&item).unwrap();
    let back: Item = serde_json::from_str(&json).unwrap();
    assert_eq!(item, back);
}

#[test]
fn reasoning_text_survives_byte_exact() {
    // §4.2: no trimming, no normalisation — odd whitespace and
    // unicode must survive transcript -> serde -> transcript
    // byte-identical.
    let text = " \t leading … trailing \n\r\n\u{00a0}ünïcode ✓ ";
    let trace = ReasoningTrace {
        text: text.into(),
        provider_data: None,
    };
    let json = serde_json::to_string(&trace).unwrap();
    let back: ReasoningTrace = serde_json::from_str(&json).unwrap();
    assert_eq!(back.text, text);
    assert_eq!(back.text.len(), text.len());
}

#[test]
fn item_serializes_with_kind_tag() {
    // The `kind` tag must line up with the persistence `kind` column.
    let user = serde_json::to_value(Item::User { text: "hi".into() }).unwrap();
    assert_eq!(user["kind"], "user");
    assert_eq!(user["text"], "hi");

    let assistant = serde_json::to_value(Item::Assistant(sample_assistant())).unwrap();
    assert_eq!(assistant["kind"], "assistant");

    let result = serde_json::to_value(Item::ToolResult(ToolResult::new(
        ToolCallId::try_from("call_1".to_string()).unwrap(),
        ToolStatus::Success,
        "file contents",
        false,
    )))
    .unwrap();
    assert_eq!(result["kind"], "tool_result");
    assert_eq!(result["call_id"], "call_1");
}

#[test]
fn malformed_arguments_excerpt_never_splits_a_multibyte_char() {
    // 399 ASCII bytes then a multi-byte char: the 400-byte cut
    // lands mid-character. The naive byte slice panics here.
    let raw = format!("{}é…", "a".repeat(399));
    assert!(raw.len() > MALFORMED_ARGUMENTS_EXCERPT);
    let args = ToolArguments::malformed(&raw);
    let excerpt = args[MALFORMED_ARGUMENTS_KEY].as_str().unwrap();
    let head = excerpt.strip_suffix("[truncated]").unwrap_or(excerpt);
    assert!(raw.starts_with(head));
    assert!(head.len() <= MALFORMED_ARGUMENTS_EXCERPT);

    // Same shape with an emoji straddling the cut.
    let emoji = format!("{}😀", "b".repeat(398));
    let args = ToolArguments::malformed(&emoji);
    let excerpt = args[MALFORMED_ARGUMENTS_KEY].as_str().unwrap();
    assert!(excerpt.ends_with("[truncated]"));
    let head = excerpt.strip_suffix("[truncated]").unwrap();
    assert!(emoji.starts_with(head));
    assert!(head.len() <= MALFORMED_ARGUMENTS_EXCERPT);
}

#[test]
fn tool_call_persists_provider_neutral_shape() {
    // Canonical persisted form: bare id/name/object-arguments — no
    // OpenAI-style {"type":"function","function":{…}} wrapper.
    let call = ToolCall {
        id: ToolCallId::try_from("call_123".to_string()).unwrap(),
        name: "read_file".into(),
        arguments: ToolArguments::try_from(serde_json::json!({"path": "src/main.rs"})).unwrap(),
    };
    let json = serde_json::to_value(&call).unwrap();
    assert_eq!(json["id"], "call_123");
    assert_eq!(json["name"], "read_file");
    assert_eq!(json["arguments"]["path"], "src/main.rs");
    assert!(json.get("type").is_none());
    assert!(json.get("function").is_none());
    assert!(json.get("index").is_none());
}

#[test]
fn tool_call_round_trips_value_arguments() {
    // ToolArguments wraps a serde_json::Value and guarantees it is an
    // object; deep/nested structures survive serialization by value
    // equality (formatting need not survive).
    let call = ToolCall {
        id: ToolCallId::try_from("c9".to_string()).unwrap(),
        name: "search".into(),
        arguments: ToolArguments::try_from(serde_json::json!({
            "query": "ünicode ✓",
            "opts": {"case_sensitive": false, "depth": 3},
        }))
        .unwrap(),
    };
    let json = serde_json::to_string(&call).unwrap();
    let back: ToolCall = serde_json::from_str(&json).unwrap();
    assert_eq!(call, back);
}

#[test]
fn tool_result_takes_call_id_directly() {
    // Strong correlation: call.id flows into result.call_id with no
    // ambiguous string handling.
    let call = ToolCall {
        id: ToolCallId::try_from("call_77".to_string()).unwrap(),
        name: "read_file".into(),
        arguments: ToolArguments::try_from(serde_json::json!({"path": "x"})).unwrap(),
    };
    let result = ToolResult::new(call.id.clone(), ToolStatus::Success, "ok", false);
    assert_eq!(result.call_id, call.id);
    assert_eq!(result.call_id.as_str(), "call_77");
}

#[test]
fn duplicate_calls_stay_distinguishable() {
    // Same tool, identical arguments, different ids — both are valid
    // distinct invocations.
    let make = |id: &str| ToolCall {
        id: ToolCallId::try_from(id.to_string()).unwrap(),
        name: "search".into(),
        arguments: ToolArguments::try_from(serde_json::json!({"q": "rust"})).unwrap(),
    };
    let a = make("call_1");
    let b = make("call_2");
    assert_ne!(a, b, "identical calls must differ by id");
    assert_eq!(a.name, b.name);
    assert_eq!(a.arguments, b.arguments);
}

#[test]
fn tool_call_id_rejects_empty_on_every_path() {
    // Construction path.
    assert!(matches!(
        ToolCallId::try_from(String::new()),
        Err(ToolCallIdError::Empty)
    ));
    // Load path: a stored empty id fails deserialization loudly.
    assert!(serde_json::from_str::<ToolCallId>("\"\"").is_err());
    // Non-empty ids pass through unchanged, whatever they contain.
    let id = ToolCallId::try_from("call_…✓".to_string()).unwrap();
    assert_eq!(id.as_str(), "call_…✓");
}

#[test]
fn tool_arguments_reject_non_objects_on_every_path() {
    // Construction path: every non-object JSON kind is rejected.
    for bad in [
        Value::Null,
        Value::Bool(true),
        serde_json::json!(3),
        serde_json::json!("str"),
        serde_json::json!([1, 2]),
    ] {
        assert!(
            ToolArguments::try_from(bad).is_err(),
            "non-object arguments must be rejected"
        );
    }
    // Load path: a corrupted row (array arguments) fails at
    // deserialization, before any tool code indexes into it.
    let json = r#"{"id":"c1","name":"t","arguments":[1,2]}"#;
    assert!(serde_json::from_str::<ToolCall>(json).is_err());
    // Objects are accepted and deref gives key access.
    let args = ToolArguments::try_from(serde_json::json!({"path": "x"})).unwrap();
    assert_eq!(args["path"], "x");
}

#[test]
fn tool_status_is_copy_eq_hash() {
    use std::collections::hash_map::DefaultHasher;
    use std::hash::{Hash, Hasher};

    let hash = |s: ToolStatus| {
        let mut h = DefaultHasher::new();
        s.hash(&mut h);
        h.finish()
    };
    assert_eq!(hash(ToolStatus::Success), hash(ToolStatus::Success));

    // Copy: `b` is a bitwise duplicate, `a` stays usable.
    let a = ToolStatus::Error(ToolFailure::Timeout);
    let b = a;
    assert_eq!(a, b);
}

#[test]
fn transcript_replay_preserves_tool_calls() {
    // Full replay path: committed assistant message -> serde -> back,
    // every call keeps id, name, arguments.
    let original = Item::Assistant(AssistantMessage::calling(
        "done",
        vec![
            ToolCall {
                id: ToolCallId::try_from("call_a".to_string()).unwrap(),
                name: "read_file".into(),
                arguments: ToolArguments::try_from(serde_json::json!({"path": "a.rs"})).unwrap(),
            },
            ToolCall {
                id: ToolCallId::try_from("call_b".to_string()).unwrap(),
                name: "read_file".into(),
                arguments: ToolArguments::try_from(serde_json::json!({"path": "b.rs"})).unwrap(),
            },
        ],
    ));

    let json = serde_json::to_string(&original).unwrap();
    let replayed: Item = serde_json::from_str(&json).unwrap();

    let Item::Assistant(msg) = replayed else {
        panic!("expected assistant item");
    };
    assert_eq!(msg.tool_calls.len(), 2);
    assert_eq!(msg.tool_calls[0].id.as_str(), "call_a");
    assert_eq!(msg.tool_calls[0].name, "read_file");
    assert_eq!(msg.tool_calls[0].arguments["path"], "a.rs");
    assert_eq!(msg.tool_calls[1].id.as_str(), "call_b");
    assert_eq!(msg.tool_calls[1].arguments["path"], "b.rs");
}

#[test]
fn every_tool_status_round_trips() {
    let statuses = [
        ToolStatus::Success,
        ToolStatus::Error(ToolFailure::UnknownTool),
        ToolStatus::Error(ToolFailure::NotExposed),
        ToolStatus::Error(ToolFailure::InvalidInput),
        ToolStatus::Error(ToolFailure::Execution),
        ToolStatus::Error(ToolFailure::Timeout),
        ToolStatus::Cancelled { started: true },
        ToolStatus::Cancelled { started: false },
    ];
    for status in statuses {
        let json = serde_json::to_string(&status).unwrap();
        let back: ToolStatus = serde_json::from_str(&json).unwrap();
        assert_eq!(status, back, "round trip failed for {json}");
    }
}

#[test]
fn cancelled_status_serializes_started_flag() {
    let json = serde_json::to_value(ToolStatus::Cancelled { started: false }).unwrap();
    assert_eq!(json["cancelled"]["started"], false);
}

#[test]
fn item_index_transparent_and_ordered() {
    let a = ItemIndex::from(41u32);
    let b = ItemIndex::from(42u32);
    assert!(a < b);
    assert_eq!(a.as_u32(), 41);
    assert_eq!(a.to_string(), "41");
    assert_eq!(serde_json::to_string(&a).unwrap(), "41");
    let back: ItemIndex = serde_json::from_str("41").unwrap();
    assert_eq!(a, back);
}

#[test]
fn tool_result_effects_round_trip() {
    let effects = ToolEffects::none()
        .with_file_written("src/lib.rs")
        .with_file_deleted("src/old.rs")
        .with_command(CommandEffect::new(
            "cargo",
            vec!["test".to_owned()],
            Some(0),
        ));
    let mut result = ToolResult::new(
        ToolCallId::try_from("call_1".to_string()).unwrap(),
        ToolStatus::Success,
        "wrote src/lib.rs",
        false,
    );
    result.effects = effects.clone();
    let json = serde_json::to_string(&result).unwrap();
    let back: ToolResult = serde_json::from_str(&json).unwrap();
    assert_eq!(back.effects, effects);
}

#[test]
fn effects_default_to_empty_when_a_record_predates_them() {
    let legacy = serde_json::json!({
        "call_id": "call_1",
        "status": "success",
        "content": "ok",
        "truncated": false,
    });
    let result: ToolResult = serde_json::from_value(legacy).unwrap();
    assert!(result.effects.is_empty());
}
