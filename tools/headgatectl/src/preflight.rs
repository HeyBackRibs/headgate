use crate::preflight_rules::{analyze_checked_file_with_buf, is_analyzable_path_str, RuleFinding};
use serde::Serialize;
use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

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

impl PreflightReport {
    pub fn to_json(&self) -> Result<String, String> {
        serde_json::to_string_pretty(self).map_err(|e| format!("failed to encode preflight report: {e}"))
    }
}

#[inline]
fn scan_one_reused(
    path: &Path,
    file_buf: &mut String,
    findings: &mut Vec<RuleFinding>,
    covered: &mut Vec<String>,
    unreadable: &mut Vec<String>,
) {
    let path_cow = path.to_string_lossy();
    if !is_analyzable_path_str(&path_cow) {
        return;
    }
    file_buf.clear();
    match fs::File::open(path).and_then(|mut f| f.read_to_string(file_buf)) {
        Ok(_) => {
            let mut lines_buf = Vec::with_capacity(256);
            let (cov, fnd) = analyze_checked_file_with_buf(&path_cow, file_buf, &mut lines_buf);
            if cov {
                covered.push(path_cow.into_owned());
            }
            findings.extend(fnd);
        }
        Err(e) if matches!(e.kind(), io::ErrorKind::NotFound | io::ErrorKind::IsADirectory) => {}
        Err(e) => unreadable.push(format!("{}: {e}", path.display())),
    }
}

pub fn run_preflight(options: PreflightOptions) -> Result<PreflightReport, String> {
    let started = Instant::now();
    let mut paths = options.paths.clone();
    if let Some(pf) = &options.paths_file {
        let raw = fs::read_to_string(pf).map_err(|e| format!("failed to read {}: {e}", pf.display()))?;
        paths.extend(raw.lines().map(str::trim).filter(|l| !l.is_empty()).map(PathBuf::from));
    }
    paths.sort_unstable();
    paths.dedup();

    let (mut findings, mut covered_paths, mut unreadable) = (Vec::new(), Vec::new(), Vec::new());
    let timed_out_flag = AtomicBool::new(false);
    let timed_out = || options.budget_ms > 0 && started.elapsed().as_millis() > u128::from(options.budget_ms);

    let threads = if paths.len() >= 8 {
        std::thread::available_parallelism().map(|n| n.get().min(paths.len())).unwrap_or(1)
    } else {
        1
    };

    if threads <= 1 {
        let mut file_buf = String::with_capacity(8192);
        for (i, p) in paths.iter().enumerate() {
            if (i & 31) == 0 && timed_out() {
                timed_out_flag.store(true, Ordering::Relaxed);
                break;
            }
            scan_one_reused(p, &mut file_buf, &mut findings, &mut covered_paths, &mut unreadable);
        }
    } else {
        let chunk_sz = paths.len().div_ceil(threads);
        let per: Vec<(Vec<String>, Vec<RuleFinding>, Vec<String>)> = std::thread::scope(|s| {
            paths
                .chunks(chunk_sz)
                .map(|chunk| {
                    let flag = &timed_out_flag;
                    s.spawn(move || {
                        let (mut cov, mut fnd, mut bad) = (Vec::with_capacity(chunk.len()), Vec::new(), Vec::new());
                        let mut file_buf = String::with_capacity(8192);
                        for (n, p) in chunk.iter().enumerate() {
                            if (n & 31) == 0 && timed_out() {
                                flag.store(true, Ordering::Relaxed);
                                break;
                            }
                            scan_one_reused(p, &mut file_buf, &mut fnd, &mut cov, &mut bad);
                        }
                        (cov, fnd, bad)
                    })
                })
                .collect::<Vec<_>>()
                .into_iter()
                .map(|h| h.join().unwrap_or_default())
                .collect()
        });
        for (cov, fnd, bad) in per {
            covered_paths.extend(cov);
            findings.extend(fnd);
            unreadable.extend(bad);
        }
        if findings.len() > 1 {
            findings.sort_by(|a, b| (&a.path, a.line, a.rule_id).cmp(&(&b.path, b.line, b.rule_id)));
        }
    }

    let is_timeout = timed_out_flag.load(Ordering::Relaxed);
    let status = if is_timeout {
        "timeout"
    } else if !findings.is_empty() {
        "completed_with_findings"
    } else {
        "passed"
    };
    let message = if is_timeout {
        Some(format!("preflight exceeded {} ms budget", options.budget_ms))
    } else if !unreadable.is_empty() {
        Some(format!("skipped {} unreadable path(s): {}", unreadable.len(), unreadable.join("; ")))
    } else {
        None
    };
    let duration_ms = started.elapsed().as_millis();
    Ok(PreflightReport {
        status,
        duration_ms,
        findings,
        covered_paths,
        analyzers: vec![AnalyzerRun { id: "headgate-custom-go-security", status, duration_ms, message }],
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parallel_preflight_is_deterministic_and_tracks_covered_paths() {
        let dir = std::env::temp_dir().join(format!("hg-pf-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let mut paths: Vec<PathBuf> = (0..10)
            .map(|i| {
                let p = dir.join(format!("f{i}.go"));
                fs::write(&p, "package x\nfunc f() { panic(\"x\") }\n").unwrap();
                p
            })
            .collect();
        let md = dir.join("skip.md");
        fs::write(&md, "# docs\n").unwrap();
        paths.push(md);
        let report = run_preflight(PreflightOptions { paths, paths_file: None, budget_ms: 5000 }).unwrap();
        let _ = fs::remove_dir_all(&dir);
        assert_eq!(
            (report.status, report.covered_paths.len(), report.findings.len()),
            ("completed_with_findings", 10, 10)
        );
    }
}
