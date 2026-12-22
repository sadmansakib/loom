//! Loom's terminal UI. The frontend owns only presentation and task control;
//! engine, provider, tools, and session semantics come from `loom-core`.

#![allow(clippy::print_stdout, clippy::print_stderr)]

mod account_screen;
mod app;
mod approval;
mod command_line;
mod compare_screen;
mod context_screen;
mod glyphs;
mod input;
mod keys;
mod labels;
mod modal;
mod palette;
mod picker;
mod recent;
mod reducer;
mod scene_views;
mod sessions_screen;
mod terminal;
mod theme;
mod tools_screen;
mod welcome;
mod wireframe_scenes;

use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result};
use crossterm::event::{self, Event, KeyCode, KeyEventKind};
use loom_core::kernel::context::PruneConfig;
use loom_core::kernel::event::ChannelEventSink;
use loom_core::kernel::model::ContextEditingHint;
use loom_core::kernel::session::Session;
use loom_core::kernel::store::{EventStore, SessionStore};
use loom_core::{Engine, EngineConfig, EventSink, ReasoningEffort, ScoutConfig, TaskControl};
use ratatui::Terminal;
use ratatui::backend::CrosstermBackend;

#[cfg(test)]
use crossterm::event::KeyModifiers;
#[cfg(test)]
use crossterm::event::{KeyEvent, MouseEventKind};
use input::{PromptEditor, mentioned_file_attachments, workspace_files};
#[cfg(test)]
use input::{expand_file_mentions, matching_file_suggestions};
#[cfg(test)]
use keys::scroll_from_mouse;
use keys::{KeyContext, route_event};
#[cfg(test)]
use keys::{handle_key, update_sidebar_scroll, update_thread_scroll};
use picker::{PickerAction, PickerState, handle_picker_key};
#[cfg(test)]
use picker::{
    catalog_credential_provider, catalog_models_url, environment_credential, model_choice,
    navigate_picker,
};
pub use reducer::Reducer;
pub use scene_views::Scene;
use terminal::{LiveFrame, draw_live, terminal_session, workspace_label};

const FRAME_TICK: Duration = Duration::from_millis(35);
/// Shortest gap between two painted frames while a task streams events.
/// Event bursts coalesce into one paint; keystrokes bypass the cap.
const MIN_FRAME: Duration = Duration::from_millis(16);
/// Repaint cadence for time-driven readouts (a running tool's ms counter).
const CLOCK_FRAME: Duration = Duration::from_millis(100);
/// DESIGN.md "Compact notice": one slot, latest wins, 8 s once the status
/// bar is uncovered.
const NOTICE_TTL: Duration = Duration::from_secs(8);
/// Whether the idle loop should draw this iteration. Rapid input must not
/// snowball latency: while events are queued the loop drains the burst and
/// skips drawing, so a swipe costs one draw at the end, not one per event.
/// A static screen is never repainted: only state changes draw.
fn draw_due(need_draw: bool, input_pending: bool) -> bool {
    need_draw && !input_pending
}

/// Engine capabilities `loom tui` exposes on top of provider, model,
/// and effort — the subset of `loom run` flags that improves an
/// interactive session (tools, memory, token saving, spend ceilings).
/// `loom run --tui` composes the full `EngineConfig` instead.
#[derive(Debug, Clone, Default)]
#[allow(clippy::struct_excessive_bools)] // One flag per independent engine feature.
pub struct TuiCapabilities {
    /// Tree-sitter symbol tools (`symbols_overview`, `replace_symbol`).
    pub symbols: bool,
    /// Structured git tools (`git_status`, `git_diff`, `git_log`).
    pub git: bool,
    /// Project skills (`.agents/skills/*.md`) and `load_skill`.
    pub skills: bool,
    /// Evidence-gated lessons in the facts block.
    pub lessons: bool,
    /// LSP semantic tools.
    pub lsp: bool,
    /// Post-verify machine-applicable compiler fixes.
    pub autofix: bool,
    /// Server-side tool-result clearing (Anthropic `clear_tool_uses`).
    pub context_editing: bool,
    /// §14 envelope: total token ceiling per task.
    pub max_total_tokens: Option<u64>,
    /// §14 envelope: tool-call ceiling per task.
    pub max_tool_calls: Option<u32>,
    /// §14 envelope: wall-clock ceiling per task.
    pub max_wall_time: Option<Duration>,
    /// Cheap `(provider, model)` child for workspace questions.
    pub scout: Option<(String, String)>,
    /// Stronger model for the max-turns escalation fork.
    pub stall_escalation_model: Option<String>,
    /// Files that fork starts from.
    pub stall_escalation_workspace: loom_core::EscalationWorkspace,
}

impl TuiCapabilities {
    fn apply(self, config: &mut EngineConfig) {
        config.symbols |= self.symbols;
        config.git |= self.git;
        config.skills |= self.skills;
        config.lessons |= self.lessons;
        config.lsp |= self.lsp;
        config.autofix |= self.autofix;
        if self.context_editing {
            config.context_editing = Some(ContextEditingHint::anthropic_default());
        }
        let mut budget = config.task_budget;
        if let Some(max) = self.max_total_tokens {
            budget = budget.with_max_total_tokens(max);
        }
        if let Some(max) = self.max_tool_calls {
            budget = budget.with_max_tool_calls(max);
        }
        if let Some(max) = self.max_wall_time {
            budget = budget.with_max_wall_time(max);
        }
        config.task_budget = budget;
        if let Some((provider, model)) = self.scout {
            config.scout = Some(ScoutConfig::new(provider, model));
        }
        if self.stall_escalation_model.is_some() {
            config.stall_escalation_model = self.stall_escalation_model;
            config.stall_escalation_workspace = self.stall_escalation_workspace;
        }
    }
}

/// Renders one of the six fixed reference scenes and restores the terminal.
///
/// # Errors
///
/// Returns an error if terminal setup, drawing, or restoration fails.
pub fn render_scene(scene: Scene) -> Result<()> {
    terminal_session(|terminal| {
        terminal.draw(|frame| scene_views::draw(frame, scene))?;
        Ok(())
    })
}

/// Open the interactive TUI using the compact settings surface shared by
/// `loom tui` and `loom run --tui`.
///
/// # Errors
///
/// Returns an error if configuration, terminal setup, or runtime initialization fails.
pub fn run_with_options(
    task: Option<String>,
    provider: Option<String>,
    model: Option<String>,
    base_url: Option<String>,
    workspace: Option<PathBuf>,
    reasoning_effort: Option<ReasoningEffort>,
    capabilities: TuiCapabilities,
) -> Result<()> {
    let use_prefs = provider.is_none() && model.is_none();
    let effort_explicit = reasoning_effort.is_some();
    let mut config = default_config(provider, model, base_url, workspace, reasoning_effort)?;
    if use_prefs {
        let prefs = load_prefs();
        config.provider = prefs.provider.unwrap_or(config.provider);
        config.model = prefs.model.unwrap_or(config.model);
        config.account = prefs.account;
        if !effort_explicit && let Some(effort) = prefs.effort {
            config.reasoning_effort = effort;
        }
    }
    capabilities.apply(&mut config);
    run_with_config(task, config)
}

/// Drive the TUI with a fully composed engine configuration. CLI callers
/// should use this to preserve all `loom run` flags.
///
/// # Errors
///
/// Returns an error if runtime initialization or terminal interaction fails.
pub fn run_with_config(task: Option<String>, config: EngineConfig) -> Result<()> {
    run_with_config_and_overrides(task, config, loom_core::EngineOverrides::default())
}

/// Drive the TUI with configuration and engine overrides composed by the CLI.
///
/// # Errors
///
/// Returns an error if runtime initialization or terminal interaction fails.
pub fn run_with_config_and_overrides(
    task: Option<String>,
    config: EngineConfig,
    overrides: loom_core::EngineOverrides,
) -> Result<()> {
    init_tui_logging();
    // Engine turns do synchronous context compilation (BPE tokenization)
    // inside a poll. A single-threaded runtime would stall input and drawing
    // for that whole span; worker threads keep the UI responsive.
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .context("create TUI async runtime")?;
    let task = task.filter(|task| !task.trim().is_empty());
    terminal_session(|terminal| {
        runtime.block_on(run_interactive(terminal, config, Some(overrides), task))
    })
}

#[derive(Default)]
struct TuiPrefs {
    provider: Option<String>,
    model: Option<String>,
    effort: Option<ReasoningEffort>,
    account: Option<String>,
}

/// Where submitted prompts are remembered between runs, one JSON string
/// per line, so Up recalls earlier sessions' prompts too.
fn prompt_history_path() -> PathBuf {
    loom_core::paths::config_dir().join("prompt-history.jsonl")
}

/// How long one blocking input poll waits before re-arming. Also bounds how
/// long a finished task can leave the reader busy for the next screen.
const INPUT_POLL: Duration = Duration::from_millis(20);

type InputPoll = tokio::task::JoinHandle<std::io::Result<bool>>;

/// Waits on the blocking pool until terminal input is ready (or a short
/// timeout passes), so the async loop can await it like any other event.
fn spawn_input_poll() -> InputPoll {
    tokio::task::spawn_blocking(|| event::poll(INPUT_POLL))
}

fn prefs_path() -> PathBuf {
    loom_core::paths::config_dir().join("tui.json")
}

fn parse_prefs(text: &str) -> TuiPrefs {
    let Ok(value) = serde_json::from_str::<serde_json::Value>(text) else {
        return TuiPrefs::default();
    };
    let string = |key: &str| {
        value
            .get(key)
            .and_then(serde_json::Value::as_str)
            .filter(|text| !text.is_empty())
            .map(str::to_owned)
    };
    TuiPrefs {
        provider: string("provider"),
        model: string("model"),
        effort: string("effort").as_deref().and_then(|effort| match effort {
            "none" => Some(ReasoningEffort::None),
            "low" => Some(ReasoningEffort::Low),
            "high" => Some(ReasoningEffort::High),
            "max" => Some(ReasoningEffort::Max),
            _ => None,
        }),
        account: string("account"),
    }
}

fn load_prefs() -> TuiPrefs {
    std::fs::read_to_string(prefs_path())
        .map_or_else(|_| TuiPrefs::default(), |text| parse_prefs(&text))
}

/// Remembers the picker selection so the next `loom tui` skips it.
fn save_prefs(config: &EngineConfig) {
    if config.model.is_empty() {
        return;
    }
    let path = prefs_path();
    let mut value = std::fs::read_to_string(&path)
        .ok()
        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
        .filter(serde_json::Value::is_object)
        .unwrap_or_else(|| serde_json::json!({}));
    let Some(object) = value.as_object_mut() else {
        return;
    };
    object.insert("provider".into(), serde_json::json!(config.provider));
    object.insert("model".into(), serde_json::json!(config.model));
    object.insert(
        "effort".into(),
        serde_json::json!(config.reasoning_effort.as_str()),
    );
    if let Some(account) = &config.account {
        object.insert("account".into(), serde_json::json!(account));
    } else {
        object.remove("account");
    }
    if let Some(parent) = path.parent()
        && let Err(error) = std::fs::create_dir_all(parent)
    {
        tracing::warn!(%error, "create TUI config directory");
        return;
    }
    match serde_json::to_vec_pretty(&value) {
        Ok(text) => {
            if let Err(error) = std::fs::write(&path, text) {
                tracing::warn!(%error, "write TUI preferences");
            }
        }
        Err(error) => tracing::warn!(%error, "serialize TUI preferences"),
    }
}

/// Footer status while the engine opens. On macOS the credential lookup can
/// sit behind a Keychain prompt, which is easy to miss behind the terminal.
fn opening_notice(model: &str) -> String {
    if cfg!(target_os = "macos") {
        format!("opening {model}… (macOS may be asking to unlock the Keychain)")
    } else {
        format!("opening {model}…")
    }
}

fn default_config(
    provider: Option<String>,
    model: Option<String>,
    base_url: Option<String>,
    workspace: Option<PathBuf>,
    reasoning_effort: Option<ReasoningEffort>,
) -> Result<EngineConfig> {
    let workspace = workspace
        .or_else(|| std::env::current_dir().ok())
        .context("resolve current workspace")?;
    Ok(EngineConfig {
        base_url,
        reasoning_effort: reasoning_effort.unwrap_or_default(),
        max_turns: 100,
        persist: true,
        background_commands: true,
        skills: true,
        // Personal skills dir, primary source; skills are default-on,
        // so this is live from the first launch.
        native_skills_dir: Some(loom_core::paths::skills_dir()),
        // The `/tools` screen shows live per-server attach status and the
        // wireframe's MCP section, so the TUI turns MCP on. Attach is
        // trust-gated (`loom trust` pins `.loom/mcp.toml`) and fails
        // closed: an unpinned or broken server contributes no tools.
        mcp: true,
        prune: Some(PruneConfig::default()),
        ..EngineConfig::new(
            provider.unwrap_or_default(),
            model.unwrap_or_default(),
            workspace,
            loom_core::paths::db_path(),
        )
    })
}

/// Runs the first-run flow. Returns `false` when the user quits.
fn run_welcome(
    terminal: &mut Terminal<CrosstermBackend<io::Stdout>>,
    config: &EngineConfig,
) -> Result<bool> {
    let provider = if config.provider.is_empty() {
        loom_core::engine::auth::DEFAULT_PROVIDER
    } else {
        config.provider.as_str()
    };
    let mut flow = welcome::Welcome::new(provider);
    loop {
        terminal.draw(|frame| {
            welcome::draw_welcome(frame, &flow, &workspace_label(&config.workspace));
        })?;
        let Event::Key(key) = event::read()? else {
            continue;
        };
        if key.kind != KeyEventKind::Press {
            continue;
        }
        match key.code {
            KeyCode::Esc => return Ok(false),
            KeyCode::Enter => match flow.advance() {
                welcome::Action::Stay => {}
                welcome::Action::Finish => {
                    if flow.env_var.is_none() && !flow.key.trim().is_empty() {
                        welcome::save_pasted_key(&config.db_path, &config.provider, &flow.key)
                            .map_err(|error| anyhow::anyhow!(error))?;
                    }
                    loom_core::tools::trust::pin(&config.workspace)?;
                    return Ok(true);
                }
            },
            KeyCode::Backspace if flow.step == welcome::Step::Key => {
                flow.key.pop();
            }
            KeyCode::Char(ch) if flow.step == welcome::Step::Key => flow.key.push(ch),
            KeyCode::Backspace
            | KeyCode::Char(_)
            | KeyCode::Left
            | KeyCode::Right
            | KeyCode::Up
            | KeyCode::Down
            | KeyCode::Home
            | KeyCode::End
            | KeyCode::PageUp
            | KeyCode::PageDown
            | KeyCode::Tab
            | KeyCode::BackTab
            | KeyCode::Delete
            | KeyCode::Insert
            | KeyCode::F(_)
            | KeyCode::Null
            | KeyCode::CapsLock
            | KeyCode::ScrollLock
            | KeyCode::NumLock
            | KeyCode::PrintScreen
            | KeyCode::Pause
            | KeyCode::Menu
            | KeyCode::KeypadBegin
            | KeyCode::Media(_)
            | KeyCode::Modifier(_) => {}
        }
    }
}

async fn run_interactive(
    terminal: &mut Terminal<CrosstermBackend<io::Stdout>>,
    mut config: EngineConfig,
    overrides: Option<loom_core::EngineOverrides>,
    pending_task: Option<String>,
) -> Result<()> {
    // The header shows the folder identity; `loom run` passes "." by default.
    if let Ok(workspace) = config.workspace.canonicalize() {
        config.workspace = workspace;
    }
    if !loom_core::tools::trust::is_pinned(&config.workspace) && !run_welcome(terminal, &config)? {
        return Ok(());
    }
    app::App::new(config, overrides, pending_task)
        .run(terminal)
        .await
}

/// The models an endpoint actually advertised, with a one-line capability
/// summary for J5's DISCOVERED list.
fn discovered_models(
    catalog: Option<&loom_core::providers::ProviderCatalog>,
) -> Vec<(String, String)> {
    use loom_core::providers::ProviderCatalog;

    let capability = |context: Option<u32>, tools: bool, reasoning: bool| {
        let mut parts = vec![context.map_or_else(
            || "context unknown".to_owned(),
            |tokens| format!("{}K context", tokens / 1000),
        )];
        parts.push(if tools {
            "tools".into()
        } else {
            "no tools".into()
        });
        if reasoning {
            parts.push("reasoning".into());
        }
        parts.join(" · ")
    };
    match catalog {
        Some(ProviderCatalog::Custom(catalog)) => catalog
            .models
            .iter()
            .map(|model| {
                (
                    model.id.clone(),
                    capability(
                        model.context_length,
                        model.tool_capable,
                        model.reasoning_capable,
                    ),
                )
            })
            .collect(),
        Some(ProviderCatalog::OpenRouter(catalog)) => catalog
            .models
            .iter()
            .map(|model| {
                (
                    model.id.clone(),
                    capability(
                        model.context_length,
                        model.tool_capable,
                        model.reasoning_capable,
                    ),
                )
            })
            .collect(),
        None => Vec::new(),
    }
}

/// Standard base64 with padding; OSC 52 carries clipboard bytes as base64.
fn base64(data: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let n = (u32::from(chunk[0]) << 16)
            | (u32::from(chunk.get(1).copied().unwrap_or(0)) << 8)
            | u32::from(chunk.get(2).copied().unwrap_or(0));
        out.push(TABLE[(n >> 18) as usize & 63] as char);
        out.push(TABLE[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 {
            TABLE[(n >> 6) as usize & 63] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[n as usize & 63] as char
        } else {
            '='
        });
    }
    out
}

/// OSC 52 copy: the terminal sets its own clipboard, so this works locally
/// and over SSH with no clipboard dependency.
// shortcut: terminals cap OSC 52 near 100 KB; answers far under that are fine.
fn copy_answer(text: &str) -> std::io::Result<()> {
    use std::io::Write;
    let mut stdout = std::io::stdout().lock();
    write!(stdout, "\x1b]52;c;{}\x07", base64(text.as_bytes()))?;
    stdout.flush()
}

fn export_task(
    base: &std::path::Path,
    log: &[loom_core::EventEnvelope],
    session: Option<&Session>,
    config: &EngineConfig,
    summary: Option<&loom_core::TaskSummary>,
) -> String {
    let Some(session) = session else {
        return "nothing to export: no active session".into();
    };
    if log.is_empty() {
        return "nothing to export: no events recorded yet, run a task first".into();
    }
    let mut writer = loom_core::engine::trace::TraceWriter::new(base.to_path_buf());
    for envelope in log {
        writer.record(envelope);
    }
    let meta = loom_core::engine::trace::TraceMeta {
        provider: &config.provider,
        model: &config.model,
        reasoning_effort: config.reasoning_effort,
        max_turns: config.max_turns,
        persisted: true,
    };
    let outcome = if summary.is_some() {
        loom_core::engine::trace::Outcome::Completed
    } else {
        loom_core::engine::trace::Outcome::Ended {
            status: "failed",
            end_reason: "task ended without a summary".into(),
        }
    };
    match writer.finish(session, meta, outcome, summary) {
        Ok(Some(dir)) => format!("exported to {}", dir.display()),
        Ok(None) => "nothing to export: no events were recorded".into(),
        Err(error) => format!("export failed: {error}"),
    }
}

/// Writes one session's recorded events as NDJSON, the same layout
/// `TraceWriter` produces, for the sessions screen's `e` key.
fn export_session_events(config: &EngineConfig, raw: &str) -> String {
    let Ok(id) = raw.parse::<loom_core::SessionId>() else {
        return "export failed: bad session id".into();
    };
    if !config.db_path.exists() {
        return "export failed: no store found".into();
    }
    let Ok(store) = loom_core::store::SqliteStore::open(&config.db_path) else {
        return "export failed: cannot open the store".into();
    };
    let events = store.load_events(&id).unwrap_or_default();
    if events.is_empty() {
        return "nothing to export: no events for that session".into();
    }
    let dir = config.workspace.join(".loom").join("exports");
    let path = dir.join(format!("{raw}.ndjson"));
    let mut body = String::new();
    for envelope in &events {
        match serde_json::to_string(envelope) {
            Ok(line) => {
                body.push_str(&line);
                body.push('\n');
            }
            Err(error) => return format!("export failed: {error}"),
        }
    }
    match std::fs::create_dir_all(&dir).and_then(|()| std::fs::write(&path, body)) {
        Ok(()) => format!("exported to {}", path.display()),
        Err(error) => format!("export failed: {error}"),
    }
}

/// Writes the compare screen's visible rows as NDJSON.
fn export_runs_ndjson(config: &EngineConfig, screen: &compare_screen::CompareScreen) -> String {
    let body = compare_screen::ndjson(screen);
    if body.is_empty() {
        return "nothing to export: no runs match".into();
    }
    let dir = config.workspace.join(".loom").join("exports");
    let path = dir.join("runs.ndjson");
    match std::fs::create_dir_all(&dir).and_then(|()| std::fs::write(&path, body)) {
        Ok(()) => format!("exported to {}", path.display()),
        Err(error) => format!("export failed: {error}"),
    }
}

/// Writes the compare screen's visible rows as CSV.
fn export_runs_csv(config: &EngineConfig, screen: &compare_screen::CompareScreen) -> String {
    let body = compare_screen::csv(screen);
    let dir = config.workspace.join(".loom").join("exports");
    let path = dir.join("runs.csv");
    match std::fs::create_dir_all(&dir).and_then(|()| std::fs::write(&path, body)) {
        Ok(()) => format!("exported to {}", path.display()),
        Err(error) => format!("export failed: {error}"),
    }
}

/// Deletes a session and its children from the store.
fn delete_session(db_path: &Path, raw: &str) -> std::result::Result<(), String> {
    let Ok(id) = raw.parse::<loom_core::SessionId>() else {
        return Err("delete failed: bad session id".into());
    };
    if !db_path.exists() {
        return Err("delete failed: no store found".into());
    }
    let Ok(store) = loom_core::store::SqliteStore::open(db_path) else {
        return Err("delete failed: cannot open the store".into());
    };
    store
        .delete_session(&id)
        .map_err(|error| format!("delete failed: {error}"))
}

/// Deletes every saved session, returning how many were removed.
fn clear_all_sessions(db_path: &Path) -> std::result::Result<usize, String> {
    if !db_path.exists() {
        return Ok(0);
    }
    let store = loom_core::store::SqliteStore::open(db_path)
        .map_err(|error| format!("clear failed: {error}"))?;
    let ids = store
        .session_ids()
        .map_err(|error| format!("clear failed: {error}"))?;
    for id in &ids {
        store
            .delete_session(id)
            .map_err(|error| format!("clear failed: {error}"))?;
    }
    Ok(ids.len())
}

/// Drops the live session and its view, then reloads the recent list.
fn clear_live_view(
    active: &mut Option<(Engine, Session)>,
    reducer: &mut Reducer,
    event_log: &mut Vec<loom_core::EventEnvelope>,
    last_elapsed: &mut Option<Duration>,
    last_dropped: &mut Option<u64>,
) {
    *active = None;
    *reducer = Reducer::default();
    event_log.clear();
    *last_elapsed = None;
    *last_dropped = None;
}

/// What a finished background `/resume` delivers to the idle loop: the id
/// (for notices) and either the rebuilt session + reducer, or a failure.
type ResumeOutcome = (
    loom_core::SessionId,
    Result<Option<(Session, reducer::Reducer)>, String>,
);

/// Sessions-screen work moved off the render loop; the idle loop applies
/// the result when the blocking task finishes.
enum SessionsBg {
    Screen(sessions_screen::SessionsScreen),
    Preview {
        id: String,
        preview: Option<sessions_screen::Preview>,
    },
    Notice(String),
}

/// Reloads the sessions list on a blocking thread — the list rebuilds up to
/// [`sessions_screen::SESSIONS_LIMIT`] full sessions, which stalls the
/// render loop on a store of multi-day sessions.
fn spawn_sessions_reload(
    slot: &mut Option<tokio::task::JoinHandle<SessionsBg>>,
    config: &EngineConfig,
) {
    let path = config.db_path.clone();
    let workspace = workspace_label(&config.workspace);
    *slot = Some(tokio::task::spawn_blocking(move || {
        let mut screen = sessions_screen::SessionsScreen::load(&path);
        screen.workspace = workspace;
        screen.refresh_preview(&path);
        SessionsBg::Screen(screen)
    }));
}

/// Refreshes the recent-sessions hint on a blocking thread: it full-loads
/// up to [`recent::RECENT_LIMIT`] sessions, which stalls the render loop
/// on a store of multi-day sessions.
fn refresh_recent(
    slot: &mut Option<tokio::task::JoinHandle<Vec<recent::RecentSession>>>,
    db_path: &Path,
) {
    let path = db_path.to_owned();
    *slot = Some(tokio::task::spawn_blocking(move || recent::load(&path)));
}

/// Swaps the live session for a recorded one so the next task continues it.
///
/// The transcript load and reducer replay reparse every item and event — a
/// multi-day session is big enough to stall the render loop — so that work
/// runs on a blocking thread and the idle loop applies it when it finishes.
/// Only the fast engine open happens inline.
async fn resume_session(
    config: &EngineConfig,
    overrides: loom_core::EngineOverrides,
    requests: &tokio::sync::mpsc::UnboundedSender<approval::Request>,
    session_allow: &std::sync::Arc<std::sync::atomic::AtomicBool>,
    active: &mut Option<(Engine, Session)>,
    resuming: &mut Option<tokio::task::JoinHandle<ResumeOutcome>>,
    raw: &str,
) -> String {
    let Ok(id) = raw.parse::<loom_core::SessionId>() else {
        return "resume failed: bad session id".into();
    };
    if active.is_none() {
        match open_engine(config, overrides, requests, session_allow).await {
            Ok(pair) => *active = Some(pair),
            Err(error) => return format!("resume failed: {error}"),
        }
    }
    if resuming.is_some() {
        return "a resume is already loading".into();
    }
    let db_path = config.db_path.clone();
    *resuming = Some(tokio::task::spawn_blocking(move || {
        // `Engine::load_session` is a plain store read, so this does the
        // same reads directly; error text is built here to stay `Send`.
        let outcome = (|| {
            let store =
                loom_core::store::SqliteStore::open(&db_path).map_err(|e| format!("{e}"))?;
            let Some(session) = store.load(&id).map_err(|e| format!("{e}"))? else {
                return Ok(None);
            };
            let events = store.load_events(&id).unwrap_or_default();
            let mut fresh = crate::reducer::Reducer::default();
            fresh.restore_session_with_events(&session, &events);
            Ok(Some((session, fresh)))
        })();
        (id, outcome)
    }));
    format!("resuming session {id}…")
}

/// What a `/rewind IDX --restore|--to-start` did, for the notice line.
#[derive(Debug)]
enum Restored {
    /// The tree was reset to the session-start commit.
    Start {
        head: String,
        saved: loom_core::engine::workspace::RecoveryPoint,
    },
    /// Recorded pre-images were written back at the boundary.
    Boundary {
        rewritten: usize,
        deleted: usize,
        snapshot: PathBuf,
    },
}

impl Restored {
    fn note(&self) -> String {
        match self {
            Restored::Start { head, saved } => format!(
                " · reset workspace to start {} (previous state: /rewind --recover {})",
                head.get(..8).unwrap_or(head),
                saved.id
            ),
            Restored::Boundary {
                rewritten,
                deleted,
                snapshot,
            } => format!(
                " · restored {rewritten} file(s), deleted {deleted} (recovery snapshot: {})",
                snapshot.display()
            ),
        }
    }
}

/// The tree half of a rewind, planned read-only before the fork.
#[derive(Clone, Copy)]
enum TreeRestore {
    /// Conversation only.
    None,
    /// Tier 2: recorded pre-images at the boundary.
    Boundary {
        /// Restore the provable files even when the dropped region ran
        /// commands no pre-image can undo.
        accept_unrestorable: bool,
    },
    /// Tier 1: `git reset` to the clean session-start commit.
    Start,
}

/// Either tier's plan, held until the fork succeeded.
enum TreePlan {
    Start(loom_core::engine::workspace::RestorePlan),
    Boundary(loom_core::kernel::workspace::BoundaryRestorePlan),
}

fn start_checkpoint(
    store: &loom_core::store::SqliteStore,
    session: &Session,
) -> Result<loom_core::kernel::store::StartCheckpoint> {
    store.start_checkpoint(&session.id)?.with_context(|| {
        "no start checkpoint recorded for this session, so its workspace \
         is unknown (the conversation fork alone is available)"
    })
}

/// Forks `session` at `boundary` through the store, optionally restoring
/// the tree first (planned read-only before the fork, applied after —
/// `docs/rewind-design.md` invariants 2 and 6).
fn fork_session(
    db_path: &Path,
    session: &Session,
    boundary: &loom_core::kernel::rewind::RewindBoundary,
    restore: TreeRestore,
) -> Result<(loom_core::SessionId, Option<Restored>)> {
    let store =
        loom_core::store::SqliteStore::open(db_path).context("opening the session store")?;
    let plan = match restore {
        TreeRestore::None => None,
        TreeRestore::Start => Some(TreePlan::Start(loom_core::engine::workspace::plan_restore(
            &start_checkpoint(&store, session)?,
        )?)),
        TreeRestore::Boundary {
            accept_unrestorable,
        } => {
            let checkpoint = start_checkpoint(&store, session)?;
            let plan = loom_core::kernel::workspace::plan_boundary_restore(
                session,
                boundary.index,
                &checkpoint.workspace,
            )?;
            if !plan.commands.is_empty() && !accept_unrestorable {
                anyhow::bail!(
                    "the dropped region ran {} command(s) Loom cannot undo; pass \
                     --accept-unrestorable to restore the provable file changes \
                     anyway, or --to-start to reset to the session-start commit",
                    plan.commands.len()
                );
            }
            Some(TreePlan::Boundary(plan))
        }
    };
    let new_id = loom_core::SessionId::new();
    store.fork(
        &session.id,
        loom_core::kernel::transcript::ItemIndex::from(boundary.index),
        &new_id,
    )?;
    let restored = match plan {
        None => None,
        Some(TreePlan::Start(plan)) => {
            let saved = loom_core::engine::workspace::apply_restore(&plan)?;
            Some(Restored::Start {
                head: plan.head,
                saved,
            })
        }
        Some(TreePlan::Boundary(plan)) => {
            let snapshot = loom_core::kernel::workspace::apply_boundary_restore(&plan, &store)?;
            let rewritten = plan
                .entries
                .iter()
                .filter(|entry| entry.content.is_some())
                .count();
            Some(Restored::Boundary {
                rewritten,
                deleted: plan.entries.len() - rewritten,
                snapshot,
            })
        }
    };
    Ok((new_id, restored))
}

/// `/rewind`: list the fork boundaries of the live session, or fork at
/// `IDX` and swap the view onto the fork. `--restore` also rewinds the
/// tree to that boundary from recorded pre-images (`--accept-unrestorable`
/// lets it proceed past commands, which no pre-image can undo);
/// `--to-start` instead resets the whole tree to the session-start commit,
/// which also undoes unrecorded changes (clean starts only).
/// `--recover [ID]` lists the state saved before every restore, or puts
/// one back — the inverse of both tree flags. The original session is
/// never touched — rewind is a copy (`docs/rewind-design.md`).
/// Handles `/skill NAME [prompt]` — the explicit half of the skills
/// seam (the model-driven half is the facts menu + `load_skill`).
///
/// The submitted task tells the model to load the named skill first, so
/// the load rides the normal tool path — budgets, telemetry, the same
/// confinement — instead of the TUI reading skill files behind the
/// engine's back. Bare `/skill` shows usage plus the on-disk menu.
fn skill_action(text: &str, config: &EngineConfig) -> (Option<String>, String) {
    if !config.skills {
        return (None, "skills are off · restart with --skills".to_owned());
    }
    let mut words = text.split_whitespace();
    words.next(); // the command itself
    let Some(name) = words.next() else {
        let names = loom_core::tools::skills::menu_names(
            config.native_skills_dir.as_deref(),
            &config.workspace,
        );
        let listing = if names.is_empty() {
            "none found — add one under .agents/skills/ or the personal \
             skills directory (~/.config/loom/skills/)"
                .to_owned()
        } else {
            format!("skills: {}", names.join(", "))
        };
        return (None, format!("usage: /skill NAME [prompt] · {listing}"));
    };
    let rest: Vec<&str> = words.collect();
    let task = if rest.is_empty() {
        format!(
            "Load the `{name}` skill now (call load_skill with name \"{name}\"), \
             then follow its instructions."
        )
    } else {
        format!(
            "Load the `{name}` skill now (call load_skill with name \"{name}\"), \
             then follow its instructions for: {}",
            rest.join(" ")
        )
    };
    (Some(task), format!("loading skill `{name}`…"))
}

async fn rewind_action(
    text: &str,
    config: &EngineConfig,
    requests: &tokio::sync::mpsc::UnboundedSender<approval::Request>,
    session_allow: &std::sync::Arc<std::sync::atomic::AtomicBool>,
    active: &mut Option<(Engine, Session)>,
    resuming: &mut Option<tokio::task::JoinHandle<ResumeOutcome>>,
) -> (Option<scene_views::InfoPanel>, String) {
    let Some((_, session)) = active.as_ref() else {
        return (None, "no session yet · send a task first".into());
    };
    let rows = loom_core::kernel::rewind::boundaries(session);
    let mut words = text.split_whitespace();
    words.next(); // the command itself
    let Some(arg) = words.next() else {
        return (
            Some(scene_views::rewind_panel(&rows)),
            format!("{} boundaries · /rewind IDX forks", rows.len()),
        );
    };
    if arg == "--recover" {
        let id = words.next().unwrap_or_default();
        if let Some(extra) = words.next() {
            return (
                None,
                format!("unexpected `{extra}` · use /rewind --recover [ID]"),
            );
        }
        return recover_action(config, session, id);
    }
    let flags: Vec<&str> = words.collect();
    if let Some(unknown) = flags
        .iter()
        .find(|flag| !matches!(**flag, "--restore" | "--to-start" | "--accept-unrestorable"))
    {
        return (
            None,
            format!(
                "`{unknown}` is not a rewind flag · use --restore or --to-start \
                 (recovery is /rewind --recover [ID])"
            ),
        );
    }
    let restore = if flags.contains(&"--to-start") {
        TreeRestore::Start
    } else if flags.contains(&"--restore") {
        TreeRestore::Boundary {
            accept_unrestorable: flags.contains(&"--accept-unrestorable"),
        }
    } else {
        TreeRestore::None
    };
    let Ok(index) = arg.parse::<u32>() else {
        return (
            None,
            format!("`{arg}` is not a boundary index · bare /rewind lists them"),
        );
    };
    let Some(boundary) = rows.iter().find(|row| row.index == index) else {
        return (
            None,
            format!("boundary {index} is not a cut point · bare /rewind lists them"),
        );
    };
    match fork_session(&config.db_path, session, boundary, restore) {
        Ok((new_id, restored)) => {
            // The engine is already open; resume swaps the live handle
            // onto the fork and rebuilds the thread from its events.
            let message = resume_session(
                config,
                loom_core::EngineOverrides::default(),
                requests,
                session_allow,
                active,
                resuming,
                &new_id.to_string(),
            )
            .await;
            let restored = restored.map_or_else(String::new, |done| done.note());
            (
                None,
                format!(
                    "forked at {} ({}){restored} · {message}",
                    boundary.index, boundary.kind
                ),
            )
        }
        Err(error) => (None, format!("rewind failed: {error}")),
    }
}

/// `/rewind --recover [ID]`: list the session workspace's recovery
/// points, or put one back. Uses the checkpoint workspace when there is
/// one (the tree the restores touched), else the TUI's own workspace.
fn recover_action(
    config: &EngineConfig,
    session: &Session,
    id: &str,
) -> (Option<scene_views::InfoPanel>, String) {
    let workspace = loom_core::store::SqliteStore::open(&config.db_path)
        .ok()
        .and_then(|store| store.start_checkpoint(&session.id).ok().flatten())
        .map_or_else(
            || config.workspace.clone(),
            |checkpoint| checkpoint.workspace,
        );
    if id.is_empty() {
        return match loom_core::engine::workspace::list_recoveries(&workspace) {
            Ok(points) => {
                let count = points.len();
                (
                    Some(scene_views::recovery_panel(&points)),
                    format!("{count} recovery points · /rewind --recover ID restores one"),
                )
            }
            Err(error) => (None, format!("recovery list failed: {error}")),
        };
    }
    let outcome = loom_core::engine::workspace::plan_recovery(&workspace, id).and_then(|plan| {
        loom_core::engine::workspace::apply_recovery(&plan).map(|saved| (plan, saved))
    });
    match outcome {
        Ok((plan, saved)) => (
            None,
            format!(
                "recovered {} · previous state saved as {}",
                plan.point.id, saved.id
            ),
        ),
        Err(error) => (None, format!("recovery failed: {error}")),
    }
}

/// Records the start checkpoint at first task start, the same one
/// `loom run` records, so `/rewind --restore` has a workspace and
/// `--to-start` has the clean HEAD to reset to. Sessions that already
/// have one (resumed, or started by the CLI) are left alone: their
/// original start is the truth.
fn record_start_checkpoint(config: &EngineConfig, session: &Session) -> Option<String> {
    let store = match loom_core::store::SqliteStore::open(&config.db_path) {
        Ok(store) => store,
        Err(error) => return Some(format!("no start checkpoint recorded: {error}")),
    };
    match store.start_checkpoint(&session.id) {
        Ok(Some(_)) => return None,
        Ok(None) => {}
        Err(error) => return Some(format!("no start checkpoint recorded: {error}")),
    }
    let checkpoint = loom_core::engine::workspace::snapshot_start(&config.workspace);
    let recorded = store
        .ensure_session(&session.id)
        .and_then(|()| store.record_start_checkpoint(&session.id, &checkpoint));
    recorded
        .err()
        .map(|error| format!("no start checkpoint recorded: {error}"))
}

async fn open_engine(
    config: &EngineConfig,
    overrides: loom_core::EngineOverrides,
    requests: &tokio::sync::mpsc::UnboundedSender<approval::Request>,
    session_allow: &std::sync::Arc<std::sync::atomic::AtomicBool>,
) -> Result<(Engine, Session)> {
    let overrides = overrides
        .with_write_approval(approval::hook(
            config.workspace.clone(),
            requests.clone(),
            session_allow.clone(),
        ))
        // `Ask` policy verdicts (commands the sandbox rules cannot
        // pre-approve) fail closed without this bridge.
        .with_ask_resolver(approval::ask_hook(requests.clone()));
    let mut config = config.clone();
    if config.provider.is_empty() {
        loom_core::engine::auth::DEFAULT_PROVIDER.clone_into(&mut config.provider);
    }
    let engine = Engine::open_async_with(config, overrides)
        .await
        .context("open Loom engine")?;
    let session = engine.new_session();
    Ok((engine, session))
}

/// Applies the compact-notice rule: latest text wins, the 8 s timer only
/// runs while the status bar is uncovered.
fn tick_notice(
    notice: &mut Option<String>,
    clock: &mut Option<(String, Option<std::time::Instant>)>,
    covered: bool,
) {
    let Some(text) = notice.as_ref() else {
        *clock = None;
        return;
    };
    if clock.as_ref().is_none_or(|(seen, _)| seen != text) {
        *clock = Some((text.clone(), None));
    }
    let Some((_, since)) = clock.as_mut() else {
        return;
    };
    if !covered && since.get_or_insert_with(std::time::Instant::now).elapsed() >= NOTICE_TTL {
        *notice = None;
        *clock = None;
    }
}

fn epoch_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .try_into()
        .unwrap_or(u64::MAX)
}

fn init_tui_logging() {
    use std::fs::{self, OpenOptions};
    let state_home = std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/state")));
    if let Some(path) = state_home.map(|path| path.join("loom"))
        && fs::create_dir_all(&path).is_ok()
        && let Ok(file) = OpenOptions::new()
            .create(true)
            .append(true)
            .open(path.join("tui.log"))
    {
        let subscriber = tracing_subscriber::fmt()
            .with_writer(file)
            .with_ansi(false)
            .finish();
        let _ = tracing::subscriber::set_global_default(subscriber);
    }
}

#[cfg(test)]
mod tests;
