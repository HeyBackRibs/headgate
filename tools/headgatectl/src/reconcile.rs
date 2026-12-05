use crate::evaluate_gate::{fetch_reviews, Review};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::io::Write;
use std::process::Command;

pub const BOT_LOGIN: &str = "headgate-code-reviewer[bot]";
const TERMINAL_STATUSES: &[&str] = &["RESOLVED", "RETRACTED", "SUPERSEDED"];
const VALID_STATUSES: &[&str] = &["RESOLVED", "RETRACTED", "SUPERSEDED", "STILL OPEN"];

pub const REVIEW_THREADS_QUERY: &str = "query($owner: String!, $repo: String!, $pr: Int!) { repository(owner: $owner, name: $repo) { pullRequest(number: $pr) { reviewThreads(first: 100) { nodes { id isResolved path line comments(first: 50) { nodes { id url author { login } } } } } } } }";
pub const RESOLVE_THREAD_MUTATION: &str = "mutation($threadId: ID!) { resolveReviewThread(input: { threadId: $threadId }) { thread { id isResolved } } }";

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ReconcileInput {
    pub repo: String,
    pub pr_number: String,
    pub head_sha: String,
    pub reviews: Vec<Review>,
    pub threads: Option<GraphqlThreadsResponse>,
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

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct GraphqlThreadsResponse {
    pub data: Option<GraphqlData>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct GraphqlData {
    pub repository: Option<GraphqlRepository>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct GraphqlRepository {
    #[serde(rename = "pullRequest")]
    pub pull_request: Option<GraphqlPullRequest>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct GraphqlPullRequest {
    #[serde(rename = "reviewThreads")]
    pub review_threads: Option<GraphqlReviewThreads>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct GraphqlReviewThreads {
    pub nodes: Vec<GraphqlThread>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct GraphqlThread {
    pub id: String,
    #[serde(rename = "isResolved")]
    pub is_resolved: bool,
    pub path: Option<String>,
    pub line: Option<u64>,
    pub comments: GraphqlThreadComments,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct GraphqlThreadComments {
    pub nodes: Vec<GraphqlComment>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct GraphqlComment {
    pub id: String,
    pub url: String,
    pub author: Option<GraphqlAuthor>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct GraphqlAuthor {
    pub login: Option<String>,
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

pub trait ThreadResolver {
    fn resolve_thread(&mut self, thread_id: &str) -> Result<(), String>;
}

pub struct GhThreadResolver;

impl ThreadResolver for GhThreadResolver {
    fn resolve_thread(&mut self, thread_id: &str) -> Result<(), String> {
        let output = Command::new("gh")
            .args([
                "api",
                "graphql",
                "-f",
                &format!("query={RESOLVE_THREAD_MUTATION}"),
                "-f",
                &format!("threadId={thread_id}"),
            ])
            .output()
            .map_err(|err| err.to_string())?;

        if output.status.success() {
            Ok(())
        } else {
            Err(String::from_utf8_lossy(&output.stderr).into_owned())
        }
    }
}

#[derive(Debug)]
pub enum ReconcileError {
    MissingEnv(&'static str),
    Gh(std::io::Error),
    GhFailed(String),
    Json(serde_json::Error),
    InvalidRepository(String),
    ResolveFailed { thread_id: String, message: String },
}

impl fmt::Display for ReconcileError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingEnv(name) => write!(formatter, "{name} is required"),
            Self::Gh(err) => write!(formatter, "failed to execute gh api: {err}"),
            Self::GhFailed(stderr) => write!(formatter, "gh api failed: {stderr}"),
            Self::Json(err) => write!(formatter, "failed to parse JSON: {err}"),
            Self::InvalidRepository(repo) => write!(formatter, "invalid GITHUB_REPOSITORY: {repo}"),
            Self::ResolveFailed { thread_id, message } => {
                write!(formatter, "failed to resolve thread {thread_id}: {message}")
            }
        }
    }
}

impl std::error::Error for ReconcileError {}

impl From<serde_json::Error> for ReconcileError {
    fn from(value: serde_json::Error) -> Self {
        Self::Json(value)
    }
}

pub enum ExtractedReconciliation {
    Ok(ReconciliationPayload),
    Missing(String),
    Invalid(String),
}

pub fn input_from_env() -> Result<ReconcileInput, ReconcileError> {
    let repo = required_env("GITHUB_REPOSITORY")?;
    let pr_number = required_env("PR_NUMBER")?;
    let head_sha = required_env("HEAD_SHA")?;
    let reviews = if let Ok(raw) = std::env::var("REVIEWS_JSON") {
        serde_json::from_str(&raw)?
    } else {
        fetch_reviews(&repo, &pr_number).map_err(|err| match err {
            crate::evaluate_gate::GateError::Gh(source) => ReconcileError::Gh(source),
            crate::evaluate_gate::GateError::GhFailed(stderr) => ReconcileError::GhFailed(stderr),
            crate::evaluate_gate::GateError::Json(source) => ReconcileError::Json(source),
            crate::evaluate_gate::GateError::MissingEnv(name) => ReconcileError::MissingEnv(name),
        })?
    };
    let threads = if let Ok(raw) = std::env::var("THREADS_JSON") {
        Some(serde_json::from_str(&raw)?)
    } else {
        None
    };

    Ok(ReconcileInput {
        repo,
        pr_number,
        head_sha,
        reviews,
        threads,
    })
}

pub fn run_reconcile(input: &ReconcileInput) -> Result<ReconcileResult, ReconcileError> {
    let Some(review) = latest_headgate_review(&input.reviews, &input.head_sha) else {
        return Ok(ReconcileResult {
            resolved: Vec::new(),
            warnings: Vec::new(),
            notice: Some(
                "HeadGate reconciliation: no current-head HeadGate review found".to_string(),
            ),
        });
    };

    let extracted = extract_json_reconciliation(review.body.as_deref().unwrap_or_default());
    let payload = match extracted {
        ExtractedReconciliation::Ok(payload) => payload,
        ExtractedReconciliation::Missing(warning) | ExtractedReconciliation::Invalid(warning) => {
            return Ok(ReconcileResult {
                resolved: Vec::new(),
                warnings: vec![warning],
                notice: None,
            });
        }
    };

    if let Err(warning) = validate_reconciliation(&payload, &input.pr_number, &input.head_sha) {
        return Ok(ReconcileResult {
            resolved: Vec::new(),
            warnings: vec![warning],
            notice: None,
        });
    }

    let threads = match &input.threads {
        Some(threads) => threads.clone(),
        None => {
            let (owner, repo_name) = split_repo(&input.repo)?;
            fetch_threads(owner, repo_name, &input.pr_number)?
        }
    };
    let thread_by_id = flatten_threads(&threads);
    let (plan, warnings) = plan_thread_resolutions(&payload.entries, &thread_by_id, BOT_LOGIN);
    let mut resolver = GhThreadResolver;
    let mut resolved = Vec::new();

    for item in plan {
        match resolver.resolve_thread(&item.thread_id) {
            Ok(()) => resolved.push(item),
            Err(err) => {
                return Err(ReconcileError::ResolveFailed {
                    thread_id: item.thread_id,
                    message: err,
                })
            }
        }
    }

    Ok(ReconcileResult {
        resolved,
        warnings,
        notice: None,
    })
}

pub fn extract_json_reconciliation(body: &str) -> ExtractedReconciliation {
    let mut matches = Vec::new();
    let mut rest = body;
    let start_marker = "```json-reconciliation";
    let end_marker = "```";

    while let Some(start) = rest.find(start_marker) {
        let after_start = &rest[start + start_marker.len()..];
        if let Some(end) = after_start.find(end_marker) {
            matches.push(after_start[..end].trim().to_string());
            rest = &after_start[end + end_marker.len()..];
        } else {
            matches.push(after_start.trim().to_string());
            break;
        }
    }

    if matches.is_empty() {
        return ExtractedReconciliation::Missing(
            "latest HeadGate review has no json-reconciliation block".to_string(),
        );
    }
    if matches.len() > 1 {
        return ExtractedReconciliation::Invalid(
            "latest HeadGate review has multiple json-reconciliation blocks".to_string(),
        );
    }

    match serde_json::from_str::<ReconciliationPayload>(&matches[0]) {
        Ok(payload) => ExtractedReconciliation::Ok(payload),
        Err(err) => {
            ExtractedReconciliation::Invalid(format!("malformed json-reconciliation block: {err}"))
        }
    }
}

pub fn validate_reconciliation(
    payload: &ReconciliationPayload,
    pr_number: &str,
    head_sha: &str,
) -> Result<(), String> {
    if payload.reconciliation_failed {
        return Err(
            "json-reconciliation reports reconciliation_failed; leaving threads untouched"
                .to_string(),
        );
    }
    if reconciliation_pr_number(&payload.pr).as_deref() != Some(pr_number) {
        return Err(format!(
            "json-reconciliation PR mismatch: expected {pr_number}, got {}",
            payload.pr
        ));
    }
    if payload.head_sha != head_sha {
        return Err(
            "json-reconciliation head_sha does not match current HEAD; leaving threads untouched"
                .to_string(),
        );
    }

    for (index, entry) in payload.entries.iter().enumerate() {
        if !VALID_STATUSES.contains(&entry.status.as_str()) {
            return Err(format!(
                "json-reconciliation entries[{index}] has invalid status {:?}",
                entry.status
            ));
        }
        if entry.prior_finding_ref.trim().is_empty() {
            return Err(format!(
                "json-reconciliation entries[{index}].prior_finding_ref must be a non-empty string"
            ));
        }
        if entry.automation_eligible && entry.status != "RESOLVED" {
            return Err(format!(
                "json-reconciliation entries[{index}] marks {} as automation eligible",
                entry.status
            ));
        }
        if is_terminal(&entry.status) && entry.blocks_automation {
            return Err(format!(
                "json-reconciliation entries[{index}] marks terminal status {} as blocking automation",
                entry.status
            ));
        }
    }

    Ok(())
}

pub fn flatten_threads(response: &GraphqlThreadsResponse) -> BTreeMap<String, Thread> {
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
                .map(|thread| {
                    (
                        thread.id.clone(),
                        Thread {
                            id: thread.id.clone(),
                            is_resolved: thread.is_resolved,
                            comments: thread
                                .comments
                                .nodes
                                .iter()
                                .map(|comment| ThreadComment {
                                    id: comment.id.clone(),
                                    url: comment.url.clone(),
                                    author: comment
                                        .author
                                        .as_ref()
                                        .and_then(|author| author.login.clone())
                                        .unwrap_or_default(),
                                })
                                .collect(),
                        },
                    )
                })
                .collect()
        })
        .unwrap_or_default()
}

pub fn plan_thread_resolutions(
    entries: &[ReconciliationEntry],
    thread_by_id: &BTreeMap<String, Thread>,
    bot_login: &str,
) -> (Vec<ResolutionPlanItem>, Vec<String>) {
    let mut seen = BTreeSet::new();
    let mut plan = Vec::new();
    let mut warnings = Vec::new();

    for entry in entries {
        if !is_terminal(&entry.status) {
            continue;
        }
        let Some(thread_id) = entry.thread_id.as_deref() else {
            warnings.push(format!(
                "Skipping {}: terminal status has no thread_id",
                entry.prior_finding_ref
            ));
            continue;
        };
        if !seen.insert(thread_id.to_string()) {
            warnings.push(format!(
                "Skipping duplicate terminal entry for thread {thread_id}"
            ));
            continue;
        }

        let Some(thread) = thread_by_id.get(thread_id) else {
            warnings.push(format!(
                "Skipping {thread_id}: thread not found on current PR"
            ));
            continue;
        };
        if thread.is_resolved {
            continue;
        }

        let bot_comments = thread
            .comments
            .iter()
            .filter(|comment| comment.author == bot_login)
            .collect::<Vec<_>>();
        if bot_comments.is_empty() {
            warnings.push(format!(
                "Skipping {thread_id}: thread has no HeadGate-authored comment"
            ));
            continue;
        }
        if entry.prior_finding_ref.starts_with("http") || entry.prior_finding_ref.starts_with("IC_")
        {
            let matches_comment = bot_comments.iter().any(|comment| {
                comment.url == entry.prior_finding_ref || comment.id == entry.prior_finding_ref
            });
            if !matches_comment {
                warnings.push(format!(
                    "Skipping {thread_id}: prior_finding_ref does not match a HeadGate thread comment"
                ));
                continue;
            }
        }

        plan.push(ResolutionPlanItem {
            thread_id: thread_id.to_string(),
            status: entry.status.clone(),
        });
    }

    (plan, warnings)
}

pub fn latest_headgate_review<'a>(reviews: &'a [Review], head_sha: &str) -> Option<&'a Review> {
    reviews
        .iter()
        .filter(|review| {
            review.commit_id.as_deref() == Some(head_sha)
                && review.user.as_ref().and_then(|user| user.login.as_deref()) == Some(BOT_LOGIN)
        })
        .max_by_key(|review| review.submitted_at.as_deref().unwrap_or_default())
}

pub fn validate_balanced_graphql(query: &str) -> Result<(), String> {
    let mut depth = 0usize;
    for (index, ch) in query.chars().enumerate() {
        match ch {
            '{' => depth += 1,
            '}' => {
                if depth == 0 {
                    return Err(format!("unmatched closing brace at byte {index}"));
                }
                depth -= 1;
            }
            _ => {}
        }
    }
    if depth == 0 {
        Ok(())
    } else {
        Err("missing closing brace".to_string())
    }
}

fn fetch_threads(
    owner: &str,
    repo_name: &str,
    pr_number: &str,
) -> Result<GraphqlThreadsResponse, ReconcileError> {
    let output = Command::new("gh")
        .args([
            "api",
            "graphql",
            "-f",
            &format!("query={REVIEW_THREADS_QUERY}"),
            "-f",
            &format!("owner={owner}"),
            "-f",
            &format!("repo={repo_name}"),
            "-F",
            &format!("pr={pr_number}"),
        ])
        .output()
        .map_err(ReconcileError::Gh)?;

    if !output.status.success() {
        return Err(ReconcileError::GhFailed(
            String::from_utf8_lossy(&output.stderr).into_owned(),
        ));
    }

    serde_json::from_slice(&output.stdout).map_err(ReconcileError::Json)
}

pub fn resolve_with<R: ThreadResolver>(
    plan: &[ResolutionPlanItem],
    resolver: &mut R,
) -> (Vec<ResolutionPlanItem>, Vec<String>) {
    let mut resolved = Vec::new();
    let mut warnings = Vec::new();

    for item in plan {
        match resolver.resolve_thread(&item.thread_id) {
            Ok(()) => resolved.push(item.clone()),
            Err(err) => warnings.push(format!("Failed to resolve {}: {err}", item.thread_id)),
        }
    }

    (resolved, warnings)
}

pub fn run_and_print(input: &ReconcileInput) -> Result<(), ReconcileError> {
    let result = run_reconcile(input)?;
    if let Some(notice) = result.notice {
        println!("::notice::{notice}");
    }
    for warning in result.warnings {
        println!("::warning::HeadGate reconciliation: {warning}");
    }
    for item in &result.resolved {
        println!(
            "::notice::HeadGate reconciliation: resolved thread {} ({})",
            item.thread_id, item.status
        );
    }
    println!(
        "::notice::HeadGate reconciliation: resolved {} thread(s)",
        result.resolved.len()
    );
    Ok(())
}

pub fn write_gh_graphql_input(mut writer: impl Write, query: &str) -> std::io::Result<()> {
    writer.write_all(query.as_bytes())
}

fn split_repo(repo: &str) -> Result<(&str, &str), ReconcileError> {
    repo.split_once('/')
        .ok_or_else(|| ReconcileError::InvalidRepository(repo.to_string()))
}

fn is_terminal(status: &str) -> bool {
    TERMINAL_STATUSES.contains(&status)
}

fn required_env(name: &'static str) -> Result<String, ReconcileError> {
    std::env::var(name).map_err(|_| ReconcileError::MissingEnv(name))
}

fn reconciliation_pr_number(value: &Value) -> Option<String> {
    value
        .as_u64()
        .map(|number| number.to_string())
        .or_else(|| value.as_str().map(ToString::to_string))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::evaluate_gate::User;

    fn review(id: u64, submitted_at: &str, commit_id: &str) -> Review {
        Review {
            id: Some(id),
            html_url: None,
            state: Some("APPROVED".to_string()),
            submitted_at: Some(submitted_at.to_string()),
            commit_id: Some(commit_id.to_string()),
            user: Some(User {
                login: Some(BOT_LOGIN.to_string()),
                user_type: Some("Bot".to_string()),
            }),
            body: None,
        }
    }

    #[test]
    fn malformed_json_reconciliation_fails_closed() {
        match extract_json_reconciliation("```json-reconciliation\n{\"pr\":\n```") {
            ExtractedReconciliation::Invalid(warning) => assert!(warning.contains("malformed")),
            _ => panic!("expected invalid reconciliation"),
        }
    }

    #[test]
    fn schema_validation_rejects_stale_head_sha() {
        let payload = ReconciliationPayload {
            pr: Value::from(42),
            head_sha: "old".to_string(),
            reconciliation_failed: false,
            entries: Vec::new(),
        };

        let result = validate_reconciliation(&payload, "42", "abc123");

        assert!(result.expect_err("schema should fail").contains("head_sha"));
    }

    #[test]
    fn schema_validation_rejects_still_open_automation_eligibility() {
        let payload = ReconciliationPayload {
            pr: Value::from(42),
            head_sha: "abc123".to_string(),
            reconciliation_failed: false,
            entries: vec![ReconciliationEntry {
                prior_finding_ref: "https://github.test/comment/1".to_string(),
                thread_id: Some("thread-1".to_string()),
                status: "STILL OPEN".to_string(),
                automation_eligible: true,
                blocks_automation: true,
            }],
        };

        let result = validate_reconciliation(&payload, "42", "abc123");

        assert!(result
            .expect_err("schema should fail")
            .contains("STILL OPEN"));
    }

    #[test]
    fn schema_validation_rejects_terminal_statuses_that_block_automation() {
        let payload = ReconciliationPayload {
            pr: Value::from(42),
            head_sha: "abc123".to_string(),
            reconciliation_failed: false,
            entries: vec![ReconciliationEntry {
                prior_finding_ref: "https://github.test/comment/1".to_string(),
                thread_id: Some("thread-1".to_string()),
                status: "RETRACTED".to_string(),
                automation_eligible: false,
                blocks_automation: true,
            }],
        };

        let result = validate_reconciliation(&payload, "42", "abc123");

        assert!(result
            .expect_err("schema should fail")
            .contains("blocking automation"));
    }

    #[test]
    fn plans_only_terminal_statuses_with_matching_headgate_thread_comments() {
        let threads: GraphqlThreadsResponse = serde_json::from_value(serde_json::json!({
            "data": {"repository": {"pullRequest": {"reviewThreads": {"nodes": [{
                "id": "thread-1",
                "isResolved": false,
                "path": "file.go",
                "line": 10,
                "comments": {"nodes": [{
                    "id": "comment-1",
                    "url": "https://github.test/comment/1",
                    "author": {"login": BOT_LOGIN}
                }]}
            }, {
                "id": "thread-2",
                "isResolved": false,
                "path": "file.go",
                "line": 20,
                "comments": {"nodes": [{
                    "id": "comment-2",
                    "url": "https://github.test/comment/2",
                    "author": {"login": "octocat"}
                }]}
            }]}}}}
        }))
        .expect("threads should parse");
        let thread_by_id = flatten_threads(&threads);

        let (plan, warnings) = plan_thread_resolutions(
            &[
                ReconciliationEntry {
                    prior_finding_ref: "https://github.test/comment/1".to_string(),
                    thread_id: Some("thread-1".to_string()),
                    status: "RESOLVED".to_string(),
                    automation_eligible: true,
                    blocks_automation: false,
                },
                ReconciliationEntry {
                    prior_finding_ref: "https://github.test/comment/2".to_string(),
                    thread_id: Some("thread-2".to_string()),
                    status: "RETRACTED".to_string(),
                    automation_eligible: false,
                    blocks_automation: false,
                },
                ReconciliationEntry {
                    prior_finding_ref: "https://github.test/comment/3".to_string(),
                    thread_id: Some("thread-3".to_string()),
                    status: "SUPERSEDED".to_string(),
                    automation_eligible: false,
                    blocks_automation: false,
                },
                ReconciliationEntry {
                    prior_finding_ref: "https://github.test/comment/4".to_string(),
                    thread_id: Some("thread-4".to_string()),
                    status: "STILL OPEN".to_string(),
                    automation_eligible: false,
                    blocks_automation: true,
                },
            ],
            &thread_by_id,
            BOT_LOGIN,
        );

        assert_eq!(
            plan,
            vec![ResolutionPlanItem {
                thread_id: "thread-1".to_string(),
                status: "RESOLVED".to_string()
            }]
        );
        assert_eq!(warnings.len(), 2);
        assert!(warnings.join("\n").contains("no HeadGate-authored comment"));
        assert!(warnings.join("\n").contains("thread not found"));
    }

    #[test]
    fn already_resolved_threads_are_idempotent_no_ops() {
        let mut threads = BTreeMap::new();
        threads.insert(
            "thread-1".to_string(),
            Thread {
                id: "thread-1".to_string(),
                is_resolved: true,
                comments: vec![ThreadComment {
                    id: "comment-1".to_string(),
                    url: "https://github.test/comment/1".to_string(),
                    author: BOT_LOGIN.to_string(),
                }],
            },
        );

        let (plan, warnings) = plan_thread_resolutions(
            &[ReconciliationEntry {
                prior_finding_ref: "https://github.test/comment/1".to_string(),
                thread_id: Some("thread-1".to_string()),
                status: "RESOLVED".to_string(),
                automation_eligible: true,
                blocks_automation: false,
            }],
            &threads,
            BOT_LOGIN,
        );

        assert_eq!(plan, Vec::<ResolutionPlanItem>::new());
        assert_eq!(warnings, Vec::<String>::new());
    }

    #[test]
    fn latest_headgate_review_is_scoped_to_current_head() {
        let reviews = vec![
            review(1, "2026-04-24T10:00:00Z", "old"),
            review(2, "2026-04-24T09:00:00Z", "abc123"),
            review(3, "2026-04-24T11:00:00Z", "abc123"),
        ];

        let selected = latest_headgate_review(&reviews, "abc123").expect("review should exist");

        assert_eq!(selected.id, Some(3));
    }

    #[test]
    fn graphql_queries_are_balanced() {
        validate_balanced_graphql(REVIEW_THREADS_QUERY).expect("thread query should be balanced");
        validate_balanced_graphql(RESOLVE_THREAD_MUTATION)
            .expect("resolve mutation should be balanced");
        assert!(validate_balanced_graphql("query { repository { name } } }")
            .expect_err("query should fail")
            .contains("unmatched closing brace"));
    }
}
