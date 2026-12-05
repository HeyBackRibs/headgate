use crate::cleanup_stale_reviews::{input_from_env as cleanup_input_from_env, run_cleanup};
use crate::evaluate_gate::{
    evaluate_gate, fetch_reviews, input_from_env as gate_input_from_env, tier_in_array,
    GateDecision, Review,
};
use crate::github_output::{append_outputs, resolve_output_path};
use crate::workflow_scripts::PREPARE_SCRIPT;
use serde_json::json;
use std::collections::HashMap;
use std::env;
use std::fmt;
use std::io::{self, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};

const HEADGATE_BOT: &str = "headgate-code-reviewer[bot]";
const STATUS_CONTEXT: &str = "headgate/gate";

#[derive(Debug)]
pub enum WorkflowError {
    CurrentExe(io::Error),
    MissingEnv(&'static str),
    Output(io::Error),
    CommandSpawn {
        command: &'static str,
        source: io::Error,
    },
    CommandFailed {
        command: &'static str,
        stderr: String,
    },
    Gate(crate::evaluate_gate::GateError),
    Cleanup(crate::cleanup_stale_reviews::CleanupError),
}

impl fmt::Display for WorkflowError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::CurrentExe(err) => write!(formatter, "failed to resolve headgatectl path: {err}"),
            Self::MissingEnv(name) => write!(formatter, "{name} is required"),
            Self::Output(err) => write!(formatter, "failed to write GitHub output: {err}"),
            Self::CommandSpawn { command, source } => {
                write!(formatter, "failed to execute {command}: {source}")
            }
            Self::CommandFailed { command, stderr } => {
                write!(formatter, "{command} failed: {stderr}")
            }
            Self::Gate(err) => write!(formatter, "{err}"),
            Self::Cleanup(err) => write!(formatter, "{err}"),
        }
    }
}

impl std::error::Error for WorkflowError {}

pub fn run_prepare(github_output: Option<PathBuf>) -> Result<(), WorkflowError> {
    let headgatectl_bin = env::current_exe().map_err(WorkflowError::CurrentExe)?;
    let mut command = Command::new("bash");
    command
        .args(["-e", "-u", "-o", "pipefail", "-c", PREPARE_SCRIPT])
        .env("HEADGATECTL_BIN", headgatectl_bin)
        .stdin(Stdio::null());

    if let Some(path) = resolve_output_path(github_output) {
        command.env("GITHUB_OUTPUT", path);
    }

    let status = command
        .status()
        .map_err(|source| WorkflowError::CommandSpawn {
            command: "bash",
            source,
        })?;

    if status.success() {
        Ok(())
    } else {
        Err(WorkflowError::CommandFailed {
            command: "headgatectl prepare",
            stderr: status.to_string(),
        })
    }
}

pub fn run_gate_apply(github_output: Option<PathBuf>) -> Result<(), WorkflowError> {
    let input = GateApplyInput::from_env()?;
    let output_path = resolve_output_path(github_output);

    if input.opt_in != "true" {
        println!(
            "::notice::HeadGate gate: repo not opted in to auto-approval; skipping mirror and gate status"
        );
        return Ok(());
    }

    if input.should_review == "false" {
        return apply_skip_decision(&input);
    }

    let gate_input = gate_input_from_env().map_err(WorkflowError::Gate)?;
    let decision = AppliedDecision::from(evaluate_gate(&gate_input));
    if let Some(warning) = &decision.warning {
        println!("::warning::HeadGate gate: {warning}");
    }
    println!(
        "::notice::HeadGate gate decision: reason={} state={} headgate={} blockers={}",
        decision.reason, decision.state, decision.headgate_state, decision.active_blockers
    );

    // No-downgrade guard (Critic #4): a stale cached `failure` (e.g. a run that captured reviews
    // before a human approval) must not overwrite a `success` a human established on the current
    // head. `should_suppress_downgrade` is FAIL-SAFE — any read/refetch/eval error returns false, so
    // the failure is written; it re-reads the live status LAST (after the refetch + re-eval) and
    // suppresses ONLY a current-head human approval with no active human block when the status is
    // still success. It can never write a success and never blocks a legitimate failure.
    if should_suppress_downgrade(&input, &decision) {
        println!(
            "::notice::HeadGate gate: suppressed a stale downgrade — current head has a human approval after HeadGate and no active human block; preserving the existing success"
        );
        write_outputs(output_path, &suppressed_gate_outputs())?;
        return Ok(());
    }

    write_outputs(output_path, &decision.outputs())?;
    apply_decision(&input, &decision)
}

/// Fail-safe: returns true ONLY when a stale `failure` should be suppressed (current head has a
/// human approval after HeadGate, no active human block, live status already success). ANY error
/// (status read, review refetch, env parse) returns false ⇒ the caller writes the failure ⇒ never
/// fail-open. The authoritative `headgate/gate` status is read LAST — after the (slower) review
/// refetch + re-eval — so it reflects the state immediately before the write: a concurrent run that
/// wrote `failure` in the meantime is observed and the failure is preserved (closes the
/// read-then-write race; the only remaining window between the read and the suppressed-output write
/// performs no network I/O).
fn should_suppress_downgrade(input: &GateApplyInput, decision: &AppliedDecision) -> bool {
    if decision.state != "failure" {
        return false;
    }
    let reviews = match fetch_reviews(&input.repo, &input.pr_number) {
        Ok(reviews) => reviews,
        Err(err) => {
            println!(
                "::warning::HeadGate gate: no-downgrade guard could not refetch reviews ({err}); writing the failure"
            );
            return false;
        }
    };
    let human_blocked = current_head_human_blocks(&reviews, &input.head_sha) > 0;
    let mut fresh_input = match gate_input_from_env() {
        Ok(input) => input,
        Err(err) => {
            println!(
                "::warning::HeadGate gate: no-downgrade guard could not rebuild gate input ({err}); writing the failure"
            );
            return false;
        }
    };
    fresh_input.reviews = reviews;
    let fresh = evaluate_gate(&fresh_input);
    // Authoritative status read LAST, right before the decision. `read_gate_status` returns None on
    // error / no status / ambiguity, and reconcile only suppresses when this is Some("success") —
    // so a final read of `failure` (a concurrent downgrade), a missing status, or a read error all
    // write the failure.
    let current = read_gate_status(&input.repo, &input.head_sha);
    reconcile_gate_write(
        "failure",
        current.as_deref(),
        Some((fresh.state, fresh.reason)),
        human_blocked,
    ) == Reconciled::Suppress
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
enum Reconciled {
    WriteInitial,
    Suppress,
}

/// Pure no-downgrade decision. Suppress (skip the write) ONLY when the live status is already
/// `success` and a freshly-computed CURRENT-HEAD human approval (`human_approved_after_headgate`)
/// exists with no active human block. Keyed on the human-approval reason (not a generic fresh
/// success) so a stale tier/governance env cannot fabricate a suppression, and gated on
/// `!human_blocked` because `evaluate_gate`'s human-approval branch is blind to a later human
/// CHANGES_REQUESTED on the same head. Every other input writes the initial decision.
fn reconcile_gate_write(
    initial_state: &str,
    current_status: Option<&str>,
    refetched: Option<(&str, &str)>,
    human_blocked: bool,
) -> Reconciled {
    if initial_state == "failure"
        && current_status == Some("success")
        && refetched == Some(("success", "human_approved_after_headgate"))
        && !human_blocked
    {
        Reconciled::Suppress
    } else {
        Reconciled::WriteInitial
    }
}

/// GH outputs emitted when a stale downgrade is suppressed: the gate stays at its true current
/// `success`; nothing should mirror/cleanup/auto-merge off this synthetic decision.
fn suppressed_gate_outputs() -> Vec<(String, String)> {
    vec![
        ("state".to_string(), "success".to_string()),
        (
            "reason".to_string(),
            "suppressed_stale_downgrade".to_string(),
        ),
        ("gate_suppressed".to_string(), "true".to_string()),
        ("mirror".to_string(), "none".to_string()),
        (
            "cleanup_stale_actions_reviews".to_string(),
            "false".to_string(),
        ),
        ("auto_merge_eligible".to_string(), "false".to_string()),
    ]
}

/// Read the latest `headgate/gate` commit-status state for `head_sha`. Returns None on no status,
/// any API/spawn error, or an ambiguous (>1 line) result — fail-safe, so the caller WRITES the
/// failure rather than suppressing.
fn read_gate_status(repo: &str, head_sha: &str) -> Option<String> {
    let output = Command::new("gh")
        .args([
            "api",
            &format!("repos/{repo}/commits/{head_sha}/status"),
            "--jq",
            ".statuses[] | select(.context==\"headgate/gate\") | .state",
        ])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    let lines: Vec<&str> = stdout
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    match lines.as_slice() {
        [one] => Some((*one).to_string()),
        _ => None,
    }
}

fn apply_skip_decision(input: &GateApplyInput) -> Result<(), WorkflowError> {
    println!("::notice::HeadGate gate: no reviewable changes, passing");
    set_status(
        &input.repo,
        &input.head_sha,
        "success",
        "No reviewable changes",
    )
}

fn apply_decision(input: &GateApplyInput, decision: &AppliedDecision) -> Result<(), WorkflowError> {
    if decision.mirror == "approve" {
        if let Err(err) = submit_actions_review(
            &input.repo,
            &input.pr_number,
            &input.head_sha,
            "APPROVE",
            "HeadGate approved this PR.",
        ) {
            println!("::warning::Failed to mirror HeadGate approval: {err}");
        }
    } else if decision.mirror == "request_changes" {
        if let Err(err) = submit_actions_review(
            &input.repo,
            &input.pr_number,
            &input.head_sha,
            "REQUEST_CHANGES",
            "HeadGate requested changes.",
        ) {
            println!("::warning::Failed to mirror HeadGate request-changes: {err}");
        }
    }

    if decision.cleanup_stale_actions_reviews {
        let cleanup_input = cleanup_input_from_env().map_err(WorkflowError::Cleanup)?;
        let cleanup = run_cleanup(&cleanup_input).map_err(WorkflowError::Cleanup)?;
        println!(
            "::notice::Dismissed stale github-actions reviews: {}",
            join_ids(&cleanup.dismissed)
        );
    }

    set_status(
        &input.repo,
        &input.head_sha,
        &decision.state,
        &decision.description,
    )?;

    if input.auto_merge_enabled == "true"
        && decision.auto_merge_eligible
        && tier_in_array(&input.risk_tier, &input.auto_merge_tiers)
    {
        maybe_enable_auto_merge(input)?;
    }

    Ok(())
}

fn submit_actions_review(
    repo: &str,
    pr_number: &str,
    head_sha: &str,
    event: &str,
    body: &str,
) -> Result<(), WorkflowError> {
    let payload = json!({
        "commit_id": head_sha,
        "event": event,
        "body": body,
    })
    .to_string();
    let gh = gh_review_binary();
    let mut child = Command::new(&gh)
        .args([
            "api",
            &format!("repos/{repo}/pulls/{pr_number}/reviews"),
            "--method",
            "POST",
            "--input",
            "-",
            "--silent",
        ])
        .stdin(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|source| WorkflowError::CommandSpawn {
            command: "gh api reviews",
            source,
        })?;

    child
        .stdin
        .as_mut()
        .ok_or_else(|| WorkflowError::CommandFailed {
            command: "gh api reviews",
            stderr: "failed to open stdin".to_string(),
        })?
        .write_all(payload.as_bytes())
        .map_err(WorkflowError::Output)?;

    finish_command("gh api reviews", child)
}

// The gate's mirror reviews ("HeadGate approved this PR." / "HeadGate requested changes.") have
// no verdict line or findings ledger, so they MUST bypass the guarded `gh` wrapper — the guard
// would reject them (exit 65) and gate mirroring would silently die. headgate-review-setup
// exports HEADGATE_REAL_GH to $GITHUB_ENV (persists to every later step, including Apply Gate),
// so the fallback below only fires when the wrapper was never installed — where PATH `gh` IS the
// real gh. Reordering the workflow so the wrapper installs without that export would break the
// mirror; the tests below pin both directions of this contract.
fn gh_review_binary() -> String {
    gh_review_binary_from_env(env::var("HEADGATE_REAL_GH").ok())
}

fn gh_review_binary_from_env(value: Option<String>) -> String {
    value
        .and_then(|candidate| {
            let candidate = candidate.trim();
            if candidate.is_empty() {
                None
            } else {
                Some(candidate.to_string())
            }
        })
        .unwrap_or_else(|| "gh".to_string())
}

fn set_status(
    repo: &str,
    head_sha: &str,
    state: &str,
    description: &str,
) -> Result<(), WorkflowError> {
    let child = Command::new("gh")
        .args([
            "api",
            &format!("repos/{repo}/statuses/{head_sha}"),
            "-f",
            &format!("state={state}"),
            "-f",
            &format!("context={STATUS_CONTEXT}"),
            "-f",
            &format!("description={description}"),
            "--silent",
        ])
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|source| WorkflowError::CommandSpawn {
            command: "gh api statuses",
            source,
        })?;

    finish_command("gh api statuses", child)
}

fn maybe_enable_auto_merge(input: &GateApplyInput) -> Result<(), WorkflowError> {
    let reviews = fetch_reviews(&input.repo, &input.pr_number).map_err(WorkflowError::Gate)?;
    let headgate_approved = current_head_headgate_approvals(&reviews, &input.head_sha);
    let human_blocked = current_head_human_blocks(&reviews, &input.head_sha);

    if headgate_approved == 0 || human_blocked > 0 {
        println!(
            "::notice::HeadGate auto-merge: skipping (headgate_approved={headgate_approved} human_blocked={human_blocked})"
        );
        return Ok(());
    }

    println!(
        "::notice::HeadGate auto-merge: attempting {} merge for {} PR #{} (head={})",
        input.auto_merge_strategy, input.risk_tier, input.pr_number, input.head_sha
    );

    let strategy = format!("--{}", input.auto_merge_strategy);
    let mut command = Command::new("gh");
    command.args([
        "pr",
        "merge",
        &input.pr_number,
        "--repo",
        &input.repo,
        &strategy,
        "--auto",
        "--match-head-commit",
        &input.head_sha,
    ]);
    if let Ok(app_token) = env::var("APP_TOKEN") {
        command.env("GH_TOKEN", app_token);
    }

    let output = command
        .output()
        .map_err(|source| WorkflowError::CommandSpawn {
            command: "gh pr merge",
            source,
        })?;

    if !output.status.success() {
        println!(
            "::warning::HeadGate auto-merge failed for PR #{}. Check that 'Allow auto-merge' is enabled in repo settings, the HeadGate App has bypass permissions for branch protection, and HEAD has not drifted. Human merge still available.",
            input.pr_number
        );
    }

    Ok(())
}

fn current_head_headgate_approvals(reviews: &[Review], head_sha: &str) -> usize {
    reviews
        .iter()
        .filter(|review| review.commit_id.as_deref() == Some(head_sha))
        .filter(|review| review.state.as_deref() == Some("APPROVED"))
        .filter(|review| {
            review.user.as_ref().and_then(|user| user.login.as_deref()) == Some(HEADGATE_BOT)
        })
        .count()
}

fn current_head_human_blocks(reviews: &[Review], head_sha: &str) -> usize {
    let mut latest_state_by_user = HashMap::new();
    for (index, review) in reviews
        .iter()
        .filter(|review| review.commit_id.as_deref() == Some(head_sha))
        .filter(|review| {
            review
                .user
                .as_ref()
                .and_then(|user| user.user_type.as_deref())
                != Some("Bot")
        })
        .enumerate()
    {
        let reviewer = review
            .user
            .as_ref()
            .and_then(|user| user.login.as_deref())
            .map(str::to_string)
            .unwrap_or_else(|| format!("missing-login-{index}"));
        latest_state_by_user.insert(reviewer, review.state.clone());
    }

    latest_state_by_user
        .values()
        .filter(|state| state.as_deref() == Some("CHANGES_REQUESTED"))
        .count()
}

fn finish_command(command: &'static str, child: std::process::Child) -> Result<(), WorkflowError> {
    let output = child
        .wait_with_output()
        .map_err(|source| WorkflowError::CommandSpawn { command, source })?;
    if output.status.success() {
        Ok(())
    } else {
        Err(WorkflowError::CommandFailed {
            command,
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        })
    }
}

fn write_outputs(path: Option<PathBuf>, outputs: &[(String, String)]) -> Result<(), WorkflowError> {
    if let Some(path) = path {
        append_outputs(path, outputs).map_err(WorkflowError::Output)?;
    }
    Ok(())
}

fn join_ids(ids: &[u64]) -> String {
    if ids.is_empty() {
        "none".to_string()
    } else {
        ids.iter()
            .map(u64::to_string)
            .collect::<Vec<_>>()
            .join(", ")
    }
}

#[derive(Debug)]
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
    fn from_env() -> Result<Self, WorkflowError> {
        Ok(Self {
            repo: required_env("GITHUB_REPOSITORY")?,
            pr_number: required_env("PR_NUMBER")?,
            head_sha: required_env("HEAD_SHA")?,
            should_review: required_env("SHOULD_REVIEW")?,
            opt_in: env::var("OPT_IN").unwrap_or_default(),
            risk_tier: env::var("RISK_TIER").unwrap_or_default(),
            auto_merge_enabled: env::var("AUTO_MERGE_ENABLED").unwrap_or_default(),
            auto_merge_strategy: env::var("AUTO_MERGE_STRATEGY")
                .unwrap_or_else(|_| "squash".to_string()),
            auto_merge_tiers: env::var("AUTO_MERGE_TIERS").unwrap_or_else(|_| "null".to_string()),
        })
    }
}

#[derive(Debug)]
struct AppliedDecision {
    state: String,
    description: String,
    mirror: String,
    cleanup_stale_actions_reviews: bool,
    auto_merge_eligible: bool,
    reason: String,
    warning: Option<String>,
    headgate_state: String,
    active_blockers: usize,
}

impl AppliedDecision {
    fn outputs(&self) -> Vec<(String, String)> {
        let mut outputs = vec![
            ("state".to_string(), self.state.clone()),
            ("description".to_string(), self.description.clone()),
            ("mirror".to_string(), self.mirror.clone()),
            (
                "cleanup_stale_actions_reviews".to_string(),
                self.cleanup_stale_actions_reviews.to_string(),
            ),
            (
                "auto_merge_eligible".to_string(),
                self.auto_merge_eligible.to_string(),
            ),
            ("reason".to_string(), self.reason.clone()),
            ("headgateState".to_string(), self.headgate_state.clone()),
            (
                "activeBlockers".to_string(),
                self.active_blockers.to_string(),
            ),
        ];

        if let Some(warning) = &self.warning {
            outputs.push(("warning".to_string(), warning.clone()));
        }

        outputs
    }
}

impl From<GateDecision> for AppliedDecision {
    fn from(decision: GateDecision) -> Self {
        Self {
            state: decision.state.to_string(),
            description: decision.description.to_string(),
            mirror: decision.mirror.to_string(),
            cleanup_stale_actions_reviews: decision.cleanup_stale_actions_reviews.unwrap_or(false),
            auto_merge_eligible: decision.auto_merge_eligible,
            reason: decision.reason.to_string(),
            warning: decision.warning,
            headgate_state: decision.headgate_state,
            active_blockers: decision.active_blockers,
        }
    }
}

fn required_env(name: &'static str) -> Result<String, WorkflowError> {
    env::var(name).map_err(|_| WorkflowError::MissingEnv(name))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::evaluate_gate::User;

    #[test]
    fn current_head_human_blocks_uses_latest_review_per_human() {
        let reviews = vec![
            human_review("abc123", "alice", "CHANGES_REQUESTED"),
            human_review("abc123", "bob", "CHANGES_REQUESTED"),
            human_review("abc123", "alice", "APPROVED"),
            human_review("old", "carol", "CHANGES_REQUESTED"),
            bot_review("abc123", "github-actions[bot]", "CHANGES_REQUESTED"),
        ];

        assert_eq!(current_head_human_blocks(&reviews, "abc123"), 1);
    }

    #[test]
    fn current_head_human_blocks_clears_after_all_humans_approve() {
        let reviews = vec![
            human_review("abc123", "alice", "CHANGES_REQUESTED"),
            human_review("abc123", "bob", "CHANGES_REQUESTED"),
            human_review("abc123", "alice", "APPROVED"),
            human_review("abc123", "bob", "APPROVED"),
        ];

        assert_eq!(current_head_human_blocks(&reviews, "abc123"), 0);
    }

    // --- no-downgrade gate guard (Critic #4) ---
    #[test]
    fn suppress_only_on_human_approval_with_no_block() {
        // The ONE suppress case: stale failure, live status success, fresh = human approval, no block.
        assert_eq!(
            reconcile_gate_write(
                "failure",
                Some("success"),
                Some(("success", "human_approved_after_headgate")),
                false,
            ),
            Reconciled::Suppress
        );
    }

    #[test]
    fn never_suppress_a_legitimate_or_ambiguous_failure() {
        // (b) fresh success but NOT a human approval (e.g. headgate-only / stale tier) -> write.
        assert_eq!(
            reconcile_gate_write(
                "failure",
                Some("success"),
                Some(("success", "headgate_approved_no_blockers")),
                false,
            ),
            Reconciled::WriteInitial
        );
        // (b') human approval reason BUT a later human CHANGES_REQUESTED on head -> write.
        assert_eq!(
            reconcile_gate_write(
                "failure",
                Some("success"),
                Some(("success", "human_approved_after_headgate")),
                true,
            ),
            Reconciled::WriteInitial
        );
        // (c) fresh re-eval is failure -> write.
        assert_eq!(
            reconcile_gate_write(
                "failure",
                Some("success"),
                Some(("failure", "headgate_active_blockers")),
                false,
            ),
            Reconciled::WriteInitial
        );
        // (d) first status / no prior gate (current None) -> write.
        assert_eq!(
            reconcile_gate_write("failure", None, None, false),
            Reconciled::WriteInitial
        );
        // (e) current status not success -> write.
        assert_eq!(
            reconcile_gate_write("failure", Some("failure"), None, false),
            Reconciled::WriteInitial
        );
        // a success decision is always written.
        assert_eq!(
            reconcile_gate_write("success", Some("success"), None, false),
            Reconciled::WriteInitial
        );
    }

    #[test]
    fn final_status_reread_governs_suppression() {
        // `current_status` is the AUTHORITATIVE status read last, immediately before the write, so
        // it models the final-re-read race (holdout B5). It decides over the cached first state.
        let human = Some(("success", "human_approved_after_headgate"));
        // success seen at the final read + fresh human approval -> Suppress (B5: …->success).
        assert_eq!(
            reconcile_gate_write("failure", Some("success"), human, false),
            Reconciled::Suppress
        );
        // a concurrent run downgraded to failure before the write (final read = failure) -> Write,
        // even though the fresh re-eval still computes a human approval (B5: success->failure race).
        assert_eq!(
            reconcile_gate_write("failure", Some("failure"), human, false),
            Reconciled::WriteInitial
        );
        // the final status read errored / returned no status (current None) -> Write (fail-safe).
        assert_eq!(
            reconcile_gate_write("failure", None, human, false),
            Reconciled::WriteInitial
        );
    }

    #[test]
    fn gh_review_binary_falls_back_to_path_gh_only_when_no_guard_env() {
        // Contract: the fallback is ONLY legitimate when the wrapper was never installed (no
        // HEADGATE_REAL_GH exported). Empty/whitespace values behave like absent.
        assert_eq!(gh_review_binary_from_env(None), "gh");
        assert_eq!(gh_review_binary_from_env(Some(String::new())), "gh");
        assert_eq!(gh_review_binary_from_env(Some("   ".to_string())), "gh");
    }

    #[test]
    fn gh_review_binary_uses_real_gh_when_guard_is_installed() {
        assert_eq!(
            gh_review_binary_from_env(Some("/opt/hostedtoolcache/gh".to_string())),
            "/opt/hostedtoolcache/gh"
        );
    }

    #[test]
    fn gh_review_binary_defaults_to_gh_without_real_gh() {
        assert_eq!(gh_review_binary_from_env(None), "gh");
        assert_eq!(gh_review_binary_from_env(Some("  ".to_string())), "gh");
    }

    fn human_review(head_sha: &str, login: &str, state: &str) -> Review {
        review(head_sha, login, "User", state)
    }

    fn bot_review(head_sha: &str, login: &str, state: &str) -> Review {
        review(head_sha, login, "Bot", state)
    }

    fn review(head_sha: &str, login: &str, user_type: &str, state: &str) -> Review {
        Review {
            id: None,
            html_url: None,
            state: Some(state.to_string()),
            submitted_at: None,
            commit_id: Some(head_sha.to_string()),
            user: Some(User {
                login: Some(login.to_string()),
                user_type: Some(user_type.to_string()),
            }),
            body: None,
        }
    }
}
