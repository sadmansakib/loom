//! Per-turn compile and commit plumbing: the context budget, fact
//! scanning, request compilation (§8), and the persist-then-commit
//! writers for items, task records, and todo blocks (§6.1, ADR-012).

use super::Agent;
use super::continuation::MAX_TOKENS_CONTINUATION_PROMPT;
use super::error::persistence;
use super::summary::Accounting;
use super::{TaskError, derive_reserved_output_tokens};
use crate::context::{CompiledContext, ContextBudget, ContextInput, PruneCheckpoint};
use crate::event::{EventKind, EventSink};
use crate::id::TaskId;
use crate::model::ModelCapabilities;
use crate::session::{PlannedTurn, Session, TaskRecord};
use crate::tool::ToolRegistry;
use crate::transcript::{AssistantMessage, Item, ToolResult};
use std::sync::Arc;

impl Agent {
    /// The task's input budget: the window less the reserved output
    /// (§6.4), derived once per task.
    pub(super) fn task_budget(
        &self,
        capabilities: &ModelCapabilities,
    ) -> Result<ContextBudget, TaskError> {
        let reserved_output_tokens =
            derive_reserved_output_tokens(capabilities, self.output_reservation);
        Ok(ContextBudget::from_window(
            capabilities.max_context_tokens,
            reserved_output_tokens,
        )?)
    }

    /// Scans repository facts on the blocking pool (2E, ADR-015): the
    /// scan walks the tree and shells out to git — blocking work, never
    /// on this async worker. The task text lets an evidence-first source
    /// rank task-relevant files in the same one-shot snapshot.
    pub(super) async fn scan_facts(
        &self,
        task: &str,
    ) -> Result<crate::context::KnownFacts, TaskError> {
        let source = Arc::clone(&self.facts);
        let task = task.to_owned();
        tokio::task::spawn_blocking(move || source.scan_for(&task))
            .await
            .map_err(|_| TaskError::Internal("facts scan panicked".to_owned()))
    }

    /// Compiles one turn's model request from durable state (§8): the
    /// compiler owns every context decision; the loop only passes it
    /// the inputs. Runs on the blocking pool — tokenization and projection
    /// are synchronous CPU work, and the engine future is polled inline in
    /// the UI loop, so doing this on the executor would freeze input and
    /// drawing for the whole compile.
    #[allow(clippy::too_many_arguments)]
    pub(super) async fn compile_turn(
        &self,
        session: &Session,
        task_id: TaskId,
        budget: ContextBudget,
        capabilities: &ModelCapabilities,
        facts: &crate::context::KnownFacts,
        prune_checkpoint: Option<&PruneCheckpoint>,
        turn_tools: &ToolRegistry,
    ) -> Result<CompiledContext, TaskError> {
        let compiler = Arc::clone(&self.compiler);
        let session = session.clone();
        let capabilities = *capabilities;
        let facts = facts.clone();
        let checkpoint = prune_checkpoint.cloned();
        let turn_tools = turn_tools.clone();
        let model = self.model.clone();
        let config = self.config.clone();
        tokio::task::spawn_blocking(move || {
            let task = session
                .tasks
                .iter()
                .find(|task| task.id == task_id)
                .ok_or_else(|| TaskError::Protocol("task record missing".to_owned()))?;
            compiler
                .compile(ContextInput {
                    session: &session,
                    tools: &turn_tools,
                    task,
                    budget,
                    capabilities: &capabilities,
                    model: &model,
                    config: &config,
                    facts: &facts,
                    prune_checkpoint: checkpoint.as_ref(),
                })
                .map_err(std::convert::Into::into)
        })
        .await
        .map_err(|_| TaskError::Internal("context compiler panicked".to_owned()))?
    }

    /// The single atomic commit point of a turn (§6.1): the assistant item
    /// and one result per call, or nothing on a validation failure.
    ///
    /// With a store attached this is persist-then-commit: the planned turn is
    /// written first (one store transaction), then applied in memory. A store
    /// failure returns [`TaskError::Persistence`] and the transcript is
    /// untouched (ADR-012).
    pub(super) fn commit(
        &self,
        session: &mut Session,
        assistant: AssistantMessage,
        results: Vec<ToolResult>,
    ) -> Result<(), TaskError> {
        let planned: PlannedTurn = session
            .plan_turn(assistant, results)
            .map_err(|error| TaskError::Internal(error.to_string()))?;
        if let Some(store) = &self.store {
            store
                .append_turn(&session.id, &planned)
                .map_err(persistence)?;
        }
        session.apply_planned_turn(planned);
        Ok(())
    }

    /// Mirrors a task record to the store, if one is attached.
    pub(super) fn persist_task(
        &self,
        session: &Session,
        record: &TaskRecord,
    ) -> Result<(), TaskError> {
        if let Some(store) = &self.store {
            store
                .upsert_task(&session.id, record)
                .map_err(persistence)?;
        }
        Ok(())
    }

    /// Re-appends the current todo list at the transcript tail (roadmap
    /// item 8 phase B): the loop's half of the tail projection rule.
    ///
    /// Called only when a turn's tool batch changed the list, so the
    /// freshest plan block lands at the tail exactly at the moments it
    /// changed — never duplicated on quiet turns. Because the transcript
    /// is append-only, the projected prefix stays byte-identical for
    /// provider caching, and every earlier block simply rides in
    /// history (where the pruning compiler's user elision may eventually
    /// reclaim it — the last user item, which a fresh block is, is
    /// protected). Persist-then-commit like every other item; an empty
    /// list projects nothing.
    pub(super) fn append_todo_block(&self, session: &mut Session) -> Result<(), TaskError> {
        if session.todos.is_empty() {
            return Ok(());
        }
        let block = Item::User {
            text: session.todos.render(),
        };
        if let Some(store) = &self.store {
            store
                .append_item(&session.id, session.next_index(), &block)
                .map_err(persistence)?;
        }
        session
            .push_item(block)
            .map_err(|error| TaskError::Internal(error.to_string()))?;
        Ok(())
    }

    /// Persist-then-push a harness-authored user notice. The caller emits its
    /// `LoopNudge` itself, so the event-order pins stay with the call site.
    pub(super) fn inject_notice(
        &self,
        session: &mut Session,
        notice: Item,
    ) -> Result<(), TaskError> {
        if let Some(store) = &self.store {
            store
                .append_item(&session.id, session.next_index(), &notice)
                .map_err(persistence)?;
        }
        session
            .push_item(notice)
            .map_err(|error| TaskError::Internal(error.to_string()))?;
        Ok(())
    }

    /// Emit a `LoopNudge` for a harness notice, then persist and push it.
    /// Emit comes first to keep the pinned event order.
    pub(super) fn nudge(
        &self,
        session: &mut Session,
        sink: &dyn EventSink,
        task_id: TaskId,
        text: String,
    ) -> Result<(), TaskError> {
        sink.emit(task_id, EventKind::LoopNudge { text: text.clone() });
        self.inject_notice(session, Item::User { text })
    }

    /// Continuation for a truncated or paused reply: commit the partial,
    /// inject the continue reminder, emit its `LoopNudge`, then sync
    /// accounting and check the turn cap. Order is pinned by the
    /// `*_event_order_is_pinned` tests.
    pub(super) fn continue_truncated(
        &self,
        session: &mut Session,
        assistant: AssistantMessage,
        sink: &dyn EventSink,
        task_id: TaskId,
        turn: u32,
        accounting: &mut Accounting,
    ) -> Result<(), TaskError> {
        self.commit(session, assistant, Vec::new())?;
        self.inject_notice(
            session,
            Item::User {
                text: MAX_TOKENS_CONTINUATION_PROMPT.to_owned(),
            },
        )?;
        sink.emit(
            task_id,
            EventKind::LoopNudge {
                text: MAX_TOKENS_CONTINUATION_PROMPT.to_owned(),
            },
        );
        accounting.turns = turn;
        accounting.sync(session, task_id);
        if turn == self.max_turns {
            return Err(TaskError::MaxTurns {
                max_turns: self.max_turns,
            });
        }
        self.reconcile_surface();
        Ok(())
    }
}
