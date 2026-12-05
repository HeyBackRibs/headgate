//! Executes the LIVE embedded risk classifier (the bash inside `PREPARE_SCRIPT`) against
//! fixture-declared inputs, so the org gate's risk classification is actually tested (PREP-05).
//!
//! The classifier is not reimplemented here. The exact production text is marker-extracted from
//! `PREPARE_SCRIPT` and run in a hermetic shell with the non-hermetic dependencies (gh, git, the
//! repo-classifier branch) deterministically neutralized:
//!   - `BASE_SHA=""` makes the repo-classifier branch's `[ -n "$BASE_SHA" ]` guard skip it.
//!   - a `gh()` shell function stub replaces the network `gh pr view` risk-override lookup.
//!   - `SECURITY_COUNT` is computed by the SAME `SEC_PATTERN`/`PAYMENT_PATTERN` text the production
//!     script uses (also marker-extracted), not a reimplementation.
//!   - `DIFF_LINES` is injected from the fixture (production derives it from a git diff we cannot
//!     reproduce hermetically); the git-dependent diff rebuild block is intentionally not run.
//!
//! Fail-closed: any nonzero shell exit, missing/invalid `risk_tier`, unparseable output, or a
//! repo-classifier fallback warning returns `Err` — the harness never substitutes a default.

use crate::workflow_scripts::PREPARE_SCRIPT;
use std::fmt;
use std::io::Write;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

const REGION_START: &str = "# ------ Risk tier detection & auto-classification ------";
const REGION_END: &str = "# ------ Budget mode controller ------";
const SEC_PATTERN_ANCHOR: &str = "SEC_PATTERN=\"(auth/";
const SECCOUNT_START: &str = "SECURITY_COUNT=$(grep -cE \"$SEC_PATTERN\"";
const SECCOUNT_END: &str = "# ------ Language detection ------";

/// Per-call uniqueness for the hermetic temp dir (combined with the process id), so concurrent
/// callers — test threads or otherwise — never share the classifier's file inputs.
static CALL_SEQ: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone)]
pub struct ClassifyInput {
    pub changed_files: Vec<String>,
    pub diff_lines: usize,
    /// When set, the `gh` stub returns this `risk-override:R<n>` label so the override path runs.
    pub risk_override: Option<String>,
}

#[derive(Debug, Clone, Eq, PartialEq)]
pub struct ClassifyOutput {
    pub risk_tier: String,
    /// `security_files` as the live script computes it (SEC_PATTERN + payment promotion).
    pub security_count: usize,
}

#[derive(Debug)]
pub enum ClassifyError {
    AnchorMissing(&'static str),
    AnchorNotUnique(&'static str),
    Io(std::io::Error),
    Spawn(std::io::Error),
    NonZero { code: Option<i32>, stderr: String },
    FallbackWarning(String),
    RepoClassifierTaken(String),
    NoRiskTier(String),
    InvalidRiskTier(String),
}

impl fmt::Display for ClassifyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::AnchorMissing(a) => write!(f, "classify anchor not found in PREPARE_SCRIPT: {a}"),
            Self::AnchorNotUnique(a) => {
                write!(f, "classify anchor not unique in PREPARE_SCRIPT: {a}")
            }
            Self::Io(e) => write!(f, "classify harness io error: {e}"),
            Self::Spawn(e) => write!(f, "failed to spawn bash for classify: {e}"),
            Self::NonZero { code, stderr } => {
                write!(f, "classify bash exited {code:?}: {stderr}")
            }
            Self::FallbackWarning(s) => {
                write!(f, "classifier fell back to heuristic unexpectedly: {s}")
            }
            Self::RepoClassifierTaken(s) => {
                write!(f, "repo-classifier path ran in heuristic_only mode: {s}")
            }
            Self::NoRiskTier(out) => write!(f, "no risk_tier emitted by classifier; output: {out}"),
            Self::InvalidRiskTier(t) => write!(f, "classifier emitted invalid risk_tier: {t}"),
        }
    }
}

impl std::error::Error for ClassifyError {}

/// Extract the substring between two unique anchors (inclusive of `start`, exclusive of `end`).
fn extract_between(start: &'static str, end: &'static str) -> Result<String, ClassifyError> {
    if PREPARE_SCRIPT.matches(start).count() != 1 {
        return Err(if PREPARE_SCRIPT.contains(start) {
            ClassifyError::AnchorNotUnique(start)
        } else {
            ClassifyError::AnchorMissing(start)
        });
    }
    if PREPARE_SCRIPT.matches(end).count() != 1 {
        return Err(if PREPARE_SCRIPT.contains(end) {
            ClassifyError::AnchorNotUnique(end)
        } else {
            ClassifyError::AnchorMissing(end)
        });
    }
    let s = PREPARE_SCRIPT.find(start).unwrap();
    let e = PREPARE_SCRIPT.find(end).unwrap();
    Ok(PREPARE_SCRIPT[s..e].to_string())
}

/// The base `SEC_PATTERN=` definition line (verbatim production text).
fn extract_sec_pattern_line() -> Result<String, ClassifyError> {
    let mut found: Option<&str> = None;
    let mut count = 0;
    for line in PREPARE_SCRIPT.lines() {
        if line.trim_start().starts_with(SEC_PATTERN_ANCHOR) {
            found = Some(line);
            count += 1;
        }
    }
    match (found, count) {
        (Some(line), 1) => Ok(line.to_string()),
        (Some(_), _) => Err(ClassifyError::AnchorNotUnique(SEC_PATTERN_ANCHOR)),
        (None, _) => Err(ClassifyError::AnchorMissing(SEC_PATTERN_ANCHOR)),
    }
}

/// Validate the anchors used for extraction exist and are unique (guard against silent drift).
pub fn validate_anchors() -> Result<(), ClassifyError> {
    extract_sec_pattern_line()?;
    extract_between(SECCOUNT_START, SECCOUNT_END)?;
    extract_between(REGION_START, REGION_END)?;
    Ok(())
}

pub fn classify_risk(input: &ClassifyInput) -> Result<ClassifyOutput, ClassifyError> {
    let sec_pattern_line = extract_sec_pattern_line()?;
    let security_block = extract_between(SECCOUNT_START, SECCOUNT_END)?;
    let classify_block = extract_between(REGION_START, REGION_END)?;

    // Fully hermetic: a unique per-call temp dir, with the production `/tmp/*.txt` paths the
    // extracted blocks read rewritten to that dir. This removes any cross-process/thread race on
    // the shared `/tmp` inputs (only a path-prefix substitution; the classify logic is verbatim).
    let seq = CALL_SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("headgate-classify-{}-{seq}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).map_err(ClassifyError::Io)?;
    // Drop guard so every exit path — including the early `?` returns below — removes the temp dir.
    struct DirCleanup(std::path::PathBuf);
    impl Drop for DirCleanup {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let _cleanup = DirCleanup(dir.clone());
    let all_path = dir.join("all_files.txt");
    let review_path = dir.join("review_files.txt");
    let output_path = dir.join("github_output");

    let body = input
        .changed_files
        .iter()
        .map(|f| f.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    write_file(&all_path, &format!("{body}\n"))?;
    write_file(&review_path, &format!("{body}\n"))?;
    write_file(&output_path, "")?;

    let retarget = |block: String| {
        block
            .replace("/tmp/all_files.txt", &all_path.display().to_string())
            .replace("/tmp/review_files.txt", &review_path.display().to_string())
    };
    let security_block = retarget(security_block);
    let classify_block = retarget(classify_block);

    // The override label is passed via an environment variable, never interpolated into the
    // script text, so a label containing shell metacharacters cannot break out of the stub.
    let gh_stub = "gh() { printf '%s\\n' \"${RISK_OVERRIDE_LABEL:-}\"; }\n";

    // Compose: shell prelude (env + stub) + verbatim SEC_PATTERN + security-count block +
    // classify+governance region. DIFF_LINES is injected; BASE_SHA empty skips repo-classifier.
    let script = format!(
        "set -uo pipefail\n\
         export GITHUB_OUTPUT='{output}'\n\
         export PR_NUMBER='0'\n\
         export BASE_SHA=''\n\
         export DIFF_LINES='{diff}'\n\
         {gh_stub}\
         {sec_pattern}\n\
         {security_block}\n\
         echo \"security_files=$SECURITY_COUNT\" >> \"$GITHUB_OUTPUT\"\n\
         {classify_block}\n",
        output = output_path.display(),
        diff = input.diff_lines,
        gh_stub = gh_stub,
        sec_pattern = sec_pattern_line,
        security_block = security_block,
        classify_block = classify_block,
    );

    let mut command = Command::new("bash");
    command.arg("-c").arg(&script);
    if let Some(label) = &input.risk_override {
        command.env("RISK_OVERRIDE_LABEL", label);
    }
    let out = command.output().map_err(ClassifyError::Spawn)?;

    let stderr = String::from_utf8_lossy(&out.stderr).into_owned();
    if !out.status.success() {
        return Err(ClassifyError::NonZero {
            code: out.status.code(),
            stderr,
        });
    }
    // Heuristic-only mode: the repo-classifier branch must not have run, and there must be no
    // fallback-to-heuristic warning (which would mean we silently tested the wrong path). The live
    // script emits these notices to stdout (echo), so scan both streams.
    let combined = format!("{}{}", String::from_utf8_lossy(&out.stdout), stderr);
    if combined.contains("repo risk classifier applied") {
        return Err(ClassifyError::RepoClassifierTaken(combined));
    }
    if combined.contains("falling back to heuristic") {
        return Err(ClassifyError::FallbackWarning(combined));
    }

    let rendered = std::fs::read_to_string(&output_path).map_err(ClassifyError::Io)?;
    let tier = rendered
        .lines()
        .filter_map(|l| l.strip_prefix("risk_tier="))
        .next_back()
        .map(|t| t.trim().to_string());
    let security_count = rendered
        .lines()
        .filter_map(|l| l.strip_prefix("security_files="))
        .next_back()
        .and_then(|s| s.trim().parse::<usize>().ok())
        .unwrap_or(0);

    match tier {
        None => Err(ClassifyError::NoRiskTier(rendered)),
        Some(t) if matches!(t.as_str(), "R0" | "R1" | "R2" | "R3") => Ok(ClassifyOutput {
            risk_tier: t,
            security_count,
        }),
        Some(t) => Err(ClassifyError::InvalidRiskTier(t)),
    }
}

fn write_file(path: &std::path::Path, contents: &str) -> Result<(), ClassifyError> {
    let mut f = std::fs::File::create(path).map_err(ClassifyError::Io)?;
    f.write_all(contents.as_bytes()).map_err(ClassifyError::Io)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn classify(files: &[&str], diff: usize) -> String {
        classify_risk(&ClassifyInput {
            changed_files: files.iter().map(|s| s.to_string()).collect(),
            diff_lines: diff,
            risk_override: None,
        })
        .expect("classify should succeed")
        .risk_tier
    }

    #[test]
    fn anchors_are_present_and_unique() {
        validate_anchors().expect("classify anchors must exist and be unique");
    }

    #[test]
    fn docs_only_is_r0() {
        assert_eq!(classify(&["docs/guide.md"], 24), "R0");
    }

    #[test]
    fn governance_file_forces_r3() {
        assert_eq!(
            classify(&[".headgate.yml", ".github/workflows/headgate.yml"], 96),
            "R3"
        );
    }

    #[test]
    fn governance_force_wins_even_when_docs_only_would_be_r0() {
        // .github/** + .headgate.yml are all docs-only-list matches => heuristic R0, then governance
        // force => R3. Proves the force runs after the heuristic.
        assert_eq!(classify(&[".github/workflows/headgate.yml"], 12), "R3");
    }

    #[test]
    fn risk_override_is_honored() {
        // strings.go at 50 lines would heuristically be R1; a human risk-override:R3 wins.
        let out = classify_risk(&ClassifyInput {
            changed_files: vec!["internal/util/strings.go".to_string()],
            diff_lines: 50,
            risk_override: Some("risk-override:R3".to_string()),
        })
        .expect("ok");
        assert_eq!(out.risk_tier, "R3");
    }

    #[test]
    fn governance_force_beats_a_lower_override() {
        // A human risk-override:R1 on a .github/** change is still forced to R3 by governance.
        let out = classify_risk(&ClassifyInput {
            changed_files: vec![".github/workflows/ci.yml".to_string()],
            diff_lines: 40,
            risk_override: Some("risk-override:R1".to_string()),
        })
        .expect("ok");
        assert_eq!(out.risk_tier, "R3");
    }

    #[test]
    fn shell_metacharacters_in_override_label_cannot_inject() {
        // The label travels via an environment variable, never script interpolation, so a hostile
        // value is inert: it fails the ^risk-override:R[0-3]$ grep and the heuristic tier stands.
        let out = classify_risk(&ClassifyInput {
            changed_files: vec!["internal/util/strings.go".to_string()],
            diff_lines: 50,
            risk_override: Some("R1'; echo injected; gh() { echo '".to_string()),
        })
        .expect("hostile label must not break the harness");
        assert_eq!(out.risk_tier, "R1");
    }
}
