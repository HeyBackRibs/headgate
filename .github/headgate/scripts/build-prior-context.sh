#!/usr/bin/env bash
set -euo pipefail

: "${CONTEXT_FILE:?CONTEXT_FILE is required}"
: "${PR_NUMBER:?PR_NUMBER is required}"
: "${HEAD_SHA:?HEAD_SHA is required}"
: "${GITHUB_REPOSITORY:?GITHUB_REPOSITORY is required}"

PRIOR_CONTEXT_FILE="/tmp/prior_headgate_context.json"
BOT_LOGIN="headgate-code-reviewer[bot]"
OWNER="${GITHUB_REPOSITORY%%/*}"
REPO_NAME="${GITHUB_REPOSITORY#*/}"
PRIOR_CONTEXT_STATUS="ok"
PRIOR_CONTEXT_ERROR=""

write_failed_context() {
  local error="$1"

  jq -n \
    --arg pr_url "https://github.com/$GITHUB_REPOSITORY/pull/$PR_NUMBER" \
    --arg owner "$OWNER" \
    --arg repo "$REPO_NAME" \
    --argjson number "$PR_NUMBER" \
    --arg head_sha "$HEAD_SHA" \
    --arg error "$error" \
    '{prior_review_context: {pr_url: $pr_url, owner: $owner, repo: $repo, number: $number, head_sha: $head_sha, has_prior_findings: null, reconciliation_failed: true, error: $error, findings: []}}' \
    > "$PRIOR_CONTEXT_FILE"

  {
    printf '\n### Prior HeadGate Context\n'
    echo "- **Reconciliation status:** \`failed\`"
    echo "- **Error:** $error"
    echo "- **Required reviewer behavior:** fail closed by clearly marking the review as unable to reconcile prior HeadGate findings."
    echo ""
    echo '```json'
    cat "$PRIOR_CONTEXT_FILE"
    echo '```'
  } >> "$CONTEXT_FILE"
}

# shellcheck disable=SC2016 # GraphQL variables are expanded by gh, not shell.
THREAD_QUERY='query($owner: String!, $repo: String!, $pr: Int!) { repository(owner: $owner, name: $repo) { pullRequest(number: $pr) { reviewThreads(first: 100) { nodes { id isResolved isOutdated path line startLine diffSide comments(first: 50) { nodes { id body author { login } createdAt url } } } } } } }'

if ! REVIEWS_JSON=$(gh api --paginate "repos/$GITHUB_REPOSITORY/pulls/$PR_NUMBER/reviews" 2>/tmp/prior_reviews_error.txt); then
  PRIOR_CONTEXT_STATUS="failed"
  PRIOR_CONTEXT_ERROR="failed to fetch prior PR reviews"
elif ! COMMENTS_JSON=$(gh api --paginate "repos/$GITHUB_REPOSITORY/pulls/$PR_NUMBER/comments" 2>/tmp/prior_comments_error.txt); then
  PRIOR_CONTEXT_STATUS="failed"
  PRIOR_CONTEXT_ERROR="failed to fetch prior inline comments"
elif ! THREADS_JSON=$(gh api graphql -f query="$THREAD_QUERY" -f owner="$OWNER" -f repo="$REPO_NAME" -F pr="$PR_NUMBER" 2>/tmp/prior_threads_error.txt); then
  PRIOR_CONTEXT_STATUS="failed"
  PRIOR_CONTEXT_ERROR="failed to fetch prior review threads"
fi

if [ "$PRIOR_CONTEXT_STATUS" != "ok" ]; then
  write_failed_context "$PRIOR_CONTEXT_ERROR"
  exit 0
fi

REVIEW_FINDINGS=$(printf '%s' "$REVIEWS_JSON" | jq --slurp -c --arg bot "$BOT_LOGIN" --arg sha "$HEAD_SHA" '
  add | [.[]?
    | select(.user.login == $bot or ((.body // "") | test("HeadGate"; "i")))
    | {
        source: "review",
        author: .user.login,
        url: .html_url,
        created_at: .submitted_at,
        path: null,
        line: null,
        start_line: null,
        diff_side: null,
        thread_id: null,
        is_resolved: null,
        is_outdated: null,
        commit_id: .commit_id,
        review_state: .state,
        status: (if .commit_id == $sha then "current_head" elif (.commit_id // "") == "" then "unknown" else "superseded" end),
        summary: ((.body // "") | gsub("\r"; " ") | gsub("\n"; " ") | .[0:240])
      }
  ]')

COMMENT_FINDINGS=$(printf '%s' "$COMMENTS_JSON" | jq --slurp -c --arg bot "$BOT_LOGIN" --arg sha "$HEAD_SHA" '
  add | [.[]?
    | select(.user.login == $bot or ((.body // "") | test("HeadGate"; "i")))
    | {
        source: "inline_comment",
        author: .user.login,
        url: .html_url,
        created_at: .created_at,
        path: .path,
        line: .line,
        start_line: .start_line,
        diff_side: .side,
        thread_id: null,
        is_resolved: null,
        is_outdated: null,
        commit_id: .commit_id,
        review_id: .pull_request_review_id,
        status: (if .commit_id == $sha then "current_head" elif (.commit_id // "") == "" then "unknown" else "superseded" end),
        summary: ((.body // "") | gsub("\r"; " ") | gsub("\n"; " ") | .[0:240])
      }
  ]')

THREAD_FINDINGS=$(printf '%s' "$THREADS_JSON" | jq -c --arg bot "$BOT_LOGIN" '
  [.data.repository.pullRequest.reviewThreads.nodes[]? as $thread
    | $thread.comments.nodes[]?
    | select(.author.login == $bot or ((.body // "") | test("HeadGate"; "i")))
    | {
        source: "thread",
        author: .author.login,
        url: .url,
        created_at: .createdAt,
        path: $thread.path,
        line: $thread.line,
        start_line: $thread.startLine,
        diff_side: $thread.diffSide,
        thread_id: $thread.id,
        is_resolved: $thread.isResolved,
        is_outdated: $thread.isOutdated,
        commit_id: null,
        status: (if $thread.isOutdated then "superseded" else "unknown" end),
        summary: ((.body // "") | gsub("\r"; " ") | gsub("\n"; " ") | .[0:240])
      }
  ]')

ALL_FINDINGS=$(jq -n -c \
  --argjson reviews "$REVIEW_FINDINGS" \
  --argjson comments "$COMMENT_FINDINGS" \
  --argjson threads "$THREAD_FINDINGS" \
  '$reviews + $comments + $threads')
PRIOR_COUNT=$(printf '%s' "$ALL_FINDINGS" | jq 'length')
HAS_PRIOR=false
[ "$PRIOR_COUNT" -gt 0 ] && HAS_PRIOR=true

jq -n \
  --arg pr_url "https://github.com/$GITHUB_REPOSITORY/pull/$PR_NUMBER" \
  --arg owner "$OWNER" \
  --arg repo "$REPO_NAME" \
  --argjson number "$PR_NUMBER" \
  --arg head_sha "$HEAD_SHA" \
  --argjson has_prior_findings "$HAS_PRIOR" \
  --argjson findings "$ALL_FINDINGS" \
  '{prior_review_context: {pr_url: $pr_url, owner: $owner, repo: $repo, number: $number, head_sha: $head_sha, has_prior_findings: $has_prior_findings, reconciliation_failed: false, findings: $findings}}' \
  > "$PRIOR_CONTEXT_FILE"

{
  printf '\n### Prior HeadGate Context\n'
  echo "- **Reconciliation status:** \`ok\`"
  echo "- **Has prior findings:** \`$HAS_PRIOR\`"
  echo "- **Prior finding count:** $PRIOR_COUNT"
  echo "- **Source boundary:** current PR only; do not use cross-PR memory, feedback logs, or suppressions."
  echo ""
  echo '```json'
  cat "$PRIOR_CONTEXT_FILE"
  echo '```'
} >> "$CONTEXT_FILE"
