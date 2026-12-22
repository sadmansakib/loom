//! Session: transcript plus task records.
//!
//! A [`Session`] is the durable unit of conversational state (ADR-004). Its
//! transcript — an append-only `Vec` of [`Item`]s — is the **source of
//! truth**: rebuilding a session means loading its items in index order,
//! never replaying the event stream. Task records carry per-run metadata
//! only; the task's user input lives in the transcript, not duplicated in
//! the record.
//!
//! ## Turn atomicity
//!
//! [`Session::append_turn`] is the only way a tool-call turn should enter
//! the transcript. It appends the assistant item and one result per tool
//! call **as one unit**, validating that the results answer the calls in
//! original order *before* appending anything — so a failed validation
//! leaves the transcript untouched. Persistence wraps the same boundary in
//! one SQLite transaction (§6.1).

use crate::id::TaskId;
use crate::transcript::{AssistantMessage, Item, ItemIndex, ToolResult};
use serde::{Deserialize, Serialize};

pub use crate::session_data::{
    TODO_BLOCK_HEADER, TaskRecord, TaskStatus, TerminalTaskStatus, TodoItem, TodoList, TodoStatus,
};

/// Errors from mutating a [`Session`] transcript.
#[non_exhaustive]
#[derive(Debug, thiserror::Error)]
pub enum SessionError {
    /// A turn's tool results did not answer its tool calls one-to-one, in
    /// original call order. No items were appended.
    #[error("tool results do not match tool calls in order (first problem at call `{call_id}`)")]
    ToolResultsMismatch {
        /// The call id where the mismatch was detected.
        call_id: String,
    },
    /// An assistant item carrying tool calls was pushed outside
    /// [`Session::append_turn`], which would commit tool calls without
    /// their results. Nothing was appended.
    #[error("assistant items with tool calls must be committed via append_turn")]
    AssistantToolCallsNeedAppendTurn,
}

/// One conversation: its durable transcript plus metadata for every task
/// run inside it.
///
/// Items are addressed by [`ItemIndex`]; because the transcript only
/// grows, an index handed out by [`Session::push_item`] or
/// [`Session::append_turn`] stays valid for the life of the session.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Session {
    /// Identity of this session (used as the persistence key).
    pub id: crate::id::SessionId,
    /// The append-only conversation record; source of truth for context.
    pub transcript: Vec<Item>,
    /// Metadata for each task run, in start order.
    pub tasks: Vec<TaskRecord>,
    /// The kernel-owned todo list (roadmap item 8 phase B), carried as
    /// per-session state so the `todo` tool's mutations and the loop's
    /// tail re-append rule read and write one value. `#[serde(default)]`
    /// keeps pre-todo session files loading. Item-keyed stores rebuild
    /// sessions from the transcript alone, so a reloaded session starts
    /// with an empty list while the transcript's appended
    /// [`TodoList::render`] blocks keep the model's view intact; the
    /// event stream's `TodoUpdated` events reconstruct the list for
    /// replay consumers.
    #[serde(default)]
    pub todos: TodoList,
}

impl Session {
    /// Creates an empty session with the given id.
    #[must_use]
    pub fn new(id: crate::id::SessionId) -> Self {
        Self {
            id,
            transcript: Vec::new(),
            tasks: Vec::new(),
            todos: TodoList::default(),
        }
    }

    /// The index the next appended item will receive.
    #[must_use]
    pub fn next_index(&self) -> ItemIndex {
        // A u32 would overflow after 4 billion items; not a real risk for
        // an append-only conversation held in memory.
        ItemIndex::from(
            // The transcript never approaches u32::MAX items (see above).
            #[allow(clippy::cast_possible_truncation)]
            (self.transcript.len() as u32),
        )
    }

    /// Appends a single item and returns its stable transcript index.
    ///
    /// For turns that contain tool calls use [`Session::append_turn`]:
    /// it is the atomicity boundary. This method rejects an assistant
    /// item carrying tool calls in **every** build — committing one
    /// without its results would break the turn invariant.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError::AssistantToolCallsNeedAppendTurn`] when
    /// `item` is an assistant item carrying tool calls; the transcript
    /// is left unchanged.
    pub fn push_item(&mut self, item: Item) -> Result<ItemIndex, SessionError> {
        if let Item::Assistant(assistant) = &item
            && !assistant.tool_calls.is_empty()
        {
            return Err(SessionError::AssistantToolCallsNeedAppendTurn);
        }
        let index = self.next_index();
        self.transcript.push(item);
        Ok(index)
    }

    /// Atomically commits one agent turn: the assistant message followed
    /// by exactly one result per tool call, in original call order.
    ///
    /// Validation happens fully before the first append, so on
    /// [`SessionError`] the transcript is unchanged — the in-memory mirror
    /// of §6.1's "commit = turn" guarantee.
    ///
    /// Returns `[assistant_start, results_start]`. When the turn has no
    /// tool calls (`EndTurn`), `results_start` equals the index one past the
    /// assistant item — i.e. [`Session::next_index`] at commit time, a
    /// slot no item of this turn occupies. Persistence should slice
    /// `[assistant_start, next_index())`, not read through
    /// `results_start`.
    ///
    /// This is plan-then-apply in one call. The agent loop instead calls
    /// [`Session::plan_turn`], persists the [`PlannedTurn`], and then
    /// [`Session::apply_planned_turn`] — persist-then-commit (ADR-012).
    ///
    /// # Errors
    ///
    /// Returns [`SessionError`] when validation fails (results do not
    /// match tool calls one-to-one, in order); the transcript is
    /// unchanged.
    pub fn append_turn(
        &mut self,
        assistant: AssistantMessage,
        results: Vec<ToolResult>,
    ) -> Result<[ItemIndex; 2], SessionError> {
        let planned = self.plan_turn(assistant, results)?;
        Ok(self.apply_planned_turn(planned))
    }

    /// Validates one turn and computes the indices it will occupy, without
    /// mutating the transcript.
    ///
    /// Split from [`Session::append_turn`] so a caller can write the turn to
    /// durable storage **before** committing it in memory (ADR-012,
    /// persist-then-commit): the store persists the returned [`PlannedTurn`],
    /// then [`Session::apply_planned_turn`] commits it. Validation is
    /// identical to the old `append_turn`, so a planned turn always applies.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError`] when the results do not match the tool
    /// calls one-to-one, in original call order.
    pub fn plan_turn(
        &self,
        assistant: AssistantMessage,
        results: Vec<ToolResult>,
    ) -> Result<PlannedTurn, SessionError> {
        // Pairwise check first: results must answer the calls 1:1, in order.
        for (call, result) in assistant.tool_calls.iter().zip(results.iter()) {
            if call.id != result.call_id {
                return Err(SessionError::ToolResultsMismatch {
                    call_id: call.id.to_string(),
                });
            }
        }
        if assistant.tool_calls.len() != results.len() {
            // zip stopped at the shorter side without mismatching; the
            // first item past the shorter side is the offender. Missing
            // results: the first unanswered call. Surplus results: the
            // first result with no call. (Indexing is safe: lengths
            // differ, so exactly one side extends past the other.)
            let call_id = match assistant.tool_calls.get(results.len()) {
                Some(call) => call.id.to_string(),
                None => results[assistant.tool_calls.len()].call_id.to_string(),
            };
            return Err(SessionError::ToolResultsMismatch { call_id });
        }

        let assistant_at = self.next_index();
        let results_at = ItemIndex::from(assistant_at.as_u32() + 1);
        Ok(PlannedTurn {
            assistant_at,
            results_at,
            assistant,
            results,
        })
    }

    /// Applies a turn produced by [`Session::plan_turn`].
    ///
    /// Infallible: planning validated the call↔result pairing and fixed the
    /// indices. Returns `[assistant_start, results_start]` like
    /// [`Session::append_turn`].
    ///
    /// # Panics
    ///
    /// In debug builds only, if `planned` was not produced against the
    /// current transcript tip (its `assistant_at` is not
    /// [`Session::next_index`]); a `PlannedTurn` from this session's
    /// immediately preceding [`Session::plan_turn`] always holds.
    pub fn apply_planned_turn(&mut self, planned: PlannedTurn) -> [ItemIndex; 2] {
        let PlannedTurn {
            assistant_at,
            results_at,
            assistant,
            results,
        } = planned;
        debug_assert_eq!(
            assistant_at,
            self.next_index(),
            "planned turn applied against a moved transcript tip"
        );
        self.transcript.push(Item::Assistant(assistant));
        for result in results {
            self.transcript.push(Item::ToolResult(result));
        }
        [assistant_at, results_at]
    }

    /// Records a task run in this session. The task's input is *not*
    /// stored here — it is already an `Item::User` in the transcript.
    pub fn push_task(&mut self, record: TaskRecord) {
        self.tasks.push(record);
    }

    /// Mutable access to a task record by id, if present.
    pub fn task_mut(&mut self, id: TaskId) -> Option<&mut TaskRecord> {
        self.tasks.iter_mut().find(|task| task.id == id)
    }
}

/// A validated turn, planned before it is written anywhere.
///
/// [`Session::plan_turn`] returns one, fixing the indices it will occupy;
/// a store persists it and [`Session::apply_planned_turn`] commits it to the
/// in-memory transcript. Because the indices are frozen at plan time, storing
/// the turn and applying it cannot disagree (persist-then-commit, ADR-012).
#[derive(Debug, Clone, PartialEq)]
pub struct PlannedTurn {
    assistant_at: ItemIndex,
    results_at: ItemIndex,
    assistant: AssistantMessage,
    results: Vec<ToolResult>,
}

impl PlannedTurn {
    /// Index the assistant item occupies.
    #[must_use]
    pub fn assistant_at(&self) -> ItemIndex {
        self.assistant_at
    }

    /// Index the first tool result occupies. For a turn with no tool calls
    /// (`EndTurn`) no item occupies it; it is one past the turn's last item.
    #[must_use]
    pub fn results_at(&self) -> ItemIndex {
        self.results_at
    }

    /// The assistant message.
    #[must_use]
    pub fn assistant(&self) -> &AssistantMessage {
        &self.assistant
    }

    /// The tool results, in original call order.
    #[must_use]
    pub fn results(&self) -> &[ToolResult] {
        &self.results
    }

    /// The `(index, item)` pairs in append order: the assistant item first,
    /// then one item per tool result.
    pub fn items(&self) -> impl Iterator<Item = (ItemIndex, Item)> + '_ {
        let assistant =
            std::iter::once((self.assistant_at, Item::Assistant(self.assistant.clone())));
        let results = self.results.iter().enumerate().map(|(offset, result)| {
            // A turn's result count is bounded by the model's tool calls.
            #[allow(clippy::cast_possible_truncation)]
            let offset = offset as u32;
            let index = ItemIndex::from(self.results_at.as_u32() + offset);
            (index, Item::ToolResult(result.clone()))
        });
        assistant.chain(results)
    }
}

#[cfg(test)]
mod tests;
