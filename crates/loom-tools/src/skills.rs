//! The `load_skill` tool (iteration 5): serves the body of one skill
//! from the personal skills directory (when configured) or the
//! workspace's `.agents/skills/` on demand, personal first.
//!
//! Two file shapes resolve to the same menu name: the original flat
//! `.agents/skills/<name>.md`, and the spec-shaped
//! `.agents/skills/<name>/SKILL.md` (Agent Skills convention). The flat
//! shape wins when both exist.
//!
//! Both shapes may open with `---`-delimited frontmatter (a tiny
//! single-line `key: value` subset: `name`, `description`). The block
//! is stripped before the body ships, the description feeds the facts
//! menu one-liner, and a frontmatter `name` that disagrees with the
//! file stem keeps the skill off the menu (mislabeled data, not a
//! silent alias).
//!
//! The skills seam is two halves: `FsFactsSource::scan_skills` lists
//! skill **names** (plus one-line descriptions) in the facts block —
//! the model sees the menu for free at task start — and this tool turns
//! a menu pick into the full body. Bodies are capped at
//! [`SKILL_BODY_HEAD_BYTES`] with the standard omission marker, so a
//! runaway file costs one bounded turn, not the context.
//!
//! The tool is read-only and confined: a skill name resolves to exactly
//! one of the two shapes above inside the workspace (the same
//! confinement check the read tools use), and an unknown name is an
//! `InvalidInput` error that lists what is actually on the menu — the
//! model self-corrects in one turn instead of guessing.
//!
//! Registration is gated (`EngineConfig::skills`, default off) so the
//! frozen SWE-bench prompt bytes are unchanged until a frontend opts in.

use crate::budget::{ToolBudgets, head_only};
use crate::confinement::resolve_within;
use futures::future::BoxFuture;
use loom_kernel::tool::{PathTouch, Tool, ToolContext, ToolError, ToolOutput, ToolSpec};
use schemars::JsonSchema;
use serde::Deserialize;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// Loads one skill body by menu name (iteration 5).
#[derive(Debug, Default)]
pub struct LoadSkillTool {
    /// Output budgets (item 20.2): the skill-body head cap.
    pub(crate) budgets: ToolBudgets,
    /// Personal skills directory (the frontend-resolved
    /// `loom_core::paths::skills_dir`), served before the workspace's
    /// `.agents/skills/`: same-name personal skills win. `None` keeps
    /// the workspace-only behavior.
    pub(crate) native_dir: Option<PathBuf>,
}

impl LoadSkillTool {
    /// Builds the tool under explicit output budgets (the engine's
    /// registration path; item 20.2).
    #[must_use]
    pub fn with_budgets(mut self, budgets: ToolBudgets) -> Self {
        self.budgets = budgets;
        self
    }

    /// Sets the personal skills directory served before the workspace's
    /// `.agents/skills/`.
    #[must_use]
    pub fn with_native_dir(mut self, dir: Option<PathBuf>) -> Self {
        self.native_dir = dir;
        self
    }
}

/// Input shape: the skill name exactly as the facts-block menu shows it,
/// plus an optional bundled resource (L3) relative to the skill
/// directory.
#[derive(Debug, Deserialize, JsonSchema)]
struct LoadSkillInput {
    /// Skill name — the `.md` file stem or `SKILL.md` directory name
    /// under `.agents/skills/`, as listed in the facts block's skills
    /// menu.
    name: String,
    /// Optional bundled file to read instead of the body: a path
    /// relative to the skill's directory (`references/api.md`), as
    /// shown in the `bundled files` listing a body ends with. Scripts
    /// are never executed — only read.
    resource: Option<String>,
}

impl Tool for LoadSkillTool {
    fn spec(&self) -> &ToolSpec {
        static SPEC: OnceLock<ToolSpec> = OnceLock::new();
        SPEC.get_or_init(|| ToolSpec {
            name: "load_skill".to_owned(),
            description: "Loads the full body of one skill from the \
                          personal skills directory (when configured) or \
                          the workspace's `.agents/skills/` directory \
                          (flat `<name>.md` or `<name>/SKILL.md`), or — \
                          with `resource` — one bundled file from the \
                          skill's directory (see the `bundled files` \
                          listing at the end of a body). Call it with a \
                          name exactly as the skills menu in the context \
                          shows; one skill per call. Bundled scripts are \
                          data: they are read, never executed."
                .to_owned(),
            parameters: crate::schema::parameters::<LoadSkillInput>(),
        })
    }

    fn is_read_only(&self) -> bool {
        true
    }

    fn touched_paths(&self, input: &serde_json::Value) -> Option<Vec<PathTouch>> {
        Some(
            match serde_json::from_value::<LoadSkillInput>(input.clone()) {
                Ok(parsed) if is_plain_name(&parsed.name) => match parsed.resource {
                    // L3 read: only the bundled file is touched.
                    Some(resource) if is_plain_resource(&resource) => vec![PathTouch::read(
                        format!(".agents/skills/{}/{}", parsed.name, resource),
                    )],
                    Some(_) => Vec::new(),
                    // Body read: both candidate shapes are declared —
                    // which exists is known only at read time.
                    None => vec![
                        PathTouch::read(format!(".agents/skills/{}.md", parsed.name)),
                        PathTouch::read(format!(".agents/skills/{}/SKILL.md", parsed.name)),
                    ],
                },
                _ => Vec::new(),
            },
        )
    }

    fn failure_hint(&self, failure: loom_kernel::transcript::ToolFailure) -> Option<String> {
        if matches!(failure, loom_kernel::transcript::ToolFailure::InvalidInput) {
            return Some(
                "load_skill takes a skill name from the skills menu in the \
                 context (a `.md` file stem or `SKILL.md` directory name \
                 under `.agents/skills/`); one name per call, no paths or \
                 extensions."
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
            let input: LoadSkillInput = serde_json::from_value(input)
                .map_err(|err| ToolError::InvalidInput(format!("invalid arguments: {err}")))?;
            if !is_plain_name(&input.name) {
                return Err(ToolError::InvalidInput(
                    "skill names are plain menu names: no paths, no `..`, \
                     no extension"
                        .to_owned(),
                ));
            }
            let root = ctx.workspace_root.clone();
            let name = input.name;
            let native = self.native_dir.clone();
            let head_bytes = self.budgets.skill_body_head_bytes;
            // L3: a `resource` request reads one bundled file instead of
            // the body. Confined to the skill directory; scripts are
            // data, never executed.
            if let Some(resource) = input.resource {
                if !is_plain_resource(&resource) {
                    return Err(ToolError::InvalidInput(
                        "skill resources are paths relative to the skill \
                         directory: no `..`, no backslashes, no absolute \
                         paths"
                            .to_owned(),
                    ));
                }
                let (content, _) = tokio::task::spawn_blocking(move || {
                    read_resource(&root, native.as_deref(), &name, &resource, head_bytes)
                })
                .await
                .map_err(|err| ToolError::Execution(format!("load_skill task failed: {err}")))??;
                return Ok(ToolOutput::new(content));
            }
            // Resolution order: personal directory first (flat, then
            // `SKILL.md`), workspace second — the index gives personal
            // skills the same precedence, so what the menu promises is
            // what loads.
            let mut candidates = Vec::new();
            if let Some(native) = &native {
                candidates.push(resolve_within(native, &format!("{name}.md"))?);
                candidates.push(resolve_within(native, &format!("{name}/SKILL.md"))?);
            }
            candidates.push(resolve_within(&root, &format!(".agents/skills/{name}.md"))?);
            candidates.push(resolve_within(
                &root,
                &format!(".agents/skills/{name}/SKILL.md"),
            )?);
            let (content, listed) = tokio::task::spawn_blocking(move || {
                read_skill(&root, native.as_deref(), &candidates, &name, head_bytes)
            })
            .await
            .map_err(|err| ToolError::Execution(format!("load_skill task failed: {err}")))??;
            let _ = listed;
            Ok(ToolOutput::new(content))
        })
    }
}

/// A menu name must be a single path component: non-empty, no
/// separators, no `..` (the confinement check enforces the same, this
/// gives the sharper error).
fn is_plain_name(name: &str) -> bool {
    !name.is_empty() && !name.contains('/') && !name.contains('\\') && name != ".." && name != "."
}

/// The subset of `---`-delimited frontmatter loom understands: flat
/// single-line `key: value` pairs for `name` and `description`.
#[derive(Debug, Default, Clone)]
pub struct SkillFrontmatter {
    /// `name:` from the block, when present and non-empty.
    pub name: Option<String>,
    /// `description:` from the block, when present and non-empty.
    pub description: Option<String>,
}

/// Splits optional `---`-delimited frontmatter off a skill file.
///
/// Recognizes exactly a leading `---` line, `key: value` lines, and a
/// closing `---` line; anything else inside the block is ignored. A
/// missing opening fence or an unterminated block returns no
/// frontmatter and the full text as the body (fail-open to the
/// pre-frontmatter behavior — malformed metadata never hides a body).
#[must_use]
pub fn split_frontmatter(text: &str) -> (SkillFrontmatter, &str) {
    let Some(rest) = text
        .strip_prefix("---\n")
        .or_else(|| text.strip_prefix("---\r\n"))
    else {
        return (SkillFrontmatter::default(), text);
    };
    let mut frontmatter = SkillFrontmatter::default();
    let mut rest = rest;
    loop {
        let Some((line, tail)) = rest.split_once('\n') else {
            // No closing fence: treat the whole file as body.
            return (SkillFrontmatter::default(), text);
        };
        if line.trim_end_matches('\r') == "---" {
            return (frontmatter, tail);
        }
        if let Some((key, value)) = line.split_once(':') {
            let key = key.trim();
            let value = value.trim();
            match key {
                "name" if frontmatter.name.is_none() && !value.is_empty() => {
                    frontmatter.name = Some(value.to_owned());
                }
                "description" if frontmatter.description.is_none() && !value.is_empty() => {
                    frontmatter.description = Some(value.to_owned());
                }
                _ => {}
            }
        }
        rest = tail;
    }
}

/// Reads one skill body and shapes it. Unknown names list the menu so
/// the model corrects in one turn; missing directory says so plainly
/// (the facts block then simply showed no menu). `candidates` carries
/// the resolution order (flat file first, `SKILL.md` second); the first
/// readable candidate wins. Frontmatter is stripped before the head
/// budget is applied.
fn read_skill(
    root: &Path,
    native: Option<&Path>,
    candidates: &[PathBuf],
    name: &str,
    head_bytes: usize,
) -> Result<(String, bool), ToolError> {
    for path in candidates {
        match std::fs::read(path) {
            Ok(bytes) => {
                let text = String::from_utf8_lossy(&bytes).into_owned();
                let (_frontmatter, body) = split_frontmatter(&text);
                let (shaped, cut) = head_only(body, head_bytes);
                let header = if cut {
                    format!("# skill: {name} (body cut to budget)\n")
                } else {
                    format!("# skill: {name}\n")
                };
                let mut content = format!("{header}{shaped}");
                // L3 progressive disclosure: a dir-shaped skill ends
                // with a bounded listing of its bundled files so the
                // model can request them by name (`resource` input).
                if path.file_name().is_some_and(|f| f == "SKILL.md")
                    && let Some(dir) = path.parent()
                {
                    let bundled = list_bundled(dir);
                    if !bundled.is_empty() {
                        let shown: Vec<&str> = bundled
                            .iter()
                            .take(BUNDLED_LIST_MAX)
                            .map(String::as_str)
                            .collect();
                        let remaining = bundled.len() - shown.len();
                        let mut listing = format!(
                            "\n\nbundled files (load_skill with `name` + `resource`; scripts are read, never run):\n  {}",
                            shown.join("\n  ")
                        );
                        if remaining > 0 {
                            let _ = write!(listing, "\n  +{remaining} more");
                        }
                        content.push_str(&listing);
                    }
                }
                return Ok((content, true));
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => {
                return Err(ToolError::Execution(format!(
                    "reading skill `{name}` failed: {error}"
                )));
            }
        }
    }
    let available = menu_names(native, root);
    let listing = if available.is_empty() {
        "the personal skills directory (when configured) and the \
         workspace's `.agents/skills/` are missing or empty"
            .to_owned()
    } else {
        format!("available skills: {}", available.join(", "))
    };
    Err(ToolError::InvalidInput(format!(
        "no skill named `{name}` — {listing}"
    )))
}

/// Bundled-file listing cap (entries; the rest collapses to `+N more`).
const BUNDLED_LIST_MAX: usize = 16;
/// Depth cap for the bundled-file walk (SKILL.md's directory = 0).
const BUNDLED_WALK_DEPTH: usize = 4;

/// A bundled-resource path must stay a relative slash path with no
/// `..` components (the confinement check enforces the same; this
/// gives the sharper error).
fn is_plain_resource(resource: &str) -> bool {
    !resource.is_empty()
        && !resource.contains('\\')
        && !resource.starts_with('/')
        && resource
            .split('/')
            .all(|component| !component.is_empty() && component != ".." && component != ".")
}

/// Relative paths of the files bundled in a skill directory, sorted,
/// `SKILL.md` excluded. Bounded: depth ≤ [`BUNDLED_WALK_DEPTH`],
/// listing capped by the caller.
fn list_bundled(dir: &Path) -> Vec<String> {
    fn walk(out: &mut Vec<String>, dir: &Path, prefix: &str, depth: usize) {
        if depth > BUNDLED_WALK_DEPTH {
            return;
        }
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let Ok(file_type) = entry.file_type() else {
                continue;
            };
            let Some(file_name) = entry.file_name().to_str().map(str::to_owned) else {
                continue;
            };
            let relative = if prefix.is_empty() {
                file_name.clone()
            } else {
                format!("{prefix}/{file_name}")
            };
            if file_type.is_dir() {
                walk(out, &entry.path(), &relative, depth + 1);
            } else if file_type.is_file() && file_name != "SKILL.md" {
                out.push(relative);
            }
        }
    }
    let mut out = Vec::new();
    walk(&mut out, dir, "", 0);
    out.sort();
    out
}

/// Reads one bundled resource from a skill directory, head-capped with
/// the standard header. Scripts are served as data exactly like any
/// other file — execution flows through `run_command`'s policy, never
/// here.
fn read_resource(
    root: &Path,
    native: Option<&Path>,
    name: &str,
    resource: &str,
    head_bytes: usize,
) -> Result<(String, bool), ToolError> {
    // Same bases and precedence as a body load: the personal directory
    // first, the workspace second.
    let native_relative = format!("{name}/{resource}");
    let workspace_relative = format!(".agents/skills/{name}/{resource}");
    let mut found = None;
    for (base, relative) in [
        native.map(|base| (base, native_relative.as_str())),
        Some((root, workspace_relative.as_str())),
    ]
    .into_iter()
    .flatten()
    {
        let candidate = resolve_within(base, relative)?;
        if found.is_none() && candidate.is_file() {
            found = Some(candidate);
        }
    }
    let Some(path) = found else {
        return Err(ToolError::InvalidInput(format!(
            "skill `{name}` has no bundled resource `{resource}` — load \
             the skill body (`name` alone) to see its bundled files \
             listing"
        )));
    };
    let bytes = std::fs::read(&path).map_err(|error| {
        ToolError::Execution(format!(
            "reading skill resource `{name}/{resource}` failed: {error}"
        ))
    })?;
    let text = String::from_utf8_lossy(&bytes).into_owned();
    let (shaped, cut) = head_only(&text, head_bytes);
    let header = if cut {
        format!("# skill resource: {name}/{resource} (cut to budget)\n")
    } else {
        format!("# skill resource: {name}/{resource}\n")
    };
    Ok((format!("{header}{shaped}"), true))
}

/// Menu names of the skills on disk across the enabled sources — the
/// personal directory first, then the workspace's `.agents/skills/` —
/// for unknown-name errors and frontends listing the menu: flat `.md`
/// stems and `SKILL.md` directory names, sorted.
#[must_use]
pub fn menu_names(native: Option<&Path>, root: &Path) -> Vec<String> {
    let mut names = native.map_or_else(Vec::new, skill_names_in);
    names.extend(skill_names_in(&root.join(".agents").join("skills")));
    names.sort();
    names.dedup();
    names
}

/// Flat `.md` stems and `SKILL.md` directory names in one skills
/// directory.
fn skill_names_in(dir: &Path) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter_map(|entry| {
            let path = entry.path();
            if entry.file_type().is_ok_and(|t| t.is_file()) {
                let stem = path.file_stem()?.to_str()?.to_owned();
                (path.extension().and_then(|ext| ext.to_str()) == Some("md")).then_some(stem)
            } else if entry.file_type().is_ok_and(|t| t.is_dir()) && path.join("SKILL.md").is_file()
            {
                path.file_name()?.to_str().map(str::to_owned)
            } else {
                None
            }
        })
        .collect()
}

#[cfg(test)]
mod tests;
