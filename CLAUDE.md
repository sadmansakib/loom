# Loom

Rust workspace: a coding-agent engine with CLI, TUI, and ACP frontends.
Design reference: `docs/architecture.md` (sections are cited as `§n` in code).

## Commands

```bash
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings   # CI gate
cargo test --workspace
cargo test -p loom-providers --test wiremock glm::      # one provider's tests
UPDATE_TUI_SNAPSHOTS=1 cargo test -p loom-tui           # rewrite TUI snapshots
```

Tests marked `#[ignore]` call paid APIs or need Docker or language servers.
Don't run them unless asked.

## Crates

Dependencies point down the list only; `loom-kernel` depends on no other crate here.

| Crate | Owns | Start at |
|---|---|---|
| `loom-cli` | `loom` binary, flags, output | `src/main.rs`, `src/run.rs`, `src/args/` |
| `loom-tui` | terminal UI | `src/app/` (loop), `src/reducer.rs` (state), `src/scene_views/` (drawing) |
| `loom-acp` | editor protocol server | `src/session.rs` |
| `loom-eval` | SWE-bench harness | `src/swebench/`, `src/bin/` |
| `loom-core` | facade that frontends import | `src/lib.rs` |
| `loom-engine` | wiring: config, credentials, sessions | `src/engine/open.rs`, `src/engine/config.rs` |
| `loom-tools` | built-in tools, sandbox, LSP, MCP | one module per tool |
| `loom-providers` | model API adapters | `src/wire_stream.rs`, one file per provider |
| `loom-store` | SQLite persistence | `src/store.rs` |
| `loom-kernel` | domain types, turn loop, context pruning | `src/agent/run.rs`, `src/context/` |

## Conventions

- No `unwrap`, `expect`, `panic!`, or `unsafe` in production code. Fix the code
  rather than adding `#[allow]`; a necessary one carries a reason.
- Every public item needs docs; fallible public functions need `# Errors`.
- `foo.rs` keeps its tests in `foo/tests.rs` once they outgrow a screen or two.
- Build large structs with their constructor plus struct update, not by listing
  every field: `EngineConfig { skills: true, ..EngineConfig::new(..) }`,
  `ModelRequest::new(..)`, `AssistantMessage::text(..)` / `::calling(..)`.
- The NDJSON event schema, SQLite schema, and config formats are stable.
  Changing one needs a version bump.

## Common changes

- **OpenAI-compatible provider:** implement `WireEndpoint` (`wire_stream.rs`),
  overriding only what differs. Add a module under `loom-providers/tests/wiremock/`.
  `groq.rs` is a good model; `grep -rn GROQ_PROVIDER_NAME crates` and
  `grep -rn '"groq"' crates` show every place to register it.
- **LSP read tool:** `lsp_read_tool!` plus an `async fn run` (`lsp/tools/read.rs`).
- **Engine option:** add the field to `EngineConfig`, default it off in
  `EngineConfig::new`, then set it in the frontends that want it.

## Test helpers

- `loom-engine/src/engine/tests/mod.rs`: `replay`, `test_config_in`, `FakeProvider`
- `loom-kernel/tests/agent_loop.rs`: `answer`, `calls`
- `loom-tui`: `KeyHarness` (`keys.rs`), `live_screen` / `symbols` (`scene_views/tests.rs`)
- `loom-providers/tests/wiremock/common.rs`; `loom-acp/tests/server.rs`: `spawn_server`
