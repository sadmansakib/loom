use std::path::{Path, PathBuf};

use loom_kernel::tool::ToolError;
use schemars::JsonSchema;
use serde::Deserialize;

/// The build system a verification runs for. Variant meanings live in
/// the command table and the `ecosystem` field docs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, serde::Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Ecosystem {
    /// Cargo workspace or single crate (`cargo test`).
    Cargo,
    /// Go module (`go test ./...`).
    Go,
    /// Python project (`python -m pytest`).
    Python,
    /// Node project (`npm test`).
    Npm,
    /// No recognized marker, but a `Makefile` (`make test`).
    Make,
}

/// Marker files that identify an ecosystem. Detection is weighted: the
/// ecosystem with the most markers present wins, so a Python repo with
/// `pyproject.toml`, `setup.cfg`, and a stray root `package.json`
/// resolves to Python instead of losing to a one-file npm overlay.
/// Ties keep this table's priority order, so single-marker workspaces
/// detect exactly as before. Mirrors the facts scanner's
/// `BUILD_SYSTEMS` names.
const MARKERS: &[(&str, Ecosystem)] = &[
    ("Cargo.toml", Ecosystem::Cargo),
    ("package.json", Ecosystem::Npm),
    ("pyproject.toml", Ecosystem::Python),
    ("setup.py", Ecosystem::Python),
    ("setup.cfg", Ecosystem::Python),
    ("requirements.txt", Ecosystem::Python),
    ("tox.ini", Ecosystem::Python),
    ("go.mod", Ecosystem::Go),
    ("Makefile", Ecosystem::Make),
    ("makefile", Ecosystem::Make),
];

/// The weighted best ecosystem among the present markers, filtered by
/// `eligible`. First-appearance order breaks ties, keeping the
/// single-marker behavior stable.
fn best_ecosystem(root: &Path, eligible: impl Fn(Ecosystem) -> bool) -> Option<Ecosystem> {
    let mut counts: Vec<(Ecosystem, usize)> = Vec::new();
    for (marker, ecosystem) in MARKERS {
        if !root.join(marker).is_file() {
            continue;
        }
        if let Some(entry) = counts.iter_mut().find(|(seen, _)| seen == ecosystem) {
            entry.1 += 1;
        } else {
            counts.push((*ecosystem, 1));
        }
    }
    let mut best: Option<(Ecosystem, usize)> = None;
    for (ecosystem, count) in counts {
        if eligible(ecosystem) && best.is_none_or(|(_, seen)| count > seen) {
            best = Some((ecosystem, count));
        }
    }
    best.map(|(ecosystem, _)| ecosystem)
}

/// Detects the workspace's ecosystem from root marker files.
#[must_use]
pub fn detect_ecosystem(root: &Path) -> Option<Ecosystem> {
    best_ecosystem(root, |_| true)
}

/// Detects the marker-weighted ecosystem that can run `scope`, so a
/// Python repo with a root `package.json` still gets a compile check
/// instead of failing on npm's missing check scope.
#[must_use]
pub(crate) fn detect_ecosystem_for(root: &Path, scope: Scope) -> Option<Ecosystem> {
    best_ecosystem(root, |ecosystem| ecosystem.command(scope).is_ok())
}

/// Package roots one diagnosis may check, bounding a polyglot repo's
/// worst case.
const MAX_PACKAGE_ROOTS: usize = 3;

/// Resolves the package roots a diagnosis should check for `anchors`:
/// for each workspace-relative anchor, the deepest directory from the
/// workspace down the anchor's path that carries an ecosystem marker —
/// the nearest enclosing package — or the workspace itself when no
/// marker encloses it. Empty anchors anchor at the workspace root.
/// Deduplicated, order-stable, capped.
#[must_use]
pub fn package_roots(workspace: &Path, anchors: &[String]) -> Vec<PathBuf> {
    let mut roots: Vec<PathBuf> = Vec::new();
    for anchor in anchors {
        let mut dir = workspace.to_path_buf();
        let mut best = workspace.to_path_buf();
        for component in Path::new(anchor).components() {
            let std::path::Component::Normal(part) = component else {
                continue;
            };
            dir.push(part);
            if MARKERS.iter().any(|(marker, _)| dir.join(marker).is_file()) {
                best.clone_from(&dir);
            }
        }
        if !roots.contains(&best) {
            roots.push(best);
        }
    }
    if roots.is_empty() {
        roots.push(workspace.to_path_buf());
    }
    roots.truncate(MAX_PACKAGE_ROOTS);
    roots
}

impl Ecosystem {
    /// The program and arguments this scope runs. The program always
    /// comes from this table — never from model input.
    pub(crate) fn command(self, scope: Scope) -> Result<(&'static str, Vec<String>), ToolError> {
        fn owned(args: &[&str]) -> Vec<String> {
            args.iter().map(|arg| (*arg).to_owned()).collect()
        }
        match (self, scope) {
            (Self::Cargo, Scope::Check) => {
                Ok(("cargo", owned(&["check", "--message-format=json"])))
            }
            (Self::Cargo, Scope::Test) => Ok(("cargo", owned(&["test", "--message-format=json"]))),
            (Self::Go, Scope::Check) => Ok(("go", owned(&["vet", "./..."]))),
            (Self::Go, Scope::Test) => Ok(("go", owned(&["test", "./..."]))),
            (Self::Python, Scope::Check) => {
                Ok(("python3", owned(&["-m", "compileall", "-q", "."])))
            }
            (Self::Python, Scope::Test) => Ok(("python3", owned(&["-m", "pytest"]))),
            (Self::Npm, Scope::Test) => Ok(("npm", owned(&["test"]))),
            (Self::Make, scope) => Ok(("make", owned(&[scope.label()]))),
            (Self::Npm, Scope::Check) => Err(ToolError::InvalidInput(String::from(
                "npm has no build-agnostic check; use the test scope",
            ))),
        }
    }
}

/// How much verification to run.
///
/// Shared with the mutating tools' fused `verify` argument (action
/// fusion), so one enum owns the vocabulary.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Scope {
    /// Compile only.
    Check,
    /// Compile and run tests.
    #[default]
    Test,
}

impl Scope {
    /// The scope's wire name, used where an ecosystem takes it as its
    /// own argument (Make targets).
    fn label(self) -> &'static str {
        match self {
            Self::Check => "check",
            Self::Test => "test",
        }
    }
}
