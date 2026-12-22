//! Workspace path confinement (architecture.md §9.1).
//!
//! Every filesystem tool resolves user-supplied paths through
//! [`resolve_within`]: the result is either a path that provably stays
//! inside the workspace root (after symlink resolution) or an
//! [`ToolError::InvalidInput`] naming the escape. This is an execution
//! invariant, not policy — gitignore and friends never play a part
//! here.

use std::path::{Component, Path, PathBuf};

use loom_kernel::tool::ToolError;

/// Resolves `user` against `root`, rejecting anything that escapes
/// the workspace.
///
/// Resolution is **component-wise** (one segment at a time, so no
/// textual `..` collapse can smuggle a path through a symlink):
///
/// * relative paths start at the canonical root; absolute paths are
///   resolved from the filesystem root and must land inside `root`;
/// * while components exist, each is lstat-checked: a symlink is
///   fully canonicalised (targets *inside* the root are allowed,
///   targets outside are escapes — boundary = real target), a real
///   component is appended as-is;
/// * past the first missing component, the remainder is appended
///   lexically — nothing after a missing directory can exist, so no
///   symlink there can ever be followed by the OS. A `..` that pops
///   back onto an *existing* path re-canonicalises it and re-enters
///   the verified regime (it never trusts a lexically-built path as
///   canonical);
/// * a **dangling** symlink is resolved by running this same
///   component-wise walk on its target (bounded by
///   [`SYMLINK_LIMIT`]), so a `..` inside a target and nested
///   dangling links obey real resolution rules instead of textual
///   normalisation — a broken link pointing outside is an escape,
///   not a "missing path inside the root";
/// * the final path must start with the canonical root.
pub(crate) fn resolve_within(root: &Path, user: &str) -> Result<PathBuf, ToolError> {
    let canonical_root = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    // A root that cannot be canonicalized (empty path, unreadable dir,
    // already-deleted workspace) is not a usable confinement base: the
    // lexical fallback would make `starts_with` accept everything.
    if !canonical_root.is_absolute() {
        return Err(ToolError::InvalidInput(format!(
            "workspace root {:?} cannot be resolved to an absolute path",
            root.display()
        )));
    }
    walk(&canonical_root, &canonical_root, Path::new(user), 0)
}

/// The workspace-relative, `/`-separated form of a path that came from
/// [`resolve_within`], for tool effect records (ADR-012).
///
/// Effect paths are stored relative so a record means the same thing on
/// any machine and never leaks an absolute home directory. If `path`
/// does not sit under `root` (defensive — `resolve_within` guarantees
/// it does) the path is rendered as-is.
pub(crate) fn workspace_relative(root: &Path, path: &Path) -> String {
    let canonical_root = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    let relative = path.strip_prefix(&canonical_root).unwrap_or(path);
    relative
        .components()
        .map(|component| component.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}

/// Maximum nested **dangling**-link resolution depth before the walk
/// fails loudly. The kernel reports ELOOP past 40 symlink levels;
/// dangling targets are resolved recursively here, so they need
/// their own bound.
const SYMLINK_LIMIT: usize = 8;

/// Workspace control state that mutating tools refuse to touch: a
/// `.loom/` manifest is the policy/escalation layer (`commands.toml`
/// can disable the sandbox; `verify.toml` runs a declared runner
/// unsandboxed), `.git/` config and hooks are executed by host-side
/// git (facts scan, rewind, worktrees), and `.cargo/` config can
/// alias or wrap any program. Reading stays allowed — the model may
/// legitimately read a manifest to explain it — but a model-written
/// manifest is privilege escalation wearing the operator's signature
/// (threat-model trust boundary 2), so only mutation is refused.
pub(crate) const CONTROL_STATE_PREFIXES: &[&str] = &[".loom", ".git", ".cargo"];

/// Gates a *mutating* tool call: `resolved` must have come from
/// [`resolve_within`], and its first workspace-relative component must
/// not be workspace control state ([`CONTROL_STATE_PREFIXES`]).
///
/// The comparison case-folds the component: on case-insensitive
/// filesystems (macOS's default APFS) `.GIT/config` and `.git/config`
/// name the same file. A nested `sub/.git` is *not* control state —
/// loom and host git only ever read manifests and config from the
/// workspace root.
pub(crate) fn ensure_mutable(root: &Path, resolved: &Path) -> Result<(), ToolError> {
    let relative = workspace_relative(root, resolved);
    let head = relative
        .split('/')
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    if CONTROL_STATE_PREFIXES.contains(&head.as_str()) {
        return Err(ToolError::InvalidInput(format!(
            "\"{relative}\" is workspace control state (.loom/.git/.cargo) — \
             model tools cannot write it; ask the operator to edit it"
        )));
    }
    Ok(())
}

/// Re-checks, at use time, that a path [`resolve_within`] already
/// approved still lands inside the workspace (review item 2.2: the
/// check-then-open race).
///
/// Between resolution and use a directory component may have been
/// swapped to a symlink pointing outside; the open that follows would
/// follow it. Re-canonicalising now fails closed on any swap. A
/// microsecond window between this check and the caller's open or
/// rename remains — see `docs/threat-model.md` for the honest
/// residual-risk statement; this is the minimum fix, not a close.
pub(crate) fn verify_within(root: &Path, resolved: &Path) -> Result<(), ToolError> {
    let canonical_root = canonical_root(root);
    match resolved.canonicalize() {
        Ok(now) if now.starts_with(canonical_root) => Ok(()),
        Ok(_) | Err(_) => Err(ToolError::InvalidInput(format!(
            "path \"{}\" escapes the workspace root",
            resolved.display()
        ))),
    }
}

/// The [`verify_within`] variant for a path whose final components may
/// not exist yet (a file about to be created or replaced): the walk
/// climbs to the deepest **existing** ancestor — a component that
/// does not exist cannot have been swapped for a symlink — and
/// re-verifies that one. Every existing component on the way down is
/// covered because `canonicalize` resolves the whole chain.
pub(crate) fn verify_parent_within(root: &Path, resolved: &Path) -> Result<(), ToolError> {
    let canonical_root = canonical_root(root);
    let mut probe = resolved.parent();
    while let Some(dir) = probe {
        match dir.canonicalize() {
            Ok(now) => {
                return if now.starts_with(canonical_root) {
                    Ok(())
                } else {
                    Err(ToolError::InvalidInput(format!(
                        "path \"{}\" escapes the workspace root",
                        resolved.display()
                    )))
                };
            }
            // A not-yet-created component: climb. Any other failure
            // (permissions, I/O) fails closed like `verify_within`.
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => probe = dir.parent(),
            Err(_) => {
                return Err(ToolError::InvalidInput(format!(
                    "path \"{}\" can no longer be resolved inside the workspace root",
                    resolved.display()
                )));
            }
        }
    }
    // Nothing on the chain exists — the root itself must still be
    // resolvable (an unreadable or deleted workspace is not a usable
    // confinement base).
    Err(ToolError::InvalidInput(format!(
        "path \"{}\" can no longer be resolved inside the workspace root",
        resolved.display()
    )))
}

/// The canonical workspace root, falling back exactly like
/// [`resolve_within`] does (an absolute-but-lexical root still bounds
/// `starts_with` checks; a non-absolute one never matches).
fn canonical_root(root: &Path) -> PathBuf {
    root.canonicalize().unwrap_or_else(|_| root.to_path_buf())
}

/// One component-wise pass over `user`. `base` must be canonical;
/// `depth` counts dangling-link recursions.
fn walk(
    base: &Path,
    canonical_root: &Path,
    user: &Path,
    depth: usize,
) -> Result<PathBuf, ToolError> {
    let escape = || {
        ToolError::InvalidInput(format!(
            "path \"{}\" escapes the workspace root",
            user.display()
        ))
    };
    let mut current = base.to_path_buf();
    // While `false`, `current` is fully resolved (no symlinks left).
    // Once `true`, nothing past the break point exists on disk and
    // the walk stays lexical until a `..` re-canonicalises its way
    // back onto an existing path.
    let mut missing = false;

    for component in user.components() {
        match component {
            Component::CurDir => {}
            Component::Prefix(prefix) => {
                // Windows drive/UNC prefix (e.g. `C:`). `RootDir` below
                // appends rather than replaces so the drive survives.
                current = PathBuf::from(prefix.as_os_str());
                missing = false;
            }
            Component::RootDir => {
                // On Unix this starts the absolute path from `/`. On
                // Windows `C:\x` arrives as Prefix(`C:`) then RootDir:
                // `push` keeps `C:/` instead of discarding the drive
                // (a bare `=` would resolve absolute Windows paths
                // against `/` and wrongly reject them as escapes).
                current.push(Path::new("/"));
                missing = false;
            }
            Component::ParentDir => {
                // Popping at the filesystem root is a no-op. Landing
                // on an existing path re-enters verified territory —
                // canonicalise instead of trusting `current`, which
                // may carry lexically-resolved dangling-link
                // components.
                current.pop();
                if let Ok(real) = current.canonicalize() {
                    current = real;
                    missing = false;
                }
            }
            Component::Normal(name) => {
                missing = step_normal(&mut current, missing, name, canonical_root, user, depth)?;
            }
        }
    }

    if current.starts_with(canonical_root) {
        Ok(current)
    } else {
        Err(escape())
    }
}

/// Advances the walk by one normal component, lstat-checking it:
/// symlinks are followed (existing targets become the new `current`;
/// dangling targets are resolved with the same component-wise walk,
/// bounded by [`SYMLINK_LIMIT`]), real components are appended as-is,
/// and a missing component flips the walk into its lexical regime.
///
/// Returns the component's `missing` verdict; `current` is updated in
/// place.
fn step_normal(
    current: &mut PathBuf,
    missing: bool,
    name: &std::ffi::OsStr,
    canonical_root: &Path,
    user: &Path,
    depth: usize,
) -> Result<bool, ToolError> {
    if missing {
        current.push(name);
        return Ok(true);
    }
    let next = current.join(name);
    let Ok(meta) = std::fs::symlink_metadata(&next) else {
        // Stat failed: the component is gone or inaccessible; treat
        // the remainder as real entries (lexical continuation).
        *current = next;
        return Ok(true);
    };
    if !meta.file_type().is_symlink() {
        // A real (non-symlink) existing component: still canonical,
        // since `current` was.
        *current = next;
        return Ok(false);
    }
    if let Ok(resolved) = next.canonicalize() {
        *current = resolved;
        Ok(false)
    } else {
        // Dangling link: the lstat succeeded but the target
        // is gone. Resolve the target with the same
        // component-wise walk, so `..` and nested links
        // inside the target obey real resolution rules.
        if depth >= SYMLINK_LIMIT {
            return Err(ToolError::InvalidInput(format!(
                "path \"{}\" exceeds {SYMLINK_LIMIT} levels of \
                     symbolic links",
                user.display()
            )));
        }
        let target = std::fs::read_link(&next).map_err(|err| {
            ToolError::InvalidInput(format!(
                "cannot resolve symlink in path \"{}\": {err}",
                user.display()
            ))
        })?;
        *current = walk(current, canonical_root, &target, depth + 1)?;
        // The target may resolve back to an existing
        // directory (e.g. `x/..` lands on the root). Only
        // stay lexical when the resolved path is really
        // missing — hardcoding `true` let a later symlink
        // skip its lstat check entirely.
        Ok(!current.try_exists().unwrap_or(false))
    }
}

#[cfg(test)]
mod tests;
