#!/usr/bin/env node
'use strict';

const test = require('node:test');
const assert = require('node:assert/strict');
const {
  decisionForReviews,
  ensureValidReview,
  statusDescription,
} = require('./ensure-valid-review');

const expected = {
  repository: 'example-org/web-app',
  prNumber: 4142,
  headSha: 'abc123',
};

function validBody(headSha = expected.headSha) {
  return `Review body

<!-- headgate-findings-ledger
{"schema_version":1,"repository":"example-org/web-app","pr_number":4142,"head_sha":"${headSha}","findings":[]}
-->`;
}

function preflightBody(headSha = expected.headSha) {
  return `${validBody(headSha)}

<!-- headgate-preflight-review -->`;
}

function review(overrides = {}) {
  return {
    id: overrides.id || 1,
    state: overrides.state || 'COMMENTED',
    submitted_at: overrides.submitted_at || '2026-05-05T21:00:00Z',
    commit_id: overrides.commit_id || expected.headSha,
    user: { login: 'headgate-code-reviewer[bot]' },
    body: overrides.body || validBody(),
  };
}

test('truncates status descriptions for GitHub commit status limits', () => {
  const description = statusDescription('x'.repeat(500));

  assert.ok(description.length <= 140);
  assert.match(description, /^HeadGate review incomplete:/);
});

test('fails when no current-head review exists', () => {
  const decision = decisionForReviews([], expected);

  assert.equal(decision.action, 'fail');
});

test('skips when a valid current-head review exists', () => {
  const decision = decisionForReviews([review()], expected);

  assert.equal(decision.action, 'skip');
});

test('fails for malformed latest terminal review', () => {
  const decision = decisionForReviews([
    review({ id: 1, state: 'APPROVED', submitted_at: '2026-05-05T21:00:00Z' }),
    review({
      id: 2,
      state: 'CHANGES_REQUESTED',
      submitted_at: '2026-05-05T21:05:00Z',
      body: 'malformed <!-- headgate-findings-ledger\n{bad json}\n-->',
    }),
  ], expected);

  assert.equal(decision.action, 'fail');
});

test('fails for malformed comments without a terminal review', () => {
  const decision = decisionForReviews([
    review({
      id: 2,
      state: 'COMMENTED',
      body: 'malformed <!-- headgate-findings-ledger\n{bad json}\n-->',
    }),
  ], expected);

  assert.equal(decision.action, 'fail');
});

test('missing ledger comment is harmless but still fails without a valid ledger', () => {
  const decision = decisionForReviews([
    review({ id: 2, state: 'COMMENTED', body: 'plain model comment' }),
  ], expected);

  assert.equal(decision.action, 'fail');
});

test('ensureValidReview marks headgate gate failed without posting a review', () => {
  let status = null;
  const result = ensureValidReview({
    expected,
    reviews: [],
    setFailureStatus: (repo, headSha, reason) => { status = { repo, headSha, reason }; },
  });

  assert.equal(result.ok, false);
  assert.deepEqual(status, {
    repo: expected.repository,
    headSha: expected.headSha,
    reason: 'No current-head HeadGate review was found after the model review steps.',
  });
});

test('probe mode does not mark headgate gate failed when no valid review exists', () => {
  let status = null;
  const result = ensureValidReview({
    expected,
    reviews: [],
    probeOnly: true,
    setFailureStatus: (repo, headSha, reason) => { status = { repo, headSha, reason }; },
  });

  assert.equal(result.ok, false);
  assert.equal(status, null);
});

test('ensureValidReview ignores stale preflight review when current preflight is clean', () => {
  let status = null;
  const result = ensureValidReview({
    expected,
    reviews: [review({ body: preflightBody(), state: 'CHANGES_REQUESTED' })],
    preflightHasBlocking: false,
    setFailureStatus: (repo, headSha, reason) => { status = { repo, headSha, reason }; },
  });

  assert.equal(result.ok, false);
  assert.deepEqual(status, {
    repo: expected.repository,
    headSha: expected.headSha,
    reason: 'No current-head HeadGate review was found after the model review steps.',
  });
});
