//! The engine's evidence-first check source: the fixed-table `verify`
//! runner, invoked by the loop without a model call.

use std::path::Path;

use futures::future::BoxFuture;
use loom_kernel::agent::{Diagnostic, DiagnosticsSource};
use loom_tools::ToolBudgets;
use loom_tools::policy::CommandPolicy;
use loom_tools::verify::VerifyTool;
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

impl DiagnosticsSource for RepositoryDiagnostics {
    fn check<'a>(
        &'a self,
        workspace: &'a Path,
        cancellation: &'a CancellationToken,
    ) -> BoxFuture<'a, Option<Diagnostic>> {
        Box::pin(async move {
            let tool = VerifyTool::with_policy(self.policy.clone()).with_budgets(self.budgets);
            tool.diagnose(workspace, cancellation, self.tests)
                .await
                .map(|(passed, summary)| Diagnostic { passed, summary })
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
            .check(dir.path(), &CancellationToken::new())
            .await
            .expect("python check produces evidence");

        assert!(!diagnostic.passed, "{}", diagnostic.summary);
        assert!(
            diagnostic.summary.contains("broken.py"),
            "{}",
            diagnostic.summary
        );
    }
}
