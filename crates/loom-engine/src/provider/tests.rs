use super::*;

#[test]
fn anthropic_resolves_a_current_model() {
    let mut config = crate::engine::test_config();
    config.provider = "anthropic".to_owned();
    config.model = "claude-opus-5-5".to_owned();
    let handle = build(&config, "key").expect("builds");
    assert_eq!(handle.capabilities.max_context_tokens, 1_000_000);
    assert_eq!(handle.capabilities.max_output_tokens, Some(128_000));
    assert!(handle.capabilities.reasoning);
    assert!(handle.capabilities.tool_calls);
}

#[test]
fn anthropic_accepts_models_without_reasoning() {
    // Unlike DeepSeek, the adapter sends no reasoning parameter, so a
    // non-thinking entry is a configuration choice, not an error.
    let mut config = crate::engine::test_config();
    config.provider = "anthropic".to_owned();
    config.model = "claude-haiku-4-5".to_owned();
    let handle = build(&config, "key").expect("builds");
    assert!(!handle.capabilities.reasoning);
    assert_eq!(handle.capabilities.max_context_tokens, 200_000);
}

#[test]
fn anthropic_model_outside_the_table_is_unknown() {
    let mut config = crate::engine::test_config();
    config.provider = "anthropic".to_owned();
    config.model = "claude-opus-5".to_owned(); // dateless alias
    let error = build(&config, "key").expect_err("must reject");
    assert!(matches!(error, EngineError::UnknownModel { .. }));
}

#[test]
fn unknown_provider_is_rejected() {
    let mut config = crate::engine::test_config();
    config.provider = "nope".to_owned();
    let error = build(&config, "key").expect_err("must reject");
    assert!(matches!(error, EngineError::UnknownProvider(name) if name == "nope"));
}

#[test]
fn openrouter_without_catalog_fails_loudly() {
    let mut config = crate::engine::test_config();
    config.provider = "openrouter".to_owned();
    config.catalog = None;
    let error = build(&config, "key").expect_err("must reject");
    assert!(matches!(error, EngineError::CatalogMissing { .. }));
}

#[test]
fn openrouter_catalog_resolves_capabilities() {
    let mut config = crate::engine::test_config();
    config.provider = "openrouter".to_owned();
    config.model = "vendor/model:free".to_owned();
    config.catalog = Some(ProviderCatalog::OpenRouter(
        loom_providers::parse_catalog(
            r#"{"data":[{"id":"vendor/model:free","context_length":200000,
                    "pricing":{"prompt":"0","completion":"0"},
                    "supported_parameters":["tools"]}]}"#,
            1,
        )
        .expect("fixture"),
    ));
    let handle = build(&config, "key").expect("builds");
    assert_eq!(handle.capabilities.max_context_tokens, 200_000);
    assert!(handle.capabilities.tool_calls);
}

#[test]
fn openrouter_model_outside_catalog_is_unknown() {
    let mut config = crate::engine::test_config();
    config.provider = "openrouter".to_owned();
    config.model = "vendor/missing".to_owned();
    config.catalog = Some(ProviderCatalog::OpenRouter(
        loom_providers::parse_catalog(r#"{"data":[{"id":"other","context_length":100000}]}"#, 1)
            .expect("fixture"),
    ));
    let error = build(&config, "key").expect_err("must reject");
    assert!(matches!(error, EngineError::UnknownModel { .. }));
}

#[test]
fn models_below_the_pruning_floor_are_rejected() {
    let mut config = crate::engine::test_config();
    config.provider = "openrouter".to_owned();
    config.model = "vendor/tiny".to_owned();
    config.catalog = Some(ProviderCatalog::OpenRouter(
        loom_providers::parse_catalog(
            r#"{"data":[{"id":"vendor/tiny","context_length":8192}]}"#,
            1,
        )
        .expect("fixture"),
    ));
    let error = build(&config, "key").expect_err("must reject");
    assert!(matches!(
        error,
        EngineError::ModelWindowTooSmall { tokens: 8192, .. }
    ));
}

fn custom_catalog_config(model: &str, body: &str) -> crate::engine::EngineConfig {
    let mut config = crate::engine::test_config();
    config.provider = "custom".to_owned();
    config.model = model.to_owned();
    config.base_url = Some("http://gateway.test/v1".to_owned());
    config.catalog = Some(ProviderCatalog::Custom(
        loom_providers::parse_custom_catalog(body, "http://gateway.test/v1/models", 1)
            .expect("fixture"),
    ));
    config
}

#[test]
fn custom_resolves_capabilities_with_defaults_for_silent_fields() {
    let config = custom_catalog_config("bare", r#"[{"id": "bare"}]"#);
    let handle = build(&config, "key").expect("builds");
    assert_eq!(
        handle.capabilities.max_context_tokens,
        loom_providers::DEFAULT_CONTEXT_TOKENS
    );
    assert_eq!(handle.capabilities.max_output_tokens, None);
    assert!(handle.capabilities.tool_calls);
    assert!(!handle.capabilities.parallel_tool_calls);
    assert!(!handle.capabilities.reasoning);
}

#[test]
fn custom_resolves_advertised_fields() {
    let config = custom_catalog_config(
        "full",
        r#"[{"id": "full", "context_window": 200000,
                 "max_output_tokens": 8192,
                 "supported_parameters": ["tools", "parallel_tool_calls", "reasoning"]}]"#,
    );
    let handle = build(&config, "key").expect("builds");
    assert_eq!(handle.capabilities.max_context_tokens, 200_000);
    assert_eq!(handle.capabilities.max_output_tokens, Some(8192));
    assert!(handle.capabilities.tool_calls);
    assert!(handle.capabilities.parallel_tool_calls);
    assert!(handle.capabilities.reasoning);
}

#[test]
fn custom_without_base_url_fails_loudly() {
    let mut config = custom_catalog_config("bare", r#"[{"id": "bare"}]"#);
    config.base_url = None;
    let error = build(&config, "key").expect_err("must reject");
    assert!(matches!(error, EngineError::MissingBaseUrl { .. }));
}

#[test]
fn custom_without_catalog_fails_loudly() {
    let mut config = custom_catalog_config("bare", r#"[{"id": "bare"}]"#);
    config.catalog = None;
    let error = build(&config, "key").expect_err("must reject");
    assert!(matches!(error, EngineError::CatalogMissing { .. }));
}

#[test]
fn custom_model_outside_catalog_is_unknown() {
    let config = custom_catalog_config("typo", r#"[{"id": "real"}]"#);
    let error = build(&config, "key").expect_err("must reject");
    assert!(matches!(error, EngineError::UnknownModel { .. }));
}
#[test]
fn explicit_headers_override_registry_pairs_by_name() {
    let registry = std::collections::BTreeMap::from([
        ("X-Title".to_owned(), "registry".to_owned()),
        ("X-Org".to_owned(), "acme".to_owned()),
    ]);
    let explicit = vec![
        ("X-Title".to_owned(), "cli-wins".to_owned()),
        (
            "X-Loom-Run-Id".to_owned(),
            "django__django-11239".to_owned(),
        ),
    ];
    // Registry order is preserved (BTreeMap: alphabetical by name);
    // an explicit pair with the same name overrides in place,
    // brand-new names are appended.
    assert_eq!(
        merge_headers(&registry, &explicit),
        vec![
            ("X-Org".to_owned(), "acme".to_owned()),
            ("X-Title".to_owned(), "cli-wins".to_owned()),
            (
                "X-Loom-Run-Id".to_owned(),
                "django__django-11239".to_owned()
            ),
        ]
    );
    assert_eq!(
        merge_headers(&std::collections::BTreeMap::new(), &[]).len(),
        0
    );
}

#[test]
fn named_custom_provider_builds_from_the_registry() {
    let dir = std::env::temp_dir().join("loom-engine-named-provider-test");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("scratch dir");
    let mut registry = crate::registry::ProviderRegistry::default();
    registry.upsert(
        "gateway",
        crate::registry::RegistryEntry {
            base_url: "http://gateway.test/v1".to_owned(),
            models_url: None,
            headers: std::collections::BTreeMap::new(),
        },
    );
    registry.save(&dir.join("loom.db")).expect("saves");

    let mut config = crate::engine::test_config();
    config.provider = "gateway".to_owned();
    config.model = "vendor/model".to_owned();
    config.db_path = dir.join("loom.db");
    // No `--base-url`: the registry entry supplies the endpoint.
    config.base_url = None;
    config.catalog = Some(ProviderCatalog::Custom(
        loom_providers::parse_custom_catalog(
            r#"[{"id":"vendor/model","context_window":200000}]"#,
            "http://gateway.test/v1/models",
            1,
        )
        .expect("fixture"),
    ));
    let handle = build(&config, "key").expect("builds");
    assert_eq!(handle.capabilities.max_context_tokens, 200_000);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn named_custom_provider_builds_with_explicit_base_url_and_no_registry() {
    // The eval containers run nameless and registry-less: an
    // explicit base URL must be enough for a named provider.
    let mut config = crate::engine::test_config();
    config.provider = "gateway".to_owned();
    config.model = "vendor/model".to_owned();
    config.base_url = Some("http://gateway.test/v1".to_owned());
    config.catalog = Some(ProviderCatalog::Custom(
        loom_providers::parse_custom_catalog(
            r#"[{"id":"vendor/model","context_window":200000}]"#,
            "http://gateway.test/v1/models",
            1,
        )
        .expect("fixture"),
    ));
    let handle = build(&config, "key").expect("builds");
    assert_eq!(handle.capabilities.max_context_tokens, 200_000);
}

#[test]
fn custom_advertised_window_below_the_floor_is_rejected() {
    let config = custom_catalog_config("tiny", r#"[{"id": "tiny", "context_length": 8192}]"#);
    let error = build(&config, "key").expect_err("must reject");
    assert!(matches!(
        error,
        EngineError::ModelWindowTooSmall { tokens: 8192, .. }
    ));
}
