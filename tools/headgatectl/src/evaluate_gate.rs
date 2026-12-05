use crate::ledger_text::decode_base64;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::process::Command;

const BOT_LOGIN: &str = "headgate-code-reviewer[bot]";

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
    /// Whether the PR had prior HeadGate findings. Sourced from prior_headgate_context.json.
    /// When true, an approved/commented review that drops its json-reconciliation block fails
    /// closed (the block was required). Defaults to false when the signal is absent.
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
        let mut outputs = vec![
            ("state".to_string(), self.state.to_string()),
            ("description".to_string(), self.description.to_string()),
            ("mirror".to_string(), self.mirror.to_string()),
        ];

        if let Some(cleanup) = self.cleanup_stale_actions_reviews {
            outputs.push((
                "cleanup_stale_actions_reviews".to_string(),
                cleanup.to_string(),
            ));
        }

        outputs.extend([
            (
                "auto_merge_eligible".to_string(),
                self.auto_merge_eligible.to_string(),
            ),
            ("reason".to_string(), self.reason.to_string()),
        ]);

        if let Some(warning) = &self.warning {
            outputs.push(("warning".to_string(), warning.clone()));
        }

        outputs.extend([
            ("headgateState".to_string(), self.headgate_state.clone()),
            (
                "activeBlockers".to_string(),
                self.active_blockers.to_string(),
            ),
        ]);

        outputs
    }
}

#[derive(Debug)]
pub enum GateError {
    MissingEnv(&'static str),
    Gh(std::io::Error),
    GhFailed(String),
    Json(serde_json::Error),
}

impl std::fmt::Display for GateError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::MissingEnv(name) => write!(formatter, "{name} is required"),
            Self::Gh(err) => write!(formatter, "failed to execute gh api: {err}"),
            Self::GhFailed(stderr) => write!(formatter, "gh api failed: {stderr}"),
            Self::Json(err) => write!(formatter, "failed to parse reviews JSON: {err}"),
        }
    }
}

impl std::error::Error for GateError {}

pub fn input_from_env() -> Result<GateInput, GateError> {
    let repo = required_env("GITHUB_REPOSITORY")?;
    let pr_number = required_env("PR_NUMBER")?;
    let head_sha = required_env("HEAD_SHA")?;
    let reviews = if let Ok(raw) = std::env::var("REVIEWS_JSON") {
        parse_reviews(&raw)?
    } else {
        fetch_reviews(&repo, &pr_number)?
    };

    Ok(GateInput {
        reviews,
        head_sha,
        pr_number,
        risk_tier: std::env::var("RISK_TIER").unwrap_or_default(),
        auto_approve_tiers: std::env::var("AUTO_APPROVE_TIERS")
            .unwrap_or_else(|_| "null".to_string()),
        human_review_tiers: std::env::var("HUMAN_REVIEW_TIERS")
            .unwrap_or_else(|_| "null".to_string()),
        has_prior_findings: read_has_prior_findings(),
    })
}

/// Resolve whether the PR had prior HeadGate findings, for the missing-reconciliation
/// fail-closed rule. Resolution order:
///   1. `HAS_PRIOR_FINDINGS` env ("true"/"false") — test/override hook.
///   2. `${HEADGATE_CONTEXT_DIR:-/tmp}/prior_headgate_context.json`:
///        - `reconciliation_failed == true` -> true (fail closed: prior state unknown).
///        - else explicit `has_prior_findings` key, else non-empty `findings`.
///   3. file absent/unparseable -> false (no signal; the dangerous fresh-review path always
///      has prepare's prior context, so permissive-on-absence is not a hole).
pub fn read_has_prior_findings() -> bool {
    if let Ok(raw) = std::env::var("HAS_PRIOR_FINDINGS") {
        match raw.trim() {
            "true" => return true,
            "false" => return false,
            _ => {}
        }
    }
    let dir = std::env::var("HEADGATE_CONTEXT_DIR").unwrap_or_else(|_| "/tmp".to_string());
    let path = std::path::Path::new(&dir).join("prior_headgate_context.json");
    let Ok(raw) = std::fs::read_to_string(&path) else {
        return false;
    };
    let Ok(value) = serde_json::from_str::<Value>(&raw) else {
        return false;
    };
    let ctx = value.get("prior_review_context").unwrap_or(&value);
    if ctx
        .get("reconciliation_failed")
        .and_then(Value::as_bool)
        .unwrap_or(false)
    {
        return true;
    }
    if let Some(flag) = ctx.get("has_prior_findings").and_then(Value::as_bool) {
        return flag;
    }
    ctx.get("findings")
        .and_then(Value::as_array)
        .map(|findings| !findings.is_empty())
        .unwrap_or(false)
}

pub fn parse_reviews(raw: &str) -> Result<Vec<Review>, GateError> {
    serde_json::from_str(raw).map_err(GateError::Json)
}

pub fn fetch_reviews(repo: &str, pr_number: &str) -> Result<Vec<Review>, GateError> {
    let output = Command::new("gh")
        .args([
            "api",
            &format!("repos/{repo}/pulls/{pr_number}/reviews"),
            "--paginate",
            "--slurp",
        ])
        .output()
        .map_err(GateError::Gh)?;

    if !output.status.success() {
        return Err(GateError::GhFailed(
            String::from_utf8_lossy(&output.stderr).into_owned(),
        ));
    }

    let pages: Vec<Vec<Review>> =
        serde_json::from_slice(&output.stdout).map_err(GateError::Json)?;
    Ok(pages.into_iter().flatten().collect())
}

pub fn evaluate_gate(input: &GateInput) -> GateDecision {
    let head_reviews: Vec<&Review> = input
        .reviews
        .iter()
        .filter(|review| review.commit_id.as_deref() == Some(input.head_sha.as_str()))
        .collect();

    let headgate_latest = latest_review(&head_reviews, |review| {
        review.user.as_ref().and_then(|user| user.login.as_deref()) == Some(BOT_LOGIN)
    });
    let headgate_terminal = latest_review(&head_reviews, |review| {
        review.user.as_ref().and_then(|user| user.login.as_deref()) == Some(BOT_LOGIN)
            && matches!(
                review.state.as_deref(),
                Some("APPROVED") | Some("CHANGES_REQUESTED")
            )
    });
    let human_approval = latest_review(&head_reviews, |review| {
        review.state.as_deref() == Some("APPROVED")
            && review
                .user
                .as_ref()
                .and_then(|user| user.user_type.as_deref())
                != Some("Bot")
    });

    if let Some(human) = human_approval {
        let headgate_for_ordering = headgate_terminal.or(headgate_latest);
        let human_after_headgate = headgate_for_ordering
            .map(|headgate| review_time(human) > review_time(headgate))
            .unwrap_or(true);
        if human_after_headgate {
            return GateDecision {
                state: "success",
                description: "Human approved",
                mirror: "none",
                cleanup_stale_actions_reviews: Some(true),
                auto_merge_eligible: false,
                reason: "human_approved_after_headgate",
                warning: None,
                headgate_state: headgate_for_ordering
                    .and_then(|review| review.state.clone())
                    .unwrap_or_else(|| "NONE".to_string()),
                active_blockers: 0,
            };
        }
    }

    // REQ-007 anti-shadow: terminal selection prefers an APPROVED/CHANGES_REQUESTED over a later
    // COMMENTED, so a newer COMMENTED carrying an active reconciliation blocker would otherwise be
    // hidden behind an older approval on the same head. A benign later comment (no blocker) still
    // defers to the approval below; only a newer COMMENTED *with* an active blocker overrides it.
    if let Some(latest) = headgate_latest {
        if latest.state.as_deref() == Some("COMMENTED")
            && headgate_terminal
                .map(|terminal| review_time(latest) > review_time(terminal))
                .unwrap_or(true)
        {
            let blockers = active_blockers_from_review(
                latest,
                &input.pr_number,
                &input.head_sha,
                input.has_prior_findings,
            );
            if blockers.blockers > 0 {
                return GateDecision {
                    state: "failure",
                    description: "HeadGate blockers remain",
                    mirror: "none",
                    cleanup_stale_actions_reviews: None,
                    auto_merge_eligible: false,
                    reason: if blockers.ok {
                        "headgate_active_blockers"
                    } else {
                        "headgate_reconciliation_invalid"
                    },
                    warning: blockers.warning,
                    headgate_state: "COMMENTED".to_string(),
                    active_blockers: blockers.blockers,
                };
            }
        }
    }

    let Some(headgate) = headgate_terminal.or(headgate_latest) else {
        return GateDecision {
            state: "failure",
            description: "Awaiting approval (HeadGate or human)",
            mirror: "none",
            cleanup_stale_actions_reviews: None,
            auto_merge_eligible: false,
            reason: "no_current_head_headgate_review",
            warning: None,
            headgate_state: "NONE".to_string(),
            active_blockers: 0,
        };
    };

    match headgate.state.as_deref() {
        Some("CHANGES_REQUESTED") => GateDecision {
            state: "failure",
            description: "HeadGate requested changes",
            mirror: "request_changes",
            cleanup_stale_actions_reviews: None,
            auto_merge_eligible: false,
            reason: "headgate_changes_requested",
            warning: None,
            headgate_state: "CHANGES_REQUESTED".to_string(),
            active_blockers: 1,
        },
        Some("APPROVED") => {
            // No-shadow rule (stale-approval class): an APPROVED review cannot
            // silently shadow an EARLIER same-head HeadGate block. Treating the prior block as
            // "prior findings" forces the approval to carry a valid reconciliation that clears
            // the blockers (the existing machinery below); an empty-findings approval with no
            // reconciliation section then fails instead of authorizing. The trigger set mirrors
            // the submit-side downgrade check: prior CHANGES_REQUESTED state, a prior ledger
            // documenting critical/high findings, a prior COMMENTED review with findings, or a
            // prior COMMENTED review whose ledger cannot be read (fail closed past unreadable
            // evidence). A prior APPROVED with a missing ledger is benign — an approval is not
            // evidence of a block. Equal timestamps count as prior (GitHub review times are
            // second-granular; the racing pair this rule exists for can collide) — the review
            // under evaluation itself is excluded by identity. Dismissed reviews never trigger.
            // Fail direction: blocks more, never authorizes more.
            let same_head_prior_block = head_reviews.iter().any(|review| {
                if std::ptr::eq(*review, headgate) {
                    return false;
                }
                if review.user.as_ref().and_then(|user| user.login.as_deref()) != Some(BOT_LOGIN) {
                    return false;
                }
                if review_time(review) > review_time(headgate) {
                    return false;
                }
                let body = review.body.as_deref().unwrap_or("");
                match review.state.as_deref() {
                    Some("CHANGES_REQUESTED") => true,
                    Some("COMMENTED") => match prior_ledger(body) {
                        PriorLedger::Absent | PriorLedger::Unreadable => true,
                        PriorLedger::Findings { nonempty, .. } => nonempty,
                    },
                    // A prior APPROVED blocks when its ledger documents critical/high findings
                    // OR cannot be read (ambiguous evidence never authorizes — mirrors the
                    // submit-side downgrade). Absent stays benign: an approval without a ledger
                    // predates the ledger contract and is not evidence of a block.
                    Some("APPROVED") => matches!(
                        prior_ledger(body),
                        PriorLedger::Findings { blocking: true, .. } | PriorLedger::Unreadable
                    ),
                    _ => false,
                }
            });
            let blockers = active_blockers_from_review(
                headgate,
                &input.pr_number,
                &input.head_sha,
                input.has_prior_findings || same_head_prior_block,
            );
            if blockers.blockers > 0 {
                return GateDecision {
                    state: "failure",
                    description: "HeadGate blockers remain",
                    mirror: "none",
                    cleanup_stale_actions_reviews: None,
                    auto_merge_eligible: false,
                    reason: if blockers.ok {
                        "headgate_active_blockers"
                    } else {
                        "headgate_reconciliation_invalid"
                    },
                    warning: blockers.warning,
                    headgate_state: "APPROVED".to_string(),
                    active_blockers: blockers.blockers,
                };
            }

            // R3 (or any human-review tier): the engine enforces "human review required"
            // instead of delegating it to branch protection. A HeadGate approval alone does
            // not authorize merge; the human_approved_after_headgate branch above still grants
            // success once a human approves, and human-gate.yml flips the status independently.
            if let Some(decision) =
                human_review_tier_block(&input.risk_tier, &input.human_review_tiers, "APPROVED")
            {
                return decision;
            }

            GateDecision {
                state: "success",
                description: "HeadGate approved",
                mirror: if should_mirror_approve(
                    &input.risk_tier,
                    &input.auto_approve_tiers,
                    &input.human_review_tiers,
                ) {
                    "approve"
                } else {
                    "none"
                },
                cleanup_stale_actions_reviews: Some(true),
                auto_merge_eligible: true,
                reason: "headgate_approved_no_blockers",
                warning: None,
                headgate_state: "APPROVED".to_string(),
                active_blockers: 0,
            }
        }
        Some("COMMENTED") => {
            // COMMENTED is the normal verdict for clean R3/unclassified reviews, so the
            // reconciliation-blocker check and the human-review-tier enforcement must run here
            // too — not only on APPROVED — or both are no-ops for the real R3 flow.
            let blockers = active_blockers_from_review(
                headgate,
                &input.pr_number,
                &input.head_sha,
                input.has_prior_findings,
            );
            if blockers.blockers > 0 {
                return GateDecision {
                    state: "failure",
                    description: "HeadGate blockers remain",
                    mirror: "none",
                    cleanup_stale_actions_reviews: None,
                    auto_merge_eligible: false,
                    reason: if blockers.ok {
                        "headgate_active_blockers"
                    } else {
                        "headgate_reconciliation_invalid"
                    },
                    warning: blockers.warning,
                    headgate_state: "COMMENTED".to_string(),
                    active_blockers: blockers.blockers,
                };
            }

            if let Some(decision) =
                human_review_tier_block(&input.risk_tier, &input.human_review_tiers, "COMMENTED")
            {
                return decision;
            }

            GateDecision {
                state: "success",
                description: "HeadGate commented with no blockers",
                mirror: "none",
                cleanup_stale_actions_reviews: Some(true),
                auto_merge_eligible: false,
                reason: "headgate_commented_no_blockers",
                warning: None,
                headgate_state: "COMMENTED".to_string(),
                active_blockers: 0,
            }
        }
        state => GateDecision {
            state: "failure",
            description: "Awaiting approval (HeadGate or human)",
            mirror: "none",
            cleanup_stale_actions_reviews: None,
            auto_merge_eligible: false,
            reason: "headgate_no_approval",
            warning: None,
            headgate_state: state.unwrap_or("NONE").to_string(),
            active_blockers: 0,
        },
    }
}

pub fn should_mirror_approve(
    risk_tier: &str,
    auto_approve_tiers: &str,
    human_review_tiers: &str,
) -> bool {
    if tier_in_array(risk_tier, human_review_tiers) {
        return false;
    }
    if !auto_approve_tiers.is_empty() && auto_approve_tiers != "null" {
        return tier_in_array(risk_tier, auto_approve_tiers);
    }
    true
}

pub fn tier_in_array(tier: &str, raw: &str) -> bool {
    if raw.is_empty() || raw == "null" {
        return false;
    }

    serde_json::from_str::<Vec<String>>(raw)
        .map(|tiers| tiers.iter().any(|candidate| candidate == tier))
        .unwrap_or(false)
}

/// When the risk tier requires human review, a HeadGate-only verdict (APPROVED or COMMENTED)
/// must not authorize merge. Returns the failure decision the engine emits so the invariant is
/// enforced in code, not delegated to branch protection. `headgate_state` is the literal review
/// state for the decision's reporting field.
fn human_review_tier_block(
    risk_tier: &str,
    human_review_tiers: &str,
    headgate_state: &str,
) -> Option<GateDecision> {
    if tier_in_array(risk_tier, human_review_tiers) {
        Some(GateDecision {
            state: "failure",
            description: "Human review required for this risk tier",
            mirror: "none",
            cleanup_stale_actions_reviews: None,
            auto_merge_eligible: false,
            reason: "r3_requires_human_review",
            warning: None,
            headgate_state: headgate_state.to_string(),
            active_blockers: 0,
        })
    } else {
        None
    }
}

struct Blockers {
    ok: bool,
    blockers: usize,
    warning: Option<String>,
}

fn active_blockers_from_review(
    review: &Review,
    pr_number: &str,
    head_sha: &str,
    has_prior_findings: bool,
) -> Blockers {
    if !matches!(
        review.state.as_deref(),
        Some("APPROVED") | Some("COMMENTED")
    ) {
        return Blockers {
            ok: true,
            blockers: 0,
            warning: None,
        };
    }

    let extracted = extract_json_reconciliation(review.body.as_deref().unwrap_or_default());
    let payload = match extracted {
        Extracted::Missing => {
            // Fail closed only when the PR is known to have had prior findings: a review that
            // drops the required reconciliation block on such a PR is unreconciled state, not a
            // clean approval. When no prior findings existed (or the signal is absent), a missing
            // block is legitimately non-blocking.
            if has_prior_findings {
                return Blockers {
                    ok: false,
                    blockers: 1,
                    warning: Some(
                        "HeadGate review dropped the json-reconciliation block but prior findings existed; failing closed"
                            .to_string(),
                    ),
                };
            }
            return Blockers {
                ok: true,
                blockers: 0,
                warning: Some(
                    "HeadGate review has no json-reconciliation block; treating as no active blockers"
                        .to_string(),
                ),
            };
        }
        Extracted::Invalid(warning) => {
            return Blockers {
                ok: false,
                blockers: 1,
                warning: Some(warning),
            }
        }
        Extracted::Ok(payload) => payload,
    };

    match validate_reconciliation(&payload, pr_number, head_sha) {
        Ok(entries) => Blockers {
            ok: true,
            blockers: entries
                .iter()
                .filter(|entry| {
                    entry
                        .get("blocks_automation")
                        .and_then(Value::as_bool)
                        .unwrap_or(false)
                })
                .count(),
            warning: None,
        },
        Err(warning) => Blockers {
            ok: false,
            blockers: 1,
            warning: Some(warning),
        },
    }
}

enum Extracted {
    Ok(Value),
    Missing,
    Invalid(String),
}

fn extract_json_reconciliation(body: &str) -> Extracted {
    let mut blocks = Vec::new();
    let mut rest = body;
    while let Some(start) = rest.find("```json-reconciliation") {
        let after_marker = &rest[start + "```json-reconciliation".len()..];
        let Some(end) = after_marker.find("```") else {
            return Extracted::Invalid(
                "malformed json-reconciliation block: missing closing fence".to_string(),
            );
        };
        blocks.push(after_marker[..end].trim().to_string());
        rest = &after_marker[end + 3..];
    }

    if blocks.is_empty() {
        return Extracted::Missing;
    }
    if blocks.len() > 1 {
        return Extracted::Invalid(
            "latest HeadGate review has multiple json-reconciliation blocks".to_string(),
        );
    }

    serde_json::from_str(&blocks[0])
        .map(Extracted::Ok)
        .unwrap_or_else(|err| {
            Extracted::Invalid(format!("malformed json-reconciliation block: {err}"))
        })
}

fn validate_reconciliation<'a>(
    payload: &'a Value,
    pr_number: &str,
    head_sha: &str,
) -> Result<&'a Vec<Value>, String> {
    let object = payload
        .as_object()
        .ok_or_else(|| "json-reconciliation must be an object".to_string())?;
    if object.get("reconciliation_failed").and_then(Value::as_bool) != Some(false) {
        return Err(
            "json-reconciliation reports reconciliation_failed; leaving threads untouched"
                .to_string(),
        );
    }
    if object.get("pr").map(number_as_string).as_deref() != Some(pr_number) {
        return Err(format!(
            "json-reconciliation PR mismatch: expected {pr_number}, got {}",
            object
                .get("pr")
                .map(number_as_string)
                .unwrap_or_else(|| "null".to_string())
        ));
    }
    if object.get("head_sha").and_then(Value::as_str) != Some(head_sha) {
        return Err(
            "json-reconciliation head_sha does not match current HEAD; leaving threads untouched"
                .to_string(),
        );
    }

    let entries = object
        .get("entries")
        .and_then(Value::as_array)
        .ok_or_else(|| "json-reconciliation entries must be an array".to_string())?;

    for (index, entry) in entries.iter().enumerate() {
        validate_entry(entry, index)?;
    }

    Ok(entries)
}

fn validate_entry(entry: &Value, index: usize) -> Result<(), String> {
    let object = entry
        .as_object()
        .ok_or_else(|| format!("json-reconciliation entries[{index}] must be an object"))?;
    let status = object.get("status").and_then(Value::as_str);
    if !matches!(
        status,
        Some("RESOLVED") | Some("RETRACTED") | Some("SUPERSEDED") | Some("STILL OPEN")
    ) {
        return Err(format!(
            "json-reconciliation entries[{index}] has invalid status {}",
            object
                .get("status")
                .map(Value::to_string)
                .unwrap_or_else(|| "null".to_string())
        ));
    }
    if object
        .get("thread_id")
        .is_some_and(|value| !value.is_null() && !value.is_string())
    {
        return Err(format!(
            "json-reconciliation entries[{index}].thread_id must be a string or null"
        ));
    }
    if object
        .get("prior_finding_ref")
        .and_then(Value::as_str)
        .is_none_or(|value| value.trim().is_empty())
    {
        return Err(format!(
            "json-reconciliation entries[{index}].prior_finding_ref must be a non-empty string"
        ));
    }
    if object
        .get("automation_eligible")
        .and_then(Value::as_bool)
        .is_none()
    {
        return Err(format!(
            "json-reconciliation entries[{index}].automation_eligible must be boolean"
        ));
    }
    let Some(blocks_automation) = object.get("blocks_automation").and_then(Value::as_bool) else {
        return Err(format!(
            "json-reconciliation entries[{index}].blocks_automation must be boolean"
        ));
    };

    let automation_eligible = object
        .get("automation_eligible")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let status = status.unwrap_or_default();
    if automation_eligible && status != "RESOLVED" {
        return Err(format!(
            "json-reconciliation entries[{index}] marks {status} as automation eligible"
        ));
    }
    if matches!(status, "RESOLVED" | "RETRACTED" | "SUPERSEDED") && blocks_automation {
        return Err(format!(
            "json-reconciliation entries[{index}] marks terminal status {status} as blocking automation"
        ));
    }

    Ok(())
}

fn latest_review<'a, F>(reviews: &[&'a Review], predicate: F) -> Option<&'a Review>
where
    F: Fn(&Review) -> bool,
{
    reviews
        .iter()
        .copied()
        .filter(|review| predicate(review))
        .max_by_key(|review| review_time(review))
}

// --- prior-ledger introspection for the no-shadow rule ---------------------------------------
// Reads the hidden headgate-findings-ledger comment out of a HEADGATE-AUTHORED review body (both
// the raw and the :base64: framings). This is deliberately conservative: multiple ledgers or a
// payload that does not parse is Unreadable, and the caller treats unreadable COMMENTED evidence
// as a block. Bodies here are bot-authored (the caller filters on the HeadGate login), so this is
// not parsing attacker-controlled text.
#[derive(Debug, PartialEq, Eq)]
enum PriorLedger {
    Absent,
    Unreadable,
    Findings { nonempty: bool, blocking: bool },
}

fn prior_ledger(body: &str) -> PriorLedger {
    const MARKER: &str = "<!-- headgate-findings-ledger";
    let occurrences = body.matches(MARKER).count();
    if occurrences == 0 {
        return PriorLedger::Absent;
    }
    if occurrences > 1 {
        return PriorLedger::Unreadable;
    }
    let start = match body.find(MARKER) {
        Some(index) => index + MARKER.len(),
        None => return PriorLedger::Absent,
    };
    let rest = &body[start..];
    let end = match rest.find("-->") {
        Some(index) => index,
        None => return PriorLedger::Unreadable,
    };
    let payload = rest[..end].trim();
    let json_text = if let Some(encoded) = payload.strip_prefix(":base64:") {
        match decode_base64(encoded.trim()).and_then(|bytes| String::from_utf8(bytes).ok()) {
            Some(text) => text,
            None => return PriorLedger::Unreadable,
        }
    } else {
        payload.to_string()
    };
    let parsed: serde_json::Value = match serde_json::from_str(&json_text) {
        Ok(value) => value,
        Err(_) => return PriorLedger::Unreadable,
    };
    let Some(findings) = parsed.get("findings").and_then(|value| value.as_array()) else {
        return PriorLedger::Unreadable;
    };
    let blocking = findings.iter().any(|finding| {
        matches!(
            finding
                .get("severity")
                .and_then(|severity| severity.as_str())
                .map(str::to_ascii_lowercase)
                .as_deref(),
            Some("critical") | Some("high")
        )
    });
    PriorLedger::Findings {
        nonempty: !findings.is_empty(),
        blocking,
    }
}

fn review_time(review: &Review) -> i64 {
    review
        .submitted_at
        .as_deref()
        .map(timestamp_key)
        .unwrap_or_default()
}

fn timestamp_key(value: &str) -> i64 {
    value
        .chars()
        .filter(|character| character.is_ascii_digit())
        .collect::<String>()
        .parse()
        .unwrap_or_default()
}

fn number_as_string(value: &Value) -> String {
    value
        .as_i64()
        .map(|number| number.to_string())
        .or_else(|| value.as_u64().map(|number| number.to_string()))
        .or_else(|| value.as_str().map(ToString::to_string))
        .unwrap_or_else(|| value.to_string())
}

fn required_env(name: &'static str) -> Result<String, GateError> {
    std::env::var(name).map_err(|_| GateError::MissingEnv(name))
}

#[cfg(test)]
mod tests {
    use super::*;

    const HEAD_SHA: &str = "abc123";

    fn input(reviews: Vec<Review>) -> GateInput {
        GateInput {
            reviews,
            head_sha: HEAD_SHA.to_string(),
            pr_number: "42".to_string(),
            risk_tier: String::new(),
            auto_approve_tiers: "null".to_string(),
            human_review_tiers: "null".to_string(),
            has_prior_findings: false,
        }
    }

    fn headgate(state: &str, submitted_at: &str, body: &str) -> Review {
        Review {
            state: Some(state.to_string()),
            id: None,
            html_url: None,
            submitted_at: Some(submitted_at.to_string()),
            commit_id: Some(HEAD_SHA.to_string()),
            user: Some(User {
                login: Some(BOT_LOGIN.to_string()),
                user_type: Some("Bot".to_string()),
            }),
            body: Some(body.to_string()),
        }
    }

    fn stale_headgate(state: &str, submitted_at: &str) -> Review {
        Review {
            state: Some(state.to_string()),
            id: None,
            html_url: None,
            submitted_at: Some(submitted_at.to_string()),
            commit_id: Some("old-sha".to_string()),
            user: Some(User {
                login: Some(BOT_LOGIN.to_string()),
                user_type: Some("Bot".to_string()),
            }),
            body: None,
        }
    }

    fn human_approval(submitted_at: &str) -> Review {
        Review {
            state: Some("APPROVED".to_string()),
            id: None,
            html_url: None,
            submitted_at: Some(submitted_at.to_string()),
            commit_id: Some(HEAD_SHA.to_string()),
            user: Some(User {
                login: Some("octocat".to_string()),
                user_type: Some("User".to_string()),
            }),
            body: None,
        }
    }

    fn approved_body(entries: &str) -> String {
        format!(
            "```json-reconciliation\n{{\"pr\":42,\"head_sha\":\"{HEAD_SHA}\",\"reconciliation_failed\":false,\"entries\":[{entries}]}}\n```"
        )
    }

    fn ledger_body(findings_json: &str) -> String {
        format!(
            "<!-- headgate-findings-ledger\n{{\"schema_version\":1,\"repository\":\"o/r\",\"pr_number\":42,\"head_sha\":\"{HEAD_SHA}\",\"findings\":[{findings_json}]}}\n-->"
        )
    }

    const HIGH_FINDING: &str = r#"{"id":"GO-1","severity":"high"}"#;
    const MEDIUM_FINDING: &str = r#"{"id":"GO-2","severity":"medium"}"#;

    #[test]
    fn same_second_changes_requested_still_blocks_a_racing_approve() {
        // GitHub review timestamps are second-granular; the racing pair this rule exists for can
        // collide. Equal timestamps count as prior (fail closed).
        let decision = evaluate_gate(&input(vec![
            headgate("CHANGES_REQUESTED", "2026-04-24T10:00:00Z", ""),
            headgate(
                "APPROVED",
                "2026-04-24T10:00:00Z",
                "## Verdict: Ship It\n\nNo findings identified in this pass.",
            ),
        ]));

        assert_eq!(decision.state, "failure");
    }

    #[test]
    fn prior_commented_with_findings_blocks_a_later_unreconciled_approve() {
        // The stale-approval shape: primary COMMENT documents findings, aux empty APPROVE follows.
        let decision = evaluate_gate(&input(vec![
            headgate(
                "COMMENTED",
                "2026-04-24T10:00:00Z",
                &ledger_body(MEDIUM_FINDING),
            ),
            headgate(
                "APPROVED",
                "2026-04-24T10:02:00Z",
                "## Verdict: Ship It\n\nNo findings identified in this pass.",
            ),
        ]));

        assert_eq!(decision.state, "failure");
    }

    #[test]
    fn prior_commented_with_empty_ledger_does_not_block_a_later_approve() {
        let decision = evaluate_gate(&input(vec![
            headgate("COMMENTED", "2026-04-24T10:00:00Z", &ledger_body("")),
            headgate(
                "APPROVED",
                "2026-04-24T10:02:00Z",
                "## Verdict: Ship It\n\nNo findings identified in this pass.",
            ),
        ]));

        assert_eq!(decision.state, "success");
        assert_eq!(decision.reason, "headgate_approved_no_blockers");
    }

    #[test]
    fn prior_approved_ledger_with_blocking_finding_blocks_a_later_approve() {
        let decision = evaluate_gate(&input(vec![
            headgate(
                "APPROVED",
                "2026-04-24T10:00:00Z",
                &ledger_body(HIGH_FINDING),
            ),
            headgate(
                "APPROVED",
                "2026-04-24T10:02:00Z",
                "## Verdict: Ship It\n\nNo findings identified in this pass.",
            ),
        ]));

        assert_eq!(decision.state, "failure");
    }

    #[test]
    fn prior_approved_with_unreadable_ledger_blocks_a_later_approve() {
        // Ambiguous evidence never authorizes: an earlier approval whose ledger cannot be read
        // may hide blocking findings (mirrors the submit-side ambiguity downgrade).
        let decision = evaluate_gate(&input(vec![
            headgate(
                "APPROVED",
                "2026-04-24T10:00:00Z",
                "<!-- headgate-findings-ledger\nnot json\n-->",
            ),
            headgate(
                "APPROVED",
                "2026-04-24T10:02:00Z",
                "## Verdict: Ship It\n\nNo findings identified in this pass.",
            ),
        ]));

        assert_eq!(decision.state, "failure");
    }

    #[test]
    fn prior_commented_with_unreadable_ledger_blocks_a_later_approve() {
        let decision = evaluate_gate(&input(vec![
            headgate(
                "COMMENTED",
                "2026-04-24T10:00:00Z",
                "<!-- headgate-findings-ledger\nnot json\n-->",
            ),
            headgate(
                "APPROVED",
                "2026-04-24T10:02:00Z",
                "## Verdict: Ship It\n\nNo findings identified in this pass.",
            ),
        ]));

        assert_eq!(decision.state, "failure");
    }

    #[test]
    fn prior_ledger_reads_base64_framing() {
        let json = format!(
            "{{\"schema_version\":1,\"repository\":\"o/r\",\"pr_number\":42,\"head_sha\":\"{HEAD_SHA}\",\"findings\":[{HIGH_FINDING}]}}"
        );
        let encoded = {
            // tiny test-side encoder (alphabet identical to the decoder's)
            const ALPHABET: &[u8] =
                b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
            let bytes = json.as_bytes();
            let mut out = String::new();
            for chunk in bytes.chunks(3) {
                let b = [
                    chunk[0],
                    chunk.get(1).copied().unwrap_or(0),
                    chunk.get(2).copied().unwrap_or(0),
                ];
                let n = ((b[0] as u32) << 16) | ((b[1] as u32) << 8) | (b[2] as u32);
                out.push(ALPHABET[(n >> 18) as usize & 63] as char);
                out.push(ALPHABET[(n >> 12) as usize & 63] as char);
                out.push(if chunk.len() > 1 {
                    ALPHABET[(n >> 6) as usize & 63] as char
                } else {
                    '='
                });
                out.push(if chunk.len() > 2 {
                    ALPHABET[n as usize & 63] as char
                } else {
                    '='
                });
            }
            out
        };
        let body = format!("<!-- headgate-findings-ledger:base64:{encoded} -->");
        assert_eq!(
            prior_ledger(&body),
            PriorLedger::Findings {
                nonempty: true,
                blocking: true
            }
        );
    }

    // --- no-shadow rule (slice 1): APPROVED cannot shadow an earlier same-head CR ---
    #[test]
    fn approved_without_reconciliation_cannot_shadow_same_head_changes_requested() {
        // The stale-approval shape: a clean empty-findings approval lands after a same-head block.
        let decision = evaluate_gate(&input(vec![
            headgate("CHANGES_REQUESTED", "2026-04-24T10:00:00Z", ""),
            headgate(
                "APPROVED",
                "2026-04-24T11:00:00Z",
                "## Verdict: Ship It\n\nNo findings identified in this pass.",
            ),
        ]));

        assert_eq!(decision.state, "failure");
        assert!(
            decision.reason == "headgate_active_blockers"
                || decision.reason == "headgate_reconciliation_invalid",
            "unexpected reason: {}",
            decision.reason
        );
    }

    #[test]
    fn approved_with_valid_reconciliation_clears_same_head_block() {
        // A documented overturn (reconciliation present, no still-open entries) is legitimate.
        let decision = evaluate_gate(&input(vec![
            headgate("CHANGES_REQUESTED", "2026-04-24T10:00:00Z", ""),
            headgate("APPROVED", "2026-04-24T11:00:00Z", &approved_body("")),
        ]));

        assert_eq!(decision.state, "success");
        assert_eq!(decision.reason, "headgate_approved_no_blockers");
    }

    #[test]
    fn dismissed_changes_requested_does_not_trigger_no_shadow() {
        let decision = evaluate_gate(&input(vec![
            headgate("DISMISSED", "2026-04-24T10:00:00Z", ""),
            headgate(
                "APPROVED",
                "2026-04-24T11:00:00Z",
                "## Verdict: Ship It\n\nNo findings identified in this pass.",
            ),
        ]));

        assert_eq!(decision.state, "success");
        assert_eq!(decision.reason, "headgate_approved_no_blockers");
    }

    #[test]
    fn current_head_headgate_changes_requested_closes_gate() {
        let decision = evaluate_gate(&input(vec![
            headgate("APPROVED", "2026-04-24T10:00:00Z", &approved_body("")),
            headgate("CHANGES_REQUESTED", "2026-04-24T11:00:00Z", ""),
        ]));

        assert_eq!(decision.state, "failure");
        assert_eq!(decision.mirror, "request_changes");
        assert_eq!(decision.reason, "headgate_changes_requested");
    }

    #[test]
    fn later_headgate_approval_restores_success() {
        let mut gate = input(vec![
            headgate("CHANGES_REQUESTED", "2026-04-24T10:00:00Z", ""),
            headgate("APPROVED", "2026-04-24T11:00:00Z", &approved_body("")),
        ]);
        gate.risk_tier = "R1".to_string();
        gate.auto_approve_tiers = "[\"R0\",\"R1\",\"R2\"]".to_string();
        gate.human_review_tiers = "[\"R3\"]".to_string();

        let decision = evaluate_gate(&gate);

        assert_eq!(decision.state, "success");
        assert_eq!(decision.mirror, "approve");
        assert!(decision.auto_merge_eligible);
    }

    #[test]
    fn later_headgate_comment_does_not_cancel_approval() {
        let mut gate = input(vec![
            headgate("APPROVED", "2026-04-24T11:00:00Z", &approved_body("")),
            headgate("COMMENTED", "2026-04-24T11:01:00Z", ""),
        ]);
        gate.risk_tier = "R2".to_string();
        gate.auto_approve_tiers = "[\"R0\",\"R1\",\"R2\"]".to_string();
        gate.human_review_tiers = "[\"R3\"]".to_string();

        let decision = evaluate_gate(&gate);

        assert_eq!(decision.state, "success");
        assert_eq!(decision.reason, "headgate_approved_no_blockers");
        assert_eq!(decision.mirror, "approve");
        assert_eq!(decision.headgate_state, "APPROVED");
    }

    // Behavior change (REQ-006 / GATE-R3-NO-HUMAN-ENFORCEMENT): previously an R3 COMMENTED review
    // with no blockers satisfied the gate (state=success), delegating "R3 needs a human" entirely
    // to branch protection. The engine now enforces it: a human-review tier is not satisfied by a
    // HeadGate-only verdict. A non-human tier (below) is unaffected.
    #[test]
    fn comment_only_headgate_review_on_human_review_tier_requires_human() {
        let mut gate = input(vec![headgate("COMMENTED", "2026-04-24T11:00:00Z", "")]);
        gate.risk_tier = "R3".to_string();
        gate.auto_approve_tiers = "[\"R0\",\"R1\",\"R2\"]".to_string();
        gate.human_review_tiers = "[\"R3\"]".to_string();

        let decision = evaluate_gate(&gate);

        assert_eq!(decision.state, "failure");
        assert_eq!(decision.reason, "r3_requires_human_review");
        assert!(!decision.auto_merge_eligible);
        assert_eq!(decision.headgate_state, "COMMENTED");
    }

    #[test]
    fn comment_only_headgate_review_on_non_human_tier_satisfies_gate_without_auto_merge() {
        let mut gate = input(vec![headgate("COMMENTED", "2026-04-24T11:00:00Z", "")]);
        gate.risk_tier = "R2".to_string();
        gate.auto_approve_tiers = "[\"R0\",\"R1\",\"R2\"]".to_string();
        gate.human_review_tiers = "[\"R3\"]".to_string();

        let decision = evaluate_gate(&gate);

        assert_eq!(decision.state, "success");
        assert_eq!(decision.reason, "headgate_commented_no_blockers");
        assert_eq!(decision.mirror, "none");
        assert!(!decision.auto_merge_eligible);
        assert_eq!(decision.headgate_state, "COMMENTED");
    }

    #[test]
    fn later_headgate_comment_does_not_clear_requested_changes() {
        let decision = evaluate_gate(&input(vec![
            headgate("CHANGES_REQUESTED", "2026-04-24T11:00:00Z", ""),
            headgate("COMMENTED", "2026-04-24T11:01:00Z", ""),
        ]));

        assert_eq!(decision.state, "failure");
        assert_eq!(decision.reason, "headgate_changes_requested");
        assert_eq!(decision.mirror, "request_changes");
        assert_eq!(decision.headgate_state, "CHANGES_REQUESTED");
    }

    #[test]
    fn stale_headgate_approval_does_not_satisfy_gate() {
        let decision = evaluate_gate(&input(vec![stale_headgate(
            "APPROVED",
            "2026-04-24T11:00:00Z",
        )]));

        assert_eq!(decision.state, "failure");
        assert_eq!(decision.reason, "no_current_head_headgate_review");
    }

    #[test]
    fn active_reconciliation_blockers_keep_gate_closed() {
        let body = approved_body(
            "{\"prior_finding_ref\":\"https://github.test/comment/1\",\"thread_id\":\"thread-1\",\"status\":\"STILL OPEN\",\"rationale\":\"not fixed\",\"automation_eligible\":false,\"blocks_automation\":true}",
        );
        let decision = evaluate_gate(&input(vec![
            headgate("CHANGES_REQUESTED", "2026-04-24T10:00:00Z", ""),
            headgate("APPROVED", "2026-04-24T11:00:00Z", &body),
        ]));

        assert_eq!(decision.state, "failure");
        assert_eq!(decision.reason, "headgate_active_blockers");
    }

    #[test]
    fn malformed_reconciliation_fails_closed() {
        let decision = evaluate_gate(&input(vec![headgate(
            "APPROVED",
            "2026-04-24T11:00:00Z",
            "```json-reconciliation\n{\"threads\":[\n```",
        )]));

        assert_eq!(decision.state, "failure");
        assert_eq!(decision.reason, "headgate_reconciliation_invalid");
        assert_eq!(decision.active_blockers, 1);
    }

    #[test]
    fn human_approval_after_headgate_preserves_override() {
        let decision = evaluate_gate(&input(vec![
            headgate("CHANGES_REQUESTED", "2026-04-24T10:00:00Z", ""),
            human_approval("2026-04-24T11:00:00Z"),
        ]));

        assert_eq!(decision.state, "success");
        assert_eq!(decision.reason, "human_approved_after_headgate");
        assert_eq!(decision.cleanup_stale_actions_reviews, Some(true));
    }

    #[test]
    fn headgate_after_human_closes_gate_again() {
        let decision = evaluate_gate(&input(vec![
            human_approval("2026-04-24T10:00:00Z"),
            headgate("CHANGES_REQUESTED", "2026-04-24T11:00:00Z", ""),
        ]));

        assert_eq!(decision.state, "failure");
        assert_eq!(decision.reason, "headgate_changes_requested");
    }

    #[test]
    fn human_review_tiers_do_not_mirror_headgate_approval() {
        assert!(!should_mirror_approve(
            "R3",
            "[\"R0\",\"R1\",\"R2\",\"R3\"]",
            "[\"R3\"]"
        ));
    }

    fn r3(reviews: Vec<Review>) -> GateInput {
        let mut gate = input(reviews);
        gate.risk_tier = "R3".to_string();
        gate.auto_approve_tiers = "[\"R0\",\"R1\",\"R2\"]".to_string();
        gate.human_review_tiers = "[\"R3\"]".to_string();
        gate
    }

    // REQ-006: an R3 HeadGate APPROVED (no human) must not authorize merge.
    #[test]
    fn r3_headgate_approved_requires_human_review() {
        let decision = evaluate_gate(&r3(vec![headgate(
            "APPROVED",
            "2026-04-24T10:00:00Z",
            &approved_body(""),
        )]));
        assert_eq!(decision.state, "failure");
        assert_eq!(decision.reason, "r3_requires_human_review");
        assert!(!decision.auto_merge_eligible);
    }

    // REQ-006: the COMMENTED path is the *normal* R3 verdict and must also be enforced.
    #[test]
    fn r3_headgate_commented_requires_human_review() {
        let decision = evaluate_gate(&r3(vec![headgate("COMMENTED", "2026-04-24T10:00:00Z", "")]));
        assert_eq!(decision.state, "failure");
        assert_eq!(decision.reason, "r3_requires_human_review");
        assert!(!decision.auto_merge_eligible);
    }

    // REQ-006: a human approval after the HeadGate review still restores success on R3.
    #[test]
    fn r3_human_after_headgate_succeeds() {
        let decision = evaluate_gate(&r3(vec![
            headgate("COMMENTED", "2026-04-24T10:00:00Z", ""),
            human_approval("2026-04-24T11:00:00Z"),
        ]));
        assert_eq!(decision.state, "success");
        assert_eq!(decision.reason, "human_approved_after_headgate");
    }

    // Regression: a non-human-review tier APPROVED still succeeds and is auto-merge eligible.
    #[test]
    fn r1_headgate_approved_still_succeeds() {
        let mut gate = input(vec![headgate(
            "APPROVED",
            "2026-04-24T10:00:00Z",
            &approved_body(""),
        )]);
        gate.risk_tier = "R1".to_string();
        gate.auto_approve_tiers = "[\"R0\",\"R1\",\"R2\"]".to_string();
        gate.human_review_tiers = "[\"R3\"]".to_string();
        let decision = evaluate_gate(&gate);
        assert_eq!(decision.state, "success");
        assert!(decision.auto_merge_eligible);
    }

    // REQ-007: a COMMENTED review whose reconciliation carries blocks_automation:true fails.
    #[test]
    fn commented_with_active_blocker_closes_gate() {
        let body = approved_body(
            "{\"prior_finding_ref\":\"x\",\"thread_id\":null,\"status\":\"STILL OPEN\",\"rationale\":\"r\",\"automation_eligible\":false,\"blocks_automation\":true}",
        );
        let mut gate = input(vec![headgate("COMMENTED", "2026-04-24T10:00:00Z", &body)]);
        gate.risk_tier = "R1".to_string();
        let decision = evaluate_gate(&gate);
        assert_eq!(decision.state, "failure");
        assert_eq!(decision.reason, "headgate_active_blockers");
    }

    // REQ-007: a COMMENTED review with an invalid reconciliation block fails closed.
    #[test]
    fn commented_with_invalid_reconciliation_closes_gate() {
        let mut gate = input(vec![headgate(
            "COMMENTED",
            "2026-04-24T10:00:00Z",
            "```json-reconciliation\nnot json\n```",
        )]);
        gate.risk_tier = "R1".to_string();
        let decision = evaluate_gate(&gate);
        assert_eq!(decision.state, "failure");
        assert_eq!(decision.reason, "headgate_reconciliation_invalid");
    }

    // REQ-008: APPROVED with no reconciliation block + prior findings -> fail closed.
    #[test]
    fn approved_missing_reconciliation_with_prior_findings_closes_gate() {
        let mut gate = input(vec![headgate(
            "APPROVED",
            "2026-04-24T10:00:00Z",
            "no block here",
        )]);
        gate.risk_tier = "R1".to_string();
        gate.has_prior_findings = true;
        let decision = evaluate_gate(&gate);
        assert_eq!(decision.state, "failure");
        assert_eq!(decision.reason, "headgate_reconciliation_invalid");
    }

    // REQ-007 anti-shadow: a newer COMMENTED with an active blocker is not hidden by an older
    // APPROVED on the same head.
    #[test]
    fn newer_commented_blocker_overrides_older_approval() {
        let body = approved_body(
            "{\"prior_finding_ref\":\"x\",\"thread_id\":null,\"status\":\"STILL OPEN\",\"rationale\":\"r\",\"automation_eligible\":false,\"blocks_automation\":true}",
        );
        let mut gate = input(vec![
            headgate("APPROVED", "2026-04-24T10:00:00Z", &approved_body("")),
            headgate("COMMENTED", "2026-04-24T11:00:00Z", &body),
        ]);
        gate.risk_tier = "R1".to_string();
        let decision = evaluate_gate(&gate);
        assert_eq!(decision.state, "failure");
        assert_eq!(decision.reason, "headgate_active_blockers");
    }

    // REQ-008: APPROVED with no reconciliation block + NO prior findings -> unchanged success.
    #[test]
    fn approved_missing_reconciliation_without_prior_findings_succeeds() {
        let mut gate = input(vec![headgate(
            "APPROVED",
            "2026-04-24T10:00:00Z",
            "no block here",
        )]);
        gate.risk_tier = "R1".to_string();
        gate.has_prior_findings = false;
        let decision = evaluate_gate(&gate);
        assert_eq!(decision.state, "success");
        assert_eq!(decision.reason, "headgate_approved_no_blockers");
    }
}
