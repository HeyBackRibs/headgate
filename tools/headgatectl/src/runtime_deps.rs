use serde::Serialize;
use std::fs;
use std::path::Path;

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
            ("runtime_deps_status".into(), self.status.into()),
            ("runtime_deps_violations".into(), self.violations.len().to_string()),
        ]
    }
}

pub fn check_runtime_dependencies(root: &Path) -> Result<RuntimeDependencyReport, String> {
    let mut violations = Vec::new();
    for &rel in RUNTIME_FILES {
        let p = root.join(rel);
        if p.exists() {
            let content = fs::read_to_string(&p).map_err(|e| format!("failed to read {}: {e}", p.display()))?;
            violations.extend(check_file(rel, &content));
        }
    }
    Ok(RuntimeDependencyReport { status: if violations.is_empty() { "passed" } else { "failed" }, violations })
}

fn check_file(file: &str, contents: &str) -> Vec<RuntimeDependencyViolation> {
    let mut vs = Vec::new();
    let v = |line, message, matched: &str| RuntimeDependencyViolation {
        file: file.into(),
        line,
        message,
        matched: matched.into(),
    };
    let ok_slug =
        |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'));
    let (mut start, mut block) = (None, Vec::new());

    for (i, line) in contents.lines().enumerate() {
        let t = line.trim_start();
        if let Some(rest) = t.strip_prefix("uses:").or_else(|| t.strip_prefix("- uses:")) {
            let val = rest.trim().trim_matches(['\'', '"']).split('#').next().unwrap_or("").trim();
            let mut ps = val.splitn(3, '/');
            if let (Some(o), Some(r), Some(tail)) = (ps.next(), ps.next(), ps.next()) {
                let (o, r, tail) = (o.trim(), r.trim(), tail.trim());
                if ok_slug(o) && ok_slug(r) && !tail.is_empty() && (o, r) != ("HeyBackRibs", "headgate") {
                    if tail.starts_with(".github/workflows/headgate-") && val.ends_with("@main") {
                        vs.push(v(
                            i + 1,
                            "HeadGate runtime must not call external floating headgate-* workflows at @main",
                            t,
                        ));
                    }
                    if tail == "apps/headgate-auth@main" {
                        vs.push(v(
                            i + 1,
                            "HeadGate runtime must use local .github/actions/headgate-auth or HeyBackRibs/headgate",
                            t,
                        ));
                    }
                }
            }
        }
        if line.contains("secrets.ACCESS_TOKEN") {
            vs.push(v(i + 1, "HeadGate runtime must not fall back to broad ACCESS_TOKEN credentials", t));
        }
        if t.starts_with("- name:") || t.starts_with("- uses:") {
            flush_block(file, start, &block, &mut vs);
            start = Some(i + 1);
            block.clear();
        }
        if start.is_some() {
            block.push(line);
        }
    }
    flush_block(file, start, &block, &mut vs);
    vs
}

fn flush_block(file: &str, start: Option<usize>, block: &[&str], vs: &mut Vec<RuntimeDependencyViolation>) {
    let Some(line) = start else { return };
    let repo =
        block.iter().find_map(|l| l.trim().strip_prefix("repository:")).map(|s| s.trim().trim_matches(['\'', '"']));
    if repo.is_some_and(|r| r != "HeyBackRibs/headgate" && r.contains('/')) {
        let joined = block.join("\n");
        if joined.contains("sparse-checkout: apps/headgate")
            || joined.contains("path: .headgate-src")
            || block.iter().any(|l| l.trim() == "path: headgate")
        {
            vs.push(RuntimeDependencyViolation {
                file: file.into(),
                line,
                message: "remote HeadGate runtime checkout from external repository is forbidden",
                matched: joined.trim().into(),
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runtime_guard_detects_all_forbidden_patterns_and_allows_self_repo() {
        let root = std::env::temp_dir().join(format!("hg-rd-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join(".github/workflows")).unwrap();
        fs::write(
            root.join(".github/workflows/headgate.yml"),
            "uses: HeyBackRibs/headgate/.github/workflows/review.yml@main\n",
        )
        .unwrap();
        assert!(check_runtime_dependencies(&root).unwrap().passed());
        fs::write(
            root.join(".github/workflows/headgate-feedback.yml"),
            "steps:\n  - uses: example-org/shared/.github/workflows/headgate-review.yml@main\n  - uses: example-org/shared/apps/headgate-auth@main\n  - env:\n      X: ${{ secrets.ACCESS_TOKEN }}\n  - uses: actions/checkout@v6\n    with:\n      repository: example-org/shared\n      path: .headgate-src\n",
        ).unwrap();
        let rep = check_runtime_dependencies(&root).unwrap();
        let _ = fs::remove_dir_all(&root);
        assert_eq!(rep.violations.len(), 4);
    }
}
