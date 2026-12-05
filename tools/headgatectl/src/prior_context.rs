use crate::evaluate_gate::{fetch_reviews, Review};
use crate::reconcile::BOT_LOGIN;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeSet;
use std::env;
use std::fmt;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::process::Command;

fn prior_context_file() -> PathBuf {
    let dir = env::var("HEADGATE_CONTEXT_DIR").unwrap_or_else(|_| "/tmp".to_string());
    PathBuf::from(dir).join("prior_headgate_context.json")
}
pub const PRIOR_CONTEXT_THREADS_QUERY: &str = "query($owner: String!, $repo: String!, $pr: Int!) { repository(owner: $owner, name: $repo) { pullRequest(number: $pr) { reviewThreads(first: 100) { nodes { id isResolved isOutdated path line startLine diffSide comments(first: 50) { nodes { id body author { login } createdAt url } } } } } } }";

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PriorContextInput {
    pub context_file: PathBuf,
    pub repo: String,
    pub pr_number: String,
    pub head_sha: String,
    pub reviews: Option<Vec<Review>>,
    pub comments: Option<Vec<InlineComment>>,
    pub threads: Option<ThreadResponse>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct InlineComment {
    pub user: Option<CommentUser>,
    pub html_url: Option<String>,
    pub created_at: Option<String>,
    pub path: Option<String>,
    pub line: Option<u64>,
    pub start_line: Option<u64>,
    pub side: Option<String>,
    pub commit_id: Option<String>,
    pub pull_request_review_id: Option<u64>,
    pub body: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct CommentUser {
    pub login: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ThreadResponse {
    pub data: Option<ThreadData>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ThreadData {
    pub repository: Option<ThreadRepository>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ThreadRepository {
    #[serde(rename = "pullRequest")]
    pub pull_request: Option<ThreadPullRequest>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ThreadPullRequest {
    #[serde(rename = "reviewThreads")]
    pub review_threads: Option<ThreadNodes>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ThreadNodes {
    pub nodes: Vec<ReviewThread>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ReviewThread {
    pub id: String,
    #[serde(rename = "isResolved")]
    pub is_resolved: bool,
    #[serde(rename = "isOutdated")]
    pub is_outdated: bool,
    pub path: Option<String>,
    pub line: Option<u64>,
    #[serde(rename = "startLine")]
    pub start_line: Option<u64>,
    #[serde(rename = "diffSide")]
    pub diff_side: Option<String>,
    pub comments: ReviewThreadComments,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ReviewThreadComments {
    pub nodes: Vec<ReviewThreadComment>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ReviewThreadComment {
    pub id: Option<String>,
    pub body: Option<String>,
    pub author: Option<ThreadAuthor>,
    #[serde(rename = "createdAt")]
    pub created_at: Option<String>,
    pub url: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ThreadAuthor {
    pub login: Option<String>,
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
    MissingEnv(&'static str),
    InvalidRepository(String),
    InvalidPrNumber(String),
    Gh(std::io::Error),
    GhFailed(String),
    Json(serde_json::Error),
    Io(std::io::Error),
}

impl fmt::Display for PriorContextError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingEnv(name) => write!(formatter, "{name} is required"),
            Self::InvalidRepository(repo) => write!(formatter, "invalid GITHUB_REPOSITORY: {repo}"),
            Self::InvalidPrNumber(pr) => write!(formatter, "invalid PR_NUMBER: {pr}"),
            Self::Gh(err) => write!(formatter, "failed to execute gh api: {err}"),
            Self::GhFailed(stderr) => write!(formatter, "gh api failed: {stderr}"),
            Self::Json(err) => write!(formatter, "failed to parse JSON: {err}"),
            Self::Io(err) => write!(formatter, "failed to write prior context: {err}"),
        }
    }
}

impl std::error::Error for PriorContextError {}

pub fn input_from_env() -> Result<PriorContextInput, PriorContextError> {
    let context_file = PathBuf::from(required_env("CONTEXT_FILE")?);
    let repo = required_env("GITHUB_REPOSITORY")?;
    let pr_number = required_env("PR_NUMBER")?;
    let head_sha = required_env("HEAD_SHA")?;
    let reviews = env_json("REVIEWS_JSON")?;
    let comments = env_json("COMMENTS_JSON")?;
    let threads = env_json("THREADS_JSON")?;

    Ok(PriorContextInput {
        context_file,
        repo,
        pr_number,
        head_sha,
        reviews,
        comments,
        threads,
    })
}

pub fn run_prior_context(
    input: &PriorContextInput,
) -> Result<PriorReviewContext, PriorContextError> {
    let (owner, repo_name) = split_repo(&input.repo)?;
    let number = parse_pr_number(&input.pr_number)?;

    let reviews = match &input.reviews {
        Some(reviews) => reviews.clone(),
        None => fetch_reviews(&input.repo, &input.pr_number).map_err(map_gate_error)?,
    };
    let comments = match &input.comments {
        Some(comments) => comments.clone(),
        None => fetch_comments(&input.repo, &input.pr_number)?,
    };
    let threads = match &input.threads {
        Some(threads) => threads.clone(),
        None => fetch_threads(owner, repo_name, &input.pr_number)?,
    };

    let mut findings = Vec::new();
    findings.extend(review_findings(&reviews, &input.head_sha));
    findings.extend(comment_findings(&comments, &input.head_sha));
    findings.extend(thread_findings(&threads));
    let findings = trim_prior_findings(findings);
    let has_prior_findings = !findings.is_empty();

    let context = PriorReviewContext {
        pr_url: format!("https://github.com/{}/pull/{}", input.repo, input.pr_number),
        owner: owner.to_string(),
        repo: repo_name.to_string(),
        number,
        head_sha: input.head_sha.clone(),
        has_prior_findings: Some(has_prior_findings),
        reconciliation_failed: false,
        error: None,
        findings,
    };

    write_context(input, &context)?;
    Ok(context)
}

pub fn run_prior_context_fail_closed(
    input: &PriorContextInput,
    error: &str,
) -> Result<PriorReviewContext, PriorContextError> {
    let (owner, repo_name) = split_repo(&input.repo)?;
    let number = parse_pr_number(&input.pr_number)?;
    let context = PriorReviewContext {
        pr_url: format!("https://github.com/{}/pull/{}", input.repo, input.pr_number),
        owner: owner.to_string(),
        repo: repo_name.to_string(),
        number,
        head_sha: input.head_sha.clone(),
        has_prior_findings: None,
        reconciliation_failed: true,
        error: Some(error.to_string()),
        findings: Vec::new(),
    };

    write_context(input, &context)?;
    Ok(context)
}

pub fn review_findings(reviews: &[Review], head_sha: &str) -> Vec<Value> {
    reviews
        .iter()
        .filter(|review| {
            is_headgate_authored(
                review.user.as_ref().and_then(|user| user.login.as_deref()),
                review.body.as_deref(),
            )
        })
        .map(|review| {
            serde_json::json!({
                "source": "review",
                "author": review.user.as_ref().and_then(|user| user.login.clone()),
                "url": review.html_url,
                "created_at": review.submitted_at,
                "path": null,
                "line": null,
                "start_line": null,
                "diff_side": null,
                "thread_id": null,
                "is_resolved": null,
                "is_outdated": null,
                "commit_id": review.commit_id,
                "review_state": review.state,
                "status": status_for_commit(review.commit_id.as_deref(), head_sha),
                "summary": summary(review.body.as_deref().unwrap_or_default()),
            })
        })
        .collect()
}

pub fn comment_findings(comments: &[InlineComment], head_sha: &str) -> Vec<Value> {
    comments
        .iter()
        .filter(|comment| {
            is_headgate_authored(
                comment.user.as_ref().and_then(|user| user.login.as_deref()),
                comment.body.as_deref(),
            )
        })
        .map(|comment| {
            serde_json::json!({
                "source": "inline_comment",
                "author": comment.user.as_ref().and_then(|user| user.login.clone()),
                "url": comment.html_url,
                "created_at": comment.created_at,
                "path": comment.path,
                "line": comment.line,
                "start_line": comment.start_line,
                "diff_side": comment.side,
                "thread_id": null,
                "is_resolved": null,
                "is_outdated": null,
                "commit_id": comment.commit_id,
                "review_id": comment.pull_request_review_id,
                "status": status_for_commit(comment.commit_id.as_deref(), head_sha),
                "summary": summary(comment.body.as_deref().unwrap_or_default()),
            })
        })
        .collect()
}

pub fn thread_findings(response: &ThreadResponse) -> Vec<Value> {
    response
        .data
        .as_ref()
        .and_then(|data| data.repository.as_ref())
        .and_then(|repo| repo.pull_request.as_ref())
        .and_then(|pr| pr.review_threads.as_ref())
        .map(|threads| {
            threads
                .nodes
                .iter()
                .flat_map(|thread| {
                    thread.comments.nodes.iter().filter_map(|comment| {
                        if !is_headgate_authored(
                            comment.author.as_ref().and_then(|author| author.login.as_deref()),
                            comment.body.as_deref(),
                        ) {
                            return None;
                        }

                        Some(serde_json::json!({
                            "source": "thread",
                            "author": comment.author.as_ref().and_then(|author| author.login.clone()),
                            "url": comment.url,
                            "created_at": comment.created_at,
                            "path": thread.path,
                            "line": thread.line,
                            "start_line": thread.start_line,
                            "diff_side": thread.diff_side,
                            "thread_id": thread.id,
                            "is_resolved": thread.is_resolved,
                            "is_outdated": thread.is_outdated,
                            "commit_id": null,
                            "status": if thread.is_outdated { "superseded" } else { "unknown" },
                            "summary": summary(comment.body.as_deref().unwrap_or_default()),
                        }))
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

fn trim_prior_findings(findings: Vec<Value>) -> Vec<Value> {
    let mut keep = BTreeSet::new();
    let mut latest_current_head_review = None;
    let mut stale_blockers = Vec::new();

    for (index, finding) in findings.iter().enumerate() {
        let source = value_str(finding, "source");
        let status = value_str(finding, "status");
        let review_state = value_str(finding, "review_state");
        let unresolved_thread =
            source == Some("thread") && value_bool(finding, "is_resolved") == Some(false);

        if status == Some("current_head") && source == Some("review") {
            latest_current_head_review = Some(index);
        }

        if status == Some("current_head")
            && (review_state == Some("CHANGES_REQUESTED")
                || source == Some("inline_comment")
                || unresolved_thread)
        {
            keep.insert(index);
        }

        if status == Some("superseded")
            && (review_state == Some("CHANGES_REQUESTED") || unresolved_thread)
        {
            stale_blockers.push(index);
        }
    }

    if let Some(index) = latest_current_head_review {
        keep.insert(index);
    }

    for index in stale_blockers.into_iter().rev().take(5) {
        keep.insert(index);
    }

    findings
        .into_iter()
        .enumerate()
        .filter_map(|(index, finding)| keep.contains(&index).then_some(finding))
        .collect()
}

fn write_context(
    input: &PriorContextInput,
    context: &PriorReviewContext,
) -> Result<(), PriorContextError> {
    let payload = serde_json::json!({ "prior_review_context": context });
    let encoded = serde_json::to_string_pretty(&payload).map_err(PriorContextError::Json)?;
    fs::write(prior_context_file(), &encoded).map_err(PriorContextError::Io)?;

    let mut file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(&input.context_file)
        .map_err(PriorContextError::Io)?;

    writeln!(file, "\n### Prior HeadGate Context").map_err(PriorContextError::Io)?;
    if context.reconciliation_failed {
        writeln!(file, "- **Reconciliation status:** `failed`").map_err(PriorContextError::Io)?;
        writeln!(
            file,
            "- **Error:** {}",
            context.error.as_deref().unwrap_or("unknown")
        )
        .map_err(PriorContextError::Io)?;
        writeln!(file, "- **Required reviewer behavior:** fail closed by clearly marking the review as unable to reconcile prior HeadGate findings.").map_err(PriorContextError::Io)?;
    } else {
        writeln!(file, "- **Reconciliation status:** `ok`").map_err(PriorContextError::Io)?;
        writeln!(
            file,
            "- **Has prior findings:** `{}`",
            context.has_prior_findings.unwrap_or(false)
        )
        .map_err(PriorContextError::Io)?;
        writeln!(
            file,
            "- **Prior finding count:** {}",
            context.findings.len()
        )
        .map_err(PriorContextError::Io)?;
        writeln!(file, "- **Source boundary:** current PR only; do not use cross-PR memory, feedback logs, or suppressions.").map_err(PriorContextError::Io)?;
    }
    writeln!(file, "\n```json\n{encoded}\n```").map_err(PriorContextError::Io)?;
    Ok(())
}

fn fetch_comments(repo: &str, pr_number: &str) -> Result<Vec<InlineComment>, PriorContextError> {
    let output = Command::new("gh")
        .args([
            "api",
            &format!("repos/{repo}/pulls/{pr_number}/comments"),
            "--paginate",
            "--slurp",
        ])
        .output()
        .map_err(PriorContextError::Gh)?;

    if !output.status.success() {
        return Err(PriorContextError::GhFailed(
            String::from_utf8_lossy(&output.stderr).into_owned(),
        ));
    }

    let pages: Vec<Vec<InlineComment>> =
        serde_json::from_slice(&output.stdout).map_err(PriorContextError::Json)?;
    Ok(pages.into_iter().flatten().collect())
}

fn fetch_threads(
    owner: &str,
    repo_name: &str,
    pr_number: &str,
) -> Result<ThreadResponse, PriorContextError> {
    let output = Command::new("gh")
        .args([
            "api",
            "graphql",
            "-f",
            &format!("query={PRIOR_CONTEXT_THREADS_QUERY}"),
            "-f",
            &format!("owner={owner}"),
            "-f",
            &format!("repo={repo_name}"),
            "-F",
            &format!("pr={pr_number}"),
        ])
        .output()
        .map_err(PriorContextError::Gh)?;

    if !output.status.success() {
        return Err(PriorContextError::GhFailed(
            String::from_utf8_lossy(&output.stderr).into_owned(),
        ));
    }

    serde_json::from_slice(&output.stdout).map_err(PriorContextError::Json)
}

fn env_json<T>(name: &str) -> Result<Option<T>, PriorContextError>
where
    T: for<'de> Deserialize<'de>,
{
    std::env::var(name)
        .ok()
        .map(|raw| serde_json::from_str(&raw).map_err(PriorContextError::Json))
        .transpose()
}

fn map_gate_error(err: crate::evaluate_gate::GateError) -> PriorContextError {
    match err {
        crate::evaluate_gate::GateError::Gh(source) => PriorContextError::Gh(source),
        crate::evaluate_gate::GateError::GhFailed(stderr) => PriorContextError::GhFailed(stderr),
        crate::evaluate_gate::GateError::Json(source) => PriorContextError::Json(source),
        crate::evaluate_gate::GateError::MissingEnv(name) => PriorContextError::MissingEnv(name),
    }
}

fn is_headgate_authored(author: Option<&str>, body: Option<&str>) -> bool {
    author == Some(BOT_LOGIN)
        || body
            .unwrap_or_default()
            .to_ascii_lowercase()
            .contains("headgate")
}

fn status_for_commit(commit_id: Option<&str>, head_sha: &str) -> &'static str {
    match commit_id {
        Some(commit) if commit == head_sha => "current_head",
        Some("") | None => "unknown",
        Some(_) => "superseded",
    }
}

fn summary(body: &str) -> String {
    body.replace(['\r', '\n'], " ").chars().take(240).collect()
}

fn value_str<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value.get(key).and_then(Value::as_str)
}

fn value_bool(value: &Value, key: &str) -> Option<bool> {
    value.get(key).and_then(Value::as_bool)
}

fn split_repo(repo: &str) -> Result<(&str, &str), PriorContextError> {
    repo.split_once('/')
        .ok_or_else(|| PriorContextError::InvalidRepository(repo.to_string()))
}

fn parse_pr_number(raw: &str) -> Result<u64, PriorContextError> {
    raw.parse()
        .map_err(|_| PriorContextError::InvalidPrNumber(raw.to_string()))
}

fn required_env(name: &'static str) -> Result<String, PriorContextError> {
    std::env::var(name).map_err(|_| PriorContextError::MissingEnv(name))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::evaluate_gate::User;
    use crate::reconcile::validate_balanced_graphql;

    #[test]
    fn builds_review_inline_and_thread_findings_like_legacy_script() {
        let reviews = vec![Review {
            id: Some(1),
            html_url: Some("https://github.test/review/1".to_string()),
            state: Some("APPROVED".to_string()),
            submitted_at: Some("2026-04-24T10:00:00Z".to_string()),
            commit_id: Some("old".to_string()),
            user: Some(User {
                login: Some(BOT_LOGIN.to_string()),
                user_type: Some("Bot".to_string()),
            }),
            body: Some("HeadGate finding\nline two".to_string()),
        }];
        let comments = vec![InlineComment {
            user: Some(CommentUser {
                login: Some("octocat".to_string()),
            }),
            html_url: Some("https://github.test/comment/1".to_string()),
            created_at: Some("2026-04-24T10:00:00Z".to_string()),
            path: Some("file.go".to_string()),
            line: Some(10),
            start_line: None,
            side: Some("RIGHT".to_string()),
            commit_id: Some("head".to_string()),
            pull_request_review_id: Some(12),
            body: Some("HeadGate: inline finding".to_string()),
        }];
        let threads: ThreadResponse = serde_json::from_value(serde_json::json!({
            "data": {"repository": {"pullRequest": {"reviewThreads": {"nodes": [{
                "id": "thread-1",
                "isResolved": false,
                "isOutdated": true,
                "path": "file.go",
                "line": 11,
                "startLine": 10,
                "diffSide": "RIGHT",
                "comments": {"nodes": [{
                    "id": "comment-1",
                    "body": "thread body",
                    "author": {"login": BOT_LOGIN},
                    "createdAt": "2026-04-24T10:00:00Z",
                    "url": "https://github.test/comment/1"
                }]}
            }]}}}}
        }))
        .expect("threads should parse");

        let mut findings = Vec::new();
        findings.extend(review_findings(&reviews, "head"));
        findings.extend(comment_findings(&comments, "head"));
        findings.extend(thread_findings(&threads));

        assert_eq!(findings.len(), 3);
        assert_eq!(findings[0]["source"], "review");
        assert_eq!(findings[0]["status"], "superseded");
        assert_eq!(findings[1]["source"], "inline_comment");
        assert_eq!(findings[1]["status"], "current_head");
        assert_eq!(findings[2]["source"], "thread");
        assert_eq!(findings[2]["thread_id"], "thread-1");
        assert_eq!(findings[2]["status"], "superseded");
    }

    #[test]
    fn prior_context_graphql_query_is_balanced() {
        validate_balanced_graphql(PRIOR_CONTEXT_THREADS_QUERY)
            .expect("prior context thread query should be balanced");
    }

    #[test]
    fn trims_prior_context_to_active_and_reconciliation_relevant_items() {
        let findings = vec![
            serde_json::json!({
                "source": "review",
                "status": "current_head",
                "review_state": "APPROVED",
                "summary": "older approval"
            }),
            serde_json::json!({
                "source": "review",
                "status": "current_head",
                "review_state": "APPROVED",
                "summary": "latest approval"
            }),
            serde_json::json!({
                "source": "review",
                "status": "superseded",
                "review_state": "CHANGES_REQUESTED",
                "summary": "stale blocker"
            }),
            serde_json::json!({
                "source": "thread",
                "status": "superseded",
                "is_resolved": false,
                "summary": "unresolved stale thread"
            }),
            serde_json::json!({
                "source": "review",
                "status": "superseded",
                "review_state": "APPROVED",
                "summary": "old approval noise"
            }),
        ];

        let trimmed = trim_prior_findings(findings);
        let summaries: Vec<&str> = trimmed
            .iter()
            .filter_map(|finding| finding["summary"].as_str())
            .collect();

        assert_eq!(
            summaries,
            vec![
                "latest approval",
                "stale blocker",
                "unresolved stale thread"
            ]
        );
    }
}
