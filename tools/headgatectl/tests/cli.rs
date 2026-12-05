use std::env;
use std::fs;
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use headgatectl::budget::{plan_budget, BudgetInput};
use headgatectl::workflow_scripts::PREPARE_SCRIPT;

fn headgatectl() -> Command {
    Command::new(env!("CARGO_BIN_EXE_headgatectl"))
}

fn temp_output_path(name: &str) -> std::path::PathBuf {
    env::temp_dir().join(format!(
        "headgatectl-{name}-{}.txt",
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock should be after epoch")
            .as_nanos()
    ))
}

#[test]
fn help_lists_required_subcommands() {
    let output = headgatectl()
        .arg("--help")
        .output()
        .expect("help command should run");

    assert!(output.status.success());

    let stdout = String::from_utf8(output.stdout).expect("help should be utf8");
    for subcommand in [
        "prepare",
        "budget-plan",
        "gate",
        "preflight",
        "build-context",
        "evaluate-gate",
        "cleanup-stale-reviews",
        "reconcile",
        "check-runtime-deps",
        "parity",
    ] {
        assert!(
            stdout.contains(subcommand),
            "help output should contain {subcommand}"
        );
    }
}

#[test]
fn budget_plan_outputs_metrics_and_github_outputs() {
    let path = temp_output_path("budget-plan");

    let output = headgatectl()
        .args([
            "--github-output",
            path.to_str().expect("path should be utf8"),
            "budget-plan",
            "--mode",
            "gate",
            "--risk-tier",
            "R2",
            "--review-files",
            "3",
            "--skipped-files",
            "1",
            "--security-files",
            "0",
            "--diff-lines",
            "420",
            "--has-go",
            "--resolved-features",
            r#"{"security":"required","exhaustive_ledger":"on"}"#,
        ])
        .output()
        .expect("budget plan command should run");

    assert!(output.status.success());
    let stdout = String::from_utf8(output.stdout).expect("stdout should be utf8");
    let report: serde_json::Value =
        serde_json::from_str(&stdout).expect("budget plan should be JSON");
    assert_eq!(report["review_route"], "fast-review");
    assert_eq!(report["model"], "claude-sonnet-4-6");
    assert_eq!(report["turns"], 18);

    let contents = fs::read_to_string(&path).expect("output file should be readable");
    fs::remove_file(&path).expect("output file should be removed");

    assert!(contents.contains("budget_mode=gate\n"));
    assert!(contents.contains("review_route=fast-review\n"));
    assert!(contents.contains("complexity=fast-standard\n"));
    assert!(contents.contains("token_budget=48000\n"));
    assert!(contents.contains("estimated_cost_usd=0.22\n"));
    assert!(contents.contains("latency_budget_seconds=115\n"));
}

#[test]
fn budget_plan_min_complexity_floor_escalates_fast_lane_to_deep() {
    // Slice 2 route escalation: the same fast-standard-shaped input is forced onto the deep
    // standard route when the finding registry carries prior findings.
    let path = temp_output_path("budget-plan-escalated");

    let output = headgatectl()
        .args([
            "--github-output",
            path.to_str().expect("path should be utf8"),
            "budget-plan",
            "--mode",
            "gate",
            "--risk-tier",
            "R2",
            "--review-files",
            "3",
            "--diff-lines",
            "420",
            "--has-go",
            "--min-complexity",
            "standard",
        ])
        .output()
        .expect("budget plan command should run");

    assert!(output.status.success());
    let stdout = String::from_utf8(output.stdout).expect("stdout should be utf8");
    let report: serde_json::Value =
        serde_json::from_str(&stdout).expect("budget plan should be JSON");
    assert_eq!(report["review_route"], "standard-review");
    assert_eq!(report["complexity"], "standard");
    assert!(report["routing_reasons"]
        .as_array()
        .unwrap()
        .iter()
        .any(|r| r == "registry:prior_findings_deep"));

    let contents = fs::read_to_string(&path).expect("output file should be readable");
    fs::remove_file(&path).expect("output file should be removed");
    assert!(contents.contains("review_route=standard-review\n"));
    assert!(contents.contains("complexity=standard\n"));
}

#[test]
fn budget_plan_expands_frontend_standard_reviews() {
    let path = temp_output_path("budget-plan-frontend");

    let output = headgatectl()
        .args([
            "--github-output",
            path.to_str().expect("path should be utf8"),
            "budget-plan",
            "--mode",
            "gate",
            "--risk-tier",
            "R2",
            "--review-files",
            "3",
            "--skipped-files",
            "1",
            "--security-files",
            "0",
            "--diff-lines",
            "420",
            "--has-frontend",
            "--resolved-features",
            r#"{"security":"required","exhaustive_ledger":"on"}"#,
        ])
        .output()
        .expect("budget plan command should run");

    assert!(output.status.success());
    let stdout = String::from_utf8(output.stdout).expect("stdout should be utf8");
    let report: serde_json::Value =
        serde_json::from_str(&stdout).expect("budget plan should be JSON");
    assert_eq!(report["review_route"], "standard-review");
    assert_eq!(report["turns"], 30);

    let contents = fs::read_to_string(&path).expect("output file should be readable");
    fs::remove_file(&path).expect("output file should be removed");

    assert!(contents.contains("turns=30\n"));
    assert!(contents.contains("token_budget=80000\n"));
    assert!(contents.contains("estimated_cost_usd=0.45\n"));
    assert!(contents.contains("latency_budget_seconds=1500\n"));
}

#[test]
fn budget_plan_routes_large_frontend_gate_reviews_to_fast_lane() {
    let path = temp_output_path("budget-plan-large-frontend-fast");

    let output = headgatectl()
        .args([
            "--github-output",
            path.to_str().expect("path should be utf8"),
            "budget-plan",
            "--mode",
            "gate",
            "--risk-tier",
            "R3",
            "--review-files",
            "77",
            "--skipped-files",
            "0",
            "--security-files",
            "0",
            "--diff-lines",
            "11791",
            "--has-frontend",
            "--resolved-features",
            r#"{"security":"required","exhaustive_ledger":"on"}"#,
        ])
        .output()
        .expect("budget plan command should run");

    assert!(output.status.success());
    let stdout = String::from_utf8(output.stdout).expect("stdout should be utf8");
    let report: serde_json::Value =
        serde_json::from_str(&stdout).expect("budget plan should be JSON");
    assert_eq!(report["review_route"], "fast-review");
    assert_eq!(report["complexity"], "fast-standard");
    assert_eq!(report["model"], "claude-sonnet-4-6");
    assert_eq!(report["latency_budget_seconds"], 115);

    let contents = fs::read_to_string(&path).expect("output file should be readable");
    fs::remove_file(&path).expect("output file should be removed");

    assert!(contents.contains("review_route=fast-review\n"));
    assert!(contents.contains("complexity=fast-standard\n"));
    assert!(contents.contains("latency_budget_seconds=115\n"));
    assert!(contents.contains("review_timeout_minutes=10\n"));
    assert!(contents.contains("budget:large_frontend_fast_standard\n"));
}

#[test]
fn budget_plan_supports_gate_replay_without_model_budget() {
    let path = temp_output_path("budget-plan-gate-replay");

    let output = headgatectl()
        .args([
            "--github-output",
            path.to_str().expect("path should be utf8"),
            "budget-plan",
            "--mode",
            "gate-replay",
            "--risk-tier",
            "R2",
            "--review-files",
            "5",
            "--skipped-files",
            "0",
            "--security-files",
            "2",
            "--diff-lines",
            "657",
            "--has-go",
            "--resolved-features",
            r#"{"security":"required","exhaustive_ledger":"on"}"#,
        ])
        .output()
        .expect("budget plan command should run");

    assert!(output.status.success());
    let stdout = String::from_utf8(output.stdout).expect("stdout should be utf8");
    let report: serde_json::Value =
        serde_json::from_str(&stdout).expect("budget plan should be JSON");
    assert_eq!(report["review_route"], "gate-replay");
    assert_eq!(report["complexity"], "replay");
    assert_eq!(report["model"], "none");
    assert_eq!(report["turns"], 0);

    let contents = fs::read_to_string(&path).expect("output file should be readable");
    fs::remove_file(&path).expect("output file should be removed");

    assert!(contents.contains("budget_mode=gate-replay\n"));
    assert!(contents.contains("review_route=gate-replay\n"));
    assert!(contents.contains("token_budget=0\n"));
}

#[test]
fn budget_plan_supports_xai_grok_and_openai_compatible_providers() {
    let path = temp_output_path("budget-plan-xai");

    let output = headgatectl()
        .args([
            "--github-output",
            path.to_str().expect("path should be utf8"),
            "budget-plan",
            "--provider",
            "xai",
            "--mode",
            "gate",
            "--risk-tier",
            "R2",
            "--review-files",
            "4",
            "--diff-lines",
            "350",
            "--has-go",
        ])
        .output()
        .expect("xai budget-plan command should run");

    assert!(output.status.success());
    let stdout = String::from_utf8(output.stdout).expect("stdout should be utf8");
    let report: serde_json::Value =
        serde_json::from_str(&stdout).expect("xai budget plan should be JSON");
    assert_eq!(report["provider"], "xai");
    assert_eq!(report["model"], "grok-4.3");
    assert_eq!(report["estimated_cost_usd"], "0.08");

    let contents = fs::read_to_string(&path).expect("output file should be readable");
    fs::remove_file(&path).expect("output file should be removed");
    assert!(contents.contains("provider=xai\n"));
    assert!(contents.contains("model=grok-4.3\n"));

    let compat = headgatectl()
        .args([
            "budget-plan",
            "--provider",
            "openai-compatible",
            "--model-override",
            "qwen-2.5-coder-32b",
            "--mode",
            "gate",
            "--risk-tier",
            "R1",
            "--review-files",
            "2",
            "--diff-lines",
            "120",
        ])
        .output()
        .expect("openai-compatible budget-plan command should run");

    assert!(compat.status.success());
    let compat_json: serde_json::Value =
        serde_json::from_slice(&compat.stdout).expect("valid JSON");
    assert_eq!(compat_json["provider"], "openai-compatible");
    assert_eq!(compat_json["model"], "qwen-2.5-coder-32b");

    let invalid = headgatectl()
        .args([
            "budget-plan",
            "--provider",
            "invalid-provider",
            "--review-files",
            "1",
        ])
        .output()
        .expect("invalid provider command should run");
    assert!(!invalid.status.success());
}

#[test]
fn review_job_timeouts_leave_submission_buffer_after_budget_latency() {
    let workflow_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(".github/workflows/review.yml");
    let workflow = fs::read_to_string(workflow_path).expect("headgate workflow should be readable");
    let submission_buffer_seconds = 180;

    let trivial = plan_budget(budget_input("gate", "R1", 20, 1, 0)).expect("trivial budget");
    let standard = plan_budget(budget_input("gate", "R2", 420, 3, 0)).expect("standard budget");
    let audit_standard =
        plan_budget(budget_input("audit", "R1", 300, 3, 0)).expect("audit standard budget");
    let mut frontend_standard = budget_input("gate", "R2", 420, 3, 0);
    frontend_standard.has_go = false;
    frontend_standard.has_frontend = true;
    let frontend_standard = plan_budget(frontend_standard).expect("frontend standard budget");
    let mut large_frontend_fast = budget_input("gate", "R3", 11_791, 77, 0);
    large_frontend_fast.has_go = false;
    large_frontend_fast.has_frontend = true;
    let large_frontend_fast = plan_budget(large_frontend_fast).expect("large frontend fast budget");
    let deep = plan_budget(budget_input("gate", "R1", 1_600, 4, 0)).expect("deep budget");

    let grouped_timeout = workflow_timeout_minutes(&workflow, "headgate");
    for latency_budget_seconds in [
        trivial.latency_budget_seconds,
        standard.latency_budget_seconds,
        audit_standard.latency_budget_seconds,
        frontend_standard.latency_budget_seconds,
        large_frontend_fast.latency_budget_seconds,
        deep.latency_budget_seconds,
    ] {
        assert_timeout_covers_latency(
            grouped_timeout,
            latency_budget_seconds,
            submission_buffer_seconds,
        );
    }
}

#[test]
fn review_step_timeouts_leave_ledger_and_gate_buffer() {
    let workflow_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(".github/workflows/review.yml");
    let workflow = fs::read_to_string(workflow_path).expect("headgate workflow should be readable");

    // fast-route handles trivial + fast-standard complexities (one step,
    // one timeout). deep-route handles standard + complex complexities
    // (one step, the safety-net timeout = complex's). security stays separate.
    assert_eq!(workflow_step_timeout_minutes(&workflow, "fast-route"), 10);
    assert_eq!(workflow_step_timeout_minutes(&workflow, "deep-route"), 65);
    assert_eq!(
        workflow_step_timeout_minutes(&workflow, "security-review"),
        20
    );

    let grouped_timeout = workflow_timeout_minutes(&workflow, "headgate");
    let slowest_route = workflow_step_timeout_minutes(&workflow, "deep-route");
    let security = workflow_step_timeout_minutes(&workflow, "security-review");
    let ledger_gate_buffer_seconds = 300;

    assert_timeout_covers_latency(
        grouped_timeout,
        (slowest_route + security) * 60,
        ledger_gate_buffer_seconds,
    );
}

#[test]
fn headgate_workflow_groups_review_into_one_action_job() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .to_path_buf();
    let wrapper = fs::read_to_string(root.join(".github/workflows/headgate.yml"))
        .expect("headgate workflow should be readable");
    let reusable = fs::read_to_string(root.join(".github/workflows/review.yml"))
        .expect("review workflow should be readable");

    assert!(
        wrapper.contains("uses: ./.github/workflows/review.yml"),
        "local HeadGate workflow should delegate to the grouped reusable review"
    );
    assert!(
        workflow_job_block(&reusable, "headgate").contains("name: HeadGate"),
        "reusable review workflow should expose one HeadGate job"
    );
    for legacy_job in [
        "prepare:",
        "preflight-review:",
        "trivial-review:",
        "standard-review:",
        "deep-review:",
        "security-review:",
        "reconcile-review-threads:",
        "findings-ledger:",
        "gate:",
        "check-approval:",
        "notify-reviewers:",
    ] {
        assert!(
            !reusable.contains(&format!("  {legacy_job}")),
            "reusable workflow should not expose legacy fan-out job {legacy_job}"
        );
    }
    assert!(
        reusable.contains("ref: ${{ steps.prepare.outputs.head_sha }}"),
        "grouped workflow should still checkout the immutable head SHA from prepare"
    );
}

#[test]
fn prepare_script_forces_final_governance_paths_to_r3() {
    assert!(
        PREPARE_SCRIPT.contains(".github/*|.headgate.yml|CODEOWNERS|docs/CODEOWNERS|go.mod)"),
        "prepare script should force .github/** and .headgate.yml through R3 governance"
    );
    assert!(
        !PREPARE_SCRIPT.contains("headgate_migration_synchronize"),
        "temporary migration synchronize bypass should be removed"
    );
    assert!(
        !PREPARE_SCRIPT.contains("HEADGATE_MIGRATION_ONLY"),
        "temporary migration-only R0 classifier should be removed"
    );
    assert!(
        !PREPARE_SCRIPT.contains("does not auto-review on push"),
        "synchronize pushes should not skip HeadGate review"
    );
    assert!(
        !PREPARE_SCRIPT.contains("skip_reason=synchronize"),
        "synchronize pushes should not leave headgate/gate pending without review"
    );
}

#[test]
fn prepare_script_escalates_only_on_open_blockers_or_non_ok_registry() {
    // Slice C: re-review escalation keys on the guard's blocker predicate, not raw entry count.
    assert!(
        PREPARE_SCRIPT.contains(r#"jq -r '.counts.open_current_blockers // 0'"#),
        "escalation must read the open-blocker count with its missing-key fallback"
    );
    assert!(
        !PREPARE_SCRIPT.contains(".counts.entries"),
        "the broad any-entries trigger must be gone"
    );
    assert!(
        PREPARE_SCRIPT.contains(
            r#"if [ "$BUDGET_MODE" != "gate-replay" ] && { [ "$REGISTRY_OPEN_BLOCKERS" -gt 0 ] || [ "$REGISTRY_STATUS" != "ok" ]; }; then"#
        ),
        "full trigger line: blocker count OR non-ok status, gate-replay exempt"
    );
    assert!(
        PREPARE_SCRIPT.contains(r#"jq -r '.status // "failed"'"#),
        "unreadable/malformed snapshots must default the status to failed"
    );
    assert!(
        PREPARE_SCRIPT.contains("open_blockers=$REGISTRY_OPEN_BLOCKERS"),
        "escalation notice must name both trigger inputs"
    );
    assert!(
        PREPARE_SCRIPT.contains("--min-complexity standard"),
        "escalation must re-plan with the standard complexity floor"
    );
}

#[test]
fn prepare_script_has_fast_gate_replay_path() {
    assert!(
        PREPARE_SCRIPT.contains("ensure-valid-review.js\" --probe"),
        "prepare should probe for an existing valid current-head review before model setup"
    );
    assert!(
        PREPARE_SCRIPT.contains("[ \"$EVENT_NAME\" != \"issue_comment\" ]"),
        "explicit issue-comment review requests should not be auto-converted to gate-replay"
    );
    assert!(
        PREPARE_SCRIPT.contains(
            "HeadGate auto-selected gate-replay: existing current-head valid review ledger found"
        ),
        "prepare should explain when it automatically selects gate-replay"
    );
    assert!(
        PREPARE_SCRIPT.contains("[ \"$BUDGET_MODE\" = \"gate-replay\" ]"),
        "prepare should detect gate-replay before deterministic preflight"
    );
    assert!(
        PREPARE_SCRIPT.contains("HeadGate preflight skipped for gate-replay mode"),
        "gate-replay should skip deterministic preflight review work"
    );
    assert!(
        PREPARE_SCRIPT.contains(
            "HeadGate gate-replay selected; skipping PR context expansion and model review setup"
        ),
        "gate-replay should avoid building the large model review context"
    );
}

#[test]
fn ledger_and_reconcile_run_after_attempted_review_jobs() {
    let workflow_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(".github/workflows/review.yml");
    let workflow = fs::read_to_string(workflow_path).expect("headgate workflow should be readable");
    let block = workflow_job_block(&workflow, "headgate");

    for review_step in [
        "steps.fast-route.outcome != 'skipped'",
        "steps.deep-route.outcome != 'skipped'",
        "steps.security-review.outcome != 'skipped'",
    ] {
        assert!(
            block.contains(review_step),
            "reconcile should run after attempted model review step {review_step}"
        );
    }
    assert!(
        block.contains("steps.prepare.outputs.budget_mode == 'gate-replay'"),
        "gate-replay should run reconciliation even without a model review step"
    );
    assert!(
        block.contains("steps.preflight.outputs.has_blocking != 'true'"),
        "model review steps should wait for deterministic preflight to avoid duplicate blocking reviews"
    );
    assert!(
        block.contains("continue-on-error: true") && block.contains("id: ledger"),
        "ledger should run as a validation step even after model review errors"
    );
    assert!(
        block.contains("HeadGate gate application failed"),
        "grouped workflow should fail on gate application errors"
    );
    assert!(
        block.contains("::warning::HeadGate gate status is")
            && !block.contains("::error::HeadGate gate did not pass"),
        "grouped workflow should leave review rejection state to headgate/gate instead of failing the Actions check"
    );
}

#[test]
fn preflight_review_submits_before_model_jobs() {
    let workflow_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(".github/workflows/review.yml");
    let workflow = fs::read_to_string(workflow_path).expect("headgate workflow should be readable");
    let block = workflow_job_block(&workflow, "headgate");

    assert!(block.contains("Submit Preflight Review"));
    assert!(block.contains("id: preflight"));
    assert!(block.contains("submit-preflight-review.js"));
    assert!(
        block.contains("steps.prepare.outputs.budget_mode != 'gate-replay'"),
        "gate-replay should not submit a new preflight review or checkout the review head"
    );
    assert!(block.contains("pull-requests: write"));
    let preflight_position = block
        .find("Submit Preflight Review")
        .expect("preflight step should be present");
    let deep_route_position = block
        .find("id: deep-route")
        .expect("deep-route step should be present");
    assert!(
        preflight_position < deep_route_position,
        "preflight should run before any model review step"
    );
    assert!(
        block.contains("Checkout Review Head")
            && block.contains("ref: ${{ steps.prepare.outputs.head_sha }}"),
        "model review should switch to the prepared immutable head after preflight"
    );
    assert!(
        !block.contains("ref: ${{ needs.prepare.outputs.head_sha }}"),
        "preflight review should use workflow-branch scripts, not possibly stale PR-head scripts"
    );

    for step_id in ["fast-route", "deep-route", "security-review"] {
        assert!(
            block.contains(&format!("id: {step_id}")),
            "grouped workflow should keep {step_id} as a route step"
        );
    }
    assert!(
        block.contains("steps.prepare.outputs.security_files != '0'"),
        "security review should remain an additive pass for security-sensitive files"
    );
    assert!(
        !block.contains("steps.prepare.outputs.complexity == 'security'"),
        "security review should not depend on an unreachable complexity route"
    );
}

#[test]
fn gate_replay_skips_security_model_route() {
    let workflow_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(".github/workflows/review.yml");
    let workflow = fs::read_to_string(workflow_path).expect("headgate workflow should be readable");
    let block = workflow_job_block(&workflow, "headgate");

    for step_id in ["security-setup", "security-review"] {
        let step = workflow_step_block(&block, step_id);
        assert!(
            step.contains("steps.prepare.outputs.budget_mode != 'gate-replay'"),
            "{step_id} should not run during gate-replay"
        );
    }
}

#[test]
fn headgate_workflow_cancels_superseded_pr_runs() {
    let workflow_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(".github/workflows/headgate.yml");
    let workflow = fs::read_to_string(workflow_path).expect("headgate workflow should be readable");

    assert!(
        workflow.contains("concurrency:"),
        "headgate workflow should define concurrency"
    );
    assert!(
        workflow.contains("cancel-in-progress: true"),
        "new pushes should cancel superseded HeadGate runs for the PR"
    );
    assert!(
        workflow.contains("- gate-replay"),
        "manual HeadGate dispatch should expose the fast gate-replay mode"
    );
    assert!(
        workflow.contains("github.event_name"),
        "issue_comment runs should not cancel pull_request HeadGate runs before job-level filters apply"
    );
    assert!(
        workflow.contains("github.event.pull_request.number || github.event.issue.number"),
        "concurrency key should still group runs by PR within each event type"
    );
}

#[test]
fn review_prompt_forbids_placeholder_reviews_and_gh_pr_review() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let common_prompt = fs::read_to_string(root.join(".github/headgate/prompts/common.md"))
        .expect("common prompt should be readable");
    let agent_contract = fs::read_to_string(root.join(".github/headgate/CLAUDE.md"))
        .expect("agent contract should be readable");
    let review_protocol =
        fs::read_to_string(root.join(".github/headgate/.claude/rules/review-protocol.md"))
            .expect("review protocol should be readable");

    for source in [&common_prompt, &agent_contract, &review_protocol] {
        assert!(
            source.contains("Never submit test, dry-run, probe, placeholder, or partial reviews"),
            "review instructions should forbid placeholder review submissions"
        );
        assert!(
            source.contains("Do not use `gh pr review`"),
            "review instructions should forbid gh pr review"
        );
    }

    let workflow = fs::read_to_string(root.join(".github/workflows/review.yml"))
        .expect("review workflow should be readable");
    assert!(
        !workflow.contains("Bash(gh:*)"),
        "review jobs should not allow broad gh commands"
    );
    assert!(
        workflow.contains("Bash(gh api:*)"),
        "review jobs should allow the Pull Request Reviews API path"
    );
    assert!(
        !workflow.contains("Temporary HeadGate migration policy"),
        "review prompts should not describe the removed migration R0 policy"
    );
    assert!(
        common_prompt.contains("Final HeadGate governance policy"),
        "review prompts should describe final governance policy"
    );
    assert!(
        !workflow.contains("$(cat review_context.md)"),
        "workflow prompts should instruct models to read review_context.md explicitly"
    );
    assert!(
        workflow.contains(".github/headgate/prompts/common.md")
            && workflow.contains(".github/headgate/prompts/standard.md")
            && workflow.contains(".github/headgate/prompts/deep.md")
            && workflow.contains(".github/headgate/prompts/security.md"),
        "workflow prompts should read shared and lane-specific prompt fragments"
    );

    let workflow_path = ".github/workflows/review.yml";
    let workflow =
        fs::read_to_string(root.join(workflow_path)).expect("workflow should be readable");
    let schema_mentions = workflow.matches("\"schema_version\": 1").count();
    assert!(
        schema_mentions == 0,
        "{workflow_path} should not copy the canonical ledger schema across YAML prompts"
    );
    assert_eq!(
        common_prompt.matches("\"schema_version\": 1").count(),
        1,
        "shared prompt should define the canonical ledger schema once"
    );
    assert!(
        common_prompt.contains("Do NOT use legacy ledger field names"),
        "shared prompt should explicitly reject legacy ledger fields"
    );
    assert!(
        common_prompt.contains("node .github/headgate/scripts/submit-review.js"),
        "shared prompt should instruct model jobs to use the workspace-local review helper"
    );
    assert!(
        common_prompt.contains("--empty-findings"),
        "shared prompt should provide a no-quoting helper path for clean reviews"
    );
    assert!(
        common_prompt
            .matches("Valid suggestion combinations:")
            .count()
            == 1,
        "shared prompt should teach suggestion metadata invariants once"
    );
    assert!(
        common_prompt.contains("Never pair `state: emitted` with `non_committable_guidance`"),
        "shared prompt should prevent non-committable emitted suggestion metadata"
    );
    assert!(
        workflow.contains("PR_NUMBER: ${{ steps.prepare.outputs.pr_number }}")
            && workflow.contains("HEAD_SHA: ${{ steps.prepare.outputs.head_sha }}")
            && workflow.contains("RISK_TIER: ${{ steps.prepare.outputs.risk_tier }}"),
        "{workflow_path} should pass review identity into model jobs for the review helper"
    );
}

#[test]
fn workflow_removes_dead_prompt_builder_steps() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let workflow = fs::read_to_string(root.join(".github/workflows/review.yml"))
        .expect("review workflow should be readable");

    for dead_step in ["Build Trivial Review Prompt", "Build Fast Review Prompt"] {
        assert!(
            !workflow.contains(dead_step),
            "workflow should not keep disabled prompt builder step {dead_step}"
        );
    }
    assert!(
        !workflow.contains("if: ${{ false }}"),
        "workflow should not keep disabled prompt builder branches"
    );
}

#[test]
fn workflow_uses_rust_gate_apply_not_js_gate_evaluator() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let workflow = fs::read_to_string(root.join(".github/workflows/review.yml"))
        .expect("review workflow should be readable");
    let action = fs::read_to_string(root.join(".github/actions/headgate-review-setup/action.yml"))
        .expect("review setup action should be readable");

    assert!(
        workflow.contains("-- gate apply"),
        "workflow should use the Rust headgatectl gate apply command"
    );
    assert!(
        !workflow.contains("evaluate-gate.js") && !action.contains("evaluate-gate.js"),
        "workflow/action references should not use the deleted JS gate evaluator"
    );
    assert!(
        !root
            .join(".github/headgate/scripts/evaluate-gate.js")
            .exists(),
        "duplicate JS gate evaluator should be deleted"
    );
}

#[test]
fn payment_pattern_detects_ap_domain_files_outside_path_named_dirs() {
    let prepare = PREPARE_SCRIPT;

    // Filename keywords must cover AP-domain code that lives outside
    // payment/ billing/ payout/ etc. (e.g. internal/commands/, internal/domain/).
    for needle in [
        "funding",
        "virtual_card",
        "card_transfer",
        "chargeback",
        "refund",
        "dispute",
        "vendor_card_otp",
    ] {
        assert!(
            prepare.contains(needle),
            "PAYMENT_PATTERN should include '{needle}' to catch AP-domain code outside path-named directories"
        );
    }

    // Payment touches must promote SECURITY_COUNT so the risk classifier
    // doesn't auto-approve a small payment change at R1.
    assert!(
        prepare.contains("payment paths promoted security_files"),
        "PREPARE_SCRIPT should promote SECURITY_COUNT when PAYMENT_COUNT > 0"
    );
}

#[test]
fn risk_classifier_reclassifies_on_every_run_unless_human_override() {
    let prepare = PREPARE_SCRIPT;

    // HeadGate must NOT honor its own previous risk:R[0-3] label as an
    // override. That label is HeadGate's own output and using it as input
    // freezes the classification at whatever the first (possibly broken)
    // run produced.
    assert!(
        !prepare.contains("grep -E '^risk:R[0-3]$'"),
        "prepare must not read its own risk:R[0-3] label as an override"
    );

    // Humans pin the tier with a separate label namespace.
    assert!(
        prepare.contains("grep -E '^risk-override:R[0-3]$'")
            && prepare.contains("HeadGate risk override applied"),
        "prepare should honor explicit human risk-override:R[0-3] labels and log when applied"
    );
}

#[test]
fn prepare_prefers_repo_owned_risk_classifier_before_heuristic() {
    let prepare = PREPARE_SCRIPT;

    assert!(
        prepare.contains("$BASE_SHA:.github/risk-config.yml")
            && prepare.contains("$BASE_SHA:.github/scripts/classify-risk.mjs"),
        "prepare should read the repo classifier policy and script from the base branch"
    );
    assert!(
        prepare.contains("node \"$REPO_CLASSIFIER_SCRIPT\"")
            && prepare.contains("--changed-files /tmp/all_files.txt")
            && prepare.contains("HeadGate repo risk classifier applied"),
        "prepare should invoke the repo classifier on all changed files and apply a valid R0-R3 result"
    );
    let repo_classifier_index = prepare
        .find("HeadGate repo risk classifier applied")
        .expect("repo classifier notice should exist");
    let heuristic_index = prepare
        .find("Auto-classify based on diff size")
        .expect("fallback heuristic should still exist");
    assert!(
        repo_classifier_index < heuristic_index,
        "repo classifier should run before HeadGate's fallback size/security heuristic"
    );
}

#[test]
fn submit_contract_uses_body_file_not_heredoc() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let common = fs::read_to_string(root.join(".github/headgate/prompts/common.md"))
        .expect("common prompt should be readable");
    let workflow = fs::read_to_string(root.join(".github/workflows/review.yml"))
        .expect("review workflow should be readable");
    let submit_review = fs::read_to_string(root.join(".github/headgate/scripts/submit-review.js"))
        .expect("submit-review.js should be readable");

    // common.md is the canonical submit instruction. It must teach the
    // Write + --body-file pattern and explicitly forbid heredocs, because
    // the Bash tool sandbox blocks heredoc redirection regardless of the
    // allowlist (PR #555 investigation).
    assert!(
        common.contains("--body-file") && common.contains("/tmp/headgate-review.md"),
        "common prompt should instruct the Write + --body-file submit pattern"
    );
    assert!(
        common.contains("Do NOT use heredocs"),
        "common prompt should explicitly forbid the heredoc submit pattern"
    );
    assert!(
        !common.contains("--body-stdin <<"),
        "common prompt must not still recommend the heredoc form (--body-stdin <<)"
    );

    // submit-review.js must accept --body-file.
    assert!(
        submit_review.contains("bodyFile") && submit_review.contains("--body-file"),
        "submit-review.js should accept --body-file"
    );

    // The model needs the Write tool in allowedTools to honor the
    // Write + --body-file pattern. All three model-driven review steps
    // (standard, deep, security) need it.
    let claude_args_lines: Vec<&str> = workflow
        .lines()
        .filter(|line| line.contains("claude_args:") && line.contains("allowedTools"))
        .collect();
    assert_eq!(
        claude_args_lines.len(),
        2,
        "expected 2 claude_args lines (deep-route, security-review) but found {}",
        claude_args_lines.len()
    );
    for line in &claude_args_lines {
        assert!(
            line.contains("Read,Write,") || line.contains(",Write,"),
            "every claude_args allowedTools list should include Write so the model can use the --body-file submit pattern: {line}"
        );
    }
}

#[test]
fn deep_prompt_enforces_submit_by_turn_budget_minus_three() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let deep = fs::read_to_string(root.join(".github/headgate/prompts/deep.md"))
        .expect("deep prompt should be readable");
    let workflow = fs::read_to_string(root.join(".github/workflows/review.yml"))
        .expect("review workflow should be readable");

    // Deep prompt must spell out the budget rule explicitly. Pointing at
    // budget-management.md is not enough on its own -- the PR #555 failure
    // mode was Opus burning all 40 turns and never submitting because the
    // deep prompt had no visible deadline.
    for required in [
        "Budget Discipline",
        "Turn Budget",
        "Turn N-3",
        "submit-review.js",
    ] {
        assert!(
            deep.contains(required),
            "deep prompt should make the submit-by-N-3 rule explicit; missing '{required}'"
        );
    }

    // The workflow must surface the turn budget in the prompt metadata
    // so the model can compute N. Without N visible, "submit by N-3" has
    // no anchor.
    assert!(
        workflow.contains("**Turn Budget:**") && workflow.contains("steps.prepare.outputs.turns"),
        "deep-review prompt metadata should surface the turn budget"
    );
    assert!(
        workflow.contains(".claude/rules/budget-management.md"),
        "deep-review prompt should direct the model to read budget-management.md"
    );
}

#[test]
fn knowledge_base_loads_payment_packs_only_when_payment_paths_touched() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let action = fs::read_to_string(root.join(".github/actions/headgate-review-setup/action.yml"))
        .expect("review setup action should be readable");
    let workflow = fs::read_to_string(root.join(".github/workflows/review.yml"))
        .expect("review workflow should be readable");

    assert!(
        PREPARE_SCRIPT.contains("PAYMENT_PATTERN=")
            && PREPARE_SCRIPT.contains("payment/")
            && PREPARE_SCRIPT.contains("billing/")
            && PREPARE_SCRIPT.contains("payout/")
            && PREPARE_SCRIPT.contains("transfer/")
            && PREPARE_SCRIPT.contains("transaction/")
            && PREPARE_SCRIPT.contains("has_payment_paths="),
        "prepare script should detect payment-touching changes and emit has_payment_paths"
    );
    assert!(
        action.contains("has_payment_paths:") && action.contains("has_security_files:"),
        "review setup composite action should declare has_payment_paths and has_security_files inputs"
    );
    assert!(
        action.contains("HAS_PAYMENT_PATHS:") && action.contains("HAS_SECURITY_FILES:"),
        "review setup should pass the inputs into the install script env"
    );
    assert!(
        action.contains("copy_kb_file \"domain/payment-state-machines.md\"")
            && action.contains("copy_kb_file \"domain/financial-data.md\"")
            && action.contains("copy_kb_file \"security/payment-security.md\""),
        "payment knowledge files should be conditionally loaded via copy_kb_file"
    );
    assert!(
        !action.contains("for dir in domain security feedback; do"),
        "domain and security knowledge dirs should no longer be unconditionally copied as bulk dirs"
    );
    assert!(
        action.contains("if [ \"$HAS_PAYMENT_PATHS\" = \"true\" ] || [ \"${HAS_SECURITY_FILES:-false}\" = \"true\" ]; then"),
        "payment-pack load should gate on has_payment_paths OR has_security_files"
    );
    assert!(
        workflow.contains("has_payment_paths: ${{ steps.prepare.outputs.has_payment_paths }}")
            && workflow
                .contains("has_security_files: ${{ steps.prepare.outputs.security_files != '0' }}"),
        "workflow Setup steps should pass the new signals through to the composite action"
    );
}

#[test]
fn review_setup_installs_workspace_review_helper() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let action = fs::read_to_string(root.join(".github/actions/headgate-review-setup/action.yml"))
        .expect("review setup action should be readable");

    for script in [
        "generate-findings-ledger.js",
        "guard-review-submission.js",
        "submit-review.js",
    ] {
        assert!(
            action.contains(&format!("install_workspace_script {script}")),
            "review setup should install {script} into the workspace"
        );
    }
    assert!(
        action.contains("workspace_scripts=\".github/headgate/scripts\""),
        "review helper should be staged inside the model-visible workspace"
    );
    assert!(
        action.contains("echo \"HEADGATE_REAL_GH=$real_gh\" >> \"$GITHUB_ENV\""),
        "review setup should expose the unwrapped gh path for deterministic gate review submissions"
    );
    assert!(
        action.contains("real_gh=\"${HEADGATE_REAL_GH:-}\""),
        "review setup should preserve the original unwrapped gh across repeated setup steps"
    );
    assert!(
        action.contains("PATH=\"$path_without_guard\" command -v gh"),
        "review setup should resolve gh without its own guard directory when the env is missing"
    );
    assert!(
        action.contains("could not find a real gh binary outside the guard directory"),
        "review setup should explain missing real gh failures"
    );
    assert!(
        action.contains("resolved gh to its own guard wrapper"),
        "review setup should fail closed instead of installing a recursive gh guard"
    );
    assert!(
        action.contains("install_prompt_fragments")
            && action.contains("workspace_prompts=\".github/headgate/prompts\"")
            && action.contains(".github/headgate/prompts/\"*.md"),
        "review setup should install shared prompt fragments into the model-visible workspace"
    );
}

#[test]
fn review_context_uses_runner_local_staging_instead_of_artifact_roundtrip() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let workflow = fs::read_to_string(root.join(".github/workflows/review.yml"))
        .expect("review workflow should be readable");
    let action = fs::read_to_string(root.join(".github/actions/headgate-review-setup/action.yml"))
        .expect("review setup action should be readable");
    let prepare = PREPARE_SCRIPT;

    assert!(
        workflow.contains(
            "PREFLIGHT_FILE: ${{ runner.temp }}/headgate-context/headgate_preflight.json"
        ),
        "preflight step should read the staged JSON path directly"
    );
    assert!(
        !workflow.contains("- name: Stage Context"),
        "Stage Context step should be gone: prepare writes context files directly to HEADGATE_CONTEXT_DIR"
    );
    assert!(
        !workflow.contains("HEADGATE_CONTEXT_DIR: ${{ runner.temp }}"),
        "review workflow should not use runner context in workflow env: prepare derives the dir from RUNNER_TEMP at runtime"
    );
    let preflight_step = workflow
        .split("- name: Submit Preflight Review")
        .nth(1)
        .and_then(|tail| tail.split("- name: Checkout Review Head").next())
        .expect("submit preflight step should exist before checkout review head");
    assert!(
        !preflight_step.contains("steps.preflight.outputs"),
        "submit preflight step cannot read its own outputs in its env"
    );
    assert!(
        !workflow.contains("- name: Install Context For Preflight"),
        "preflight should not copy the full context into the workspace"
    );
    assert!(
        prepare.contains("CONTEXT_DIR=\"$RUNNER_TEMP/headgate-context\"")
            && prepare.contains("mkdir -p \"$CONTEXT_DIR\""),
        "prepare script should derive CONTEXT_DIR from RUNNER_TEMP and create it"
    );
    assert!(
        prepare.contains("export HEADGATE_CONTEXT_DIR=\"$CONTEXT_DIR\""),
        "prepare script should export HEADGATE_CONTEXT_DIR so child headgatectl invocations honor the same path"
    );
    assert!(
        prepare.contains("$CONTEXT_DIR/headgate_features.json")
            && prepare.contains("$CONTEXT_DIR/headgate_preflight.json")
            && prepare.contains("$CONTEXT_DIR/headgate_budget.json")
            && prepare.contains("$CONTEXT_DIR/review_context.md"),
        "prepare script should write the staged context files into CONTEXT_DIR"
    );
    assert!(
        action.contains("$RUNNER_TEMP/headgate-context"),
        "review setup action should consume the runner-local context directory"
    );
    assert!(
        !workflow.contains("- name: Upload Context\n")
            && !workflow.contains("Download Context For Preflight")
            && !workflow.contains("actions/download-artifact@v4")
            && !workflow.contains("name: headgate-context"),
        "review workflow should not upload/download the context artifact on the hot path"
    );
    assert!(
        !action.contains("actions/download-artifact@v4")
            && action.contains("HeadGate review context missing"),
        "review setup should fail clearly instead of downloading context artifacts"
    );
}

#[test]
fn frontend_prompt_learnings_survive_centralized_runtime() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let frontend_rules =
        fs::read_to_string(root.join(".github/headgate/.claude/rules/frontend-review.md"))
            .expect("frontend rules should be readable");
    let manifest = fs::read_to_string(root.join(".github/headgate/RULE_MANIFEST.md"))
        .expect("rule manifest should be readable");
    let common_prompt = fs::read_to_string(root.join(".github/headgate/prompts/common.md"))
        .expect("common prompt should be readable");
    let docs = fs::read_to_string(root.join("docs/architecture-and-design-decisions.md"))
        .expect("architecture and design decisions doc should be readable");

    for required in [
        "GraphQL operation",
        "testid",
        "hydration",
        "loading, error, empty, unauthorized, and navigation states",
        "false success",
        "human reviewer or QA",
    ] {
        assert!(
            frontend_rules.contains(required),
            "frontend rules should preserve frontend review learning: {required}"
        );
    }

    assert!(
        manifest.contains("deletion/refactor safety for exports/props/flags/testids"),
        "manifest should map frontend refactor-safety behavior to the surviving rule file"
    );
    assert!(
        common_prompt.contains("Before using investigation tools, submit a formal review"),
        "shared prompt should preserve submit-before-investigation sequencing"
    );
    assert!(
        docs.contains("Submit-before-investigation discipline")
            && docs.contains("Frontend safety checklist"),
        "docs should record frontend and sequencing design learnings"
    );
}

#[test]
fn budget_plan_rejects_invalid_mode_without_github_outputs() {
    let path = temp_output_path("budget-plan-invalid");

    let output = headgatectl()
        .args([
            "--github-output",
            path.to_str().expect("path should be utf8"),
            "budget-plan",
            "--mode",
            "expensive",
            "--review-files",
            "1",
        ])
        .output()
        .expect("budget plan command should run");

    assert!(!output.status.success());
    assert!(!path.exists());
}

#[test]
fn preflight_outputs_structured_findings() {
    let root = temp_repo("preflight");
    let source = root.join("internal/payment/client.go");
    fs::create_dir_all(source.parent().expect("source should have parent"))
        .expect("source parent should be created");
    fs::write(
        &source,
        r#"package payment
import "net/http"
const endpoint = "http://payments.internal"
func NewClient() *http.Client {
  return &http.Client{}
}
"#,
    )
    .expect("source should be writable");

    let output = headgatectl()
        .arg("preflight")
        .arg("--path")
        .arg(&source)
        .output()
        .expect("preflight command should run");

    fs::remove_dir_all(&root).expect("temp repo should be removed");

    assert!(output.status.success());
    let stdout = String::from_utf8(output.stdout).expect("stdout should be utf8");
    let report: serde_json::Value =
        serde_json::from_str(&stdout).expect("preflight output should be JSON");

    assert_eq!(report["status"], "completed_with_findings");
    assert!(report["findings"]
        .as_array()
        .expect("findings should be an array")
        .iter()
        .any(|finding| finding["rule_id"] == "GOSEC-HTTP-001"));
    assert!(report["findings"]
        .as_array()
        .expect("findings should be an array")
        .iter()
        .any(|finding| finding["rule_id"] == "GO-HTTP-001"));
}

#[test]
fn gate_help_lists_apply_subcommand() {
    let output = headgatectl()
        .args(["gate", "--help"])
        .output()
        .expect("gate help command should run");

    assert!(output.status.success());

    let stdout = String::from_utf8(output.stdout).expect("help should be utf8");
    assert!(stdout.contains("apply"));
}

#[test]
fn gate_apply_noops_when_repo_is_not_opted_in() {
    let output = headgatectl()
        .env("GITHUB_REPOSITORY", "owner/repo")
        .env("PR_NUMBER", "42")
        .env("HEAD_SHA", "abc123")
        .env("SHOULD_REVIEW", "true")
        .env("OPT_IN", "false")
        .args(["gate", "apply"])
        .output()
        .expect("gate apply command should run");

    assert!(output.status.success());

    let stdout = String::from_utf8(output.stdout).expect("stdout should be utf8");
    assert!(stdout.contains("repo not opted in"));
}

#[test]
#[cfg(unix)]
fn gate_apply_writes_outputs_and_sets_gate_status() {
    let output_path = temp_output_path("gate-apply-output");
    let fake_bin = temp_output_path("gate-apply-bin");
    let call_log = temp_output_path("gate-apply-gh");
    fs::create_dir_all(&fake_bin).expect("fake bin dir should be created");
    let gh = fake_bin.join("gh");
    fs::write(
        &gh,
        "#!/bin/sh\nfor arg in \"$@\"; do printf '%s\\n' \"$arg\" >> \"$GH_CALL_LOG\"; done\n",
    )
    .expect("fake gh should be writable");
    let mut permissions = fs::metadata(&gh)
        .expect("fake gh metadata should be readable")
        .permissions();
    permissions.set_mode(0o755);
    fs::set_permissions(&gh, permissions).expect("fake gh should be executable");

    let path = format!(
        "{}:{}",
        fake_bin.display(),
        env::var("PATH").expect("PATH should be set")
    );
    let output = headgatectl()
        .env("PATH", path)
        .env("GH_CALL_LOG", &call_log)
        .env("GITHUB_REPOSITORY", "owner/repo")
        .env("PR_NUMBER", "42")
        .env("HEAD_SHA", "abc123")
        .env("SHOULD_REVIEW", "true")
        .env("OPT_IN", "true")
        .env("RISK_TIER", "R1")
        .env("AUTO_APPROVE_TIERS", "null")
        .env("HUMAN_REVIEW_TIERS", "null")
        .env("REVIEWS_JSON", "[]")
        .args([
            "--github-output",
            output_path.to_str().expect("output path should be utf8"),
            "gate",
            "apply",
        ])
        .output()
        .expect("gate apply command should run");

    assert!(output.status.success());

    let contents = fs::read_to_string(&output_path).expect("output file should be readable");
    let calls = fs::read_to_string(&call_log).expect("fake gh log should be readable");
    fs::remove_file(&output_path).expect("output file should be removed");
    fs::remove_file(&call_log).expect("call log should be removed");
    fs::remove_dir_all(&fake_bin).expect("fake bin dir should be removed");

    assert!(contents.contains("state=failure\n"));
    assert!(contents.contains("description=Awaiting approval (HeadGate or human)\n"));
    assert!(contents.contains("mirror=none\n"));
    assert!(contents.contains("reason=no_current_head_headgate_review\n"));
    assert!(calls.contains("repos/owner/repo/statuses/abc123"));
    assert!(calls.contains("state=failure"));
    assert!(calls.contains("context=headgate/gate"));
}

#[test]
fn github_output_env_receives_outputs() {
    let path = temp_output_path("env");
    let root = temp_repo("runtime-env");

    let output = headgatectl()
        .env("GITHUB_OUTPUT", &path)
        .args(["check-runtime-deps", "--root"])
        .arg(&root)
        .output()
        .expect("check-runtime-deps command should run");

    assert!(output.status.success());

    let contents = fs::read_to_string(&path).expect("output file should be readable");
    fs::remove_file(&path).expect("output file should be removed");
    fs::remove_dir_all(&root).expect("temp repo should be removed");

    assert!(contents.contains("command=check-runtime-deps\n"));
    assert!(contents.contains("status=passed\n"));
    assert!(contents.contains("runtime_deps_status=passed\n"));
}

#[test]
fn check_runtime_deps_fails_for_shared_runtime_references() {
    let root = temp_repo("runtime-fail");
    fs::write(
        root.join(".github/workflows/headgate.yml"),
        "jobs:\n  review:\n    uses: example-org/shared-workflows/.github/workflows/headgate-review.yml@main\n",
    )
    .expect("headgate workflow should be writable");

    let output = headgatectl()
        .arg("check-runtime-deps")
        .arg("--root")
        .arg(&root)
        .output()
        .expect("check-runtime-deps command should run");

    fs::remove_dir_all(&root).expect("temp repo should be removed");

    assert!(!output.status.success());

    let stderr = String::from_utf8(output.stderr).expect("stderr should be utf8");
    assert!(stderr.contains("headgate-review.yml@main"));
}

#[test]
fn evaluate_gate_writes_legacy_decision_outputs() {
    let path = temp_output_path("gate");
    let reviews = r#"[{
      "state":"APPROVED",
      "submitted_at":"2026-04-24T11:00:00Z",
      "commit_id":"abc123",
      "user":{"login":"headgate-code-reviewer[bot]","type":"Bot"},
      "body":"```json-reconciliation\n{\"pr\":42,\"head_sha\":\"abc123\",\"reconciliation_failed\":false,\"entries\":[]}\n```"
    }]"#;

    let output = headgatectl()
        .env("GITHUB_REPOSITORY", "owner/repo")
        .env("PR_NUMBER", "42")
        .env("HEAD_SHA", "abc123")
        .env("RISK_TIER", "R1")
        .env("AUTO_APPROVE_TIERS", r#"["R0","R1","R2"]"#)
        .env("HUMAN_REVIEW_TIERS", r#"["R3"]"#)
        .env("REVIEWS_JSON", reviews)
        .args([
            "--github-output",
            path.to_str().expect("path should be utf8"),
        ])
        .arg("evaluate-gate")
        .output()
        .expect("evaluate-gate command should run");

    assert!(output.status.success());

    let contents = fs::read_to_string(&path).expect("output file should be readable");
    fs::remove_file(&path).expect("output file should be removed");

    assert!(contents.contains("state=success\n"));
    assert!(contents.contains("mirror=approve\n"));
    assert!(contents.contains("cleanup_stale_actions_reviews=true\n"));
    assert!(contents.contains("reason=headgate_approved_no_blockers\n"));
}

#[test]
fn build_context_appends_prior_context_from_json_inputs() {
    let path = temp_output_path("context");
    fs::write(&path, "base\n").expect("context file should be writable");

    let reviews = r#"[{
      "id":1,
      "html_url":"https://github.test/review/1",
      "state":"CHANGES_REQUESTED",
      "submitted_at":"2026-04-24T11:00:00Z",
      "commit_id":"old",
      "user":{"login":"headgate-code-reviewer[bot]","type":"Bot"},
      "body":"HeadGate finding"
    }]"#;

    let output = headgatectl()
        .env("CONTEXT_FILE", &path)
        .env("GITHUB_REPOSITORY", "owner/repo")
        .env("PR_NUMBER", "42")
        .env("HEAD_SHA", "abc123")
        .env("REVIEWS_JSON", reviews)
        .env("COMMENTS_JSON", "[]")
        .env(
            "THREADS_JSON",
            r#"{"data":{"repository":{"pullRequest":{"reviewThreads":{"nodes":[]}}}}}"#,
        )
        .arg("build-context")
        .output()
        .expect("build-context command should run");

    assert!(output.status.success());

    let contents = fs::read_to_string(&path).expect("context file should be readable");
    fs::remove_file(&path).expect("context file should be removed");

    assert!(contents.contains("### Prior HeadGate Context"));
    assert!(contents.contains(r#""has_prior_findings": true"#));
    assert!(contents.contains(r#""status": "superseded""#));
}

#[test]
fn reconcile_no_current_head_review_is_successful_noop() {
    let output = headgatectl()
        .env("GITHUB_REPOSITORY", "owner/repo")
        .env("PR_NUMBER", "42")
        .env("HEAD_SHA", "abc123")
        .env("REVIEWS_JSON", "[]")
        .arg("reconcile")
        .output()
        .expect("reconcile command should run");

    assert!(output.status.success());

    let stdout = String::from_utf8(output.stdout).expect("stdout should be utf8");
    assert!(stdout.contains("no current-head HeadGate review found"));
    assert!(stdout.contains("resolved 0 thread(s)"));
}

fn temp_repo(name: &str) -> std::path::PathBuf {
    let root = temp_output_path(name);
    fs::create_dir_all(root.join(".github/workflows")).expect("workflow dir should be created");
    fs::create_dir_all(root.join(".github/actions/headgate-auth"))
        .expect("action dir should be created");
    fs::write(
        root.join(".github/workflows/headgate.yml"),
        "jobs:\n  review:\n    uses: ./.github/workflows/headgate-review.yml\n",
    )
    .expect("headgate workflow should be writable");
    fs::write(
        root.join(".github/workflows/headgate-feedback.yml"),
        "jobs:\n  detect:\n    steps:\n      - uses: ./.github/actions/headgate-auth\n",
    )
    .expect("feedback workflow should be writable");
    root
}

fn budget_input(
    mode: &str,
    risk_tier: &str,
    diff_lines: usize,
    review_files: usize,
    security_files: usize,
) -> BudgetInput {
    BudgetInput {
        mode: mode.to_string(),
        risk_tier: risk_tier.to_string(),
        review_files,
        skipped_files: 0,
        security_files,
        diff_lines,
        has_go: true,
        has_frontend: false,
        resolved_features: r#"{"security":"required","exhaustive_ledger":"on"}"#.to_string(),
        min_complexity: String::new(),
        provider: "anthropic".to_string(),
        model_override: String::new(),
    }
}

fn workflow_timeout_minutes(workflow: &str, job: &str) -> u32 {
    let job_header = format!("  {job}:");
    let mut in_job = false;

    for line in workflow.lines() {
        if line == job_header {
            in_job = true;
            continue;
        }

        if in_job && line.starts_with("  ") && !line.starts_with("    ") {
            break;
        }

        if in_job {
            if let Some(value) = line.trim().strip_prefix("timeout-minutes:") {
                return value
                    .trim()
                    .parse()
                    .expect("timeout-minutes should be numeric");
            }
        }
    }

    panic!("timeout-minutes for job {job} should be present");
}

fn workflow_job_block(workflow: &str, job: &str) -> String {
    let job_header = format!("  {job}:");
    let mut in_job = false;
    let mut block = Vec::new();

    for line in workflow.lines() {
        if line == job_header {
            in_job = true;
            block.push(line);
            continue;
        }

        if in_job && line.starts_with("  ") && !line.starts_with("    ") {
            break;
        }

        if in_job {
            block.push(line);
        }
    }

    assert!(in_job, "job {job} should be present");
    block.join("\n")
}

fn workflow_step_timeout_minutes(workflow: &str, step_id: &str) -> u32 {
    let mut current_step = Vec::new();

    for line in workflow.lines() {
        if line.trim_start().starts_with("- name:") && !current_step.is_empty() {
            if let Some(timeout) = step_timeout_from_block(&current_step, step_id) {
                return timeout;
            }
            current_step.clear();
        }

        if !current_step.is_empty() || line.trim_start().starts_with("- name:") {
            current_step.push(line);
        }
    }

    if let Some(timeout) = step_timeout_from_block(&current_step, step_id) {
        return timeout;
    }

    panic!("timeout-minutes for step {step_id} should be present");
}

fn workflow_step_block(workflow: &str, step_id: &str) -> String {
    let mut current_step: Vec<&str> = Vec::new();

    for line in workflow.lines() {
        if line.trim_start().starts_with("- name:") && !current_step.is_empty() {
            if current_step
                .iter()
                .any(|current_line| current_line.trim() == format!("id: {step_id}"))
            {
                return current_step.join("\n");
            }
            current_step.clear();
        }

        if !current_step.is_empty() || line.trim_start().starts_with("- name:") {
            current_step.push(line);
        }
    }

    if current_step
        .iter()
        .any(|current_line| current_line.trim() == format!("id: {step_id}"))
    {
        return current_step.join("\n");
    }

    panic!("step {step_id} should be present");
}

fn step_timeout_from_block(block: &[&str], step_id: &str) -> Option<u32> {
    if !block
        .iter()
        .any(|line| line.trim() == format!("id: {step_id}"))
    {
        return None;
    }

    for line in block {
        if let Some(value) = line.trim().strip_prefix("timeout-minutes:") {
            return Some(
                value
                    .trim()
                    .parse()
                    .expect("timeout-minutes should be numeric"),
            );
        }
    }

    panic!("timeout-minutes for step {step_id} should be present");
}

fn assert_timeout_covers_latency(
    timeout_minutes: u32,
    latency_budget_seconds: u32,
    submission_buffer_seconds: u32,
) {
    assert!(
        timeout_minutes * 60 >= latency_budget_seconds + submission_buffer_seconds,
        "timeout {timeout_minutes}m should cover latency budget {latency_budget_seconds}s plus {submission_buffer_seconds}s submission buffer"
    );
}

// --- Slice 3: risk routing (item 7) ---

/// Extract the DEFAULT `SEC_PATTERN="..."` assignment (the first one — not the
/// repo-append merge line) from PREPARE_SCRIPT.
fn extract_default_sec_pattern() -> String {
    let marker = "SEC_PATTERN=\"";
    let start = PREPARE_SCRIPT
        .find(marker)
        .expect("SEC_PATTERN assignment should be present")
        + marker.len();
    let rest = &PREPARE_SCRIPT[start..];
    let end = rest
        .find('"')
        .expect("SEC_PATTERN should have a closing quote");
    rest[..end].to_string()
}

/// Run the system `grep -E PATTERN` against a single path on stdin and classify
/// the exit code. A grep error (exit 2 = invalid ERE) would, in production, be
/// masked by `... || SECURITY_COUNT=0` and fail OPEN, so we panic on it here.
fn sec_pattern_matches(pattern: &str, path: &str) -> bool {
    use std::io::Write;
    use std::process::Stdio;

    let mut child = Command::new("grep")
        .args(["-E", pattern])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("grep should be available");
    child
        .stdin
        .take()
        .expect("grep stdin")
        .write_all(format!("{path}\n").as_bytes())
        .expect("write path to grep");
    match child.wait().expect("grep should run").code() {
        Some(0) => true,
        Some(1) => false,
        other => panic!(
            "grep errored (exit {other:?}) — default SEC_PATTERN is not a valid ERE (fail-open risk)"
        ),
    }
}

#[test]
fn sec_pattern_detects_filename_security_signals_without_overmatching() {
    let pattern = extract_default_sec_pattern();

    let positives = [
        "internal/session/token.go",
        "internal/auth/permissions.go",
        "pkg/jwt/jwt.go",
        "oauth_handler.go",
        "credentials.go",
        "rbac.go",
        "keys.go",
        "vault.go",
        "kms_client.go",
        "authz.go",
        "internal/transport/tls.go",
        "pkg/http/tls_config.go",
        "config/api-key.yml",
        "secrets/private-key.pem",
        "private_key.go",
        "x509.go",
        // preserved path-segment matches
        "auth/foo.go",
        "payment/bill.go",
        "crypto/keystore.go",
    ];
    let negatives = [
        "README.md",
        "internal/concert/concert.go",
        "pkg/util/strings.go",
        "frontend/TokenBadge.tsx",
        "pkg/tokenizer/tokenizer.go",
        "internal/sessionize/sessionize.go",
        "certification/report.go",
        "author/author.go",
        "pkg/tools/tools.go",
        "internal/utils/utils.go",
    ];

    for path in positives {
        assert!(
            sec_pattern_matches(&pattern, path),
            "SEC_PATTERN should flag security-relevant file: {path}"
        );
    }
    for path in negatives {
        assert!(
            !sec_pattern_matches(&pattern, path),
            "SEC_PATTERN should NOT over-match benign file: {path}"
        );
    }
}

#[test]
fn prepare_script_has_explicit_security_floor() {
    assert!(
        PREPARE_SCRIPT.contains("elif [ \"$SECURITY_COUNT\" -gt 0 ]; then"),
        "auto-classify should carry an explicit security-floor branch (any security>0 => >=R2)"
    );
    assert!(
        PREPARE_SCRIPT.contains("Explicit security floor: security-touching code is never R0/R1."),
        "security floor branch should be documented"
    );
}

#[test]
fn prepare_script_preserves_payment_to_security_promotion() {
    assert!(
        PREPARE_SCRIPT.contains("SECURITY_COUNT=\"$PAYMENT_COUNT\""),
        "payment paths should still be promoted to security_files (no regression)"
    );
}

#[test]
fn prepare_script_emits_dedup_defaults_before_decision() {
    let security_files_emission = PREPARE_SCRIPT
        .find("echo \"security_files=$SECURITY_COUNT\" >> \"$GITHUB_OUTPUT\"")
        .expect("final security_files emission should be present");
    let budget_controller = PREPARE_SCRIPT
        .find("# ------ Budget controller ------")
        .expect("budget controller anchor should be present");

    for default in [
        "echo \"security_pass_dedup=run\"",
        "echo \"security_dedup_reason=none\"",
        "echo \"security_diff_hash=\"",
        "echo \"security_content_gate=not_evaluated\"",
    ] {
        let index = PREPARE_SCRIPT
            .find(default)
            .unwrap_or_else(|| panic!("dedup default should be emitted: {default}"));
        assert!(
            index > security_files_emission && index < budget_controller,
            "dedup default {default} should sit between the final security_files emission and the budget controller"
        );
    }
}

#[test]
fn prepare_script_has_audit_and_promoted_bypasses() {
    assert!(
        PREPARE_SCRIPT.contains("SEC_FILENAME_COUNT=\"$SECURITY_COUNT\""),
        "raw filename count should be captured before promotions can clobber SECURITY_COUNT"
    );
    assert!(
        PREPARE_SCRIPT.contains("SPD_REASON=\"audit_mode\""),
        "audit mode should bypass dedup and content-gating"
    );
    assert!(
        PREPARE_SCRIPT.contains("SPD_REASON=\"promoted_trigger\""),
        "promoted triggers should bypass dedup and content-gating"
    );
}

#[test]
fn prepare_script_pins_diff_command() {
    for fragment in [
        "-c core.quotePath=false",
        "-c diff.algorithm=myers",
        "-c diff.mnemonicPrefix=false",
        "-c diff.noprefix=false",
        "diff --no-color --no-ext-diff --full-index --unified=3",
        "\"$BASE_SHA\"..\"$HEAD_SHA\" -- \"${SPD_PATHS[@]}\"",
        "headgate-security-pass:v1",
    ] {
        assert!(
            PREPARE_SCRIPT.contains(fragment),
            "hash preimage diff command should pin fragment: {fragment}"
        );
    }
}

#[test]
fn prepare_script_hash_charset_and_marker_validation() {
    assert!(
        PREPARE_SCRIPT.contains("^[0-9a-f]{64}$"),
        "hash values should be validated against the 64-hex charset"
    );
    assert!(
        PREPARE_SCRIPT.contains("user.type == \"Bot\""),
        "marker lookup should require a Bot-typed author"
    );
    assert!(
        PREPARE_SCRIPT.contains("headgate-security-pass-registry:v1"),
        "marker lookup should target the v1 registry block"
    );
    assert!(
        PREPARE_SCRIPT.contains("timeout 30 gh api"),
        "marker lookup should be time-capped at 30 seconds"
    );
}

#[test]
fn security_steps_gate_on_dedup_and_keep_existing_clauses() {
    let workflow_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(".github/workflows/review.yml");
    let workflow = fs::read_to_string(workflow_path).expect("headgate workflow should be readable");
    let block = workflow_job_block(&workflow, "headgate");

    for step_id in ["security-setup", "security-review"] {
        let step = workflow_step_block(&block, step_id);
        assert!(
            step.contains("steps.prepare.outputs.security_pass_dedup != 'skip'"),
            "{step_id} should skip when the dedup decision is skip"
        );
        assert!(
            step.contains("steps.prepare.outputs.security_files != '0'"),
            "{step_id} should keep the existing security_files clause"
        );
        assert!(
            step.contains("steps.prepare.outputs.budget_mode != 'gate-replay'"),
            "{step_id} should keep the existing gate-replay clause"
        );
    }
}

#[test]
fn workflow_has_precount_before_security_review_and_record_after() {
    let workflow_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(".github/workflows/review.yml");
    let workflow = fs::read_to_string(workflow_path).expect("headgate workflow should be readable");
    let block = workflow_job_block(&workflow, "headgate");

    let precount_index = block
        .find("id: security-precount")
        .expect("security-precount step should be present");
    let review_index = block
        .find("id: security-review")
        .expect("security-review step should be present");
    assert!(
        precount_index < review_index,
        "security-precount should run before security-review"
    );

    let record_step = workflow_step_block(&block, "record-security-pass");
    assert!(
        record_step.contains("steps.security-review.outcome == 'success'"),
        "record-security-pass should be gated on a successful security review"
    );
}

#[test]
fn security_outcome_expression_has_both_dedup_literals() {
    let workflow_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(".github/workflows/review.yml");
    let workflow = fs::read_to_string(workflow_path).expect("headgate workflow should be readable");
    let line = workflow
        .lines()
        .find(|line| line.trim_start().starts_with("security_outcome:"))
        .expect("security_outcome job output should be present");
    assert!(
        line.contains("'dedup_skipped'"),
        "security_outcome should surface the dedup_skipped literal"
    );
    assert!(
        line.contains("'content_gated'"),
        "security_outcome should surface the content_gated literal"
    );
}

#[test]
fn prepare_script_content_gate_event_fidelity() {
    assert!(
        PREPARE_SCRIPT.contains("[ \"$EVENT_NAME\" != \"pull_request\" ]"),
        "content-gate should only trust preflight contents on pull_request events"
    );
}

#[test]
fn prepare_script_content_gate_status_guard() {
    assert!(
        PREPARE_SCRIPT.contains("[ \"$SPD_PF_STATUS\" != \"passed\" ]"),
        "content-gate should reject reports whose status is not passed"
    );
    assert!(
        PREPARE_SCRIPT.contains("[ \"$SPD_PF_STATUS\" != \"completed_with_findings\" ]"),
        "content-gate should accept completed_with_findings as a complete analysis"
    );
    assert!(
        PREPARE_SCRIPT.contains("(.covered_paths | type) == \"array\""),
        "content-gate should require an array-typed covered_paths field (missing or non-array = stale/corrupt runtime)"
    );
}

#[test]
fn prepare_script_content_gate_subset_check() {
    assert!(
        PREPARE_SCRIPT.contains("select(. as $p | ($cov | index($p)) | not)"),
        "content-gate should require every trigger file inside covered_paths"
    );
}

#[test]
fn prepare_script_content_gate_any_severity_finding() {
    assert!(
        PREPARE_SCRIPT.contains("test(\"^(SEC|GOSEC)-\")"),
        "content-gate should veto suppression on any-severity SEC-/GOSEC- findings"
    );
}

#[test]
fn prepare_script_content_gate_suppress_skips_lookup() {
    let suppress_index = PREPARE_SCRIPT
        .find("SPD_REASON=\"content_gated\"")
        .expect("suppress branch should set the content_gated reason");
    let lookup_index = PREPARE_SCRIPT
        .find("timeout 30 gh api")
        .expect("marker lookup should be present");
    assert!(
        suppress_index < lookup_index,
        "content-gate suppression should short-circuit before the marker lookup"
    );
}
