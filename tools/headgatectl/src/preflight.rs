use crate::preflight_rules::{analyze_file, RuleFinding};
use serde::Serialize;
use std::collections::BTreeSet;
use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::Instant;

const CUSTOM_ANALYZER_ID: &str = "headgate-custom-go-security";

#[derive(Clone, Debug)]
pub struct PreflightOptions {
    pub paths: Vec<PathBuf>,
    pub paths_file: Option<PathBuf>,
    pub budget_ms: u64,
}

#[derive(Debug, Serialize)]
pub struct PreflightReport {
    pub status: &'static str,
    pub duration_ms: u128,
    pub findings: Vec<RuleFinding>,
    pub covered_paths: Vec<String>,
    pub analyzers: Vec<AnalyzerRun>,
}

#[derive(Debug, Serialize)]
pub struct AnalyzerRun {
    pub id: &'static str,
    pub status: &'static str,
    pub duration_ms: u128,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

#[derive(Debug)]
pub enum PreflightError {
    Io { path: PathBuf, source: io::Error },
    Encode(serde_json::Error),
}

impl fmt::Display for PreflightError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io { path, source } => {
                write!(formatter, "failed to read {}: {source}", path.display())
            }
            Self::Encode(err) => write!(formatter, "failed to encode preflight report: {err}"),
        }
    }
}

impl std::error::Error for PreflightError {}

impl PreflightReport {
    pub fn to_json(&self) -> Result<String, PreflightError> {
        serde_json::to_string_pretty(self).map_err(PreflightError::Encode)
    }
}

pub fn run_preflight(options: PreflightOptions) -> Result<PreflightReport, PreflightError> {
    let started = Instant::now();
    let mut findings = Vec::new();
    let mut covered_paths = Vec::new();
    let mut status = "passed";
    let mut message = None;
    let mut unreadable_paths = Vec::new();

    let paths = collect_paths(&options)?;
    for path in paths {
        if timed_out(started, options.budget_ms) {
            status = "timeout";
            message = Some(format!(
                "preflight exceeded {} ms budget",
                options.budget_ms
            ));
            break;
        }

        if !path.is_file() {
            continue;
        }

        let contents = match fs::read_to_string(&path) {
            Ok(contents) => contents,
            Err(source) => {
                unreadable_paths.push(format!("{}: {source}", path.display()));
                continue;
            }
        };
        if crate::preflight_rules::is_analyzable_source(&path, &contents) {
            covered_paths.push(path.to_string_lossy().to_string());
        }
        findings.extend(analyze_file(&path, &contents));
    }

    if status != "timeout" && !findings.is_empty() {
        status = "completed_with_findings";
    }
    if message.is_none() && !unreadable_paths.is_empty() {
        message = Some(format!(
            "skipped {} unreadable path(s): {}",
            unreadable_paths.len(),
            unreadable_paths.join("; ")
        ));
    }

    let duration_ms = started.elapsed().as_millis();
    Ok(PreflightReport {
        status,
        duration_ms,
        findings,
        covered_paths,
        analyzers: vec![AnalyzerRun {
            id: CUSTOM_ANALYZER_ID,
            status,
            duration_ms,
            message,
        }],
    })
}

fn collect_paths(options: &PreflightOptions) -> Result<Vec<PathBuf>, PreflightError> {
    let mut paths = BTreeSet::new();
    for path in &options.paths {
        paths.insert(path.clone());
    }

    if let Some(paths_file) = &options.paths_file {
        let contents = fs::read_to_string(paths_file).map_err(|source| PreflightError::Io {
            path: paths_file.clone(),
            source,
        })?;
        for line in contents.lines() {
            let trimmed = line.trim();
            if !trimmed.is_empty() {
                paths.insert(Path::new(trimmed).to_path_buf());
            }
        }
    }

    Ok(paths.into_iter().collect())
}

fn timed_out(started: Instant, budget_ms: u64) -> bool {
    budget_ms > 0 && started.elapsed().as_millis() > u128::from(budget_ms)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn reports_no_findings_for_empty_input() {
        let report = run_preflight(PreflightOptions {
            paths: vec![],
            paths_file: None,
            budget_ms: 5000,
        })
        .expect("preflight should succeed");

        assert_eq!(report.status, "passed");
        assert!(report.findings.is_empty());
    }

    #[test]
    fn reads_paths_file() {
        let dir = temp_dir("preflight-paths");
        fs::create_dir_all(&dir).expect("temp dir should be created");
        let source = dir.join("internal/payment/client.go");
        fs::create_dir_all(source.parent().expect("source should have parent"))
            .expect("source parent should be created");
        fs::write(
            &source,
            r#"package payment
const endpoint = "http://payments.internal"
"#,
        )
        .expect("source should be writable");
        let paths = dir.join("paths.txt");
        fs::write(&paths, source.display().to_string()).expect("paths file should be writable");

        let report = run_preflight(PreflightOptions {
            paths: vec![],
            paths_file: Some(paths),
            budget_ms: 5000,
        })
        .expect("preflight should succeed");
        fs::remove_dir_all(&dir).expect("temp dir should be removed");

        assert_eq!(report.status, "completed_with_findings");
        assert!(report
            .findings
            .iter()
            .any(|finding| finding.rule_id == "GOSEC-HTTP-001"));
    }

    #[test]
    fn unreadable_path_does_not_abort_remaining_analysis() {
        let dir = temp_dir("preflight-unreadable");
        fs::create_dir_all(&dir).expect("temp dir should be created");
        let unreadable = dir.join("invalid-utf8.go");
        let source = dir.join("internal/payment/client.go");
        fs::create_dir_all(source.parent().expect("source should have parent"))
            .expect("source parent should be created");
        fs::write(&unreadable, [0xff, 0xfe, 0xfd]).expect("invalid utf8 should be writable");
        fs::write(
            &source,
            r#"package payment
const endpoint = "http://payments.internal"
"#,
        )
        .expect("source should be writable");

        let report = run_preflight(PreflightOptions {
            paths: vec![unreadable, source],
            paths_file: None,
            budget_ms: 5000,
        })
        .expect("preflight should not abort on one unreadable path");
        fs::remove_dir_all(&dir).expect("temp dir should be removed");

        assert_eq!(report.status, "completed_with_findings");
        assert!(report.analyzers[0]
            .message
            .as_deref()
            .expect("warning message should be present")
            .contains("skipped 1 unreadable path"));
        assert!(report
            .findings
            .iter()
            .any(|finding| finding.rule_id == "GOSEC-HTTP-001"));
    }

    #[test]
    fn timeout_budget_is_enforced_and_zero_disables_it() {
        let started = Instant::now() - Duration::from_millis(2);

        assert!(timed_out(started, 1));
        assert!(!timed_out(started, 0));
    }

    const PRODUCTION_GO_SOURCE: &str = r#"package payment
const endpoint = "http://payments.internal"
"#;

    fn write_fixture(dir: &Path, relative: &str, contents: &str) -> PathBuf {
        let path = dir.join(relative);
        fs::create_dir_all(path.parent().expect("fixture should have parent"))
            .expect("fixture parent should be created");
        fs::write(&path, contents).expect("fixture should be writable");
        path
    }

    fn covered(report: &PreflightReport, path: &Path) -> bool {
        report
            .covered_paths
            .iter()
            .any(|covered| covered == &path.to_string_lossy())
    }

    #[test]
    fn covered_paths_lists_analyzed_production_go() {
        let dir = temp_dir("preflight-covered-go");
        let source = write_fixture(&dir, "internal/payment/client.go", PRODUCTION_GO_SOURCE);

        let report = run_preflight(PreflightOptions {
            paths: vec![source.clone()],
            paths_file: None,
            budget_ms: 5000,
        })
        .expect("preflight should succeed");
        fs::remove_dir_all(&dir).expect("temp dir should be removed");

        assert!(covered(&report, &source));
    }

    #[test]
    fn covered_paths_excludes_non_go() {
        let dir = temp_dir("preflight-covered-non-go");
        let source = write_fixture(&dir, "internal/auth/config.ts", PRODUCTION_GO_SOURCE);

        let report = run_preflight(PreflightOptions {
            paths: vec![source.clone()],
            paths_file: None,
            budget_ms: 5000,
        })
        .expect("preflight should succeed");
        fs::remove_dir_all(&dir).expect("temp dir should be removed");

        assert!(!covered(&report, &source));
    }

    #[test]
    fn covered_paths_excludes_test_file() {
        let dir = temp_dir("preflight-covered-test");
        let source = write_fixture(&dir, "internal/auth/handler_test.go", PRODUCTION_GO_SOURCE);

        let report = run_preflight(PreflightOptions {
            paths: vec![source.clone()],
            paths_file: None,
            budget_ms: 5000,
        })
        .expect("preflight should succeed");
        fs::remove_dir_all(&dir).expect("temp dir should be removed");

        assert!(!covered(&report, &source));
    }

    #[test]
    fn covered_paths_excludes_mock_file() {
        let dir = temp_dir("preflight-covered-mock");
        let source = write_fixture(&dir, "internal/auth/client_mock.go", PRODUCTION_GO_SOURCE);

        let report = run_preflight(PreflightOptions {
            paths: vec![source.clone()],
            paths_file: None,
            budget_ms: 5000,
        })
        .expect("preflight should succeed");
        fs::remove_dir_all(&dir).expect("temp dir should be removed");

        assert!(!covered(&report, &source));
    }

    #[test]
    fn covered_paths_excludes_generated_marker() {
        let dir = temp_dir("preflight-covered-generated");
        let generated =
            format!("// Code generated by protoc-gen-go. DO NOT EDIT.\n{PRODUCTION_GO_SOURCE}");
        let source = write_fixture(&dir, "internal/payment/types.go", &generated);

        let report = run_preflight(PreflightOptions {
            paths: vec![source.clone()],
            paths_file: None,
            budget_ms: 5000,
        })
        .expect("preflight should succeed");
        fs::remove_dir_all(&dir).expect("temp dir should be removed");

        assert!(!covered(&report, &source));
    }

    #[test]
    fn covered_paths_excludes_missing_path() {
        let dir = temp_dir("preflight-covered-missing");
        let missing = dir.join("internal/payment/deleted.go");

        let report = run_preflight(PreflightOptions {
            paths: vec![missing.clone()],
            paths_file: None,
            budget_ms: 5000,
        })
        .expect("preflight should succeed");

        assert!(!covered(&report, &missing));
        assert!(report.covered_paths.is_empty());
    }

    #[test]
    fn covered_paths_excludes_unreadable_path() {
        let dir = temp_dir("preflight-covered-unreadable");
        fs::create_dir_all(&dir).expect("temp dir should be created");
        let unreadable = dir.join("invalid-utf8.go");
        fs::write(&unreadable, [0xff, 0xfe, 0xfd]).expect("invalid utf8 should be writable");
        let source = write_fixture(&dir, "internal/payment/client.go", PRODUCTION_GO_SOURCE);

        let report = run_preflight(PreflightOptions {
            paths: vec![unreadable.clone(), source.clone()],
            paths_file: None,
            budget_ms: 5000,
        })
        .expect("preflight should not abort on one unreadable path");
        fs::remove_dir_all(&dir).expect("temp dir should be removed");

        assert!(!covered(&report, &unreadable));
        assert!(covered(&report, &source));
    }

    #[test]
    fn covered_paths_truncates_on_timeout() {
        let dir = temp_dir("preflight-covered-timeout");
        let total = 400;
        let paths: Vec<PathBuf> = (0..total)
            .map(|index| {
                write_fixture(
                    &dir,
                    &format!("internal/payment/file_{index:04}.go"),
                    PRODUCTION_GO_SOURCE,
                )
            })
            .collect();

        let report = run_preflight(PreflightOptions {
            paths,
            paths_file: None,
            budget_ms: 1,
        })
        .expect("preflight should succeed");
        fs::remove_dir_all(&dir).expect("temp dir should be removed");

        assert_eq!(report.status, "timeout");
        assert!(
            report.covered_paths.len() < total,
            "timeout should truncate covered_paths ({} inputs, {} covered)",
            total,
            report.covered_paths.len()
        );
    }

    fn temp_dir(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "headgatectl-{name}-{}",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .expect("clock should be after epoch")
                .as_nanos()
        ))
    }
}
