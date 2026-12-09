use crate::cleanup_stale_reviews::{input_from_env as cleanup_input_from_env, run_cleanup};
use crate::evaluate_gate::{
    evaluate_gate, fetch_reviews, input_from_env as gate_input_from_env, tier_in_array, GateDecision, Review,
};
use crate::github_output::{append_outputs, resolve_output_path};
use crate::util::{req_env, BOT_LOGIN};
use serde_json::json;
use std::collections::HashMap;
use std::env;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};

pub fn run_gate_apply(github_output: Option<PathBuf>) -> Result<(), String> {
    let input = GateApplyInput::from_env()?;
    let output_path = resolve_output_path(github_output);
    if input.opt_in != "true" {
        println!("::notice::HeadGate gate: repo not opted in; skipping");
        return Ok(());
    }
    if input.should_review == "false" {
        return set_status(&input.repo, &input.head_sha, "success", "No reviewable changes");
    }
    let d = evaluate_gate(&gate_input_from_env()?);
    if let Some(w) = &d.warning {
        println!("::warning::HeadGate gate: {w}");
    }
    println!(
        "::notice::HeadGate gate decision: reason={} state={} headgate={} blockers={}",
        d.reason, d.state, d.headgate_state, d.active_blockers
    );

    if should_suppress_downgrade(&input, &d) {
        let suppressed = vec![
            ("state".into(), "success".into()),
            ("reason".into(), "suppressed_stale_downgrade".into()),
            ("gate_suppressed".into(), "true".into()),
            ("mirror".into(), "none".into()),
            ("cleanup_stale_actions_reviews".into(), "false".into()),
            ("auto_merge_eligible".into(), "false".into()),
        ];
        if let Some(p) = output_path {
            append_outputs(p, &suppressed).map_err(|e| e.to_string())?;
        }
        return Ok(());
    }
    let mut outs = d.outputs();
    if !outs.iter().any(|(k, _)| k == "cleanup_stale_actions_reviews") {
        outs.push(("cleanup_stale_actions_reviews".into(), "false".into()));
    }
    if let Some(p) = output_path {
        append_outputs(p, &outs).map_err(|e| e.to_string())?;
    }
    if matches!(d.mirror, "approve" | "request_changes") {
        let (ev, body) = if d.mirror == "approve" {
            ("APPROVE", "HeadGate approved this PR.")
        } else {
            ("REQUEST_CHANGES", "HeadGate requested changes.")
        };
        if let Err(e) = submit_actions_review(&input.repo, &input.pr_number, &input.head_sha, ev, body) {
            println!("::warning::Failed to mirror {ev}: {e}");
        }
    }
    if d.cleanup_stale_actions_reviews == Some(true) {
        let res = run_cleanup(&cleanup_input_from_env()?)?;
        let joined = if res.dismissed.is_empty() {
            "none".into()
        } else {
            res.dismissed.iter().map(u64::to_string).collect::<Vec<_>>().join(", ")
        };
        println!("::notice::Dismissed stale github-actions reviews: {joined}");
    }
    set_status(&input.repo, &input.head_sha, d.state, d.description)?;
    if input.auto_merge_enabled == "true"
        && d.auto_merge_eligible
        && tier_in_array(&input.risk_tier, &input.auto_merge_tiers)
    {
        maybe_enable_auto_merge(&input)?;
    }
    Ok(())
}

fn should_suppress_downgrade(input: &GateApplyInput, d: &GateDecision) -> bool {
    if d.state != "failure" {
        return false;
    }
    let Ok(reviews) = fetch_reviews(&input.repo, &input.pr_number) else { return false };
    let human_blocked = current_head_human_blocks(&reviews, &input.head_sha) > 0;
    let Ok(mut fresh) = gate_input_from_env() else { return false };
    fresh.reviews = reviews;
    let fresh_d = evaluate_gate(&fresh);
    // Authoritative status read LAST, right before suppression decision.
    let current = read_gate_status(&input.repo, &input.head_sha);
    reconcile_gate_write("failure", current.as_deref(), Some((fresh_d.state, fresh_d.reason)), human_blocked)
}
fn reconcile_gate_write(
    initial: &str,
    current: Option<&str>,
    refetched: Option<(&str, &str)>,
    human_blocked: bool,
) -> bool {
    initial == "failure"
        && current == Some("success")
        && refetched == Some(("success", "human_approved_after_headgate"))
        && !human_blocked
}
fn read_gate_status(repo: &str, head_sha: &str) -> Option<String> {
    let out = Command::new("gh")
        .args([
            "api",
            &format!("repos/{repo}/commits/{head_sha}/status"),
            "--jq",
            ".statuses[] | select(.context==\"headgate/gate\") | .state",
        ])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let lines: Vec<&str> =
        std::str::from_utf8(&out.stdout).ok()?.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    (lines.len() == 1).then(|| lines[0].into())
}
fn submit_actions_review(repo: &str, pr: &str, sha: &str, event: &str, body: &str) -> Result<(), String> {
    let payload = json!({ "commit_id": sha, "event": event, "body": body }).to_string();
    let gh = gh_review_binary_from_env(env::var("HEADGATE_REAL_GH").ok());
    let mut ch = Command::new(&gh)
        .args(["api", &format!("repos/{repo}/pulls/{pr}/reviews"), "--method", "POST", "--input", "-", "--silent"])
        .stdin(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("failed to execute gh api reviews: {e}"))?;
    ch.stdin.as_mut().unwrap().write_all(payload.as_bytes()).map_err(|e| e.to_string())?;
    let out = ch.wait_with_output().map_err(|e| format!("gh api reviews failed: {e}"))?;
    if out.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).into())
    }
}
fn gh_review_binary_from_env(v: Option<String>) -> String {
    v.map(|s| s.trim().into()).filter(|s: &String| !s.is_empty()).unwrap_or_else(|| "gh".into())
}
fn set_status(repo: &str, sha: &str, state: &str, desc: &str) -> Result<(), String> {
    let out = Command::new("gh")
        .args([
            "api",
            &format!("repos/{repo}/statuses/{sha}"),
            "-f",
            &format!("state={state}"),
            "-f",
            "context=headgate/gate",
            "-f",
            &format!("description={desc}"),
            "--silent",
        ])
        .output()
        .map_err(|e| format!("gh api statuses failed: {e}"))?;
    if out.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).into())
    }
}
fn maybe_enable_auto_merge(input: &GateApplyInput) -> Result<(), String> {
    let reviews = fetch_reviews(&input.repo, &input.pr_number)?;
    let approved = reviews
        .iter()
        .filter(|r| {
            r.commit_id.as_deref() == Some(input.head_sha.as_str())
                && r.state.as_deref() == Some("APPROVED")
                && r.user.as_ref().and_then(|u| u.login.as_deref()) == Some(BOT_LOGIN)
        })
        .count();
    if approved == 0 || current_head_human_blocks(&reviews, &input.head_sha) > 0 {
        return Ok(());
    }
    let mut cmd = Command::new("gh");
    cmd.args([
        "pr",
        "merge",
        &input.pr_number,
        "--repo",
        &input.repo,
        &format!("--{}", input.auto_merge_strategy),
        "--auto",
        "--match-head-commit",
        &input.head_sha,
    ]);
    if let Ok(tok) = env::var("APP_TOKEN") {
        cmd.env("GH_TOKEN", tok);
    }
    let out = cmd.output().map_err(|e| e.to_string())?;
    if !out.status.success() {
        println!("::warning::HeadGate auto-merge failed for PR #{}.", input.pr_number);
    }
    Ok(())
}
fn current_head_human_blocks(reviews: &[Review], head_sha: &str) -> usize {
    let mut latest = HashMap::new();
    for (i, r) in reviews.iter().enumerate() {
        if r.commit_id.as_deref() == Some(head_sha)
            && r.user.as_ref().and_then(|u| u.user_type.as_deref()) != Some("Bot")
        {
            latest.insert(
                r.user.as_ref().and_then(|u| u.login.clone()).unwrap_or_else(|| format!("anon-{i}")),
                r.state.clone(),
            );
        }
    }
    latest.values().filter(|s| s.as_deref() == Some("CHANGES_REQUESTED")).count()
}
struct GateApplyInput {
    repo: String,
    pr_number: String,
    head_sha: String,
    should_review: String,
    opt_in: String,
    risk_tier: String,
    auto_merge_enabled: String,
    auto_merge_strategy: String,
    auto_merge_tiers: String,
}
impl GateApplyInput {
    fn from_env() -> Result<Self, String> {
        Ok(Self {
            repo: req_env("GITHUB_REPOSITORY")?,
            pr_number: req_env("PR_NUMBER")?,
            head_sha: req_env("HEAD_SHA")?,
            should_review: req_env("SHOULD_REVIEW")?,
            opt_in: env::var("OPT_IN").unwrap_or_default(),
            risk_tier: env::var("RISK_TIER").unwrap_or_default(),
            auto_merge_enabled: env::var("AUTO_MERGE_ENABLED").unwrap_or_default(),
            auto_merge_strategy: env::var("AUTO_MERGE_STRATEGY").unwrap_or_else(|_| "squash".into()),
            auto_merge_tiers: env::var("AUTO_MERGE_TIERS").unwrap_or_else(|_| "null".into()),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn no_downgrade_and_real_gh_bypass_work() {
        assert!(reconcile_gate_write(
            "failure",
            Some("success"),
            Some(("success", "human_approved_after_headgate")),
            false
        ));
        assert!(!reconcile_gate_write(
            "failure",
            Some("success"),
            Some(("success", "human_approved_after_headgate")),
            true
        ));
        assert!(!reconcile_gate_write(
            "failure",
            Some("failure"),
            Some(("success", "human_approved_after_headgate")),
            false
        ));
        assert_eq!(
            (gh_review_binary_from_env(Some("/usr/bin/gh".into())).as_str(), gh_review_binary_from_env(None).as_str()),
            ("/usr/bin/gh", "gh")
        );
    }
}
