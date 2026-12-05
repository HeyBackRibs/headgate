#!/usr/bin/env node
'use strict';

const { execFileSync } = require('node:child_process');

const ACTIONS_LOGIN = 'github-actions[bot]';

function staleActionsChangeRequests(reviews, headSha) {
  return reviews.filter((review) => (
    review?.user?.login === ACTIONS_LOGIN
    && review?.state === 'CHANGES_REQUESTED'
    && review?.commit_id !== headSha
  ));
}

function gh(args, token, input) {
  return execFileSync('gh', ['api', ...args], {
    input,
    encoding: 'utf8',
    stdio: input === undefined ? ['ignore', 'pipe', 'pipe'] : ['pipe', 'pipe', 'pipe'],
    env: { ...process.env, GH_TOKEN: token || process.env.GH_TOKEN || '' },
  });
}

function fetchReviews(repo, prNumber) {
  const output = gh([`repos/${repo}/pulls/${prNumber}/reviews`, '--paginate', '--slurp']);
  return JSON.parse(output).flat();
}

function dismissReview(repo, prNumber, reviewId, token) {
  return gh([
    `repos/${repo}/pulls/${prNumber}/reviews/${reviewId}/dismissals`,
    '--method', 'PUT',
    '--input', '-',
  ], token, JSON.stringify({
    message: 'Clearing stale HeadGate mirror after current-head approval.',
  }));
}

function dismissWithFallback(repo, prNumber, reviewId, tokens) {
  let lastError = null;
  for (const token of tokens.filter(Boolean)) {
    try {
      dismissReview(repo, prNumber, reviewId, token);
      return { ok: true };
    } catch (error) {
      lastError = error;
    }
  }
  return { ok: false, error: lastError };
}

function cleanup({ repo, prNumber, headSha, reviews, githubToken, appToken }) {
  const staleReviews = staleActionsChangeRequests(reviews, headSha);
  const dismissed = [];
  const failed = [];

  for (const review of staleReviews) {
    const result = dismissWithFallback(repo, prNumber, review.id, [githubToken, appToken]);
    if (result.ok) {
      dismissed.push(review.id);
    } else {
      failed.push(review.id);
    }
  }

  return { stale: staleReviews.map((review) => review.id), dismissed, failed };
}

function run() {
  const repo = process.env.GITHUB_REPOSITORY;
  const prNumber = process.env.PR_NUMBER;
  const headSha = process.env.HEAD_SHA;

  if (!repo || !prNumber || !headSha) {
    throw new Error('GITHUB_REPOSITORY, PR_NUMBER, and HEAD_SHA are required');
  }

  const result = cleanup({
    repo,
    prNumber,
    headSha,
    reviews: fetchReviews(repo, prNumber),
    githubToken: process.env.GH_TOKEN,
    appToken: process.env.APP_TOKEN,
  });

  if (result.failed.length > 0) {
    throw new Error(`Failed to dismiss stale github-actions reviews: ${result.failed.join(', ')}`);
  }

  console.log(`::notice::Dismissed stale github-actions reviews: ${result.dismissed.join(', ') || 'none'}`);
}

if (require.main === module) {
  run();
}

module.exports = {
  cleanup,
  staleActionsChangeRequests,
};
