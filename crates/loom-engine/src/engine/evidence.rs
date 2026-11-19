//! The engine's evidence-first check source: the fixed-table `verify`
//! runner, invoked by the loop without a model call.

use std::path::Path;

use futures::future::BoxFuture;
use loom_kernel::agent::{Diagnostic, DiagnosticsSource};
use loom_tools::ToolBudgets;
use loom_tools::policy::CommandPolicy;
use loom_tools::verify::{VerifyTool, package_roots};
use tokio_util::sync::CancellationToken;

/// Runs the ecosystem's compile check (or full test suite) in the
/// workspace and returns the rendered result as loop evidence.
pub(super) struct RepositoryDiagnostics {
    policy: CommandPolicy,
    budgets: ToolBudgets,
    tests: bool,
}

impl RepositoryDiagnostics {
    pub(super) fn new(policy: CommandPolicy, budgets: ToolBudgets, tests: bool) -> Self {
        Self {
            policy,
            budgets,
            tests,
        }
    }
}

/// Character cap on one package's section when several packages report,
/// so a polyglot check cannot flood the transcript with full renders.
const SECTION_CAP: usize = 1600;

fn truncate_section(summary: &str) -> String {
    if summary.len() <= SECTION_CAP {
        return summary.to_owned();
    }
    let mut end = SECTION_CAP;
    while !summary.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}\n...[section truncated]", &summary[..end])
}

impl DiagnosticsSource for RepositoryDiagnostics {
    fn check<'a>(
        &'a self,
        workspace: &'a Path,
        anchors: &'a [String],
        cancellation: &'a CancellationToken,
    ) -> BoxFuture<'a, Option<Diagnostic>> {
        Box::pin(async move {
            let tool = VerifyTool::with_policy(self.policy.clone()).with_budgets(self.budgets);
            // Structurally complex repos: each anchor's nearest
            // enclosing package gets its own check; a single root keeps
            // the plain single-run shape.
            let roots = package_roots(workspace, anchors);
            let mut verdicts: Vec<(bool, String)> = Vec::new();
            for (index, root) in roots.iter().enumerate() {
                if let Some((passed, summary)) = tool.diagnose(root, cancellation, self.tests).await
                {
                    if index == 0 && roots.len() == 1 {
                        verdicts.push((passed, summary));
                    } else {
                        let label = root
                            .strip_prefix(workspace)
                            .ok()
                            .and_then(|rel| rel.to_str())
                            .filter(|rel| !rel.is_empty())
                            .unwrap_or(".");
                        verdicts.push((
                            passed,
                            format!(
                                "[{label}] {}\n{}",
                                if passed { "PASSED" } else { "FAILED" },
                                truncate_section(&summary)
                            ),
                        ));
                    }
                }
            }
            if verdicts.is_empty() {
                return None;
            }
            let passed = verdicts.iter().all(|(passed, _)| *passed);
            let summary = if verdicts.len() == 1 {
                verdicts.remove(0).1
            } else {
                verdicts
                    .into_iter()
                    .map(|(_, section)| section)
                    .collect::<Vec<_>>()
                    .join("\n\n")
            };
            Some(Diagnostic { passed, summary })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn python_repo_with_package_json_is_checked_with_python() {
        // Django-style repo: npm tooling markers at the root must not hide
        // the Python check.
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::write(dir.path().join("package.json"), "{}\n").expect("package.json");
        std::fs::write(dir.path().join("setup.py"), "").expect("setup.py");
        std::fs::write(dir.path().join("broken.py"), "def f(:\n").expect("broken.py");
        let source =
            RepositoryDiagnostics::new(CommandPolicy::cargo_only(), ToolBudgets::default(), false);

        let diagnostic = source
            .check(dir.path(), &[], &CancellationToken::new())
            .await
            .expect("python check produces evidence");

        assert!(!diagnostic.passed, "{}", diagnostic.summary);
        assert!(
            diagnostic.summary.contains("broken.py"),
            "{}",
            diagnostic.summary
        );
    }

    #[tokio::test]
    async fn a_polyglot_anchor_checks_its_own_package() {
        // Structurally complex repo: npm tooling at the root, a Python
        // service nested under services/api. An anchor inside the
        // service must check the service, not the root overlay; an
        // anchor with no enclosing python markers stays fail-soft.
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::write(dir.path().join("package.json"), "{}\n").expect("package.json");
        let api = dir.path().join("services/api");
        std::fs::create_dir_all(&api).expect("create service dir");
        std::fs::write(api.join("setup.py"), "").expect("setup.py");
        std::fs::write(api.join("broken.py"), "def f(:\n").expect("broken.py");
        let source =
            RepositoryDiagnostics::new(CommandPolicy::cargo_only(), ToolBudgets::default(), false);

        let diagnostic = source
            .check(
                dir.path(),
                &["services/api/broken.py".to_owned()],
                &CancellationToken::new(),
            )
            .await
            .expect("the service's own check produces evidence");

        assert!(!diagnostic.passed, "{}", diagnostic.summary);
        assert!(
            diagnostic.summary.contains("broken.py"),
            "{}",
            diagnostic.summary
        );

        // A root-side anchor resolves to the npm overlay, which has no
        // check scope: no evidence rather than a wrong check.
        assert!(
            source
                .check(
                    dir.path(),
                    &["tool.js".to_owned()],
                    &CancellationToken::new()
                )
                .await
                .is_none()
        );
    }
}
