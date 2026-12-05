use serde::Serialize;
use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

const RUNTIME_FILES: &[&str] = &[
    ".github/workflows/headgate.yml",
    ".github/workflows/headgate-feedback.yml",
    ".github/workflows/headgate-human-gate.yml",
    ".github/workflows/review.yml",
    ".github/workflows/feedback.yml",
    ".github/workflows/human-gate.yml",
    ".github/actions/headgate-auth/action.yml",
    ".github/actions/headgate-review-setup/action.yml",
    ".github/actions/headgate-runtime/action.yml",
];

const SELF_RUNTIME_REPO: &str = "HeyBackRibs/headgate";

#[derive(Debug)]
pub enum RuntimeDependencyError {
    Io { path: PathBuf, source: io::Error },
}

impl fmt::Display for RuntimeDependencyError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io { path, source } => {
                write!(formatter, "failed to read {}: {source}", path.display())
            }
        }
    }
}

impl std::error::Error for RuntimeDependencyError {}

#[derive(Debug, Eq, PartialEq, Serialize)]
pub struct RuntimeDependencyViolation {
    pub file: String,
    pub line: usize,
    pub message: &'static str,
    pub matched: String,
}

#[derive(Debug, Eq, PartialEq, Serialize)]
pub struct RuntimeDependencyReport {
    pub status: &'static str,
    pub violations: Vec<RuntimeDependencyViolation>,
}

impl RuntimeDependencyReport {
    pub fn passed(&self) -> bool {
        self.violations.is_empty()
    }

    pub fn outputs(&self) -> Vec<(String, String)> {
        vec![
            ("runtime_deps_status".to_string(), self.status.to_string()),
            (
                "runtime_deps_violations".to_string(),
                self.violations.len().to_string(),
            ),
        ]
    }
}

pub fn check_runtime_dependencies(
    root: &Path,
) -> Result<RuntimeDependencyReport, RuntimeDependencyError> {
    let mut violations = Vec::new();

    for relative in RUNTIME_FILES {
        let path = root.join(relative);
        if !path.exists() {
            continue;
        }

        let contents = fs::read_to_string(&path).map_err(|source| RuntimeDependencyError::Io {
            path: path.clone(),
            source,
        })?;

        violations.extend(check_file(relative, &contents));
    }

    Ok(RuntimeDependencyReport {
        status: if violations.is_empty() {
            "passed"
        } else {
            "failed"
        },
        violations,
    })
}

fn check_file(file: &str, contents: &str) -> Vec<RuntimeDependencyViolation> {
    let lines: Vec<&str> = contents.lines().collect();
    let mut violations = Vec::new();

    for (index, line) in lines.iter().enumerate() {
        if let Some(target) = extract_uses_target(line) {
            if is_external_floating_headgate_workflow(target) {
                violations.push(RuntimeDependencyViolation {
                    file: file.to_string(),
                    line: index + 1,
                    message: "HeadGate runtime must not call external floating headgate-* workflows at @main",
                    matched: line.trim().to_string(),
                });
            }

            if is_external_apps_headgate_auth(target) {
                violations.push(RuntimeDependencyViolation {
                    file: file.to_string(),
                    line: index + 1,
                    message: "HeadGate runtime must use the local .github/actions/headgate-auth or HeyBackRibs/headgate action",
                    matched: line.trim().to_string(),
                });
            }
        }

        if line.contains("secrets.ACCESS_TOKEN") {
            violations.push(RuntimeDependencyViolation {
                file: file.to_string(),
                line: index + 1,
                message: "HeadGate runtime must not fall back to broad ACCESS_TOKEN credentials",
                matched: line.trim().to_string(),
            });
        }
    }

    violations.extend(check_remote_runtime_checkout(file, &lines));
    violations
}

fn extract_uses_target(line: &str) -> Option<&str> {
    let trimmed = line.trim_start();
    let rest = trimmed
        .strip_prefix("uses:")
        .or_else(|| trimmed.strip_prefix("- uses:"))?;
    let value = rest.trim().trim_matches(|c| c == '\'' || c == '"');
    let before_comment = value.split('#').next()?.trim();
    if before_comment.is_empty() {
        None
    } else {
        Some(before_comment)
    }
}

fn split_owner_repo(target: &str) -> Option<(&str, &str)> {
    let mut parts = target.splitn(3, '/');
    let owner = parts.next()?.trim();
    let repo = parts.next()?.trim();
    let rest = parts.next()?;
    if is_slug_segment(owner) && is_slug_segment(repo) && !rest.is_empty() {
        Some((owner, repo))
    } else {
        None
    }
}

fn is_slug_segment(segment: &str) -> bool {
    !segment.is_empty()
        && segment
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
}

fn is_self_repo_prefix(owner: &str, repo: &str) -> bool {
    let expected = SELF_RUNTIME_REPO.split_once('/').expect("valid self repo");
    owner == expected.0 && repo == expected.1
}

fn is_external_floating_headgate_workflow(target: &str) -> bool {
    let Some((owner, repo)) = split_owner_repo(target) else {
        return false;
    };
    if is_self_repo_prefix(owner, repo) {
        return false;
    }
    let prefix = format!("{owner}/{repo}/.github/workflows/headgate-");
    target.starts_with(&prefix) && target.ends_with("@main")
}

fn is_external_apps_headgate_auth(target: &str) -> bool {
    let Some((owner, repo)) = split_owner_repo(target) else {
        return false;
    };
    if is_self_repo_prefix(owner, repo) {
        return false;
    }
    target == format!("{owner}/{repo}/apps/headgate-auth@main")
}

fn check_remote_runtime_checkout(file: &str, lines: &[&str]) -> Vec<RuntimeDependencyViolation> {
    let mut violations = Vec::new();
    let mut block_start = None;
    let mut block = Vec::new();

    for (index, line) in lines.iter().enumerate() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("- name:") || trimmed.starts_with("- uses:") {
            push_checkout_violation(file, block_start, &block, &mut violations);
            block_start = Some(index + 1);
            block.clear();
        }

        if block_start.is_some() {
            block.push(*line);
        }
    }

    push_checkout_violation(file, block_start, &block, &mut violations);
    violations
}

fn extract_checkout_repository(block: &[&str]) -> Option<String> {
    for line in block {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("repository:") {
            let repo = rest.trim().trim_matches(|c| c == '\'' || c == '"');
            if let Some((owner, name)) = repo.split_once('/') {
                if is_slug_segment(owner) && is_slug_segment(name) {
                    return Some(repo.to_string());
                }
            }
        }
    }
    None
}

fn push_checkout_violation(
    file: &str,
    block_start: Option<usize>,
    block: &[&str],
    violations: &mut Vec<RuntimeDependencyViolation>,
) {
    let Some(line) = block_start else {
        return;
    };
    let Some(repo) = extract_checkout_repository(block) else {
        return;
    };
    if repo == SELF_RUNTIME_REPO {
        return;
    }
    let text = block.join("\n");
    let headgate_path = text.contains("sparse-checkout: apps/headgate")
        || text.contains("path: .headgate-src")
        || block.iter().any(|line| line.trim() == "path: headgate");

    if headgate_path {
        violations.push(RuntimeDependencyViolation {
            file: file.to_string(),
            line,
            message: "remote HeadGate runtime checkout from external repository is forbidden",
            matched: text.trim().to_string(),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn passes_local_and_self_runtime_tree() {
        let root = temp_dir("runtime-ok");
        write_file(
            &root,
            ".github/workflows/headgate.yml",
            "jobs:\n  review:\n    uses: ./.github/workflows/review.yml\n",
        );
        write_file(
            &root,
            ".github/workflows/headgate-feedback.yml",
            "jobs:\n  detect:\n    steps:\n      - uses: ./.github/actions/headgate-auth\n      - uses: HeyBackRibs/headgate/.github/actions/headgate-auth@main\n",
        );

        let report = check_runtime_dependencies(&root).expect("guard should run");
        fs::remove_dir_all(&root).expect("temp root should be removed");

        assert!(report.passed());
        assert!(report.violations.is_empty());
    }

    #[test]
    fn flags_shared_headgate_workflow_and_auth() {
        let root = temp_dir("runtime-shared");
        write_file(
            &root,
            ".github/workflows/headgate.yml",
            "jobs:\n  review:\n    uses: example-org/shared-workflows/.github/workflows/headgate-review.yml@main\n",
        );
        write_file(
            &root,
            ".github/workflows/headgate-feedback.yml",
            "steps:\n  - uses: example-org/shared-workflows/apps/headgate-auth@main\n",
        );

        let report = check_runtime_dependencies(&root).expect("guard should run");
        fs::remove_dir_all(&root).expect("temp root should be removed");

        assert_eq!(report.violations.len(), 2);
        assert!(report
            .violations
            .iter()
            .any(|violation| violation.matched.contains("headgate-review.yml@main")));
        assert!(report
            .violations
            .iter()
            .any(|violation| violation.matched.contains("headgate-auth@main")));
    }

    #[test]
    fn flags_broad_pat_fallback() {
        let root = temp_dir("runtime-pat");
        write_file(
            &root,
            ".github/workflows/headgate-feedback.yml",
            "env:\n  FALLBACK_TOKEN: ${{ secrets.ACCESS_TOKEN }}\n",
        );

        let report = check_runtime_dependencies(&root).expect("guard should run");
        fs::remove_dir_all(&root).expect("temp root should be removed");

        assert_eq!(report.violations.len(), 1);
        assert!(report.violations[0].matched.contains("ACCESS_TOKEN"));
    }

    #[test]
    fn flags_remote_runtime_checkout_block() {
        let root = temp_dir("runtime-checkout");
        write_file(
            &root,
            ".github/workflows/headgate-feedback.yml",
            r#"steps:
  - uses: actions/checkout@v6.0.2
    with:
      repository: example-org/shared-workflows
      path: .headgate-src
      sparse-checkout: apps/headgate/knowledge-base
"#,
        );

        let report = check_runtime_dependencies(&root).expect("guard should run");
        fs::remove_dir_all(&root).expect("temp root should be removed");

        assert_eq!(report.violations.len(), 1);
        assert_eq!(report.violations[0].line, 2);
        assert!(report.violations[0].matched.contains("repository:"));
    }

    fn write_file(root: &Path, relative: &str, contents: &str) {
        let path = root.join(relative);
        fs::create_dir_all(path.parent().expect("file should have parent"))
            .expect("parent dir should be created");
        fs::write(path, contents).expect("fixture should be written");
    }

    fn temp_dir(name: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "headgatectl-{name}-{}",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .expect("clock should be after epoch")
                .as_nanos()
        ));
        fs::create_dir_all(&path).expect("temp dir should be created");
        path
    }
}
