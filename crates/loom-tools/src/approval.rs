//! The operator's approval for tools that write model-authored text:
//! what a frontend is asked, what it answers, and the checks every gated
//! tool shares.

use loom_kernel::tool::ToolError;
use std::ops::Range;
use std::path::Path;

use crate::confinement::workspace_relative;

/// The operator's answer to one write approval.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WriteDecision {
    /// Write the proposed content as-is.
    Allow,
    /// Refuse the write.
    Decline,
    /// Write this edited content instead of the proposed one.
    Edit(String),
}

/// One file change waiting for the operator's answer.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct WriteProposal {
    /// Workspace-relative path of the file.
    pub path: String,
    /// The complete file content that would be written.
    pub content: String,
    /// The `(old, new)` text of each replacement, for the preview. Empty
    /// when the call writes the whole file.
    pub replacements: Vec<(String, String)>,
    /// Further files the same answer covers.
    pub other_files: Vec<String>,
    /// Files the call creates, moves, or deletes, one description each.
    pub file_operations: Vec<String>,
}

impl WriteProposal {
    /// Whether the operator may answer with [`WriteDecision::Edit`]: one
    /// text can only stand for a single file's content. Otherwise
    /// `content` is empty and such an answer counts as a refusal.
    #[must_use]
    pub fn is_editable(&self) -> bool {
        self.other_files.is_empty() && self.file_operations.is_empty()
    }
}

/// Execution budget of a call that asks the operator first: the wait for
/// the answer counts against it, and the default budget is too short for
/// a person.
pub(crate) const APPROVAL_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(600);

/// Asks the operator to approve one write. The frontend returns a
/// [`WriteDecision`]; "never ask again" is recorded in the trust store
/// by the frontend before it returns `Allow`.
pub type WriteApproval = std::sync::Arc<
    dyn Fn(WriteProposal) -> futures::future::BoxFuture<'static, WriteDecision> + Send + Sync,
>;

/// Asks the operator about one proposal. `None` means write it as
/// proposed, `Some` carries the text the operator wants instead. `action`
/// names the change in the refusal the model reads.
pub(crate) async fn resolve_approval(
    approval: &WriteApproval,
    action: &str,
    proposal: WriteProposal,
) -> Result<Option<String>, ToolError> {
    let proposed = proposal.content.clone();
    let editable = proposal.is_editable();
    let target = if proposal.other_files.is_empty() {
        format!("\"{}\"", proposal.path)
    } else {
        format!("{} files", proposal.other_files.len() + 1)
    };
    match approval(proposal).await {
        WriteDecision::Allow => Ok(None),
        WriteDecision::Edit(edited) if editable => Ok((edited != proposed).then_some(edited)),
        WriteDecision::Edit(_) | WriteDecision::Decline => Err(ToolError::Declined(format!(
            "{action} to {target} was declined by the operator"
        ))),
    }
}

/// Refuses a write whose file changed while the operator was deciding:
/// writing the approved text would undo that change.
pub(crate) fn ensure_unchanged(root: &Path, path: &Path, original: &str) -> Result<(), ToolError> {
    if crate::edit_file::load_text(path)? == original {
        return Ok(());
    }
    Err(changed_while_waiting(root, path))
}

/// The refusal of a write whose file is no longer what was proposed.
pub(crate) fn changed_while_waiting(root: &Path, path: &Path) -> ToolError {
    ToolError::Execution(format!(
        "\"{}\" changed while the edit waited for approval; read it again",
        workspace_relative(root, path)
    ))
}

/// The whole lines a set of replacements touches, before and after.
/// `changes` are byte ranges of `text` with their new text, in ascending
/// order, without overlaps, on char boundaries. Changes that share a line
/// share an entry.
pub(crate) fn changed_blocks(
    text: &str,
    changes: impl IntoIterator<Item = (Range<usize>, String)>,
) -> Vec<(String, String)> {
    /// `start..end` in the original, rewritten up to `cursor`.
    struct Block {
        start: usize,
        end: usize,
        cursor: usize,
        new: String,
    }
    let mut blocks: Vec<Block> = Vec::new();
    for (range, replacement) in changes {
        let start = text[..range.start].rfind('\n').map_or(0, |at| at + 1);
        let end = text[range.end..]
            .find('\n')
            .map_or(text.len(), |at| range.end + at);
        if blocks.last().is_none_or(|block| start > block.end) {
            blocks.push(Block {
                start,
                end,
                cursor: start,
                new: String::new(),
            });
        }
        if let Some(block) = blocks.last_mut() {
            block.new.push_str(&text[block.cursor..range.start]);
            block.new.push_str(&replacement);
            block.cursor = range.end;
            block.end = block.end.max(end);
        }
    }
    blocks
        .into_iter()
        .map(|mut block| {
            block.new.push_str(&text[block.cursor..block.end]);
            (text[block.start..block.end].to_owned(), block.new)
        })
        .collect()
}

/// The note a result carries when the operator changed the model's text.
pub(crate) fn operator_edit_note(files: &[String]) -> String {
    if files.is_empty() {
        return String::new();
    }
    format!(
        "; the operator changed the edit to {} before it was written",
        files.join(", ")
    )
}

/// Runs the file work on either side of the operator's answer off the
/// async threads.
pub(crate) async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, ToolError> + Send + 'static,
) -> Result<T, ToolError> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|err| ToolError::Execution(format!("file task failed: {err}")))?
}
