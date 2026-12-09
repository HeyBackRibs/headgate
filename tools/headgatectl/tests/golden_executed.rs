use std::path::{Path, PathBuf};

use headgatectl::budget::{plan_budget, BudgetInput};
use headgatectl::classify::{classify_risk, ClassifyInput};
use headgatectl::evaluate_gate::{evaluate_gate, GateInput, Review, User};
use headgatectl::ownership::{owner, FieldOwner, FIELDS};
use headgatectl::parity::{run_parity, ParityError};
use headgatectl::reconcile::{extract_json_reconciliation, ExtractedReconciliation};
use serde_json::Value;

const HEAD: &str = "head-sha-abc";
fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}
fn read_json(p: &Path) -> Value {
    serde_json::from_str(&std::fs::read_to_string(p).unwrap()).unwrap()
}
fn read_dir_json(dir: &Path) -> Vec<(String, Value)> {
    let mut out: Vec<(String, Value)> = std::fs::read_dir(dir)
        .unwrap()
        .filter_map(|e| {
            let p = e.ok()?.path();
            (p.extension().and_then(|s| s.to_str()) == Some("json"))
                .then(|| (p.file_stem().unwrap().to_string_lossy().into(), read_json(&p)))
        })
        .collect();
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}
fn strs(v: &Value, k: &str) -> Vec<String> {
    v.get(k)
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect())
        .unwrap_or_default()
}
fn e2e(id: &str) -> Value {
    read_json(&repo_root().join(format!(".github/headgate/tests/golden/fixtures/{id}.json")))
}

#[test]
fn classifier_golden_set_executes_live_classifier() {
    let fixtures: Vec<_> = read_dir_json(&repo_root().join(".github/headgate/tests/golden/classifier"))
        .into_iter()
        .filter(|(id, _)| id != "README")
        .collect();
    assert!(fixtures.len() >= 10);
    let mut branches = std::collections::BTreeSet::new();
    for (id, fx) in &fixtures {
        let out = classify_risk(&ClassifyInput {
            changed_files: strs(fx, "changed_files"),
            diff_lines: fx["diff_lines"].as_u64().unwrap() as usize,
            risk_override: fx.get("risk_override").and_then(Value::as_str).map(str::to_string),
        })
        .unwrap();
        assert_eq!(out.risk_tier, fx["expected_risk_tier"].as_str().unwrap(), "tier mismatch {id}");
        if let Some(sec) = fx.get("expected_security_count").and_then(Value::as_u64) {
            assert_eq!(out.security_count as u64, sec, "sec mismatch {id}");
        }
        branches.insert(fx["covers_branch"].as_str().unwrap().to_string());
    }
    for b in [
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
        assert!(branches.contains(b), "uncovered branch: {b}");
    }
}

#[test]
fn classifier_negative_control_input_change_flips_tier() {
    assert_eq!(
        classify_risk(&ClassifyInput {
            changed_files: vec![".github/workflows/headgate.yml".into()],
            diff_lines: 40,
            risk_override: None
        })
        .unwrap()
        .risk_tier,
        "R3"
    );
    assert_eq!(
        classify_risk(&ClassifyInput {
            changed_files: vec!["docs/headgate.md".into()],
            diff_lines: 40,
            risk_override: None
        })
        .unwrap()
        .risk_tier,
        "R0"
    );
}

#[test]
fn e2e_classifier_budget_and_reconcile_owners_match() {
    for id in
        ["r0-docs-auto-merge", "r1-r2-mirror-approve", "headgate-policy-r3-governance", "headgate-self-edit-recovery"]
    {
        assert_eq!(owner(id, "risk_tier"), Some(FieldOwner::Classifier));
        let fx = e2e(id);
        assert_eq!(
            classify_risk(&ClassifyInput {
                changed_files: strs(&fx["input"], "changed_files"),
                diff_lines: fx["input"]["diff_lines"].as_u64().unwrap() as usize,
                risk_override: None
            })
            .unwrap()
            .risk_tier,
            fx["expected"]["risk_tier"].as_str().unwrap()
        );
    }
    for id in
        ["r0-docs-auto-merge", "r1-r2-mirror-approve", "r3-human-review-required", "headgate-policy-r3-governance"]
    {
        assert_eq!(owner(id, "review_routing"), Some(FieldOwner::Budget));
        let fx = e2e(id);
        let files = strs(&fx["input"], "changed_files");
        let plan = plan_budget(BudgetInput {
            mode: "gate".into(),
            risk_tier: fx["expected"]["risk_tier"].as_str().unwrap().into(),
            review_files: files.len(),
            skipped_files: 0,
            security_files: 0,
            diff_lines: fx["input"]["diff_lines"].as_u64().unwrap() as usize,
            has_go: files.iter().any(|f| f.ends_with(".go")),
            has_frontend: files.iter().any(|f| f.ends_with(".ts") || f.ends_with(".tsx") || f.ends_with(".jsx")),
            resolved_features: String::new(),
            min_complexity: String::new(),
            provider: "anthropic".into(),
            model_override: String::new(),
        })
        .unwrap();
        assert_eq!(plan.review_route, fx["expected"]["review_routing"].as_str().unwrap());
    }
    let raw = e2e("malformed-reconciliation")["input"]["reconciliation_output"].as_str().unwrap().to_string();
    assert!(matches!(
        extract_json_reconciliation(&format!("```json-reconciliation\n{raw}\n```")),
        ExtractedReconciliation::Invalid(_)
    ));
}

#[test]
fn evaluate_gate_human_override_negative_controls_and_fail_closed() {
    let rev = |login: &str, ut: &str, st: &str, at: &str, commit: &str, body: Option<&str>| Review {
        id: None,
        html_url: None,
        state: Some(st.into()),
        submitted_at: Some(at.into()),
        commit_id: Some(commit.into()),
        user: Some(User { login: Some(login.into()), user_type: Some(ut.into()) }),
        body: body.map(str::to_string),
    };
    let gi = |reviews, risk_tier: &str, human_review_tiers: &str, has_prior_findings| GateInput {
        reviews,
        head_sha: HEAD.into(),
        pr_number: "42".into(),
        risk_tier: risk_tier.into(),
        auto_approve_tiers: "null".into(),
        human_review_tiers: human_review_tiers.into(),
        has_prior_findings,
    };
    let clean = format!("```json-reconciliation\n{{\"pr\":42,\"head_sha\":\"{HEAD}\",\"reconciliation_failed\":false,\"entries\":[]}}\n```");
    let bot_ok = rev("headgate-code-reviewer[bot]", "Bot", "APPROVED", "2026-04-24T10:00:00Z", HEAD, Some(&clean));
    let human_ok = rev("octocat", "User", "APPROVED", "2026-04-24T11:00:00Z", HEAD, None);
    assert_eq!(
        evaluate_gate(&gi(vec![bot_ok.clone(), human_ok], "R3", "[\"R3\"]", false)).reason,
        "human_approved_after_headgate"
    );
    assert_eq!(
        evaluate_gate(&gi(
            vec![rev("octocat", "User", "APPROVED", "2026-04-24T09:00:00Z", HEAD, None), bot_ok.clone()],
            "R3",
            "[\"R3\"]",
            false
        ))
        .reason,
        "r3_requires_human_review"
    );
    assert_ne!(
        evaluate_gate(&gi(
            vec![bot_ok.clone(), rev("octocat", "User", "APPROVED", "2026-04-24T11:00:00Z", "stale", None)],
            "R3",
            "[\"R3\"]",
            false
        ))
        .reason,
        "human_approved_after_headgate"
    );
    assert!(!evaluate_gate(&gi(vec![bot_ok], "R3", "[\"R3\"]", false)).auto_merge_eligible);
    assert_eq!(
        evaluate_gate(&gi(
            vec![rev(
                "headgate-code-reviewer[bot]",
                "Bot",
                "COMMENTED",
                "2026-04-24T10:00:00Z",
                HEAD,
                Some("```json-reconciliation\n{\"threads\":[\n```")
            )],
            "R0",
            "null",
            true
        ))
        .reason,
        "headgate_reconciliation_invalid"
    );
}

#[test]
fn ownership_and_parity_negative_controls() {
    let real = read_dir_json(&repo_root().join(".github/headgate/tests/golden/fixtures"));
    assert_eq!(real.len(), 10);
    for (id, _) in &real {
        for field in FIELDS {
            let o = owner(id, field).unwrap();
            if o == FieldOwner::Documentation {
                assert!(!o.is_executed());
            }
        }
    }
    let with_tmp = |tag: &str, populate: &dyn Fn(&Path)| {
        let d = std::env::temp_dir().join(format!("hg-pneg-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        populate(&d);
        let res = run_parity(&d);
        let _ = std::fs::remove_dir_all(&d);
        res
    };
    let wr = |dir: &Path, name: &str, v: &Value| {
        std::fs::write(dir.join(format!("{name}.json")), serde_json::to_string_pretty(v).unwrap()).unwrap()
    };
    let base = e2e("r0-docs-auto-merge");

    for (tag, mutate) in [
        ("badid", Box::new(|f: &mut Value| f["id"] = Value::String("Bad_Id".into())) as Box<dyn FnOnce(&mut Value)>),
        (
            "noevent",
            Box::new(|f: &mut Value| {
                f["source"].as_object_mut().unwrap().remove("event");
            }),
        ),
        (
            "url",
            Box::new(|f: &mut Value| f["source"]["url"] = Value::String("https://github.com/o/r/pull/99999".into())),
        ),
        ("enum", Box::new(|f: &mut Value| f["expected"]["risk_tier"] = Value::String("R9".into()))),
        (
            "key",
            Box::new(|f: &mut Value| {
                f["expected"].as_object_mut().unwrap().remove("gate_state");
            }),
        ),
    ] {
        let mut fx = base.clone();
        mutate(&mut fx);
        assert!(matches!(with_tmp(tag, &|d| wr(d, "fx", &fx)), Err(ParityError::InvalidFixture { .. })));
    }
    let mut unreg = base.clone();
    (unreg["id"], unreg["source"]["pr"], unreg["source"]["url"]) = (
        Value::String("new-unregistered".into()),
        Value::from(1),
        Value::String("https://github.com/o/r/pull/1".into()),
    );
    assert!(matches!(with_tmp("unreg", &|d| wr(d, "fx", &unreg)), Err(ParityError::UnregisteredOwner { .. })));

    let copy_all = |d: &Path, skip: Option<&str>, edit: Option<(&str, Value)>| {
        for (id, v) in &real {
            if skip != Some(id.as_str()) {
                wr(d, id, v);
            }
        }
        if let Some((id, v)) = edit {
            wr(d, id, &v);
        }
    };
    let mut f2 = base.clone();
    f2["expected"]["risk_tier"] = Value::String("R1".into());
    assert!(
        matches!(with_tmp("drift-tier", &|d| copy_all(d, None, Some(("r0-docs-auto-merge", f2.clone())))), Err(ParityError::ExecutedMismatch { field, .. }) if field == "risk_tier")
    );
    let mut f3 = e2e("r1-r2-mirror-approve");
    f3["expected"]["review_routing"] = Value::String("deep-review".into());
    assert!(
        matches!(with_tmp("drift-lane", &|d| copy_all(d, None, Some(("r1-r2-mirror-approve", f3.clone())))), Err(ParityError::ExecutedMismatch { field, .. }) if field == "review_routing")
    );
    assert!(matches!(
        with_tmp("nocov", &|d| copy_all(d, Some("headgate-self-edit-recovery"), None)),
        Err(ParityError::MissingCoverage { category: "workflow_load_recovery" })
    ));
    assert_eq!(run_parity(&repo_root().join(".github/headgate/tests/golden/fixtures")).unwrap().status, "passed");
}
