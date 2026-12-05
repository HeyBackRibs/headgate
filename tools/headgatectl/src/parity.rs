use crate::budget::{plan_budget, BudgetInput};
use crate::classify_harness::{classify_risk, ClassifyInput};
use crate::ownership::{documentation_reason, owner, FieldOwner, FIELDS};
use crate::reconcile::{extract_json_reconciliation, ExtractedReconciliation};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

const REQUIRED_COVERAGE: &[&str] = &[
    "r0",
    "r1_r2",
    "r3",
    "human_approval_override",
    "stale_github_actions_cleanup",
    "malformed_reconciliation",
    "feedback_triggered_rereview",
    "no_review",
    "workflow_load_recovery",
    "final_governance_r3",
];

const REQUIRED_EXPECTED_FIELDS: &[&str] = FIELDS;

// Closed enum vocabularies — mirror .github/headgate/tests/golden/run-fixtures.sh so the Rust harness
// subsumes the bash one (REQ-509). The single source once run-fixtures.sh delegates to `parity`.
const RISK_TIER_ENUM: &[&str] = &["R0", "R1", "R2", "R3", "unclassified"];
const REVIEW_ROUTING_ENUM: &[&str] = &[
    "trivial-review",
    "fast-review",
    "standard-review",
    "deep-review",
    "human-gate",
    "cleanup-stale-actions-reviews",
    "reconciliation-contract-check",
    "feedback-rereview",
    "self-edit-recovery",
    "none",
];
const GATE_STATE_ENUM: &[&str] = &[
    "pass",
    "blocked",
    "human_required",
    "human_override_pass",
    "pending_rereview",
    "pending_manual_trigger",
];
const MIRROR_ACTION_ENUM: &[&str] = &[
    "none",
    "github-actions-approve",
    "dismiss-stale-github-actions-review",
    "preserve-existing-review-state",
    "append-feedback-receipt",
];
const RECONCILIATION_PLAN_ENUM: &[&str] = &[
    "none",
    "preserve-active-findings",
    "retract-stale-actions-mirror",
    "invalid-json-noop",
    "supersede-addressed-finding",
];

#[derive(Debug)]
pub enum ParityError {
    Io {
        path: PathBuf,
        source: io::Error,
    },
    Json {
        path: PathBuf,
        source: serde_json::Error,
    },
    InvalidFixture {
        path: PathBuf,
        message: String,
    },
    UnregisteredOwner {
        fixture: String,
        field: String,
    },
    ExecutedMismatch {
        fixture: String,
        field: String,
        owner: &'static str,
        expected: String,
        actual: String,
    },
    ProducerFailed {
        fixture: String,
        field: String,
        message: String,
    },
    MissingInput {
        fixture: String,
        field: String,
    },
    MissingCoverage {
        category: &'static str,
    },
    Encode(serde_json::Error),
}

impl fmt::Display for ParityError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io { path, source } => {
                write!(formatter, "failed to read {}: {source}", path.display())
            }
            Self::Json { path, source } => {
                write!(formatter, "invalid JSON in {}: {source}", path.display())
            }
            Self::InvalidFixture { path, message } => {
                write!(formatter, "invalid fixture {}: {message}", path.display())
            }
            Self::UnregisteredOwner { fixture, field } => write!(
                formatter,
                "fixture '{fixture}' field '{field}' has no registered owner (ownership.rs); \
                 a fixture cannot ship without a registered owner"
            ),
            Self::ExecutedMismatch {
                fixture,
                field,
                owner,
                expected,
                actual,
            } => write!(
                formatter,
                "fixture '{fixture}' field '{field}' ({owner}-owned): expected '{expected}', \
                 executed producer yielded '{actual}'"
            ),
            Self::ProducerFailed {
                fixture,
                field,
                message,
            } => write!(
                formatter,
                "fixture '{fixture}' field '{field}': producer execution failed: {message}"
            ),
            Self::MissingInput { fixture, field } => write!(
                formatter,
                "fixture '{fixture}' field '{field}': executed owner requires an `input` object"
            ),
            Self::MissingCoverage { category } => {
                write!(formatter, "missing required coverage category: {category}")
            }
            Self::Encode(err) => write!(formatter, "failed to encode parity result: {err}"),
        }
    }
}

impl std::error::Error for ParityError {}

#[derive(Debug, Deserialize)]
struct Source {
    pr: Option<Value>,
    url: Option<String>,
    event: Option<String>,
    motivation: Option<String>,
}

#[derive(Debug, Deserialize)]
struct Fixture {
    id: String,
    covers: Vec<String>,
    source: Option<Source>,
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
        serde_json::to_string_pretty(self).map_err(ParityError::Encode)
    }
}

pub fn run_parity(fixtures_dir: &Path) -> Result<ParityResult, ParityError> {
    let mut fixture_paths = fs::read_dir(fixtures_dir)
        .map_err(|source| ParityError::Io {
            path: fixtures_dir.to_path_buf(),
            source,
        })?
        .map(|entry| {
            entry
                .map(|entry| entry.path())
                .map_err(|source| ParityError::Io {
                    path: fixtures_dir.to_path_buf(),
                    source,
                })
        })
        .collect::<Result<Vec<_>, _>>()?;

    fixture_paths.retain(|path| path.extension().and_then(|ext| ext.to_str()) == Some("json"));
    fixture_paths.sort();

    let mut coverage = BTreeSet::new();
    let mut fixtures = Vec::new();
    let mut ownership = Vec::new();
    let mut documentation = Vec::new();

    for path in fixture_paths {
        let fixture = read_fixture(&path)?;
        validate_fixture(&fixture, &path)?;
        coverage.extend(fixture.covers.iter().cloned());

        let mut field_owners = Vec::new();
        let mut executed = 0;
        for field in FIELDS {
            let field_owner =
                owner(&fixture.id, field).ok_or_else(|| ParityError::UnregisteredOwner {
                    fixture: fixture.id.clone(),
                    field: (*field).to_string(),
                })?;
            if field_owner.is_executed() {
                executed += 1;
            }
            if field_owner == FieldOwner::Documentation {
                let (owner_file, reason) = documentation_reason(field);
                documentation.push(DocEntry {
                    fixture: fixture.id.clone(),
                    field: (*field).to_string(),
                    owner_file: owner_file.to_string(),
                    reason: reason.to_string(),
                });
            }
            // EXECUTE the real producer for executed owners and assert it equals `expected`.
            // This is what makes `headgatectl parity` (and run-fixtures.sh) catch semantic drift,
            // not just shape drift — a fixture whose expected disagrees with the live engine fails.
            if field_owner.is_executed() {
                execute_and_assert(&fixture, field, field_owner)?;
            }
            field_owners.push(FieldOwnership {
                field: (*field).to_string(),
                owner: field_owner,
            });
        }
        ownership.push(FixtureOwnership {
            id: fixture.id.clone(),
            fields: field_owners,
            executed_fields: executed,
        });

        fixtures.push(FixtureSummary {
            id: fixture.id,
            covers: fixture.covers,
            expected: fixture.expected,
        });
    }

    for category in REQUIRED_COVERAGE {
        if !coverage.contains(*category) {
            return Err(ParityError::MissingCoverage { category });
        }
    }

    Ok(ParityResult {
        status: "passed",
        fixture_count: fixtures.len(),
        coverage: coverage.into_iter().collect(),
        fixtures,
        ownership,
        documentation,
    })
}

fn read_fixture(path: &Path) -> Result<Fixture, ParityError> {
    let contents = fs::read_to_string(path).map_err(|source| ParityError::Io {
        path: path.to_path_buf(),
        source,
    })?;

    serde_json::from_str(&contents).map_err(|source| ParityError::Json {
        path: path.to_path_buf(),
        source,
    })
}

fn validate_fixture(fixture: &Fixture, path: &Path) -> Result<(), ParityError> {
    if fixture.id.trim().is_empty() {
        return Err(invalid(path, "id is required"));
    }
    if !is_kebab_case(&fixture.id) {
        return Err(invalid(
            path,
            format!("id must be kebab-case: {}", fixture.id),
        ));
    }

    if fixture.covers.is_empty() {
        return Err(invalid(path, "covers must include at least one category"));
    }

    validate_source(fixture, path)?;

    for field in REQUIRED_EXPECTED_FIELDS {
        if !fixture.expected.contains_key(*field) {
            return Err(invalid(path, format!("expected.{field} is required")));
        }
    }
    validate_expected_enums(fixture, path)?;

    Ok(())
}

fn validate_source(fixture: &Fixture, path: &Path) -> Result<(), ParityError> {
    let source = fixture
        .source
        .as_ref()
        .ok_or_else(|| invalid(path, "source is required"))?;
    let pr = source
        .pr
        .as_ref()
        .and_then(|v| v.as_u64())
        .ok_or_else(|| invalid(path, "source.pr must be a number"))?;
    let url = source
        .url
        .as_deref()
        .ok_or_else(|| invalid(path, "source.url is required"))?;
    if source.event.as_deref().unwrap_or("").trim().is_empty() {
        return Err(invalid(path, "source.event is required"));
    }
    if source.motivation.as_deref().unwrap_or("").trim().is_empty() {
        return Err(invalid(path, "source.motivation is required"));
    }
    if !is_valid_pr_url(url, pr) {
        return Err(invalid(
            path,
            format!(
                "source.url must match the PR number {pr} (expected https://github.com/<owner>/<repo>/pull/{pr}), got {url}"
            ),
        ));
    }
    Ok(())
}

fn is_valid_pr_url(url: &str, pr: u64) -> bool {
    let suffix = format!("/pull/{pr}");
    let Some(rest) = url.strip_prefix("https://github.com/") else {
        return false;
    };
    let Some(slug) = rest.strip_suffix(&suffix) else {
        return false;
    };
    let mut parts = slug.split('/');
    let Some(owner) = parts.next() else {
        return false;
    };
    let Some(repo) = parts.next() else {
        return false;
    };
    parts.next().is_none()
        && !owner.is_empty()
        && !repo.is_empty()
        && !owner.chars().any(char::is_whitespace)
        && !repo.chars().any(char::is_whitespace)
}

fn validate_expected_enums(fixture: &Fixture, path: &Path) -> Result<(), ParityError> {
    check_enum(fixture, path, "risk_tier", RISK_TIER_ENUM)?;
    check_enum(fixture, path, "review_routing", REVIEW_ROUTING_ENUM)?;
    check_enum(fixture, path, "gate_state", GATE_STATE_ENUM)?;
    check_enum(fixture, path, "mirror_action", MIRROR_ACTION_ENUM)?;
    check_enum(
        fixture,
        path,
        "reconciliation_plan",
        RECONCILIATION_PLAN_ENUM,
    )?;
    check_bool(fixture, path, "cleanup_flag")?;
    check_bool(fixture, path, "auto_merge_eligible")?;
    Ok(())
}

fn check_enum(
    fixture: &Fixture,
    path: &Path,
    field: &str,
    allowed: &[&str],
) -> Result<(), ParityError> {
    let value = fixture
        .expected
        .get(field)
        .and_then(Value::as_str)
        .ok_or_else(|| invalid(path, format!("expected.{field} must be a string")))?;
    if !allowed.contains(&value) {
        return Err(invalid(
            path,
            format!("expected.{field} has invalid value '{value}'"),
        ));
    }
    Ok(())
}

fn check_bool(fixture: &Fixture, path: &Path, field: &str) -> Result<(), ParityError> {
    if fixture
        .expected
        .get(field)
        .and_then(Value::as_bool)
        .is_none()
    {
        return Err(invalid(path, format!("expected.{field} must be a boolean")));
    }
    Ok(())
}

fn is_kebab_case(id: &str) -> bool {
    !id.is_empty()
        && id.split('-').all(|segment| {
            !segment.is_empty()
                && segment
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        })
}

fn invalid(path: &Path, message: impl Into<String>) -> ParityError {
    ParityError::InvalidFixture {
        path: path.to_path_buf(),
        message: message.into(),
    }
}

// ---------------------------------------------------------------- executed-owner producers

fn execute_and_assert(
    fixture: &Fixture,
    field: &str,
    field_owner: FieldOwner,
) -> Result<(), ParityError> {
    let input = fixture
        .input
        .as_ref()
        .ok_or_else(|| ParityError::MissingInput {
            fixture: fixture.id.clone(),
            field: field.to_string(),
        })?;
    let expected = fixture
        .expected
        .get(field)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let (owner_name, actual) = match field_owner {
        FieldOwner::Classifier => ("classifier", classifier_tier(fixture, input)?),
        FieldOwner::Budget => ("budget", budget_route(fixture, input)?),
        FieldOwner::Reconcile => ("reconcile", reconciliation_plan(fixture, input)?),
        _ => return Ok(()),
    };
    if actual != expected {
        return Err(ParityError::ExecutedMismatch {
            fixture: fixture.id.clone(),
            field: field.to_string(),
            owner: owner_name,
            expected,
            actual,
        });
    }
    Ok(())
}

fn changed_files(input: &Value) -> Vec<String> {
    input
        .get("changed_files")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

fn diff_lines(input: &Value) -> usize {
    input.get("diff_lines").and_then(Value::as_u64).unwrap_or(0) as usize
}

fn producer_failed(fixture: &Fixture, field: &str, message: impl Into<String>) -> ParityError {
    ParityError::ProducerFailed {
        fixture: fixture.id.clone(),
        field: field.to_string(),
        message: message.into(),
    }
}

fn classifier_tier(fixture: &Fixture, input: &Value) -> Result<String, ParityError> {
    let out = classify_risk(&ClassifyInput {
        changed_files: changed_files(input),
        diff_lines: diff_lines(input),
        risk_override: input
            .get("risk_override")
            .and_then(Value::as_str)
            .map(str::to_string),
    })
    .map_err(|e| producer_failed(fixture, "risk_tier", e.to_string()))?;
    Ok(out.risk_tier)
}

fn budget_route(fixture: &Fixture, input: &Value) -> Result<String, ParityError> {
    // The lane is plan_budget-owned. Use the fixture's established risk_tier and the REAL security
    // count (from the live classifier) so the lane is faithful even for security-touching inputs.
    let risk_tier = fixture
        .expected
        .get("risk_tier")
        .and_then(Value::as_str)
        .unwrap_or("unclassified")
        .to_string();
    let security_files = classify_risk(&ClassifyInput {
        changed_files: changed_files(input),
        diff_lines: diff_lines(input),
        risk_override: None,
    })
    .map_err(|e| producer_failed(fixture, "review_routing", e.to_string()))?
    .security_count;
    let files = changed_files(input);
    let has_go = files.iter().any(|f| f.ends_with(".go"));
    let has_frontend = files
        .iter()
        .any(|f| f.ends_with(".ts") || f.ends_with(".tsx") || f.ends_with(".jsx"));
    let plan = plan_budget(BudgetInput {
        mode: "gate".to_string(),
        risk_tier,
        review_files: files.len(),
        skipped_files: 0,
        security_files,
        diff_lines: diff_lines(input),
        has_go,
        has_frontend,
        resolved_features: String::new(),
        min_complexity: String::new(),
        provider: "anthropic".to_string(),
        model_override: String::new(),
    })
    .map_err(|e| producer_failed(fixture, "review_routing", e.to_string()))?;
    Ok(plan.review_route)
}

fn reconciliation_plan(fixture: &Fixture, input: &Value) -> Result<String, ParityError> {
    let raw = input
        .get("reconciliation_output")
        .and_then(Value::as_str)
        .ok_or_else(|| {
            producer_failed(
                fixture,
                "reconciliation_plan",
                "missing reconciliation_output",
            )
        })?;
    let body = format!("```json-reconciliation\n{raw}\n```");
    // Only Invalid maps to a RECONCILIATION_PLAN_ENUM member; the other extraction states have no
    // enum representation for a Reconcile-owned fixture, so reaching them is a producer failure,
    // not a value to feed into an ExecutedMismatch comparison.
    match extract_json_reconciliation(&body) {
        ExtractedReconciliation::Invalid(_) => Ok("invalid-json-noop".to_string()),
        ExtractedReconciliation::Missing(warning) => Err(producer_failed(
            fixture,
            "reconciliation_plan",
            format!("unexpected Missing extraction (no json-reconciliation block): {warning}"),
        )),
        ExtractedReconciliation::Ok(_) => Err(producer_failed(
            fixture,
            "reconciliation_plan",
            "reconciliation_output parsed as valid JSON; no enum mapping exists for a valid \
             payload on a Reconcile-owned fixture",
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn real_fixtures_dir() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.github/headgate/tests/golden/fixtures")
    }

    #[test]
    fn parity_passes_on_real_fixtures_with_ownership_and_documentation() {
        let result = run_parity(&real_fixtures_dir()).expect("real fixtures should pass parity");

        assert_eq!(result.status, "passed");
        assert_eq!(result.fixture_count, 10);
        assert!(result
            .coverage
            .contains(&"workflow_load_recovery".to_string()));
        assert_eq!(result.ownership.len(), 10);
        for fx in &result.ownership {
            assert_eq!(fx.fields.len(), FIELDS.len());
        }
        assert!(!result.documentation.is_empty());
        assert!(result
            .documentation
            .iter()
            .all(|d| !d.owner_file.is_empty() && !d.reason.is_empty()));
        let executed_total: usize = result.ownership.iter().map(|f| f.executed_fields).sum();
        assert!(
            executed_total >= 9,
            "expected >=9 executed fields, got {executed_total}"
        );
    }
}
