use crate::approval::{
    APPROVAL_TIMEOUT, WriteApproval, WriteProposal, blocking, ensure_unchanged, operator_edit_note,
    resolve_approval,
};
use crate::budget::ToolBudgets;
use crate::confinement::{resolve_within, workspace_relative};
use futures::future::BoxFuture;
use loom_kernel::tool::{
    BeforeImage, PathTouch, Tool, ToolContext, ToolEffects, ToolError, ToolOutput, ToolSpec,
};
use schemars::JsonSchema;
use serde::Deserialize;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use super::{
    FlatSymbol, Symbol, SymbolLanguage, name_path_matches, parse_symbols, read_symbol_source,
    replaced_head,
};

// ---------------------------------------------------------------------------
// replace_symbol
// ---------------------------------------------------------------------------

/// Rewrites one symbol's definition by name-path — the one-call
/// replacement for the read→edit chain when the change is "rewrite this
/// function".
#[derive(Default)]
pub struct ReplaceSymbolTool {
    /// Output budgets (item 20.2): the replaced-definition echo head.
    pub(crate) budgets: ToolBudgets,
    /// Operator approval before anything touches disk. `None` writes
    /// unattended.
    approval: Option<WriteApproval>,
}

impl std::fmt::Debug for ReplaceSymbolTool {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // `dyn Fn` has no `Debug`; report only whether a gate is attached.
        formatter
            .debug_struct("ReplaceSymbolTool")
            .field("budgets", &self.budgets)
            .field("approval", &self.approval.is_some())
            .finish()
    }
}

impl ReplaceSymbolTool {
    /// Builds the tool under explicit output budgets (the engine's
    /// registration path; item 20.2).
    #[must_use]
    pub fn with_budgets(mut self, budgets: ToolBudgets) -> Self {
        self.budgets = budgets;
        self
    }

    /// Attaches the operator approval gate for symbol rewrites.
    #[must_use]
    pub fn with_approval(mut self, approval: WriteApproval) -> Self {
        self.approval = Some(approval);
        self
    }
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
struct ReplaceInput {
    /// Workspace-relative path of the file holding the symbol.
    #[serde(default)]
    path: Option<String>,
    /// Name-path addressing the symbol (`Class/method`). Suffix match by
    /// default; a leading `/` anchors at the top level.
    #[serde(default)]
    name_path: Option<String>,
    /// The full replacement definition, including the signature and
    /// decorators where the language uses them. Must parse on its own.
    #[serde(default)]
    body: Option<String>,
    /// Batch: several symbols rewritten in order, stopping at the first
    /// failure (earlier changes stay).
    #[serde(default)]
    changes: Option<Vec<SymbolChange>>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
struct SymbolChange {
    /// Workspace-relative path of the file holding the symbol.
    path: String,
    /// Name-path addressing the symbol.
    name_path: String,
    /// The full replacement definition.
    body: String,
}

impl ReplaceInput {
    /// Splits the call into ordered changes, rejecting the missing and
    /// mixed forms once, up front.
    fn batch(self) -> Result<Vec<SymbolChange>, ToolError> {
        match (self.path, self.name_path, self.body, self.changes) {
            (Some(path), Some(name_path), Some(body), None) => Ok(vec![SymbolChange {
                path,
                name_path,
                body,
            }]),
            (None, None, None, Some(changes)) => {
                if changes.is_empty() {
                    return Err(ToolError::InvalidInput(String::from(
                        "changes must contain at least one change",
                    )));
                }
                Ok(changes)
            }
            _ => Err(ToolError::InvalidInput(String::from(
                "pass either path + name_path + body (single symbol) or changes (batch), \
                 not a mix",
            ))),
        }
    }
}

impl Tool for ReplaceSymbolTool {
    fn spec(&self) -> &ToolSpec {
        static SPEC: OnceLock<ToolSpec> = OnceLock::new();
        SPEC.get_or_init(|| ToolSpec {
            name: "replace_symbol".to_owned(),
            description: "Replaces one symbol's whole definition in a Rust, \
                          Python, or TypeScript file, addressed by name-path \
                          (e.g. `Class/method`, suffix-matched; leading `/` \
                          anchors at top level). `body` is the complete new \
                          definition including its signature; `changes` does \
                          several in order, stopping at the first failure. One \
                          atomic write per file; the file must still parse. Find \
                          name-paths with `symbols_overview`."
                .to_owned(),
            parameters: crate::schema::parameters::<ReplaceInput>(),
        })
    }

    fn is_read_only(&self) -> bool {
        false
    }

    fn requires_approval(&self, _input: &serde_json::Value) -> bool {
        self.approval.is_some()
    }

    fn timeout(&self) -> Option<std::time::Duration> {
        self.approval.is_some().then_some(APPROVAL_TIMEOUT)
    }

    fn touched_paths(&self, input: &serde_json::Value) -> Option<Vec<PathTouch>> {
        Some(
            match serde_json::from_value::<ReplaceInput>(input.clone()) {
                Ok(parsed) => {
                    let mut paths: Vec<String> = Vec::new();
                    if let Ok(changes) = parsed.batch() {
                        for change in changes {
                            if !paths.contains(&change.path) {
                                paths.push(change.path);
                            }
                        }
                    }
                    paths.into_iter().map(PathTouch::write).collect()
                }
                Err(_) => Vec::new(),
            },
        )
    }

    fn failure_hint(&self, failure: loom_kernel::transcript::ToolFailure) -> Option<String> {
        if matches!(failure, loom_kernel::transcript::ToolFailure::InvalidInput) {
            return Some(
                "call `symbols_overview` on the file first; address the \
                 symbol by its listed name-path (`Class/method` — extend it \
                 if several symbols share the suffix), and pass the complete \
                 new definition including the signature as `body`."
                    .to_owned(),
            );
        }
        None
    }

    fn call<'a>(
        &'a self,
        input: serde_json::Value,
        ctx: &'a ToolContext,
    ) -> BoxFuture<'a, Result<ToolOutput, ToolError>> {
        Box::pin(async move {
            let input: ReplaceInput = serde_json::from_value(input)
                .map_err(|err| ToolError::InvalidInput(format!("invalid arguments: {err}")))?;
            let batch = input.batch()?;
            let root = ctx.workspace_root.clone();
            let artifacts = ctx.artifacts.clone();
            let head_bytes = self.budgets.replace_symbol_head_bytes;
            // Applied one at a time, each reread from disk, so several
            // changes to one file compose. A single change keeps the
            // previous-definition echo; a batch reports one line each
            // instead, because the model wrote every body it sent.
            let mut applied: Vec<(String, String, usize, String)> = Vec::with_capacity(batch.len());
            let mut effects = ToolEffects::none();
            let mut operator_edited: Vec<String> = Vec::new();
            for change in batch {
                let result = self.apply(&root, change, artifacts.clone()).await;
                let (applied_change, before_images) = match result {
                    Ok(value) => value,
                    // A refusal stays a refusal: the operator's answer is
                    // recorded from the error kind.
                    Err(ToolError::Declined(message)) if !applied.is_empty() => {
                        return Err(ToolError::Declined(format!(
                            "{message} ({} earlier change(s) were applied)",
                            applied.len()
                        )));
                    }
                    // Stop at the first failure; say what already landed
                    // so the model does not redo it.
                    Err(err) if !applied.is_empty() => {
                        return Err(ToolError::Execution(format!(
                            "{err} ({} earlier change(s) were applied)",
                            applied.len()
                        )));
                    }
                    Err(err) => return Err(err),
                };
                effects = effects.with_file_written(applied_change.relative.clone());
                for image in before_images {
                    effects = effects.with_before_image(image);
                }
                if applied_change.operator_edited {
                    operator_edited.push(applied_change.relative.clone());
                }
                applied.push((
                    applied_change.relative,
                    applied_change.symbol.display(),
                    applied_change.new_text.len(),
                    applied_change.replaced,
                ));
            }

            let note = operator_edit_note(&operator_edited);
            let content = if let [(relative, display, len, replaced)] = applied.as_slice() {
                format!(
                    "replaced {display} in {relative} ({len} byte body){note}; previous \
                     definition started with:\n{}",
                    replaced_head(replaced, head_bytes),
                )
            } else {
                applied
                    .iter()
                    .map(|(relative, display, len, _)| {
                        format!("replaced {display} in {relative} ({len} byte body)")
                    })
                    .collect::<Vec<String>>()
                    .join("\n")
                    + &note
            };
            Ok(ToolOutput::new(content).with_effects(effects))
        })
    }
}

impl ReplaceSymbolTool {
    /// Applies one change: proposes it in memory, asks the operator when a
    /// gate is attached, then writes it. Returns what was written and the
    /// tier-2 pre-image of the touched file.
    async fn apply(
        &self,
        root: &Path,
        change: SymbolChange,
        artifacts: Option<std::sync::Arc<dyn loom_kernel::store::ArtifactStore>>,
    ) -> Result<(SymbolProposal, Vec<BeforeImage>), ToolError> {
        let task_root = root.to_path_buf();
        let (mut proposal, body) = blocking(move || {
            let proposal =
                propose_symbol(&task_root, &change.path, &change.name_path, &change.body)?;
            Ok((proposal, change.body))
        })
        .await?;
        if let Some(approval) = &self.approval {
            let request = WriteProposal {
                path: proposal.relative.clone(),
                content: proposal.new_text.clone(),
                replacements: vec![(proposal.replaced.clone(), body)],
                ..WriteProposal::default()
            };
            if let Some(edited) = resolve_approval(approval, "edit", request).await? {
                proposal.new_text = edited;
                proposal.operator_edited = true;
            }
        }
        let gated = self.approval.is_some();
        let root = root.to_path_buf();
        blocking(move || {
            if gated {
                ensure_unchanged(&root, &proposal.path, &proposal.source)?;
            }
            let file = (
                proposal.path.clone(),
                std::mem::take(&mut proposal.source),
                proposal.new_text.clone(),
            );
            let (_, before_images) =
                crate::edit_file::write_touched(&root, &[file], artifacts.as_deref())?;
            Ok((proposal, before_images))
        })
        .await
    }
}

/// One symbol replacement computed in memory; nothing is written yet.
struct SymbolProposal {
    path: PathBuf,
    /// `path`, relative to the workspace.
    relative: String,
    /// The file as it was read.
    source: String,
    /// The file as it will be written.
    new_text: String,
    /// The definition being replaced.
    replaced: String,
    symbol: Symbol,
    /// Whether the operator changed `new_text` before approving it.
    operator_edited: bool,
}

/// The replace pipeline up to the write: resolves, parses, matches,
/// splices, and guards.
fn propose_symbol(
    root: &Path,
    display_path: &str,
    name_path: &str,
    body: &str,
) -> Result<SymbolProposal, ToolError> {
    let path = resolve_within(root, display_path)?;
    // Symbol splicing mutates the file, so control state is off-limits
    // like any other write.
    crate::confinement::ensure_mutable(root, &path)?;
    let relative = workspace_relative(root, &path);
    let lang = SymbolLanguage::for_path(&path).ok_or_else(|| {
        ToolError::InvalidInput(format!(
            "symbol tools serve .rs, .py, and .ts/.tsx files; \
             \"{relative}\" is not one"
        ))
    })?;
    let source = read_symbol_source(&path, &relative)?;
    let (_, flat) = parse_symbols(lang, &source).map_err(ToolError::Execution)?;

    let matches: Vec<&FlatSymbol> = flat
        .iter()
        .filter(|symbol| name_path_matches(name_path, &symbol.path))
        .collect();
    let hit = match matches.as_slice() {
        [] => {
            let available: Vec<String> = flat
                .iter()
                .filter(|s| s.depth == 0)
                .map(|s| s.path.clone())
                .collect();
            return Err(ToolError::InvalidInput(format!(
                "no symbol matches name_path \"{name_path}\" in {relative}; \
                 top-level symbols: {}",
                summarize_paths(&available)
            )));
        }
        [one] => *one,
        many => {
            let listed: Vec<String> = many.iter().map(|s| s.display()).collect();
            return Err(ToolError::InvalidInput(format!(
                "name_path \"{name_path}\" matches {} symbols: {}; \
                 extend the path to disambiguate",
                many.len(),
                listed.join(", ")
            )));
        }
    };

    let replaced = source[hit.start_byte..hit.end_byte].to_owned();
    let mut new_text = String::with_capacity(source.len() - replaced.len() + body.len());
    new_text.push_str(&source[..hit.start_byte]);
    new_text.push_str(body);
    new_text.push_str(&source[hit.end_byte..]);

    // Same gate as edit_file: refuse a candidate that introduces a
    // parse error the original did not have.
    crate::syntax::guard_against(&source, &new_text, &path).map_err(|err| {
        ToolError::InvalidInput(format!(
            "refusing to write \"{relative}\": the replacement body does \
             not parse — {err}"
        ))
    })?;

    let symbol = symbol_from_flat(hit);
    Ok(SymbolProposal {
        path,
        relative,
        source,
        new_text,
        replaced,
        symbol,
        operator_edited: false,
    })
}

/// Rebuilds a minimal `Symbol` for the result display.
fn symbol_from_flat(flat: &FlatSymbol) -> Symbol {
    Symbol {
        kind: flat.kind,
        path: flat.path.clone(),
        start_byte: flat.start_byte,
        end_byte: flat.end_byte,
        start_line: flat.start_line,
        end_line: flat.end_line,
        children: Vec::new(),
    }
}

/// Compact listing of available paths for a no-match error.
fn summarize_paths(paths: &[String]) -> String {
    const SHOWN: usize = 24;
    if paths.len() <= SHOWN {
        paths.join(", ")
    } else {
        format!("{} … ({} total)", paths[..SHOWN].join(", "), paths.len())
    }
}
