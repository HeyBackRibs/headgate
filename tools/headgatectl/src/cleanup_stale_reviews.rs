use crate::evaluate_gate::{fetch_reviews, parse_reviews, Review};
use crate::util::req_env;
use std::io::Write;
use std::process::{Command, Stdio};

const ACTIONS_LOGIN: &str = "github-actions[bot]";

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CleanupInput {
    pub repo: String,
    pub pr_number: String,
    pub head_sha: String,
    pub reviews: Vec<Review>,
    pub github_token: Option<String>,
    pub app_token: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CleanupResult {
    pub stale: Vec<u64>,
    pub dismissed: Vec<u64>,
    pub failed: Vec<u64>,
}

pub fn input_from_env() -> Result<CleanupInput, String> {
    let (repo, pr_number, head_sha) = (req_env("GITHUB_REPOSITORY")?, req_env("PR_NUMBER")?, req_env("HEAD_SHA")?);
    let reviews = match std::env::var("REVIEWS_JSON") {
        Ok(raw) => parse_reviews(&raw)?,
        Err(_) => fetch_reviews(&repo, &pr_number)?,
    };
    Ok(CleanupInput {
        repo,
        pr_number,
        head_sha,
        reviews,
        github_token: std::env::var("GH_TOKEN").ok(),
        app_token: std::env::var("APP_TOKEN").ok(),
    })
}

pub fn stale_actions_change_requests(reviews: &[Review], head_sha: &str) -> Vec<u64> {
    reviews
        .iter()
        .filter(|r| {
            r.user.as_ref().and_then(|u| u.login.as_deref()) == Some(ACTIONS_LOGIN)
                && r.state.as_deref() == Some("CHANGES_REQUESTED")
                && r.commit_id.as_deref() != Some(head_sha)
        })
        .filter_map(|r| r.id)
        .collect()
}

pub fn run_cleanup(input: &CleanupInput) -> Result<CleanupResult, String> {
    let stale = stale_actions_change_requests(&input.reviews, &input.head_sha);
    let (mut dismissed, mut failed) = (Vec::new(), Vec::new());
    let tokens = [input.github_token.as_deref().unwrap_or(""), input.app_token.as_deref().unwrap_or("")];
    for &id in &stale {
        let ep = format!("repos/{}/pulls/{}/reviews/{id}/dismissals", input.repo, input.pr_number);
        let ok = tokens.iter().copied().filter(|t| !t.is_empty()).any(|tok| {
            let Ok(mut ch) = Command::new("gh")
                .args(["api", &ep, "--method", "PUT", "--input", "-"])
                .env("GH_TOKEN", tok)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
            else {
                return false;
            };
            if let Some(mut sin) = ch.stdin.take() {
                let _ = sin.write_all(br#"{"message":"Clearing stale HeadGate mirror after current-head approval."}"#);
            }
            ch.wait().is_ok_and(|s| s.success())
        });
        if ok {
            dismissed.push(id)
        } else {
            failed.push(id)
        }
    }
    if failed.is_empty() {
        Ok(CleanupResult { stale, dismissed, failed })
    } else {
        Err(format!("Failed to dismiss stale reviews: {failed:?}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::evaluate_gate::User;

    #[test]
    fn selects_only_stale_actions_change_requests() {
        let mk = |id, st: &str, sha: &str, login: &str| Review {
            id: Some(id),
            html_url: None,
            state: Some(st.into()),
            submitted_at: None,
            commit_id: Some(sha.into()),
            user: Some(User { login: Some(login.into()), user_type: Some("Bot".into()) }),
            body: None,
        };
        let revs = vec![
            mk(1, "CHANGES_REQUESTED", "old", ACTIONS_LOGIN),
            mk(2, "CHANGES_REQUESTED", "head", ACTIONS_LOGIN),
            mk(3, "APPROVED", "old", ACTIONS_LOGIN),
            mk(4, "CHANGES_REQUESTED", "old", "headgate-code-reviewer[bot]"),
        ];
        assert_eq!(stale_actions_change_requests(&revs, "head"), vec![1]);
    }
}
