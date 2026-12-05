//! Executed behavioral tests for the HeadGate golden fixtures (item 13 / PREP-05).
//!
//! These RUN the real decision engine against the fixtures' inputs and assert the outputs, instead
//! of only validating that the fixtures are well-formed JSON. Owners are driven by ownership.rs:
//! Classifier (live PREPARE_SCRIPT classify) and Budget (plan_budget) and Reconcile are executed;
//! orchestration-vocab fields are documentation-only (asserted not-executed). evaluate_gate's native
//! behavior is asserted directly with anti-tautology negative controls.

use std::path::{Path, PathBuf};

use headgatectl::budget::{plan_budget, BudgetInput};
use headgatectl::classify_harness::{classify_risk, ClassifyInput};
use headgatectl::evaluate_gate::{evaluate_gate, GateInput, Review, User};
use headgatectl::ownership::{owner, FieldOwner, FIELDS};
use headgatectl::parity::{run_parity, ParityError};
use headgatectl::reconcile::{extract_json_reconciliation, ExtractedReconciliation};
use serde_json::Value;

const HEAD: &str = "head-sha-abc";

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn read_json(path: &Path) -> Value {
    let text =
        std::fs::read_to_string(path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("parse {}: {e}", path.display()))
}

fn read_dir_json(dir: &Path) -> Vec<(String, Value)> {
    let mut out = Vec::new();
    for entry in std::fs::read_dir(dir).expect("read fixtures dir") {
        let path = entry.expect("dir entry").path();
        if path.extension().and_then(|e| e.to_str()) == Some("json") {
            out.push((
                path.file_stem().unwrap().to_string_lossy().into_owned(),
                read_json(&path),
            ));
        }
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

fn strs(v: &Value, key: &str) -> Vec<String> {
    v.get(key)
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|x| x.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

// ---------------------------------------------------------------- classifier golden set (PREP-05)

#[test]
fn classifier_golden_set_executes_live_classifier() {
    let dir = repo_root().join(".github/headgate/tests/golden/classifier");
    let fixtures: Vec<(String, Value)> = read_dir_json(&dir)
        .into_iter()
        .filter(|(id, _)| id != "README")
        .collect();
    assert!(
        fixtures.len() >= 10,
        "expected >=10 classifier fixtures, got {}",
        fixtures.len()
    );

    let mut branches = std::collections::BTreeSet::new();
    for (id, fx) in &fixtures {
        let out = classify_risk(&ClassifyInput {
            changed_files: strs(fx, "changed_files"),
            diff_lines: fx["diff_lines"].as_u64().expect("diff_lines") as usize,
            risk_override: fx
                .get("risk_override")
                .and_then(Value::as_str)
                .map(str::to_string),
        })
        .unwrap_or_else(|e| panic!("classify {id}: {e}"));

        let expected_tier = fx["expected_risk_tier"]
            .as_str()
            .expect("expected_risk_tier");
        assert_eq!(out.risk_tier, expected_tier, "risk_tier mismatch for {id}");

        if let Some(expected_sec) = fx.get("expected_security_count").and_then(Value::as_u64) {
            assert_eq!(
                out.security_count as u64, expected_sec,
                "security_count mismatch for {id}"
            );
        }
        branches.insert(
            fx["covers_branch"]
                .as_str()
                .expect("covers_branch")
                .to_string(),
        );
    }

    // Every classifier branch is exercised (comprehensive PREP-05 closure).
    for branch in [
        "docs_only",
        "small_diff_lt_200",
        "non_security_200_to_2999",
        "non_security_ge_3000",
        "security_lt_1500_floor",
        "security_ge_1500",
        "payment_promotion_floor",
        "governance_force",
        "risk_override_honored",
        "governance_beats_override",
    ] {
        assert!(
            branches.contains(branch),
            "uncovered classifier branch: {branch}"
        );
    }
}

#[test]
fn classifier_negative_control_input_change_flips_tier() {
    // Same shape, only the changed file differs: governance file => R3; docs sibling => R0.
    let gov = classify_risk(&ClassifyInput {
        changed_files: vec![".github/workflows/headgate.yml".to_string()],
        diff_lines: 40,
        risk_override: None,
    })
    .expect("ok")
    .risk_tier;
    let docs = classify_risk(&ClassifyInput {
        changed_files: vec!["docs/headgate.md".to_string()],
        diff_lines: 40,
        risk_override: None,
    })
    .expect("ok")
    .risk_tier;
    assert_eq!(gov, "R3");
    assert_eq!(docs, "R0");
    assert_ne!(gov, docs, "classifier output must depend on input");
}

// ---------------------------------------------------------------- e2e fixtures: executed owners

fn e2e_fixture(id: &str) -> Value {
    read_json(&repo_root().join(format!(".github/headgate/tests/golden/fixtures/{id}.json")))
}

#[test]
fn e2e_classifier_owned_risk_tier_matches_live_classifier() {
    // Only fixtures whose risk_tier is Classifier-owned are executed against the classifier.
    for id in [
        "r0-docs-auto-merge",
        "r1-r2-mirror-approve",
        "headgate-policy-r3-governance",
        "headgate-self-edit-recovery",
    ] {
        assert_eq!(owner(id, "risk_tier"), Some(FieldOwner::Classifier));
        let fx = e2e_fixture(id);
        let input = &fx["input"];
        let out = classify_risk(&ClassifyInput {
            changed_files: strs(input, "changed_files"),
            diff_lines: input["diff_lines"].as_u64().expect("diff_lines") as usize,
            risk_override: None,
        })
        .unwrap_or_else(|e| panic!("classify {id}: {e}"));
        assert_eq!(
            out.risk_tier,
            fx["expected"]["risk_tier"].as_str().unwrap(),
            "classifier-owned risk_tier mismatch for {id}"
        );
    }
}

#[test]
fn e2e_budget_owned_review_routing_matches_plan_budget() {
    for id in [
        "r0-docs-auto-merge",
        "r1-r2-mirror-approve",
        "r3-human-review-required",
        "headgate-policy-r3-governance",
    ] {
        assert_eq!(owner(id, "review_routing"), Some(FieldOwner::Budget));
        let fx = e2e_fixture(id);
        let input = &fx["input"];
        let changed = strs(input, "changed_files");
        let risk_tier = fx["expected"]["risk_tier"].as_str().unwrap().to_string();
        let has_go = changed.iter().any(|f| f.ends_with(".go"));
        let has_frontend = changed
            .iter()
            .any(|f| f.ends_with(".ts") || f.ends_with(".tsx") || f.ends_with(".jsx"));
        let plan = plan_budget(BudgetInput {
            mode: "gate".to_string(),
            risk_tier,
            review_files: changed.len(),
            skipped_files: 0,
            security_files: 0,
            diff_lines: input["diff_lines"].as_u64().expect("diff_lines") as usize,
            has_go,
            has_frontend,
            resolved_features: String::new(),
            min_complexity: String::new(),
            provider: "anthropic".to_string(),
            model_override: String::new(),
        })
        .expect("plan_budget");
        assert_eq!(
            plan.review_route,
            fx["expected"]["review_routing"].as_str().unwrap(),
            "budget-owned review_routing mismatch for {id}"
        );
    }
}

#[test]
fn malformed_reconciliation_is_invalid_via_reconcile() {
    let fx = e2e_fixture("malformed-reconciliation");
    assert_eq!(
        owner("malformed-reconciliation", "reconciliation_plan"),
        Some(FieldOwner::Reconcile)
    );
    let raw = fx["input"]["reconciliation_output"].as_str().unwrap();
    let body = format!("```json-reconciliation\n{raw}\n```");
    match extract_json_reconciliation(&body) {
        ExtractedReconciliation::Invalid(_) => {}
        ExtractedReconciliation::Missing(_) => {
            panic!("expected Invalid for malformed reconciliation, got Missing")
        }
        ExtractedReconciliation::Ok(_) => {
            panic!("expected Invalid for malformed reconciliation, got Ok")
        }
    }
}

// ---------------------------------------------------------------- evaluate_gate native + controls

fn bot(state: &str, at: &str, commit: &str, body: &str) -> Review {
    Review {
        id: None,
        html_url: None,
        state: Some(state.to_string()),
        submitted_at: Some(at.to_string()),
        commit_id: Some(commit.to_string()),
        user: Some(User {
            login: Some("headgate-code-reviewer[bot]".to_string()),
            user_type: Some("Bot".to_string()),
        }),
        body: Some(body.to_string()),
    }
}

fn human(state: &str, at: &str, commit: &str) -> Review {
    Review {
        id: None,
        html_url: None,
        state: Some(state.to_string()),
        submitted_at: Some(at.to_string()),
        commit_id: Some(commit.to_string()),
        user: Some(User {
            login: Some("octocat".to_string()),
            user_type: Some("User".to_string()),
        }),
        body: None,
    }
}

fn gate(reviews: Vec<Review>, risk: &str, human_tiers: &str, prior: bool) -> GateInput {
    GateInput {
        reviews,
        head_sha: HEAD.to_string(),
        pr_number: "42".to_string(),
        risk_tier: risk.to_string(),
        auto_approve_tiers: "null".to_string(),
        human_review_tiers: human_tiers.to_string(),
        has_prior_findings: prior,
    }
}

fn clean_body() -> String {
    format!(
        "```json-reconciliation\n{{\"pr\":42,\"head_sha\":\"{HEAD}\",\"reconciliation_failed\":false,\"entries\":[]}}\n```"
    )
}

#[test]
fn gate_human_override_is_native_human_approved_after_headgate() {
    let d = evaluate_gate(&gate(
        vec![
            bot("APPROVED", "2026-04-24T10:00:00Z", HEAD, &clean_body()),
            human("APPROVED", "2026-04-24T11:00:00Z", HEAD),
        ],
        "R3",
        "[\"R3\"]",
        false,
    ));
    assert_eq!(d.state, "success");
    assert_eq!(d.reason, "human_approved_after_headgate");
}

#[test]
fn gate_negative_human_before_headgate_is_not_override() {
    let d = evaluate_gate(&gate(
        vec![
            human("APPROVED", "2026-04-24T10:00:00Z", HEAD),
            bot("APPROVED", "2026-04-24T11:00:00Z", HEAD, &clean_body()),
        ],
        "R3",
        "[\"R3\"]",
        false,
    ));
    assert_ne!(
        d.reason, "human_approved_after_headgate",
        "human approval BEFORE headgate must not count as an override"
    );
    // R3 human tier still requires a human after headgate => not authorized.
    assert_eq!(d.reason, "r3_requires_human_review");
}

#[test]
fn gate_negative_wrong_commit_human_is_ignored() {
    let d = evaluate_gate(&gate(
        vec![
            bot("APPROVED", "2026-04-24T10:00:00Z", HEAD, &clean_body()),
            human("APPROVED", "2026-04-24T11:00:00Z", "stale-sha"),
        ],
        "R3",
        "[\"R3\"]",
        false,
    ));
    assert_ne!(d.reason, "human_approved_after_headgate");
}

#[test]
fn gate_r3_human_tier_blocks_auto_merge() {
    let d = evaluate_gate(&gate(
        vec![bot("APPROVED", "2026-04-24T10:00:00Z", HEAD, &clean_body())],
        "R3",
        "[\"R3\"]",
        false,
    ));
    assert_eq!(d.reason, "r3_requires_human_review");
    assert!(!d.auto_merge_eligible);
}

#[test]
fn gate_malformed_reconciliation_fails_closed() {
    let body = "```json-reconciliation\n{\"threads\":[\n```";
    let d = evaluate_gate(&gate(
        vec![bot("COMMENTED", "2026-04-24T10:00:00Z", HEAD, body)],
        "R0",
        "null",
        true,
    ));
    assert_eq!(d.state, "failure");
    assert_eq!(d.reason, "headgate_reconciliation_invalid");
}

// ---------------------------------------------------------------- owner registry invariants

#[test]
fn ownership_documentation_fields_are_never_executed() {
    let e2e = read_dir_json(&repo_root().join(".github/headgate/tests/golden/fixtures"));
    for (id, _) in &e2e {
        for field in FIELDS {
            let o =
                owner(id, field).unwrap_or_else(|| panic!("no owner registered for {id}.{field}"));
            if o == FieldOwner::Documentation {
                assert!(
                    !o.is_executed(),
                    "documentation field {id}.{field} must not be executed"
                );
            }
        }
    }
}

#[test]
fn ownership_table_covers_every_e2e_field() {
    let e2e = read_dir_json(&repo_root().join(".github/headgate/tests/golden/fixtures"));
    assert_eq!(e2e.len(), 10);
    for (id, _) in &e2e {
        for field in FIELDS {
            assert!(
                owner(id, field).is_some(),
                "ownership.rs is missing an entry for {id}.{field}"
            );
        }
    }
}

// ---------------------------------------------------------------- parity subsumes bash (REQ-509)

fn unique_tmp(tag: &str) -> PathBuf {
    let dir =
        std::env::temp_dir().join(format!("headgate-parity-neg-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("temp dir");
    dir
}

fn write_fixture(dir: &Path, name: &str, value: &Value) {
    std::fs::write(
        dir.join(format!("{name}.json")),
        serde_json::to_string_pretty(value).unwrap(),
    )
    .expect("write fixture");
}

/// A structurally-valid baseline fixture the registry knows (r0), used to mutate one invariant.
fn baseline() -> Value {
    e2e_fixture("r0-docs-auto-merge")
}

#[test]
fn parity_negative_corpus_rejects_each_old_bash_invariant() {
    // Each case writes a single fixture violating exactly one invariant; run_parity must reject it.
    // bad id (non-kebab)
    {
        let dir = unique_tmp("badid");
        let mut fx = baseline();
        fx["id"] = Value::String("Bad_Id".to_string());
        write_fixture(&dir, "Bad_Id", &fx);
        assert!(
            matches!(run_parity(&dir), Err(ParityError::InvalidFixture { message, .. }) if message.contains("kebab"))
        );
    }
    // missing source.event
    {
        let dir = unique_tmp("noevent");
        let mut fx = baseline();
        fx["source"].as_object_mut().unwrap().remove("event");
        write_fixture(&dir, "r0-docs-auto-merge", &fx);
        assert!(
            matches!(run_parity(&dir), Err(ParityError::InvalidFixture { message, .. }) if message.contains("source.event"))
        );
    }
    // url / pr mismatch
    {
        let dir = unique_tmp("urlmismatch");
        let mut fx = baseline();
        fx["source"]["url"] =
            Value::String("https://github.com/example-org/example-service/pull/99999".to_string());
        write_fixture(&dir, "r0-docs-auto-merge", &fx);
        assert!(
            matches!(run_parity(&dir), Err(ParityError::InvalidFixture { message, .. }) if message.contains("match the PR number"))
        );
    }
    // invalid enum value
    {
        let dir = unique_tmp("badenum");
        let mut fx = baseline();
        fx["expected"]["risk_tier"] = Value::String("R9".to_string());
        write_fixture(&dir, "r0-docs-auto-merge", &fx);
        assert!(
            matches!(run_parity(&dir), Err(ParityError::InvalidFixture { message, .. }) if message.contains("invalid value"))
        );
    }
    // missing required expected key
    {
        let dir = unique_tmp("missingkey");
        let mut fx = baseline();
        fx["expected"].as_object_mut().unwrap().remove("gate_state");
        write_fixture(&dir, "r0-docs-auto-merge", &fx);
        assert!(
            matches!(run_parity(&dir), Err(ParityError::InvalidFixture { message, .. }) if message.contains("gate_state"))
        );
    }
    // unregistered owner (valid structure, unknown id)
    {
        let dir = unique_tmp("unregistered");
        let mut fx = baseline();
        fx["id"] = Value::String("totally-new-fixture".to_string());
        fx["source"]["pr"] = Value::from(1);
        fx["source"]["url"] =
            Value::String("https://github.com/example-org/example-service/pull/1".to_string());
        write_fixture(&dir, "totally-new-fixture", &fx);
        assert!(matches!(
            run_parity(&dir),
            Err(ParityError::UnregisteredOwner { .. })
        ));
    }
}

fn copy_real_fixtures(dir: &Path) {
    let src = repo_root().join(".github/headgate/tests/golden/fixtures");
    for (id, value) in read_dir_json(&src) {
        write_fixture(dir, &id, &value);
    }
}

#[test]
fn parity_executes_and_rejects_enum_valid_semantic_drift() {
    // A risk_tier flipped to a DIFFERENT enum-valid value (R0 -> R1) must be caught by EXECUTING the
    // classifier, not just passing the enum check. This is the core PREP-05 guarantee: parity (and
    // thus run-fixtures.sh) catches behavior drift, not only shape drift.
    let dir = unique_tmp("execdrift-tier");
    copy_real_fixtures(&dir);
    let mut fx = baseline(); // r0-docs-auto-merge (classifier => R0)
    fx["expected"]["risk_tier"] = Value::String("R1".to_string()); // enum-valid, behavior-wrong
    write_fixture(&dir, "r0-docs-auto-merge", &fx);
    match run_parity(&dir) {
        Err(ParityError::ExecutedMismatch { field, .. }) => assert_eq!(field, "risk_tier"),
        other => panic!("expected ExecutedMismatch on risk_tier, got {other:?}"),
    }
}

#[test]
fn parity_executes_and_rejects_budget_lane_drift() {
    // A review_routing flipped to a different valid lane must be caught by EXECUTING plan_budget.
    let dir = unique_tmp("execdrift-lane");
    copy_real_fixtures(&dir);
    let mut fx = e2e_fixture("r1-r2-mirror-approve"); // budget => fast-review
    fx["expected"]["review_routing"] = Value::String("deep-review".to_string());
    write_fixture(&dir, "r1-r2-mirror-approve", &fx);
    match run_parity(&dir) {
        Err(ParityError::ExecutedMismatch { field, .. }) => assert_eq!(field, "review_routing"),
        other => panic!("expected ExecutedMismatch on review_routing, got {other:?}"),
    }
}

#[test]
fn parity_passes_on_unmodified_real_fixtures() {
    let dir = unique_tmp("execclean");
    copy_real_fixtures(&dir);
    run_parity(&dir).expect("unmodified real fixtures must pass executed parity");
}

#[test]
fn parity_requires_workflow_load_recovery_coverage() {
    // Copy all real fixtures EXCEPT the one carrying workflow_load_recovery => MissingCoverage.
    let dir = unique_tmp("nocoverage");
    let src = repo_root().join(".github/headgate/tests/golden/fixtures");
    for (id, value) in read_dir_json(&src) {
        if id == "headgate-self-edit-recovery" {
            continue; // the sole carrier of workflow_load_recovery
        }
        write_fixture(&dir, &id, &value);
    }
    assert!(matches!(
        run_parity(&dir),
        Err(ParityError::MissingCoverage {
            category: "workflow_load_recovery"
        })
    ));
}
