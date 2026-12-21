//! Keyboard and mouse routing for the TUI: maps key and wheel events to
//! prompt editing, scrolling, panel toggles, and task control.

use std::path::Path;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseEvent, MouseEventKind};
use loom_core::TaskControl;

use crate::input::{PromptEditor, expand_file_mentions};
use crate::reducer::Reducer;

#[allow(clippy::too_many_arguments)]
pub(crate) fn update_thread_scroll(key: KeyEvent, scroll_back: &mut usize) -> bool {
    match (key.code, key.modifiers) {
        (KeyCode::PageUp, _) | (KeyCode::Char('u'), KeyModifiers::CONTROL) => {
            *scroll_back = scroll_back.saturating_add(8);
            true
        }
        (KeyCode::PageDown, _) | (KeyCode::Char('d'), KeyModifiers::CONTROL) => {
            *scroll_back = scroll_back.saturating_sub(8);
            true
        }
        (KeyCode::End, KeyModifiers::CONTROL) => {
            *scroll_back = 0;
            true
        }
        _ => false,
    }
}

pub(crate) fn update_sidebar_scroll(key: KeyEvent, scroll_back: &mut usize) -> bool {
    match (key.code, key.modifiers) {
        (KeyCode::PageUp, KeyModifiers::SHIFT) => {
            *scroll_back = scroll_back.saturating_add(3);
            true
        }
        (KeyCode::PageDown, KeyModifiers::SHIFT) => {
            *scroll_back = scroll_back.saturating_sub(3);
            true
        }
        (KeyCode::Home, KeyModifiers::SHIFT) => {
            *scroll_back = 0;
            true
        }
        _ => false,
    }
}

pub(crate) fn update_sidebar_mouse(mouse: MouseEvent, scroll_back: &mut usize) {
    match mouse.kind {
        MouseEventKind::ScrollUp => *scroll_back = scroll_back.saturating_add(3),
        MouseEventKind::ScrollDown => *scroll_back = scroll_back.saturating_sub(3),
        MouseEventKind::Down(_)
        | MouseEventKind::Up(_)
        | MouseEventKind::Drag(_)
        | MouseEventKind::Moved
        | MouseEventKind::ScrollLeft
        | MouseEventKind::ScrollRight => {}
    }
}

pub(crate) fn update_thread_mouse(mouse: MouseEvent, scroll_back: &mut usize) {
    match mouse.kind {
        MouseEventKind::ScrollUp => *scroll_back = scroll_back.saturating_add(3),
        MouseEventKind::ScrollDown => *scroll_back = scroll_back.saturating_sub(3),
        MouseEventKind::Down(_)
        | MouseEventKind::Up(_)
        | MouseEventKind::Drag(_)
        | MouseEventKind::Moved
        | MouseEventKind::ScrollLeft
        | MouseEventKind::ScrollRight => {}
    }
}

#[cfg(test)]
pub(crate) fn scroll_from_mouse(kind: MouseEventKind, scroll_back: &mut usize) {
    update_thread_mouse(
        MouseEvent {
            kind,
            column: 0,
            row: 0,
            modifiers: KeyModifiers::NONE,
        },
        scroll_back,
    );
}

/// The published key map. It lives beside the handlers so a new binding
/// lands with its documentation; the help screen renders this table.
pub(crate) struct KeyBinding {
    pub(crate) keys: &'static str,
    pub(crate) action: &'static str,
}

pub(crate) struct KeySection {
    pub(crate) title: &'static str,
    pub(crate) rows: &'static [KeyBinding],
}

pub(crate) const KEYMAP: &[KeySection] = &[
    KeySection {
        title: "MAIN",
        rows: &[
            KeyBinding {
                keys: "Enter",
                action: "send task / steer next turn",
            },
            KeyBinding {
                keys: "Shift+Enter",
                action: "insert newline (Alt+Enter too)",
            },
            KeyBinding {
                keys: "Esc",
                action: "cancel the running task",
            },
            KeyBinding {
                keys: "Ctrl-C",
                action: "cancel; twice quits; idle quits",
            },
            KeyBinding {
                keys: "F1 / F2",
                action: "toggle help / model picker (idle)",
            },
            KeyBinding {
                keys: "Up / Down",
                action: "lines, then prompt history",
            },
            KeyBinding {
                keys: "^A/E/W/K/U",
                action: "readline edit · Alt-B/F words",
            },
        ],
    },
    KeySection {
        title: "APPROVAL · TASK PAUSED",
        rows: &[
            KeyBinding {
                keys: "y",
                action: "allow once and resume",
            },
            KeyBinding {
                keys: "a",
                action: "allow writes this session, resume",
            },
            KeyBinding {
                keys: "e",
                action: "edit the write, then resume",
            },
            KeyBinding {
                keys: "n",
                action: "deny the write and resume",
            },
        ],
    },
    KeySection {
        title: "SCROLL AND VIEW",
        rows: &[
            KeyBinding {
                keys: "PgUp / PgDn",
                action: "scroll thread (Ctrl+U / Ctrl+D)",
            },
            KeyBinding {
                keys: "Ctrl+End",
                action: "jump to the latest output",
            },
            KeyBinding {
                keys: "Shift+PgUp/Dn",
                action: "scroll sidebar; Shift+Home top",
            },
            KeyBinding {
                keys: "Ctrl+B / Tab",
                action: "toggle the sidebar",
            },
            KeyBinding {
                keys: "Up / Down",
                action: "select result; Ctrl+O expands",
            },
            KeyBinding {
                keys: "Ctrl+R / L",
                action: "reasoning / redraw",
            },
            KeyBinding {
                keys: "@path Tab",
                action: "complete a workspace file mention",
            },
        ],
    },
    KeySection {
        title: "PALETTE AND PICKER",
        rows: &[
            KeyBinding {
                keys: "/",
                action: "open the command palette",
            },
            KeyBinding {
                keys: "Up / Down",
                action: "move; j/k in picker",
            },
            KeyBinding {
                keys: "Tab / r",
                action: "complete / effort / refresh",
            },
            KeyBinding {
                keys: "F2",
                action: "open model picker",
            },
            KeyBinding {
                keys: "Enter / Esc",
                action: "run or apply / close",
            },
        ],
    },
    KeySection {
        title: "SCREENS",
        rows: &[
            KeyBinding {
                keys: "Esc",
                action: "close screen; Up/Down move",
            },
            KeyBinding {
                keys: "Sessions",
                action: "Enter resume · e export · d delete",
            },
            KeyBinding {
                keys: "Ctrl+N",
                action: "new session (Sessions)",
            },
            KeyBinding {
                keys: "Tools",
                action: "Space allow writes · r retry MCP",
            },
            KeyBinding {
                keys: "Compare",
                action: "Space/b mark baseline · e/c export",
            },
            KeyBinding {
                keys: "Account",
                action: "Enter switch · a/d/t add/remove/test",
            },
            KeyBinding {
                keys: "Context",
                action: "/pin /drop /compact /close",
            },
        ],
    },
];

#[allow(clippy::too_many_lines)] // one flat key table
pub(crate) fn handle_key(key: KeyEvent, context: &mut KeyContext<'_>) {
    let KeyContext {
        input,
        workspace,
        help,
        picker,
        sidebar,
        quit,
        pending_task,
        pending_display_prompt,
        control,
        reducer,
        redraw,
    } = context;
    match (key.code, key.modifiers) {
        (KeyCode::Char('c'), KeyModifiers::CONTROL) => {
            if let Some(control) = control {
                control.cancel();
            } else {
                **quit = true;
            }
        }
        // Idle has no agent to cancel: Esc is reserved for the palette and
        // does nothing once the palette is closed. Quit is `/quit` or ^C.
        (KeyCode::Esc, _) => {
            if let Some(control) = control {
                control.cancel();
            }
        }
        (KeyCode::Char('l'), KeyModifiers::CONTROL) => **redraw = true,
        // Up/Down move between lines of a multi-line prompt first; at the
        // edge, an idle composer walks the prompt history.
        (KeyCode::Up, _) => {
            if !input.line_up() && control.is_none() {
                if let Some(last) = reducer
                    .task
                    .display_prompts
                    .last()
                    .or(reducer.original_instruction.as_ref())
                {
                    input.seed_history(last);
                }
                input.history_prev();
            }
        }
        (KeyCode::Down, _) => {
            if !input.line_down() && control.is_none() {
                input.history_next();
            }
        }
        (KeyCode::F(1), _) => **help = !**help,
        (KeyCode::F(2), _) if control.is_none() => {
            **picker = true;
        }
        (KeyCode::Tab, _) if input.has_file_mention() => input.complete_file(workspace),
        (KeyCode::Char('b'), KeyModifiers::CONTROL) | (KeyCode::Tab, _) => **sidebar = !**sidebar,
        (KeyCode::Char('r'), KeyModifiers::CONTROL) => reducer.toggle_reasoning(),
        (KeyCode::Char('o'), KeyModifiers::CONTROL) => reducer.toggle_selected_result(),
        (KeyCode::Enter, modifiers)
            if modifiers.intersects(KeyModifiers::SHIFT | KeyModifiers::ALT) =>
        {
            input.insert('\n');
        }
        (KeyCode::Enter, _) => {
            let message = std::mem::take(&mut input.text);
            input.cursor = 0;
            input.remember(&message);
            if !message.trim().is_empty() {
                let original_message = message;
                let (message, attachments) = expand_file_mentions(&original_message, workspace);
                let display_prompt = original_message.clone();
                if let Some(control) = control {
                    control.steer(message);
                    reducer.set_follow_up_queued(true);
                    reducer.push_display_prompt(display_prompt);
                    reducer.task.attachments.extend(attachments);
                } else {
                    **pending_display_prompt = Some(original_message);
                    reducer.set_attachments(attachments);
                    **pending_task = Some(message);
                    **picker = false;
                }
            }
        }
        (KeyCode::Char('u'), KeyModifiers::CONTROL) => input.kill_line_start(),
        (KeyCode::Char('k'), KeyModifiers::CONTROL) => input.kill_line_end(),
        (KeyCode::Char('w'), KeyModifiers::CONTROL) | (KeyCode::Backspace, KeyModifiers::ALT) => {
            input.delete_word_back();
        }
        (KeyCode::Char('b'), KeyModifiers::ALT)
        | (KeyCode::Left, KeyModifiers::ALT | KeyModifiers::CONTROL) => input.word_left(),
        (KeyCode::Char('f'), KeyModifiers::ALT)
        | (KeyCode::Right, KeyModifiers::ALT | KeyModifiers::CONTROL) => input.word_right(),
        (KeyCode::Char('d'), KeyModifiers::ALT) => input.delete_word_forward(),
        (KeyCode::Backspace, _) => {
            input.backspace();
        }
        (KeyCode::Delete, _) | (KeyCode::Char('d'), KeyModifiers::CONTROL) => input.delete(),
        (KeyCode::Left, _) => input.left(),
        (KeyCode::Right, _) => input.right(),
        (KeyCode::Home, _) | (KeyCode::Char('a'), KeyModifiers::CONTROL) => input.line_home(),
        (KeyCode::End, _) | (KeyCode::Char('e'), KeyModifiers::CONTROL) => input.line_end(),
        (KeyCode::Char(c), modifiers)
            if !c.is_control()
                && !modifiers.intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) =>
        {
            input.insert(c);
        }
        _ => {}
    }
}

/// Routes one terminal event that arrived while the UI is not in the picker:
/// scroll keys first, then prompt/command keys, mouse by column, and paste.
/// `mouse_split_column` is read only for mouse events, matching the original
/// timing of the terminal size lookup.
pub(crate) fn route_event(
    event: crossterm::event::Event,
    mouse_split_column: impl FnOnce() -> std::io::Result<u16>,
    scroll: (&mut usize, &mut usize),
    context: &mut KeyContext<'_>,
) -> std::io::Result<()> {
    use crossterm::event::Event;
    let (thread_scroll_back, sidebar_scroll_back) = scroll;
    match event {
        Event::Key(key) => {
            // Up/Down walk the thread rows whenever a transcript can be
            // selected: mid-run, and after a terminal event where the run's
            // rows settle into the final ledger.
            let terminal = matches!(
                context.reducer.task.status,
                Some(
                    loom_core::kernel::session::TaskStatus::Completed
                        | loom_core::kernel::session::TaskStatus::Failed
                        | loom_core::kernel::session::TaskStatus::Cancelled
                )
            );
            let selecting = matches!(key.code, KeyCode::Up | KeyCode::Down)
                && context.input.text.is_empty()
                && (context.control.is_some() || terminal);
            if selecting {
                let forward = key.code == KeyCode::Down;
                let at_first = !forward
                    && context.reducer.selected.as_ref().is_none_or(|selection| {
                        Some(selection) == context.reducer.selection_targets().first()
                    });
                if at_first && context.control.is_none() {
                    // Up past the first row edits the last task instead.
                    handle_key(key, context);
                    return Ok(());
                }
                context.reducer.move_selection(forward);
                *thread_scroll_back = 0;
                return Ok(());
            }
            // Ctrl-U / Ctrl-D scroll the thread only while the composer is
            // empty; with text in it they are the readline kill/delete keys.
            let editing_chord = !context.input.text.is_empty()
                && key.modifiers == KeyModifiers::CONTROL
                && matches!(key.code, KeyCode::Char('u' | 'd'));
            if editing_chord
                || (!update_sidebar_scroll(key, sidebar_scroll_back)
                    && !update_thread_scroll(key, thread_scroll_back))
            {
                handle_key(key, context);
            } else if key.code == KeyCode::End && key.modifiers == KeyModifiers::CONTROL {
                // Jump to latest also drops the selection, restoring follow mode.
                context.reducer.selected = None;
            }
        }
        Event::Mouse(mouse) => {
            if mouse.column >= mouse_split_column()? {
                update_sidebar_mouse(mouse, sidebar_scroll_back);
            } else {
                update_thread_mouse(mouse, thread_scroll_back);
            }
        }
        Event::Paste(text) => context.input.insert_paste(&text),
        Event::FocusGained | Event::FocusLost | Event::Resize(..) => {}
    }
    Ok(())
}

pub(crate) struct KeyContext<'a> {
    pub(crate) input: &'a mut PromptEditor,
    pub(crate) workspace: &'a Path,
    pub(crate) help: &'a mut bool,
    pub(crate) picker: &'a mut bool,
    pub(crate) sidebar: &'a mut bool,
    pub(crate) quit: &'a mut bool,
    pub(crate) pending_task: &'a mut Option<String>,
    pub(crate) pending_display_prompt: &'a mut Option<String>,
    pub(crate) control: Option<&'a TaskControl>,
    pub(crate) reducer: &'a mut Reducer,
    /// Set by ^L; the app loop clears and redraws the terminal.
    pub(crate) redraw: &'a mut bool,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::PromptEditor;
    use crate::reducer::Reducer;
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

    fn press_tab(input: &mut PromptEditor, sidebar: &mut bool) {
        let mut help = false;
        let mut picker = false;
        let mut quit = false;
        let mut pending_task = None;
        let mut pending_display_prompt = None;
        let mut reducer = Reducer::default();
        let mut redraw = false;
        let mut context = KeyContext {
            input,
            workspace: Path::new("."),
            help: &mut help,
            picker: &mut picker,
            sidebar,
            quit: &mut quit,
            pending_task: &mut pending_task,
            pending_display_prompt: &mut pending_display_prompt,
            control: None,
            reducer: &mut reducer,
            redraw: &mut redraw,
        };
        handle_key(
            KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE),
            &mut context,
        );
    }

    #[test]
    fn tab_toggles_sidebar_when_no_mention_is_typed() {
        let mut input = PromptEditor::default();
        let mut sidebar = false;
        press_tab(&mut input, &mut sidebar);
        assert!(sidebar);
        press_tab(&mut input, &mut sidebar);
        assert!(!sidebar);
    }

    #[test]
    fn tab_completes_mention_instead_of_toggling_sidebar() {
        let mut input = PromptEditor::default();
        input.insert('@');
        let mut sidebar = false;
        press_tab(&mut input, &mut sidebar);
        assert!(!sidebar);
    }

    #[test]
    fn terminal_states_select_rows_and_up_at_top_recalls_the_last_task() {
        use loom_core::TaskControl;
        use loom_core::kernel::event::{EVENT_SCHEMA_VERSION, EventEnvelope, EventKind};
        use loom_core::kernel::id::TaskId;
        use loom_core::kernel::session::TaskStatus;

        let mut reducer = Reducer::default();
        reducer.begin_task("check the ledger");
        let task_id = TaskId::new();
        let envelope = |sequence: u64, kind: EventKind| EventEnvelope {
            schema_version: EVENT_SCHEMA_VERSION,
            timestamp_millis: None,
            sequence,
            task_id,
            kind,
        };
        reducer.reduce(&envelope(1, EventKind::TaskStarted), 0);
        reducer.reduce(&envelope(2, EventKind::TurnStarted { turn: 1 }), 0);
        reducer.reduce(&envelope(3, EventKind::TaskCompleted), 0);
        assert_eq!(reducer.task.status, Some(TaskStatus::Completed));
        assert_eq!(reducer.selection_targets().len(), 1, "turn 1 is selectable");

        let mut input = PromptEditor::default();
        let mut help = false;
        let mut picker = false;
        let mut sidebar = false;
        let mut quit = false;
        let mut pending_task = None;
        let mut pending_display_prompt = None;
        let mut redraw = false;
        let mut thread_scroll_back = 0usize;
        let mut sidebar_scroll_back = 0usize;
        {
            let mut context = KeyContext {
                input: &mut input,
                workspace: Path::new("."),
                help: &mut help,
                picker: &mut picker,
                sidebar: &mut sidebar,
                quit: &mut quit,
                pending_task: &mut pending_task,
                pending_display_prompt: &mut pending_display_prompt,
                control: None::<&'static TaskControl>,
                reducer: &mut reducer,
                redraw: &mut redraw,
            };
            // Down selects the first row even with no live task.
            route_event(
                crossterm::event::Event::Key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE)),
                || Ok(80u16),
                (&mut thread_scroll_back, &mut sidebar_scroll_back),
                &mut context,
            )
            .unwrap();
            assert!(context.reducer.selected.is_some());
            // Up past the first row recalls the last task into the composer.
            route_event(
                crossterm::event::Event::Key(KeyEvent::new(KeyCode::Up, KeyModifiers::NONE)),
                || Ok(80u16),
                (&mut thread_scroll_back, &mut sidebar_scroll_back),
                &mut context,
            )
            .unwrap();
        }
        assert_eq!(input.text, "check the ledger");
        assert_eq!(input.cursor, input.text.len());
    }

    #[test]
    fn idle_esc_does_not_quit_and_up_recalls_the_last_task() {
        let mut input = PromptEditor::default();
        let mut reducer = Reducer::default();
        reducer.begin_task("inspect the retry path");
        let mut help = false;
        let mut picker = false;
        let mut sidebar = false;
        let mut quit = false;
        let mut pending_task = None;
        let mut pending_display_prompt = None;
        let mut redraw = false;
        let mut context = KeyContext {
            input: &mut input,
            workspace: Path::new("."),
            help: &mut help,
            picker: &mut picker,
            sidebar: &mut sidebar,
            quit: &mut quit,
            pending_task: &mut pending_task,
            pending_display_prompt: &mut pending_display_prompt,
            control: None,
            reducer: &mut reducer,
            redraw: &mut redraw,
        };
        {
            handle_key(
                KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
                &mut context,
            );
            handle_key(KeyEvent::new(KeyCode::Up, KeyModifiers::NONE), &mut context);
        }
        assert!(!quit, "idle Esc must leave the composer, not quit");
        assert_eq!(input.text, "inspect the retry path");
        assert_eq!(input.cursor, input.text.len());
    }

    #[test]
    fn enter_on_an_empty_composer_sends_nothing() {
        let mut input = PromptEditor::default();
        let mut reducer = Reducer::default();
        let mut help = false;
        let mut picker = false;
        let mut sidebar = false;
        let mut quit = false;
        let mut pending_task = None;
        let mut pending_display_prompt = None;
        let mut redraw = false;
        let mut context = KeyContext {
            input: &mut input,
            workspace: Path::new("."),
            help: &mut help,
            picker: &mut picker,
            sidebar: &mut sidebar,
            quit: &mut quit,
            pending_task: &mut pending_task,
            pending_display_prompt: &mut pending_display_prompt,
            control: None,
            reducer: &mut reducer,
            redraw: &mut redraw,
        };
        handle_key(
            KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE),
            &mut context,
        );
        assert!(pending_task.is_none());
        assert!(pending_display_prompt.is_none());
        assert!(!quit);
    }

    #[test]
    fn ctrl_l_requests_a_redraw_and_resize_keeps_the_buffer() {
        let mut input = PromptEditor::default();
        input.insert('a');
        input.insert('b');
        let mut reducer = Reducer::default();
        let mut help = false;
        let mut picker = false;
        let mut sidebar = false;
        let mut quit = false;
        let mut pending_task = None;
        let mut pending_display_prompt = None;
        let mut redraw = false;
        let mut context = KeyContext {
            input: &mut input,
            workspace: Path::new("."),
            help: &mut help,
            picker: &mut picker,
            sidebar: &mut sidebar,
            quit: &mut quit,
            pending_task: &mut pending_task,
            pending_display_prompt: &mut pending_display_prompt,
            control: None,
            reducer: &mut reducer,
            redraw: &mut redraw,
        };
        {
            handle_key(
                KeyEvent::new(KeyCode::Char('l'), KeyModifiers::CONTROL),
                &mut context,
            );
            let mut thread_scroll = 0;
            let mut sidebar_scroll = 0;
            route_event(
                crossterm::event::Event::Resize(70, 24),
                || Ok(0),
                (&mut thread_scroll, &mut sidebar_scroll),
                &mut context,
            )
            .unwrap();
        }
        assert!(redraw);
        assert_eq!(input.text, "ab");
        assert_eq!(input.cursor, 2);
    }
}
