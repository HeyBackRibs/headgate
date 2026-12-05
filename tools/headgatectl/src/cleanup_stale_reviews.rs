use crate::evaluate_gate::{fetch_reviews, parse_reviews, GateError, Review};
use std::io::Write;
use std::process::Command;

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

pub trait ReviewDismisser {
    fn dismiss_review(
        &mut self,
        repo: &str,
        pr_number: &str,
        review_id: u64,
        token: &str,
    ) -> Result<(), String>;
}

pub struct GhReviewDismisser;

impl ReviewDismisser for GhReviewDismisser {
    fn dismiss_review(
        &mut self,
        repo: &str,
        pr_number: &str,
        review_id: u64,
        token: &str,
    ) -> Result<(), String> {
        let mut child = Command::new("gh")
            .args([
                "api",
                &format!("repos/{repo}/pulls/{pr_number}/reviews/{review_id}/dismissals"),
                "--method",
                "PUT",
                "--input",
                "-",
            ])
            .env("GH_TOKEN", token)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .map_err(|err| err.to_string())?;

        child
            .stdin
            .as_mut()
            .ok_or_else(|| "failed to open gh stdin".to_string())?
            .write_all(dismissal_payload().as_bytes())
            .map_err(|err| err.to_string())?;

        let output = child.wait_with_output().map_err(|err| err.to_string())?;

        if output.status.success() {
            Ok(())
        } else {
            Err(String::from_utf8_lossy(&output.stderr).into_owned())
        }
    }
}

#[derive(Debug)]
pub enum CleanupError {
    Gate(GateError),
    MissingEnv(&'static str),
    FailedDismissals(Vec<u64>),
}

impl std::fmt::Display for CleanupError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Gate(err) => write!(formatter, "{err}"),
            Self::MissingEnv(name) => write!(formatter, "{name} is required"),
            Self::FailedDismissals(ids) => {
                let joined = ids
                    .iter()
                    .map(u64::to_string)
                    .collect::<Vec<_>>()
                    .join(", ");
                write!(
                    formatter,
                    "Failed to dismiss stale github-actions reviews: {joined}"
                )
            }
        }
    }
}

impl std::error::Error for CleanupError {}

impl From<GateError> for CleanupError {
    fn from(value: GateError) -> Self {
        Self::Gate(value)
    }
}

pub fn input_from_env() -> Result<CleanupInput, CleanupError> {
    let repo = required_env("GITHUB_REPOSITORY")?;
    let pr_number = required_env("PR_NUMBER")?;
    let head_sha = required_env("HEAD_SHA")?;
    let reviews = if let Ok(raw) = std::env::var("REVIEWS_JSON") {
        parse_reviews(&raw)?
    } else {
        fetch_reviews(&repo, &pr_number)?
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
        .filter(|review| {
            review.user.as_ref().and_then(|user| user.login.as_deref()) == Some(ACTIONS_LOGIN)
                && review.state.as_deref() == Some("CHANGES_REQUESTED")
                && review.commit_id.as_deref() != Some(head_sha)
        })
        .filter_map(review_id)
        .collect()
}

pub fn cleanup<D>(input: &CleanupInput, dismisser: &mut D) -> CleanupResult
where
    D: ReviewDismisser,
{
    let stale = stale_actions_change_requests(&input.reviews, &input.head_sha);
    let mut dismissed = Vec::new();
    let mut failed = Vec::new();
    let tokens = [
        input.github_token.as_deref().unwrap_or_default(),
        input.app_token.as_deref().unwrap_or_default(),
    ];

    for review_id in &stale {
        if dismiss_with_fallback(
            dismisser,
            &input.repo,
            &input.pr_number,
            *review_id,
            &tokens,
        ) {
            dismissed.push(*review_id);
        } else {
            failed.push(*review_id);
        }
    }

    CleanupResult {
        stale,
        dismissed,
        failed,
    }
}

pub fn run_cleanup(input: &CleanupInput) -> Result<CleanupResult, CleanupError> {
    let mut dismisser = GhReviewDismisser;
    let result = cleanup(input, &mut dismisser);
    if result.failed.is_empty() {
        Ok(result)
    } else {
        Err(CleanupError::FailedDismissals(result.failed))
    }
}

pub fn dismissal_payload() -> &'static str {
    r#"{"message":"Clearing stale HeadGate mirror after current-head approval."}"#
}

fn dismiss_with_fallback<D>(
    dismisser: &mut D,
    repo: &str,
    pr_number: &str,
    review_id: u64,
    tokens: &[&str; 2],
) -> bool
where
    D: ReviewDismisser,
{
    tokens
        .iter()
        .copied()
        .filter(|token| !token.is_empty())
        .any(|token| {
            dismisser
                .dismiss_review(repo, pr_number, review_id, token)
                .is_ok()
        })
}

fn review_id(review: &Review) -> Option<u64> {
    review.id
}

fn required_env(name: &'static str) -> Result<String, CleanupError> {
    std::env::var(name).map_err(|_| CleanupError::MissingEnv(name))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::evaluate_gate::User;

    fn review(id: u64, state: &str, commit_id: &str, login: &str) -> Review {
        let mut value = serde_json::json!({
            "id": id,
            "state": state,
            "commit_id": commit_id,
            "user": {"login": login, "type": "Bot"}
        });
        serde_json::from_value(value.take()).expect("review should deserialize")
    }

    #[test]
    fn finds_only_stale_github_actions_change_request_reviews() {
        let reviews = vec![
            review(1, "CHANGES_REQUESTED", "old", ACTIONS_LOGIN),
            review(2, "CHANGES_REQUESTED", "head", ACTIONS_LOGIN),
            review(3, "APPROVED", "old", ACTIONS_LOGIN),
            review(4, "CHANGES_REQUESTED", "old", "headgate-code-reviewer[bot]"),
        ];

        assert_eq!(stale_actions_change_requests(&reviews, "head"), vec![1]);
    }

    #[derive(Default)]
    struct MockDismisser {
        calls: Vec<(String, String, u64, String)>,
        fail_tokens: Vec<String>,
    }

    impl ReviewDismisser for MockDismisser {
        fn dismiss_review(
            &mut self,
            repo: &str,
            pr_number: &str,
            review_id: u64,
            token: &str,
        ) -> Result<(), String> {
            self.calls.push((
                repo.to_string(),
                pr_number.to_string(),
                review_id,
                token.to_string(),
            ));
            if self.fail_tokens.iter().any(|candidate| candidate == token) {
                Err("failed".to_string())
            } else {
                Ok(())
            }
        }
    }

    #[test]
    fn cleanup_uses_testable_dismisser_with_token_fallback() {
        let input = CleanupInput {
            repo: "owner/repo".to_string(),
            pr_number: "42".to_string(),
            head_sha: "head".to_string(),
            reviews: vec![review(10, "CHANGES_REQUESTED", "old", ACTIONS_LOGIN)],
            github_token: Some("github".to_string()),
            app_token: Some("app".to_string()),
        };
        let mut dismisser = MockDismisser {
            fail_tokens: vec!["github".to_string()],
            ..MockDismisser::default()
        };

        let result = cleanup(&input, &mut dismisser);

        assert_eq!(result.stale, vec![10]);
        assert_eq!(result.dismissed, vec![10]);
        assert_eq!(result.failed, Vec::<u64>::new());
        assert_eq!(dismisser.calls.len(), 2);
        assert_eq!(dismisser.calls[0].3, "github");
        assert_eq!(dismisser.calls[1].3, "app");
    }

    #[test]
    fn cleanup_reports_failed_reviews_when_all_tokens_fail() {
        let input = CleanupInput {
            repo: "owner/repo".to_string(),
            pr_number: "42".to_string(),
            head_sha: "head".to_string(),
            reviews: vec![review(11, "CHANGES_REQUESTED", "old", ACTIONS_LOGIN)],
            github_token: Some("github".to_string()),
            app_token: Some("app".to_string()),
        };
        let mut dismisser = MockDismisser {
            fail_tokens: vec!["github".to_string(), "app".to_string()],
            ..MockDismisser::default()
        };

        let result = cleanup(&input, &mut dismisser);

        assert_eq!(result.dismissed, Vec::<u64>::new());
        assert_eq!(result.failed, vec![11]);
    }

    #[test]
    fn review_without_id_is_ignored() {
        let reviews = vec![Review {
            id: None,
            html_url: None,
            state: Some("CHANGES_REQUESTED".to_string()),
            submitted_at: None,
            commit_id: Some("old".to_string()),
            user: Some(User {
                login: Some(ACTIONS_LOGIN.to_string()),
                user_type: Some("Bot".to_string()),
            }),
            body: None,
        }];

        assert_eq!(
            stale_actions_change_requests(&reviews, "head"),
            Vec::<u64>::new()
        );
    }
}
