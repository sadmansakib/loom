//! The engine-facing [`FactsSource`] adapter over the scan.

use std::path::PathBuf;

use loom_kernel::context::{FactsSource, KnownFacts};

use super::index::{scan_lessons, scan_skills};
use super::localize::localize;
use super::scan::scan;

/// A [`FactsSource`] that scans the filesystem and git.
///
/// The engine constructs one with the canonical workspace root; the agent loop
/// calls it once per task.
#[derive(Debug, Clone)]
pub struct FsFactsSource {
    root: PathBuf,
    skills: bool,
    native_skills_dir: Option<PathBuf>,
    lessons: bool,
    evidence: bool,
    mcp_menu: Option<String>,
    lsp_menu: Option<String>,
}

impl FsFactsSource {
    /// Creates a source that scans `root`.
    #[must_use]
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self {
            root: root.into(),
            skills: false,
            native_skills_dir: None,
            lessons: false,
            evidence: false,
            mcp_menu: None,
            lsp_menu: None,
        }
    }

    /// Also indexes `.agents/skills/*.md` into the facts block (iteration 5).
    ///
    /// Off by default: the skills index and the `load_skill` tool are one
    /// opt-in capability, so a default run's facts block is unchanged.
    #[must_use]
    pub fn with_skills(mut self, enabled: bool) -> Self {
        self.skills = enabled;
        self
    }

    /// Sets the user's personal skills directory, scanned as the primary
    /// source before the workspace's neutral `.agents/skills/` (same-name
    /// personal skills win). `None` keeps the workspace-only behavior.
    #[must_use]
    pub fn with_native_skills_dir(mut self, dir: Option<PathBuf>) -> Self {
        self.native_skills_dir = dir;
        self
    }

    /// Also reads `.loom/lessons.json` into the facts block (roadmap
    /// item 20.4).
    ///
    /// Off by default: `loom run --lessons` opts in, so a default run's
    /// facts block is unchanged. A missing or unreadable store degrades
    /// to no lessons, like the rest of the scan.
    #[must_use]
    pub fn with_lessons(mut self, enabled: bool) -> Self {
        self.lessons = enabled;
        self
    }

    /// Ranks task-relevant files into the facts block (evidence-first).
    ///
    /// Off by default: the ranking needs the task text, so only
    /// `scan_for` fills it in; a default run's facts block is unchanged.
    #[must_use]
    pub fn with_evidence(mut self, enabled: bool) -> Self {
        self.evidence = enabled;
        self
    }

    /// Bakes the deferred MCP catalog menu into the facts block
    /// (slice D2). The menu is static per task — captured here, rendered
    /// byte-stable by [`KnownFacts::render`] — because the catalog is
    /// fixed at attach time; loads and evictions change the tool
    /// surface, never the menu.
    ///
    /// [`KnownFacts::render`]: loom_kernel::context::KnownFacts::render
    #[must_use]
    pub fn with_mcp_menu(mut self, menu: Option<String>) -> Self {
        self.mcp_menu = menu;
        self
    }

    /// Bakes the attached LSP servers menu into the facts block
    /// (slice E1). Static per task, like the MCP menu: the server set
    /// is fixed at attach time.
    #[must_use]
    pub fn with_lsp_menu(mut self, menu: Option<String>) -> Self {
        self.lsp_menu = menu;
        self
    }
}

impl FactsSource for FsFactsSource {
    fn scan(&self) -> KnownFacts {
        let mut facts = scan(&self.root);
        if self.skills {
            facts.skills = scan_skills(&self.root, self.native_skills_dir.as_deref());
        }
        if self.lessons {
            facts.lessons = scan_lessons(&self.root);
        }
        facts.mcp_menu.clone_from(&self.mcp_menu);
        facts.lsp_menu.clone_from(&self.lsp_menu);
        facts
    }

    fn scan_for(&self, task: &str) -> KnownFacts {
        let mut facts = self.scan();
        if self.evidence {
            facts.suspect_files = localize(&self.root, task);
        }
        facts
    }
}
