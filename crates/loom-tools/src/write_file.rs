//! The `write_file` tool: create or overwrite one workspace file.
//!
//! Mutating (architecture §10): the engine runs it sequentially. Path
//! handling goes through [`resolve_within`] exactly like the read-only
//! tools, so an escape is an execution-invariant violation, not policy.

use futures::future::BoxFuture;
use loom_kernel::tool::{
    BeforeImage, PathTouch, Tool, ToolContext, ToolEffects, ToolError, ToolOutput, ToolSpec,
};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::Value;
use std::path::Path;
use std::sync::OnceLock;

use crate::confinement::{resolve_within, workspace_relative};
use crate::policy::CommandPolicy;

/// Creates or overwrites one UTF-8 text file, confined to the workspace
/// root, creating missing parent directories.
#[derive(Default)]
pub struct WriteFileTool {
    /// Whether a failing fused cargo verify attempts one
    /// machine-applicable fix round under a never-worse gate (roadmap
    /// item 33). Off by default; set from the engine's opt-in config.
    autofix: bool,
    /// Workspace command policy consulted by the fused-verify path
    /// (item 2.6): an explicit deny on the fixed-table program skips
    /// the verification. Default = permissive, keeping the
    /// historical auto-allow.
    policy: CommandPolicy,
    /// Operator approval for a write before it touches disk. `None`
    /// fails closed: a write with no frontend to ask is refused.
    approval: Option<WriteApproval>,
}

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

/// Asks the operator to approve one write. The frontend returns a
/// [`WriteDecision`]; "never ask again" is recorded in the trust store
/// by the frontend before it returns `Allow`.
pub type WriteApproval = std::sync::Arc<
    dyn Fn(String, String) -> futures::future::BoxFuture<'static, WriteDecision> + Send + Sync,
>;

impl std::fmt::Debug for WriteFileTool {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // `dyn Fn` has no `Debug`; report only whether a gate is attached.
        formatter
            .debug_struct("WriteFileTool")
            .field("autofix", &self.autofix)
            .field("policy", &self.policy)
            .field("approval", &self.approval.is_some())
            .finish()
    }
}

impl WriteFileTool {
    /// Enables the fused-verify autofix round (roadmap item 33).
    #[must_use]
    pub fn with_autofix(mut self, autofix: bool) -> Self {
        self.autofix = autofix;
        self
    }

    /// Sets the workspace policy consulted by fused verify (item 2.6).
    #[must_use]
    pub fn with_policy(mut self, policy: CommandPolicy) -> Self {
        self.policy = policy;
        self
    }

    /// Attaches the operator approval gate for writes.
    #[must_use]
    pub fn with_approval(mut self, approval: WriteApproval) -> Self {
        self.approval = Some(approval);
        self
    }
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
struct WriteInput {
    /// Workspace-relative file path.
    path: String,
    /// File content to write.
    content: String,
    /// Optional cargo run after the write: check or test.
    #[serde(default)]
    verify: Option<crate::verify::Scope>,
}

impl Tool for WriteFileTool {
    fn spec(&self) -> &ToolSpec {
        static SPEC: OnceLock<ToolSpec> = OnceLock::new();
        SPEC.get_or_init(|| ToolSpec {
            name: "write_file".to_owned(),
            description: "Creates or overwrites one text file, creating parent \
                          directories. Read first if it exists; use edit_file for a \
                          targeted change."
                .to_owned(),
            parameters: crate::schema::parameters::<WriteInput>(),
        })
    }

    fn is_read_only(&self) -> bool {
        false
    }

    fn touched_paths(&self, input: &Value) -> Option<Vec<PathTouch>> {
        Some(match serde_json::from_value::<WriteInput>(input.clone()) {
            Ok(parsed) => vec![PathTouch::write(parsed.path)],
            Err(_) => Vec::new(),
        })
    }

    fn requires_approval(&self, _input: &Value) -> bool {
        self.approval.is_some()
    }

    fn call<'a>(
        &'a self,
        input: Value,
        ctx: &'a ToolContext,
    ) -> BoxFuture<'a, Result<ToolOutput, ToolError>> {
        Box::pin(async move {
            let input: WriteInput = serde_json::from_value(input)
                .map_err(|err| ToolError::InvalidInput(format!("invalid arguments: {err}")))?;
            let display = input.path;
            let path = resolve_within(&ctx.workspace_root, &display)?;
            // Control-state gate (threat-model trust boundary 2): a
            // model-written `.loom/commands.toml` or `.git/hooks/*` is
            // escalation wearing the operator's signature.
            crate::confinement::ensure_mutable(&ctx.workspace_root, &path)?;
            let relative = workspace_relative(&ctx.workspace_root, &path);
            let mut content = input.content;
            if let Some(approval) = &self.approval {
                match approval(relative.clone(), content.clone()).await {
                    WriteDecision::Allow => {}
                    WriteDecision::Edit(edited) => content = edited,
                    WriteDecision::Decline => {
                        return Err(ToolError::Declined(format!(
                            "write to \"{relative}\" was declined by the operator"
                        )));
                    }
                }
            }
            let scope = input.verify;
            let written = content.len();
            let moved_path = path.clone();
            let moved_display = display.clone();
            let moved_root = ctx.workspace_root.clone();
            // Tier-2 rewind capture rides the blocking write below: the
            // pre-image is read from the file the tool is about to
            // modify, before the write, and returned to the effects.
            let artifacts = ctx.artifacts.clone();
            let captured_relative = relative.clone();
            let before_images =
                tokio::task::spawn_blocking(move || -> Result<Vec<BeforeImage>, ToolError> {
                    // Syntax guard (roadmap item 5 phase B): refuse the
                    // candidate before anything reaches the disk. A file the
                    // grammar already cannot read (no file yet, or a legacy
                    // buffer that fails to parse) must not block the write:
                    // the guard only refuses a buffer it is making worse.
                    // One read feeds both the guard and the tier-2
                    // pre-image: raw bytes (UTF-8 loss degrades to the same
                    // empty previous the guard already tolerated).
                    let bytes = match std::fs::read(&moved_path) {
                        Ok(bytes) => {
                            // Check-then-open re-verification (review
                            // item 2.2): the pre-image read follows any
                            // component swapped to an outside symlink
                            // after resolution — refuse before the bytes
                            // reach the transcript.
                            crate::confinement::verify_within(&moved_root, &moved_path)?;
                            Some(bytes)
                        }
                        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
                        Err(error) => {
                            return Err(ToolError::Execution(format!(
                                "cannot read \"{moved_display}\": {error}"
                            )));
                        }
                    };
                    let previous =
                        std::str::from_utf8(bytes.as_deref().unwrap_or(b"")).unwrap_or_default();
                    crate::syntax::guard_against(previous, &content, &moved_path).map_err(
                        |err| {
                            ToolError::InvalidInput(format!(
                                "refusing to write \"{moved_display}\": {err}"
                            ))
                        },
                    )?;
                    let before_images = crate::pre_image::capture_before_image(
                        artifacts.as_deref(),
                        &captured_relative,
                        bytes.as_deref(),
                    )
                    .into_iter()
                    .collect();
                    write_file(&moved_root, &moved_path, content.as_bytes()).map_err(|err| {
                        ToolError::Execution(format!("cannot write \"{moved_display}\": {err}"))
                    })?;
                    Ok(before_images)
                })
                .await
                .map_err(|err| ToolError::Execution(format!("write task failed: {err}")))??;
            let mut effects = ToolEffects::none().with_file_written(relative.clone());
            for image in before_images {
                effects = effects.with_before_image(image);
            }
            let mut content = format!("wrote {written} bytes to {display}");
            let mut truncated = false;
            // Trace-level observations from the fused verify (e.g. the
            // unconfined-runner notice) ride the host output.
            let mut notices = Vec::new();
            if let Some(scope) = scope {
                let (rendered, fused_effects) =
                    crate::fusion::run_fused(scope, ctx, &relative, self.autofix, &self.policy)
                        .await?;
                content = format!("{content}\n\n--- verify ---\n{}", rendered.content);
                truncated = rendered.truncated;
                notices = rendered.notices;
                // The fused run's command (and any kept autofix writes,
                // pre-images, and repair notes) fold into this call's
                // effects (roadmap item 33).
                effects = effects.merge(fused_effects);
            }
            let mut output = ToolOutput::new(content).with_effects(effects);
            output.notices = notices;
            if truncated {
                output = output.with_truncated();
            }
            Ok(output)
        })
    }
}

/// Verifies the parent is still confined (review item 2.2), then
/// replaces the file atomically (review item 2.3): temp file in the
/// same directory, fsync, permissions carry-over, rename. A crash
/// mid-write can no longer leave a truncated file behind.
fn write_file(root: &Path, path: &Path, bytes: &[u8]) -> Result<(), ToolError> {
    crate::confinement::verify_parent_within(root, path)?;
    crate::atomic::atomic_write(path, bytes)
        .map_err(|err| ToolError::Execution(format!("cannot write: {err}")))
}

#[cfg(test)]
mod tests;
