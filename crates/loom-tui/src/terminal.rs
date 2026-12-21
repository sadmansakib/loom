//! Terminal lifecycle and frame drawing: raw-mode setup and restoration,
//! and the live frame composed from the reducer, picker, and input state.

use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result};
use crossterm::event;
use loom_core::EngineConfig;
use loom_core::kernel::model::ModelCapabilities;
use ratatui::Terminal;
use ratatui::backend::CrosstermBackend;

use crate::input::{PromptEditor, matching_file_suggestions};
use crate::picker::{ModelPricing, PickerState};
use crate::recent::RecentSession;
use crate::reducer::Reducer;
use crate::{Scene, scene_views};

/// Everything the live frame needs, grouped so `draw_live` takes one argument
/// instead of a long positional list.
/// Full-screen modal scenes drawn instead of the live view.
#[derive(Clone, Copy)]
pub(crate) enum Overlay {
    Context,
}

pub(crate) struct LiveFrame<'a> {
    pub(crate) reducer: &'a Reducer,
    pub(crate) input: &'a str,
    pub(crate) cursor: usize,
    pub(crate) help: bool,
    pub(crate) picker: bool,
    pub(crate) sidebar: bool,
    pub(crate) elapsed: Option<Duration>,
    pub(crate) dropped: Option<u64>,
    pub(crate) thread_scroll_back: usize,
    pub(crate) sidebar_scroll_back: usize,
    pub(crate) pricing: Option<ModelPricing>,
    pub(crate) input_editor: &'a PromptEditor,
    pub(crate) file_index: &'a [String],
    pub(crate) recent: &'a [RecentSession],
    /// Write awaiting the operator, shown as the amber approval prompt.
    pub(crate) approval: Option<&'a crate::approval::Request>,
    /// One-line status message (`/export` result, `/compact` note).
    pub(crate) notice: Option<&'a str>,
    /// Highlighted row while the `/` command palette is open.
    pub(crate) palette_selected: usize,
    /// The `/sessions` screen, drawn over the live view while open.
    pub(crate) sessions: Option<&'a crate::sessions_screen::SessionsScreen>,
    pub(crate) overlay: Option<Overlay>,
    pub(crate) tools: Option<&'a crate::tools_screen::ToolsScreen>,
    pub(crate) compare: Option<&'a crate::compare_screen::CompareScreen>,
    pub(crate) accounts: Option<&'a crate::account_screen::AccountScreen>,
    /// Dismiss-on-any-key panel (`/stats`, `/rewind` listing).
    pub(crate) info: Option<&'a crate::scene_views::InfoPanel>,
    /// Largest tool results for the `/context` items list, and the
    /// highlighted row.
    pub(crate) context_items: &'a [crate::context_screen::ContextItem],
    pub(crate) context_selected: usize,
    /// The `/command` being typed inside the context modal, if any.
    pub(crate) context_command: Option<ratatui::text::Line<'static>>,
    pub(crate) config: &'a EngineConfig,
    pub(crate) session_id: Option<&'a str>,
    pub(crate) capabilities: Option<ModelCapabilities>,
    pub(crate) workspace: &'a str,
    pub(crate) effort: &'a str,
}

#[allow(clippy::too_many_lines)] // one branch per frame owner, all drawing in one place
pub(crate) fn draw_live(frame: &mut ratatui::Frame<'_>, view: &LiveFrame<'_>) {
    let LiveFrame {
        reducer,
        input,
        cursor,
        help,
        picker,
        sidebar,
        elapsed,
        dropped,
        thread_scroll_back,
        sidebar_scroll_back,
        pricing,
        input_editor,
        file_index,
        recent,
        approval,
        notice,
        palette_selected,
        sessions,
        overlay,
        tools,
        compare,
        accounts,
        info,
        context_items,
        context_selected,
        ref context_command,
        config,
        session_id,
        capabilities,
        workspace,
        effort,
    } = *view;
    if help {
        scene_views::draw(frame, Scene::Help);
        return;
    }
    let modal_open = sessions.is_some()
        || overlay.is_some()
        || tools.is_some()
        || compare.is_some()
        || accounts.is_some();
    if picker && !modal_open {
        scene_views::draw_picker(frame, &PickerState::empty());
        return;
    }
    let suggestions = input_editor
        .mention_query()
        .map_or_default(|query| matching_file_suggestions(file_index, query));
    scene_views::draw_live_scrolled(
        frame,
        reducer,
        input,
        cursor,
        scene_views::LiveViewOptions {
            sidebar_visible: sidebar,
            elapsed,
            dropped,
            thread_scroll_back,
            sidebar_scroll_back,
            file_suggestions: &suggestions,
            recent,
            approval,
            notice,
            palette_selected,
            pricing,
            workspace: Some(workspace),
            session_id,
            model: Some(&config.model),
            effort: Some(effort),
            // The run profile is enforcement, not a label: read-only
            // opens the engine without mutating tools.
            task_mode: Some(if config.read_only {
                "read-only"
            } else {
                "read-write"
            }),
            // The task label and billing period are not on EngineConfig or
            // the event stream yet; the sidebar omits them rather than
            // inventing benchmark metadata.
            task_label: None,
            billing_period: None,
            thinking: capabilities.map(
                |capabilities| {
                    if capabilities.reasoning { "on" } else { "off" }
                },
            ),
            turn_limit: Some(config.max_turns),
            scene: None,
            // TODO(loom-cli): fill tool permissions and non-turn budget
            // defaults from the resolved policy once EngineConfig exposes
            // them. Until then the idle sidebar shows the TUI's effective
            // defaults (reads allowed, writes/shell ask, unbounded caps).
            idle: scene_views::IdleFacts::default(),
            // The terminal's colour depth is a capability, resolved here
            // rather than read from the environment inside `draw`.
            depth: Some(crate::theme::Depth::detect()),
            glyph_set: Some(scene_views::glyph_set()),
            hide_cursor: modal_open || info.is_some(),
        },
    );
    // Overlays sit over the dimmed live scene instead of replacing it.
    if let Some(screen) = sessions {
        crate::sessions_screen::draw(frame, frame.area(), screen);
    } else if let Some(Overlay::Context) = overlay {
        crate::context_screen::draw(
            frame,
            frame.area(),
            reducer,
            context_items,
            context_selected,
            context_command.clone(),
        );
    } else if let Some(screen) = tools {
        crate::tools_screen::draw(frame, frame.area(), screen);
    } else if let Some(screen) = compare {
        crate::compare_screen::draw(frame, frame.area(), screen, pricing);
    } else if let Some(screen) = accounts {
        crate::account_screen::draw(frame, frame.area(), screen);
    }
    if let Some(panel) = info {
        scene_views::draw_info_box(frame, frame.area(), panel);
    }
}

#[cfg(test)]
mod tests {
    use ratatui::style::Color;
    use ratatui::{Terminal, backend::TestBackend};

    use super::*;

    #[test]
    fn modal_frames_draw_the_live_scene_under_the_dim() {
        let config =
            crate::default_config(None, None, None, Some(std::env::temp_dir()), None).unwrap();
        let reducer = Reducer::default();
        let editor = PromptEditor::default();
        let sessions = crate::sessions_screen::SessionsScreen::default();
        let view = LiveFrame {
            reducer: &reducer,
            input: "",
            cursor: 0,
            help: false,
            picker: false,
            sidebar: true,
            elapsed: None,
            dropped: None,
            thread_scroll_back: 0,
            sidebar_scroll_back: 0,
            pricing: None,
            input_editor: &editor,
            file_index: &[],
            recent: &[],
            approval: None,
            notice: None,
            palette_selected: 0,
            sessions: Some(&sessions),
            overlay: None,
            tools: None,
            compare: None,
            accounts: None,
            info: None,
            context_items: &[],
            context_selected: 0,
            context_command: None,
            config: &config,
            session_id: None,
            capabilities: None,
            workspace: "~/work/loom",
            effort: "high",
        };
        let mut terminal = Terminal::new(TestBackend::new(160, 50)).unwrap();
        terminal.draw(|frame| draw_live(frame, &view)).unwrap();
        let buffer = terminal.backend().buffer();
        let text = buffer
            .content()
            .iter()
            .map(ratatui::buffer::Cell::symbol)
            .collect::<String>();
        // The idle home sits above the modal and must survive the dim.
        assert!(text.contains("RECENT"), "{text}");
        // The backdrop still owns the ground instead of the terminal default.
        assert!(buffer.content().iter().all(|cell| cell.bg != Color::Reset));
    }
}

pub(crate) fn workspace_label(workspace: &Path) -> String {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    home.as_deref()
        .and_then(|home| workspace.strip_prefix(home).ok())
        .map_or_else(
            || workspace.display().to_string(),
            |relative| format!("~/{}", relative.display()),
        )
}

pub(crate) fn terminal_session<T>(
    f: impl FnOnce(&mut Terminal<CrosstermBackend<io::Stdout>>) -> Result<T>,
) -> Result<T> {
    let mut guard = TerminalGuard::default();
    crossterm::terminal::enable_raw_mode().context("enable terminal raw mode")?;
    guard.raw_mode = true;
    crossterm::execute!(io::stdout(), crossterm::terminal::EnterAlternateScreen)
        .context("enter alternate screen")?;
    guard.alternate_screen = true;
    // The composer shows a block cursor, independent of the terminal's
    // configured shape, and restores the user's shape on exit.
    crossterm::execute!(io::stdout(), crossterm::cursor::SetCursorStyle::SteadyBlock)
        .context("set block cursor")?;
    guard.cursor_style = true;
    crossterm::execute!(io::stdout(), event::EnableMouseCapture).context("enable mouse capture")?;
    guard.mouse_capture = true;
    crossterm::execute!(io::stdout(), event::EnableBracketedPaste)
        .context("enable bracketed paste")?;
    guard.bracketed_paste = true;
    let backend = CrosstermBackend::new(io::stdout());
    let mut terminal = Terminal::new(backend).context("initialize terminal")?;
    let result = f(&mut terminal);
    let restore = guard.restore(terminal.backend_mut());
    match (result, restore) {
        (Err(error), _) | (Ok(_), Err(error)) => Err(error),
        (Ok(value), Ok(())) => Ok(value),
    }
}

#[derive(Default)]
#[allow(clippy::struct_excessive_bools)] // independent terminal modes must be restored after partial setup
pub(crate) struct TerminalGuard {
    raw_mode: bool,
    alternate_screen: bool,
    cursor_style: bool,
    mouse_capture: bool,
    bracketed_paste: bool,
}

impl TerminalGuard {
    pub(crate) fn restore(&mut self, output: &mut impl io::Write) -> Result<()> {
        // ratatui hides the cursor on every draw but never shows it again.
        // Without this, Ghostty leaves you with an invisible prompt after exit.
        crossterm::execute!(output, crossterm::cursor::Show).context("show cursor")?;
        if self.cursor_style {
            crossterm::execute!(output, crossterm::cursor::SetCursorStyle::DefaultUserShape)
                .context("restore cursor shape")?;
            self.cursor_style = false;
        }
        if self.alternate_screen {
            crossterm::execute!(output, crossterm::terminal::LeaveAlternateScreen)
                .context("restore terminal screen")?;
            self.alternate_screen = false;
        }
        if self.mouse_capture {
            crossterm::execute!(output, event::DisableMouseCapture)
                .context("disable mouse capture")?;
            self.mouse_capture = false;
        }
        if self.bracketed_paste {
            crossterm::execute!(output, event::DisableBracketedPaste)
                .context("disable bracketed paste")?;
            self.bracketed_paste = false;
        }
        if self.raw_mode {
            crossterm::terminal::disable_raw_mode().context("disable terminal raw mode")?;
            self.raw_mode = false;
        }
        Ok(())
    }
}

impl Drop for TerminalGuard {
    fn drop(&mut self) {
        if self.cursor_style {
            let _ = crossterm::execute!(
                io::stdout(),
                crossterm::cursor::SetCursorStyle::DefaultUserShape
            );
        }
        if self.alternate_screen {
            let _ = crossterm::execute!(io::stdout(), crossterm::terminal::LeaveAlternateScreen);
        }
        if self.mouse_capture {
            let _ = crossterm::execute!(io::stdout(), event::DisableMouseCapture);
        }
        if self.bracketed_paste {
            let _ = crossterm::execute!(io::stdout(), event::DisableBracketedPaste);
        }
        if self.raw_mode {
            let _ = crossterm::terminal::disable_raw_mode();
        }
    }
}
