use crate::evaluate_gate::{fetch_reviews, Review};
pub use crate::util::BOT_LOGIN;
use crate::util::{env_json, extract_fence_blocks, gh_json, jptr, jstr, req_env};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

const REVIEW_THREADS_QUERY: &str = "query($owner: String!, $repo: String!, $pr: Int!) { repository(owner: $owner, name: $repo) { pullRequest(number: $pr) { reviewThreads(first: 100) { nodes { id isResolved path line comments(first: 50) { nodes { id url author { login } } } } } } } }";
const RESOLVE_THREAD_MUTATION: &str =
    "mutation($threadId: ID!) { resolveReviewThread(input: { threadId: $threadId }) { thread { id isResolved } } }";

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ReconcileInput {
    pub repo: String,
    pub pr_number: String,
    pub head_sha: String,
    pub reviews: Vec<Review>,
    pub threads: Option<Value>,
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ReconcileResult {
    pub resolved: Vec<ResolutionPlanItem>,
    pub warnings: Vec<String>,
    pub notice: Option<String>,
}
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ReconciliationPayload {
    pub pr: Value,
    pub head_sha: String,
    pub reconciliation_failed: bool,
    pub entries: Vec<ReconciliationEntry>,
}
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ReconciliationEntry {
    pub prior_finding_ref: String,
    pub thread_id: Option<String>,
    pub status: String,
    pub automation_eligible: bool,
    pub blocks_automation: bool,
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Thread {
    pub id: String,
    pub is_resolved: bool,
    pub comments: Vec<ThreadComment>,
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ThreadComment {
    pub id: String,
    pub url: String,
    pub author: String,
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ResolutionPlanItem {
    pub thread_id: String,
    pub status: String,
}
pub enum ExtractedReconciliation {
    Ok(ReconciliationPayload),
    Missing(String),
    Invalid(String),
}

pub fn input_from_env() -> Result<ReconcileInput, String> {
    let (repo, pr_number, head_sha) = (req_env("GITHUB_REPOSITORY")?, req_env("PR_NUMBER")?, req_env("HEAD_SHA")?);
    let reviews = match std::env::var("REVIEWS_JSON") {
        Ok(raw) => serde_json::from_str(&raw).map_err(|e| format!("failed to parse JSON: {e}"))?,
        Err(_) => fetch_reviews(&repo, &pr_number)?,
    };
    Ok(ReconcileInput { repo, pr_number, head_sha, reviews, threads: env_json("THREADS_JSON")? })
}

pub fn run_reconcile(input: &ReconcileInput) -> Result<ReconcileResult, String> {
    let Some(review) = input
        .reviews
        .iter()
        .filter(|r| {
            r.commit_id.as_deref() == Some(input.head_sha.as_str())
                && r.user.as_ref().and_then(|u| u.login.as_deref()) == Some(BOT_LOGIN)
        })
        .max_by_key(|r| r.submitted_at.as_deref().unwrap_or_default())
    else {
        return Ok(ReconcileResult {
            resolved: Vec::new(),
            warnings: Vec::new(),
            notice: Some("HeadGate reconciliation: no current-head HeadGate review found".into()),
        });
    };
    let payload = match extract_and_validate_reconciliation(
        review.body.as_deref().unwrap_or_default(),
        &input.pr_number,
        &input.head_sha,
    ) {
        Ok(Some(p)) => p,
        Ok(None) => {
            return Ok(ReconcileResult {
                resolved: Vec::new(),
                warnings: vec!["latest HeadGate review has no json-reconciliation block".into()],
                notice: None,
            })
        }
        Err(w) => return Ok(ReconcileResult { resolved: Vec::new(), warnings: vec![w], notice: None }),
    };
    let threads = match &input.threads {
        Some(t) => t.clone(),
        None => {
            let (owner, name) =
                input.repo.split_once('/').ok_or_else(|| format!("invalid GITHUB_REPOSITORY: {}", input.repo))?;
            gh_json(&[
                "api",
                "graphql",
                "-f",
                &format!("query={REVIEW_THREADS_QUERY}"),
                "-f",
                &format!("owner={owner}"),
                "-f",
                &format!("repo={name}"),
                "-F",
                &format!("pr={}", input.pr_number),
            ])?
        }
    };
    let (plan, warnings) = plan_thread_resolutions(&payload.entries, &flatten_threads(&threads), BOT_LOGIN);
    let mut resolved = Vec::new();
    for item in plan {
        gh_json::<Value>(&[
            "api",
            "graphql",
            "-f",
            &format!("query={RESOLVE_THREAD_MUTATION}"),
            "-f",
            &format!("threadId={}", item.thread_id),
        ])
        .map_err(|e| format!("failed to resolve thread {}: {e}", item.thread_id))?;
        resolved.push(item);
    }
    Ok(ReconcileResult { resolved, warnings, notice: None })
}

pub fn extract_json_reconciliation(body: &str) -> ExtractedReconciliation {
    if let Some(pos) = body.find("```json-reconciliation") {
        if !body[pos + 22..].contains("```") {
            return ExtractedReconciliation::Invalid(
                "malformed json-reconciliation block: missing closing fence".into(),
            );
        }
    }
    let matches = extract_fence_blocks(body, "```json-reconciliation", "```");
    if matches.is_empty() {
        return ExtractedReconciliation::Missing("latest HeadGate review has no json-reconciliation block".into());
    }
    if matches.len() > 1 {
        return ExtractedReconciliation::Invalid(
            "latest HeadGate review has multiple json-reconciliation blocks".into(),
        );
    }
    serde_json::from_str(matches[0])
        .map(ExtractedReconciliation::Ok)
        .map_err(|e| format!("malformed json-reconciliation block: {e}"))
        .unwrap_or_else(ExtractedReconciliation::Invalid)
}

pub fn extract_and_validate_reconciliation(
    body: &str,
    pr_number: &str,
    head_sha: &str,
) -> Result<Option<ReconciliationPayload>, String> {
    let p = match extract_json_reconciliation(body) {
        ExtractedReconciliation::Missing(_) => return Ok(None),
        ExtractedReconciliation::Invalid(w) => return Err(w),
        ExtractedReconciliation::Ok(p) => p,
    };
    validate_reconciliation(&p, pr_number, head_sha)?;
    Ok(Some(p))
}

pub fn validate_reconciliation(p: &ReconciliationPayload, pr_number: &str, head_sha: &str) -> Result<(), String> {
    if p.reconciliation_failed {
        return Err("json-reconciliation reports reconciliation_failed; leaving threads untouched".into());
    }
    let pr_ok = p.pr.as_u64().map(|n| n.to_string()).or_else(|| p.pr.as_str().map(str::to_string)).as_deref()
        == Some(pr_number);
    if !pr_ok || p.head_sha != head_sha {
        return Err("json-reconciliation PR or head_sha mismatch".into());
    }
    for (i, e) in p.entries.iter().enumerate() {
        let term = matches!(e.status.as_str(), "RESOLVED" | "RETRACTED" | "SUPERSEDED");
        if (!term && e.status != "STILL OPEN")
            || e.prior_finding_ref.trim().is_empty()
            || (e.automation_eligible && e.status != "RESOLVED")
            || (term && e.blocks_automation)
        {
            return Err(format!("json-reconciliation entries[{i}] invalid"));
        }
    }
    Ok(())
}

pub fn flatten_threads(resp: &Value) -> BTreeMap<String, Thread> {
    let mut map = BTreeMap::new();
    for t in
        resp.pointer("/data/repository/pullRequest/reviewThreads/nodes").and_then(Value::as_array).into_iter().flatten()
    {
        let id = jstr(t, "id").to_string();
        if id.is_empty() {
            continue;
        }
        let comments = t
            .pointer("/comments/nodes")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .map(|c| ThreadComment {
                id: jstr(c, "id").into(),
                url: jstr(c, "url").into(),
                author: jptr(c, "/author/login").into(),
            })
            .collect();
        map.insert(
            id.clone(),
            Thread { id, is_resolved: t.get("isResolved").and_then(Value::as_bool) == Some(true), comments },
        );
    }
    map
}

pub fn plan_thread_resolutions(
    entries: &[ReconciliationEntry],
    by_id: &BTreeMap<String, Thread>,
    bot_login: &str,
) -> (Vec<ResolutionPlanItem>, Vec<String>) {
    let (mut seen, mut plan, mut warnings) = (BTreeSet::new(), Vec::new(), Vec::new());
    for e in entries {
        if !matches!(e.status.as_str(), "RESOLVED" | "RETRACTED" | "SUPERSEDED") {
            continue;
        }
        let Some(tid) = e.thread_id.as_deref() else {
            warnings.push(format!("Skipping {}: terminal status has no thread_id", e.prior_finding_ref));
            continue;
        };
        if !seen.insert(tid.to_string()) {
            warnings.push(format!("Skipping duplicate entry for {tid}"));
            continue;
        }
        let Some(thread) = by_id.get(tid) else {
            warnings.push(format!("Skipping {tid}: thread not found"));
            continue;
        };
        if thread.is_resolved {
            continue;
        }
        let bots: Vec<_> = thread.comments.iter().filter(|c| c.author == bot_login).collect();
        if bots.is_empty() {
            warnings.push(format!("Skipping {tid}: no HeadGate comment"));
            continue;
        }
        if (e.prior_finding_ref.starts_with("http") || e.prior_finding_ref.starts_with("IC_"))
            && !bots.iter().any(|c| c.url == e.prior_finding_ref || c.id == e.prior_finding_ref)
        {
            warnings.push(format!("Skipping {tid}: prior_finding_ref mismatch"));
            continue;
        }
        plan.push(ResolutionPlanItem { thread_id: tid.into(), status: e.status.clone() });
    }
    (plan, warnings)
}

pub fn run_and_print(input: &ReconcileInput) -> Result<(), String> {
    let r = run_reconcile(input)?;
    if let Some(n) = r.notice {
        println!("::notice::{n}");
    }
    for w in r.warnings {
        println!("::warning::HeadGate reconciliation: {w}");
    }
    for i in &r.resolved {
        println!("::notice::HeadGate reconciliation: resolved {} ({})", i.thread_id, i.status);
    }
    println!("::notice::HeadGate reconciliation: resolved {} thread(s)", r.resolved.len());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reconciliation_plans_bot_threads_and_rejects_malformed() {
        assert!(matches!(
            extract_json_reconciliation("```json-reconciliation\n{\"pr\":["),
            ExtractedReconciliation::Invalid(_)
        ));
        let mut by_id = BTreeMap::new();
        by_id.insert(
            "T1".into(),
            Thread {
                id: "T1".into(),
                is_resolved: false,
                comments: vec![ThreadComment { id: "IC_1".into(), url: "u1".into(), author: BOT_LOGIN.into() }],
            },
        );
        let (plan, w) = plan_thread_resolutions(
            &[ReconciliationEntry {
                prior_finding_ref: "IC_1".into(),
                thread_id: Some("T1".into()),
                status: "RESOLVED".into(),
                automation_eligible: true,
                blocks_automation: false,
            }],
            &by_id,
            BOT_LOGIN,
        );
        assert!(w.is_empty() && plan.len() == 1);
    }
}
