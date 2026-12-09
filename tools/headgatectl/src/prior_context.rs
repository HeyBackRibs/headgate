use crate::evaluate_gate::{fetch_reviews, Review};
use crate::util::{context_dir, env_json, gh_json, jptr, jstr, req_env, BOT_LOGIN};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;

pub const PRIOR_CONTEXT_THREADS_QUERY: &str = "query($owner: String!, $repo: String!, $pr: Int!) { repository(owner: $owner, name: $repo) { pullRequest(number: $pr) { reviewThreads(first: 100) { nodes { id isResolved isOutdated path line startLine diffSide comments(first: 50) { nodes { id body author { login } createdAt url } } } } } } }";

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PriorContextInput {
    pub context_file: PathBuf,
    pub repo: String,
    pub pr_number: String,
    pub head_sha: String,
    pub reviews: Option<Vec<Review>>,
    pub comments: Option<Vec<Value>>,
    pub threads: Option<Value>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct PriorReviewContext {
    pub pr_url: String,
    pub owner: String,
    pub repo: String,
    pub number: u64,
    pub head_sha: String,
    pub has_prior_findings: Option<bool>,
    pub reconciliation_failed: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    pub findings: Vec<Value>,
}

#[derive(Debug)]
pub enum PriorContextError {
    Fetch(String),
    Json(String),
    Fatal(String),
}
impl std::fmt::Display for PriorContextError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Fetch(s) | Self::Json(s) | Self::Fatal(s) => f.write_str(s),
        }
    }
}

pub fn input_from_env() -> Result<PriorContextInput, PriorContextError> {
    let req = |k| req_env(k).map_err(PriorContextError::Fatal);
    Ok(PriorContextInput {
        context_file: PathBuf::from(req("CONTEXT_FILE")?),
        repo: req("GITHUB_REPOSITORY")?,
        pr_number: req("PR_NUMBER")?,
        head_sha: req("HEAD_SHA")?,
        reviews: env_json("REVIEWS_JSON").map_err(PriorContextError::Json)?,
        comments: env_json("COMMENTS_JSON").map_err(PriorContextError::Json)?,
        threads: env_json("THREADS_JSON").map_err(PriorContextError::Json)?,
    })
}

pub fn run_prior_context(input: &PriorContextInput) -> Result<PriorReviewContext, PriorContextError> {
    let (owner, repo_name) = input
        .repo
        .split_once('/')
        .ok_or_else(|| PriorContextError::Fatal(format!("invalid GITHUB_REPOSITORY: {}", input.repo)))?;
    let number: u64 = input
        .pr_number
        .parse()
        .map_err(|_| PriorContextError::Fatal(format!("invalid PR_NUMBER: {}", input.pr_number)))?;
    let reviews = match &input.reviews {
        Some(r) => r.clone(),
        None => fetch_reviews(&input.repo, &input.pr_number).map_err(PriorContextError::Fetch)?,
    };
    let comments: Vec<Value> = match &input.comments {
        Some(c) => c.clone(),
        None => gh_json::<Vec<Vec<Value>>>(&[
            "api",
            &format!("repos/{}/pulls/{}/comments", input.repo, input.pr_number),
            "--paginate",
            "--slurp",
        ])
        .map(|p| p.into_iter().flatten().collect())
        .map_err(PriorContextError::Fetch)?,
    };
    let threads = match &input.threads {
        Some(t) => t.clone(),
        None => gh_json(&[
            "api",
            "graphql",
            "-f",
            &format!("query={PRIOR_CONTEXT_THREADS_QUERY}"),
            "-f",
            &format!("owner={owner}"),
            "-f",
            &format!("repo={repo_name}"),
            "-F",
            &format!("pr={}", input.pr_number),
        ])
        .map_err(PriorContextError::Fetch)?,
    };

    let mut raw = Vec::new();
    for r in &reviews {
        if is_hg(r.user.as_ref().and_then(|u| u.login.as_deref()), r.body.as_deref()) {
            raw.push(json!({
                "source": "review", "author": r.user.as_ref().and_then(|u| u.login.clone()),
                "url": r.html_url, "created_at": r.submitted_at, "commit_id": r.commit_id,
                "review_state": r.state, "status": status_for(r.commit_id.as_deref(), &input.head_sha),
                "summary": summary(r.body.as_deref().unwrap_or(""))
            }));
        }
    }
    for c in &comments {
        let login = jptr(c, "/user/login");
        let body = jstr(c, "body");
        if is_hg((!login.is_empty()).then_some(login), Some(body)) {
            let cid = jstr(c, "commit_id");
            raw.push(json!({
                "source": "inline_comment", "author": login, "url": c.get("html_url"), "created_at": c.get("created_at"),
                "path": c.get("path"), "line": c.get("line"), "commit_id": cid, "review_id": c.get("pull_request_review_id"),
                "status": status_for((!cid.is_empty()).then_some(cid), &input.head_sha), "summary": summary(body)
            }));
        }
    }
    for t in threads
        .pointer("/data/repository/pullRequest/reviewThreads/nodes")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let outdated = t.get("isOutdated").and_then(Value::as_bool) == Some(true);
        for c in t.pointer("/comments/nodes").and_then(Value::as_array).into_iter().flatten() {
            let login = jptr(c, "/author/login");
            let body = jstr(c, "body");
            if is_hg((!login.is_empty()).then_some(login), Some(body)) {
                raw.push(json!({
                    "source": "thread", "author": login, "url": c.get("url"), "created_at": c.get("createdAt"),
                    "path": t.get("path"), "line": t.get("line"), "thread_id": t.get("id"),
                    "is_resolved": t.get("isResolved"), "is_outdated": outdated,
                    "status": if outdated { "superseded" } else { "unknown" }, "summary": summary(body)
                }));
            }
        }
    }
    let findings = trim_findings(raw);
    let ctx = PriorReviewContext {
        pr_url: format!("https://github.com/{}/pull/{}", input.repo, input.pr_number),
        owner: owner.into(),
        repo: repo_name.into(),
        number,
        head_sha: input.head_sha.clone(),
        has_prior_findings: Some(!findings.is_empty()),
        reconciliation_failed: false,
        error: None,
        findings,
    };
    write_ctx(input, &ctx)?;
    Ok(ctx)
}

pub fn run_prior_context_fail_closed(
    input: &PriorContextInput,
    err: &str,
) -> Result<PriorReviewContext, PriorContextError> {
    let (owner, repo_name) =
        input.repo.split_once('/').ok_or_else(|| PriorContextError::Fatal("invalid repo".into()))?;
    let number: u64 = input.pr_number.parse().map_err(|_| PriorContextError::Fatal("invalid pr".into()))?;
    let ctx = PriorReviewContext {
        pr_url: format!("https://github.com/{}/pull/{}", input.repo, input.pr_number),
        owner: owner.into(),
        repo: repo_name.into(),
        number,
        head_sha: input.head_sha.clone(),
        has_prior_findings: None,
        reconciliation_failed: true,
        error: Some(err.into()),
        findings: Vec::new(),
    };
    write_ctx(input, &ctx)?;
    Ok(ctx)
}

fn trim_findings(findings: Vec<Value>) -> Vec<Value> {
    let (mut keep, mut latest_rev, mut stale) = (BTreeSet::new(), None, Vec::new());
    for (i, f) in findings.iter().enumerate() {
        let (src, st, rs) = (jstr(f, "source"), jstr(f, "status"), jstr(f, "review_state"));
        let unres = src == "thread" && f.get("is_resolved").and_then(Value::as_bool) == Some(false);
        if st == "current_head" && src == "review" {
            latest_rev = Some(i);
        }
        if st == "current_head" && (rs == "CHANGES_REQUESTED" || src == "inline_comment" || unres) {
            keep.insert(i);
        }
        if st == "superseded" && (rs == "CHANGES_REQUESTED" || unres) {
            stale.push(i);
        }
    }
    if let Some(i) = latest_rev {
        keep.insert(i);
    }
    keep.extend(stale.into_iter().rev().take(5));
    findings.into_iter().enumerate().filter_map(|(i, f)| keep.contains(&i).then_some(f)).collect()
}

fn write_ctx(input: &PriorContextInput, ctx: &PriorReviewContext) -> Result<(), PriorContextError> {
    let encoded = serde_json::to_string_pretty(&json!({ "prior_review_context": ctx }))
        .map_err(|e| PriorContextError::Json(e.to_string()))?;
    fs::write(context_dir().join("prior_headgate_context.json"), &encoded)
        .map_err(|e| PriorContextError::Fatal(e.to_string()))?;
    let mut f = OpenOptions::new()
        .create(true)
        .append(true)
        .open(&input.context_file)
        .map_err(|e| PriorContextError::Fatal(e.to_string()))?;
    writeln!(f, "\n### Prior HeadGate Context").map_err(|e| PriorContextError::Fatal(e.to_string()))?;
    if ctx.reconciliation_failed {
        writeln!(f, "- **Reconciliation status:** `failed`\n- **Error:** {}", ctx.error.as_deref().unwrap_or("unknown"))
    } else {
        writeln!(
            f,
            "- **Reconciliation status:** `ok`\n- **Has prior findings:** `{}`\n- **Prior finding count:** {}",
            ctx.has_prior_findings.unwrap_or(false),
            ctx.findings.len()
        )
    }
    .and_then(|()| writeln!(f, "\n```json\n{encoded}\n```"))
    .map_err(|e| PriorContextError::Fatal(e.to_string()))
}

fn is_hg(author: Option<&str>, body: Option<&str>) -> bool {
    author == Some(BOT_LOGIN) || body.unwrap_or("").to_ascii_lowercase().contains("headgate")
}
fn status_for(commit: Option<&str>, head: &str) -> &'static str {
    match commit {
        Some(c) if c == head => "current_head",
        Some("") | None => "unknown",
        Some(_) => "superseded",
    }
}
fn summary(b: &str) -> String {
    b.replace(['\r', '\n'], " ").chars().take(240).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fail_closed_and_prior_context_write_output() {
        let p = std::env::temp_dir().join(format!("hg-pc-{}.md", std::process::id()));
        fs::write(&p, "").unwrap();
        let inp = PriorContextInput {
            context_file: p.clone(),
            repo: "o/r".into(),
            pr_number: "42".into(),
            head_sha: "h1".into(),
            reviews: Some(vec![]),
            comments: Some(vec![]),
            threads: Some(json!({})),
        };
        assert!(!run_prior_context(&inp).unwrap().reconciliation_failed);
        assert!(run_prior_context_fail_closed(&inp, "gh err").unwrap().reconciliation_failed);
        let _ = fs::remove_file(&p);
    }
}
