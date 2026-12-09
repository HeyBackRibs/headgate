use crate::ledger::{extract_ledger_findings, LedgerExtract};
use crate::reconcile::extract_and_validate_reconciliation;
use crate::util::{context_dir, fetch_paginated, req_env, BOT_LOGIN};
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Review {
    pub id: Option<u64>,
    pub html_url: Option<String>,
    pub state: Option<String>,
    pub submitted_at: Option<String>,
    pub commit_id: Option<String>,
    pub user: Option<User>,
    pub body: Option<String>,
}
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct User {
    pub login: Option<String>,
    #[serde(rename = "type")]
    pub user_type: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct GateInput {
    pub reviews: Vec<Review>,
    pub head_sha: String,
    pub pr_number: String,
    pub risk_tier: String,
    pub auto_approve_tiers: String,
    pub human_review_tiers: String,
    pub has_prior_findings: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct GateDecision {
    pub state: &'static str,
    pub description: &'static str,
    pub mirror: &'static str,
    pub cleanup_stale_actions_reviews: Option<bool>,
    pub auto_merge_eligible: bool,
    pub reason: &'static str,
    pub warning: Option<String>,
    pub headgate_state: String,
    pub active_blockers: usize,
}

impl GateDecision {
    pub fn outputs(&self) -> Vec<(String, String)> {
        let mut out = vec![
            ("state".into(), self.state.into()),
            ("description".into(), self.description.into()),
            ("mirror".into(), self.mirror.into()),
        ];
        if let Some(c) = self.cleanup_stale_actions_reviews {
            out.push(("cleanup_stale_actions_reviews".into(), c.to_string()));
        }
        out.extend([
            ("auto_merge_eligible".into(), self.auto_merge_eligible.to_string()),
            ("reason".into(), self.reason.into()),
        ]);
        if let Some(w) = &self.warning {
            out.push(("warning".into(), w.clone()));
        }
        out.extend([
            ("headgateState".into(), self.headgate_state.clone()),
            ("activeBlockers".into(), self.active_blockers.to_string()),
        ]);
        out
    }
}

pub fn input_from_env() -> Result<GateInput, String> {
    let (repo, pr_number, head_sha) = (req_env("GITHUB_REPOSITORY")?, req_env("PR_NUMBER")?, req_env("HEAD_SHA")?);
    let reviews = match std::env::var("REVIEWS_JSON") {
        Ok(raw) => parse_reviews(&raw)?,
        Err(_) => fetch_reviews(&repo, &pr_number)?,
    };
    Ok(GateInput {
        reviews,
        head_sha,
        pr_number,
        risk_tier: std::env::var("RISK_TIER").unwrap_or_default(),
        auto_approve_tiers: std::env::var("AUTO_APPROVE_TIERS").unwrap_or_else(|_| "null".into()),
        human_review_tiers: std::env::var("HUMAN_REVIEW_TIERS").unwrap_or_else(|_| "null".into()),
        has_prior_findings: read_has_prior_findings(),
    })
}

pub fn read_has_prior_findings() -> bool {
    if let Ok(raw) = std::env::var("HAS_PRIOR_FINDINGS") {
        if matches!(raw.trim(), "true" | "false") {
            return raw.trim() == "true";
        }
    }
    let Ok(raw) = std::fs::read_to_string(context_dir().join("prior_headgate_context.json")) else { return false };
    let Ok(val) = serde_json::from_str::<Value>(&raw) else { return false };
    let ctx = val.get("prior_review_context").unwrap_or(&val);
    if ctx.get("reconciliation_failed").and_then(Value::as_bool) == Some(true) {
        return true;
    }
    ctx.get("has_prior_findings")
        .and_then(Value::as_bool)
        .unwrap_or_else(|| ctx.get("findings").and_then(Value::as_array).is_some_and(|a| !a.is_empty()))
}

pub fn parse_reviews(raw: &str) -> Result<Vec<Review>, String> {
    serde_json::from_str(raw).map_err(|e| format!("failed to parse reviews JSON: {e}"))
}
pub fn fetch_reviews(repo: &str, pr_number: &str) -> Result<Vec<Review>, String> {
    serde_json::from_value(Value::Array(fetch_paginated(&format!("repos/{repo}/pulls/{pr_number}/reviews"))?))
        .map_err(|e| format!("failed to decode reviews: {e}"))
}

#[allow(clippy::too_many_arguments)]
fn dec(
    state: &'static str,
    description: &'static str,
    mirror: &'static str,
    clean: Option<bool>,
    merge: bool,
    reason: &'static str,
    warning: Option<String>,
    hg_state: impl Into<String>,
    blockers: usize,
) -> GateDecision {
    GateDecision {
        state,
        description,
        mirror,
        cleanup_stale_actions_reviews: clean,
        auto_merge_eligible: merge,
        reason,
        warning,
        headgate_state: hg_state.into(),
        active_blockers: blockers,
    }
}
fn blocker_decision(ok: bool, blockers: usize, warning: Option<String>, state: &str) -> GateDecision {
    dec(
        "failure",
        "HeadGate blockers remain",
        "none",
        None,
        false,
        if ok { "headgate_active_blockers" } else { "headgate_reconciliation_invalid" },
        warning,
        state,
        blockers,
    )
}

pub fn evaluate_gate(input: &GateInput) -> GateDecision {
    let head_revs: Vec<&Review> =
        input.reviews.iter().filter(|r| r.commit_id.as_deref() == Some(input.head_sha.as_str())).collect();
    let is_bot = |r: &&Review| r.user.as_ref().and_then(|u| u.login.as_deref()) == Some(BOT_LOGIN);
    let hg_latest = latest(&head_revs, |r| is_bot(&r));
    let hg_term =
        latest(&head_revs, |r| is_bot(&r) && matches!(r.state.as_deref(), Some("APPROVED" | "CHANGES_REQUESTED")));
    let human_ok = latest(&head_revs, |r| {
        r.state.as_deref() == Some("APPROVED") && r.user.as_ref().and_then(|u| u.user_type.as_deref()) != Some("Bot")
    });

    if let Some(h) = human_ok {
        let hg = hg_term.or(hg_latest);
        if hg.is_none_or(|b| rtime(h) > rtime(b)) {
            return dec(
                "success",
                "Human approved",
                "none",
                Some(true),
                false,
                "human_approved_after_headgate",
                None,
                hg.and_then(|r| r.state.clone()).unwrap_or_else(|| "NONE".into()),
                0,
            );
        }
    }
    if let Some(l) = hg_latest {
        if l.state.as_deref() == Some("COMMENTED") && hg_term.is_none_or(|t| rtime(l) > rtime(t)) {
            let (ok, blockers, warn) = active_blockers(l, &input.pr_number, &input.head_sha, input.has_prior_findings);
            if blockers > 0 {
                return blocker_decision(ok, blockers, warn, "COMMENTED");
            }
        }
    }
    let Some(hg) = hg_term.or(hg_latest) else {
        return dec(
            "failure",
            "Awaiting approval (HeadGate or human)",
            "none",
            None,
            false,
            "no_current_head_headgate_review",
            None,
            "NONE",
            0,
        );
    };

    match hg.state.as_deref() {
        Some("CHANGES_REQUESTED") => dec(
            "failure",
            "HeadGate requested changes",
            "request_changes",
            None,
            false,
            "headgate_changes_requested",
            None,
            "CHANGES_REQUESTED",
            1,
        ),
        Some("APPROVED") => {
            let same_head_prior = head_revs.iter().any(|r| {
                !std::ptr::eq(*r, hg) && r.user.as_ref().and_then(|u| u.login.as_deref()) == Some(BOT_LOGIN) && rtime(r) <= rtime(hg)
                    && match r.state.as_deref() {
                        Some("CHANGES_REQUESTED") => true,
                        Some("COMMENTED") => !matches!(extract_ledger_findings(r.body.as_deref().unwrap_or("")), LedgerExtract::Findings(ref f) if f.is_empty()),
                        Some("APPROVED") => match extract_ledger_findings(r.body.as_deref().unwrap_or("")) {
                            LedgerExtract::Unreadable(_) => true,
                            LedgerExtract::Findings(f) => f.iter().any(|x| matches!(x.get("severity").and_then(Value::as_str).map(str::to_ascii_lowercase).as_deref(), Some("critical" | "high"))),
                            LedgerExtract::Absent => false,
                        },
                        _ => false,
                    }
            });
            let (ok, blk, warn) =
                active_blockers(hg, &input.pr_number, &input.head_sha, input.has_prior_findings || same_head_prior);
            if blk > 0 {
                return blocker_decision(ok, blk, warn, "APPROVED");
            }
            if let Some(d) = human_tier_block(&input.risk_tier, &input.human_review_tiers, "APPROVED") {
                return d;
            }
            let mirror =
                if should_mirror_approve(&input.risk_tier, &input.auto_approve_tiers, &input.human_review_tiers) {
                    "approve"
                } else {
                    "none"
                };
            dec(
                "success",
                "HeadGate approved",
                mirror,
                Some(true),
                true,
                "headgate_approved_no_blockers",
                None,
                "APPROVED",
                0,
            )
        }
        Some("COMMENTED") => {
            let (ok, blk, warn) = active_blockers(hg, &input.pr_number, &input.head_sha, input.has_prior_findings);
            if blk > 0 {
                return blocker_decision(ok, blk, warn, "COMMENTED");
            }
            if let Some(d) = human_tier_block(&input.risk_tier, &input.human_review_tiers, "COMMENTED") {
                return d;
            }
            dec(
                "success",
                "HeadGate commented with no blockers",
                "none",
                Some(true),
                false,
                "headgate_commented_no_blockers",
                None,
                "COMMENTED",
                0,
            )
        }
        state => dec(
            "failure",
            "Awaiting approval (HeadGate or human)",
            "none",
            None,
            false,
            "headgate_no_approval",
            None,
            state.unwrap_or("NONE"),
            0,
        ),
    }
}

pub fn should_mirror_approve(risk_tier: &str, auto_approve_tiers: &str, human_review_tiers: &str) -> bool {
    !tier_in_array(risk_tier, human_review_tiers)
        && (auto_approve_tiers.is_empty()
            || auto_approve_tiers == "null"
            || tier_in_array(risk_tier, auto_approve_tiers))
}
pub fn tier_in_array(tier: &str, raw: &str) -> bool {
    !raw.is_empty()
        && raw != "null"
        && serde_json::from_str::<Vec<String>>(raw).is_ok_and(|t| t.iter().any(|c| c == tier))
}
fn human_tier_block(risk_tier: &str, human_review_tiers: &str, state: &str) -> Option<GateDecision> {
    tier_in_array(risk_tier, human_review_tiers).then(|| {
        dec(
            "failure",
            "Human review required for this risk tier",
            "none",
            None,
            false,
            "r3_requires_human_review",
            None,
            state,
            0,
        )
    })
}

fn active_blockers(review: &Review, pr_number: &str, head_sha: &str, has_prior: bool) -> (bool, usize, Option<String>) {
    if !matches!(review.state.as_deref(), Some("APPROVED" | "COMMENTED")) {
        return (true, 0, None);
    }
    match extract_and_validate_reconciliation(review.body.as_deref().unwrap_or_default(), pr_number, head_sha) {
        Ok(Some(p)) => (true, p.entries.iter().filter(|e| e.blocks_automation).count(), None),
        Ok(None) if has_prior => (
            false,
            1,
            Some(
                "HeadGate review dropped the json-reconciliation block but prior findings existed; failing closed"
                    .into(),
            ),
        ),
        Ok(None) => {
            (true, 0, Some("HeadGate review has no json-reconciliation block; treating as no active blockers".into()))
        }
        Err(w) => (false, 1, Some(w)),
    }
}

fn latest<'a>(reviews: &[&'a Review], pred: impl Fn(&Review) -> bool) -> Option<&'a Review> {
    reviews.iter().copied().filter(|r| pred(r)).max_by_key(|r| rtime(r))
}
fn rtime(r: &Review) -> i64 {
    r.submitted_at
        .as_deref()
        .unwrap_or("")
        .chars()
        .filter(|c| c.is_ascii_digit())
        .collect::<String>()
        .parse()
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn mk_rev(state: &str, at: &str, login: &str, ut: &str, body: &str) -> Review {
        Review {
            id: None,
            html_url: None,
            state: Some(state.into()),
            submitted_at: Some(at.into()),
            commit_id: Some("h1".into()),
            user: Some(User { login: Some(login.into()), user_type: Some(ut.into()) }),
            body: Some(body.into()),
        }
    }
    #[test]
    fn fail_closed_no_shadow_and_human_override() {
        let clean = "```json-reconciliation\n{\"pr\":42,\"head_sha\":\"h1\",\"reconciliation_failed\":false,\"entries\":[]}\n```";
        let approve = mk_rev("APPROVED", "2026-04-24T10:00:00Z", BOT_LOGIN, "Bot", clean);
        let prior = mk_rev("CHANGES_REQUESTED", "2026-04-24T09:59:00Z", BOT_LOGIN, "Bot", "old block");
        let empty = mk_rev("APPROVED", "2026-04-24T10:00:00Z", BOT_LOGIN, "Bot", "Ship It");
        let gi = |revs, tier: &str| GateInput {
            reviews: revs,
            head_sha: "h1".into(),
            pr_number: "42".into(),
            risk_tier: tier.into(),
            auto_approve_tiers: "[\"R0\",\"R1\"]".into(),
            human_review_tiers: "[\"R3\"]".into(),
            has_prior_findings: false,
        };
        assert_eq!(evaluate_gate(&gi(vec![prior, empty], "R1")).state, "failure");
        assert_eq!(evaluate_gate(&gi(vec![approve.clone()], "R3")).reason, "r3_requires_human_review");
        let human = mk_rev("APPROVED", "2026-04-24T11:00:00Z", "alice", "User", "");
        assert_eq!(evaluate_gate(&gi(vec![approve, human], "R3")).reason, "human_approved_after_headgate");
    }
}
