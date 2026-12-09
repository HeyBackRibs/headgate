use crate::budget::{plan_budget, BudgetInput};
use crate::classify::{classify_risk, ClassifyInput};
use crate::ownership::{documentation_reason, owner, FieldOwner, FIELDS};
use crate::reconcile::{extract_json_reconciliation, ExtractedReconciliation};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::{
    fmt, fs,
    path::{Path, PathBuf},
};

const REQUIRED_COVERAGE: &str = "r0|r1_r2|r3|human_approval_override|stale_github_actions_cleanup|malformed_reconciliation|feedback_triggered_rereview|no_review|workflow_load_recovery|final_governance_r3";

#[derive(Debug)]
pub enum ParityError {
    InvalidFixture { message: String },
    UnregisteredOwner { fixture: String, field: String },
    ExecutedMismatch { fixture: String, field: String, owner: &'static str, expected: String, actual: String },
    MissingCoverage { category: &'static str },
    Msg(String),
}
impl fmt::Display for ParityError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidFixture { message } => write!(f, "invalid fixture: {message}"),
            Self::UnregisteredOwner { fixture, field } => write!(f, "fixture '{fixture}' field '{field}' has no owner"),
            Self::ExecutedMismatch { fixture, field, owner, expected, actual } => {
                write!(f, "{fixture}.{field} ({owner}): expected '{expected}', got '{actual}'")
            }
            Self::MissingCoverage { category } => write!(f, "missing required coverage: {category}"),
            Self::Msg(s) => f.write_str(s),
        }
    }
}
impl std::error::Error for ParityError {}

#[derive(Debug, Deserialize)]
struct Fixture {
    id: String,
    covers: Vec<String>,
    source: Option<Value>,
    input: Option<Value>,
    expected: BTreeMap<String, Value>,
}
#[derive(Debug, Eq, PartialEq, Serialize)]
pub struct FixtureSummary {
    pub id: String,
    pub covers: Vec<String>,
    pub expected: BTreeMap<String, Value>,
}
#[derive(Debug, Eq, PartialEq, Serialize)]
pub struct FieldOwnership {
    pub field: String,
    pub owner: FieldOwner,
}
#[derive(Debug, Eq, PartialEq, Serialize)]
pub struct FixtureOwnership {
    pub id: String,
    pub fields: Vec<FieldOwnership>,
    pub executed_fields: usize,
}
#[derive(Debug, Eq, PartialEq, Serialize)]
pub struct DocEntry {
    pub fixture: String,
    pub field: String,
    pub owner_file: String,
    pub reason: String,
}
#[derive(Debug, Eq, PartialEq, Serialize)]
pub struct ParityResult {
    pub status: &'static str,
    pub fixture_count: usize,
    pub coverage: Vec<String>,
    pub fixtures: Vec<FixtureSummary>,
    pub ownership: Vec<FixtureOwnership>,
    pub documentation: Vec<DocEntry>,
}
impl ParityResult {
    pub fn to_json(&self) -> Result<String, ParityError> {
        serde_json::to_string_pretty(self).map_err(|e| ParityError::Msg(e.to_string()))
    }
}

pub fn run_parity(dir: &Path) -> Result<ParityResult, ParityError> {
    let mut paths: Vec<PathBuf> = fs::read_dir(dir)
        .map_err(|e| ParityError::Msg(e.to_string()))?
        .filter_map(|e| e.ok().map(|x| x.path()))
        .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("json"))
        .collect();
    paths.sort();
    let (mut cov, mut fixtures, mut ownership, mut docs) = (BTreeSet::new(), Vec::new(), Vec::new(), Vec::new());
    for path in paths {
        let raw = fs::read_to_string(&path).map_err(|e| ParityError::Msg(e.to_string()))?;
        let fx: Fixture = serde_json::from_str(&raw)
            .map_err(|e| ParityError::InvalidFixture { message: format!("{}: {e}", path.display()) })?;
        validate_fixture(&fx)?;
        cov.extend(fx.covers.iter().cloned());
        let (mut fo, mut executed) = (Vec::new(), 0usize);
        for &field in FIELDS {
            let own = owner(&fx.id, field)
                .ok_or_else(|| ParityError::UnregisteredOwner { fixture: fx.id.clone(), field: field.into() })?;
            if own.is_executed() {
                executed += 1;
                execute_and_assert(&fx, field, own)?;
            } else if own == FieldOwner::Documentation {
                let (file, reason) = documentation_reason(field);
                docs.push(DocEntry {
                    fixture: fx.id.clone(),
                    field: field.into(),
                    owner_file: file.into(),
                    reason: reason.into(),
                });
            }
            fo.push(FieldOwnership { field: field.into(), owner: own });
        }
        ownership.push(FixtureOwnership { id: fx.id.clone(), fields: fo, executed_fields: executed });
        fixtures.push(FixtureSummary { id: fx.id, covers: fx.covers, expected: fx.expected });
    }
    for cat in REQUIRED_COVERAGE.split('|') {
        if !cov.contains(cat) {
            return Err(ParityError::MissingCoverage { category: cat });
        }
    }
    Ok(ParityResult {
        status: "passed",
        fixture_count: fixtures.len(),
        coverage: cov.into_iter().collect(),
        fixtures,
        ownership,
        documentation: docs,
    })
}

fn validate_fixture(fx: &Fixture) -> Result<(), ParityError> {
    let inv = |m: String| ParityError::InvalidFixture { message: m };
    if fx.id.trim().is_empty()
        || !fx.id.split('-').all(|s| !s.is_empty() && s.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit()))
    {
        return Err(inv(format!("invalid kebab-case id: {}", fx.id)));
    }
    if fx.covers.is_empty() {
        return Err(inv("covers is empty".into()));
    }
    let src = fx.source.as_ref().ok_or_else(|| inv("source required".into()))?;
    let pr = src.get("pr").and_then(Value::as_u64).ok_or_else(|| inv("source.pr required".into()))?;
    let url = src.get("url").and_then(Value::as_str).unwrap_or("");
    if src.get("event").and_then(Value::as_str).unwrap_or("").trim().is_empty()
        || src.get("motivation").and_then(Value::as_str).unwrap_or("").trim().is_empty()
    {
        return Err(inv("source.event and source.motivation required".into()));
    }
    let ok_url = url
        .strip_prefix("https://github.com/")
        .and_then(|r| r.strip_suffix(&format!("/pull/{pr}")))
        .is_some_and(|slug| {
            let mut ps = slug.split('/');
            ps.next().is_some_and(|o| !o.is_empty() && !o.contains(char::is_whitespace))
                && ps.next().is_some_and(|r| !r.is_empty() && !r.contains(char::is_whitespace))
                && ps.next().is_none()
        });
    if !ok_url {
        return Err(inv(format!("source.url mismatch for PR {pr}")));
    }
    for f in FIELDS {
        if !fx.expected.contains_key(*f) {
            return Err(inv(format!("expected.{f} required")));
        }
    }
    for (f, al) in [
        ("risk_tier", "R0|R1|R2|R3|unclassified"),
        ("review_routing", "trivial-review|fast-review|standard-review|deep-review|human-gate|cleanup-stale-actions-reviews|reconciliation-contract-check|feedback-rereview|self-edit-recovery|none"),
        ("gate_state", "pass|blocked|human_required|human_override_pass|pending_rereview|pending_manual_trigger"),
        ("mirror_action", "none|github-actions-approve|dismiss-stale-github-actions-review|preserve-existing-review-state|append-feedback-receipt"),
        ("reconciliation_plan", "none|preserve-active-findings|retract-stale-actions-mirror|invalid-json-noop|supersede-addressed-finding"),
    ] {
        let v = fx.expected.get(f).and_then(Value::as_str).ok_or_else(|| inv(format!("expected.{f} string required")))?;
        if !al.split('|').any(|x| x == v) { return Err(inv(format!("expected.{f} invalid '{v}'"))); }
    }
    for f in ["cleanup_flag", "auto_merge_eligible"] {
        if fx.expected.get(f).and_then(Value::as_bool).is_none() {
            return Err(inv(format!("expected.{f} bool required")));
        }
    }
    Ok(())
}

fn execute_and_assert(fx: &Fixture, field: &str, own: FieldOwner) -> Result<(), ParityError> {
    let input = fx.input.as_ref().ok_or_else(|| ParityError::Msg(format!("{}.{field}: missing input", fx.id)))?;
    let expected = fx.expected.get(field).and_then(Value::as_str).unwrap_or_default().to_string();
    let files: Vec<String> = input
        .get("changed_files")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect())
        .unwrap_or_default();
    let dl = input.get("diff_lines").and_then(Value::as_u64).unwrap_or(0) as usize;
    let pf = |m: String| ParityError::Msg(format!("{}.{field}: {m}", fx.id));
    let (owner_name, actual) = match own {
        FieldOwner::Classifier => (
            "classifier",
            classify_risk(&ClassifyInput {
                changed_files: files,
                diff_lines: dl,
                risk_override: input.get("risk_override").and_then(Value::as_str).map(str::to_string),
            })
            .map_err(pf)?
            .risk_tier,
        ),
        FieldOwner::Budget => {
            let risk_tier = fx.expected.get("risk_tier").and_then(Value::as_str).unwrap_or("unclassified").to_string();
            let sec =
                classify_risk(&ClassifyInput { changed_files: files.clone(), diff_lines: dl, risk_override: None })
                    .map_err(pf)?
                    .security_count;
            let plan = plan_budget(BudgetInput {
                mode: "gate".into(),
                risk_tier,
                review_files: files.len(),
                skipped_files: 0,
                security_files: sec,
                diff_lines: dl,
                has_go: files.iter().any(|f| f.ends_with(".go")),
                has_frontend: files.iter().any(|f| f.ends_with(".ts") || f.ends_with(".tsx") || f.ends_with(".jsx")),
                resolved_features: String::new(),
                min_complexity: String::new(),
                provider: "anthropic".into(),
                model_override: String::new(),
            })
            .map_err(pf)?;
            ("budget", plan.review_route)
        }
        FieldOwner::Reconcile => {
            let raw = input
                .get("reconciliation_output")
                .and_then(Value::as_str)
                .ok_or_else(|| pf("missing reconciliation_output".into()))?;
            let ExtractedReconciliation::Invalid(_) =
                extract_json_reconciliation(&format!("```json-reconciliation\n{raw}\n```"))
            else {
                return Err(pf("expected malformed reconciliation payload".into()));
            };
            ("reconcile", "invalid-json-noop".into())
        }
        _ => return Ok(()),
    };
    if actual != expected {
        return Err(ParityError::ExecutedMismatch {
            fixture: fx.id.clone(),
            field: field.into(),
            owner: owner_name,
            expected,
            actual,
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parity_passes_on_real_fixtures() {
        let r = run_parity(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.github/headgate/tests/golden/fixtures"))
            .unwrap();
        assert_eq!((r.status, r.fixture_count), ("passed", 10));
        assert!(r.ownership.iter().map(|f| f.executed_fields).sum::<usize>() >= 9);
    }
}
