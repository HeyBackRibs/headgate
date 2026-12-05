#!/usr/bin/env node
'use strict';

const test = require('node:test');
const assert = require('node:assert/strict');
const { shouldDowngradeEmptyApprove } = require('./same-head-reviews');
const { renderFindingsLedgerComment } = require('./ledger-comment');
const { resolveEmptyFindingsEvent } = require('./submit-review');

const expected = {
  repository: 'example-org/payments-service',
  prNumber: 529,
  headSha: 'abc123',
};

function ledgerBody(findings) {
  return `## Verdict: Needs Work\n\n${renderFindingsLedgerComment({
    schema_version: 1,
    repository: expected.repository,
    pr_number: expected.prNumber,
    head_sha: expected.headSha,
    findings,
  })}`;
}

function finding(severity) {
  return {
    id: `GO-${severity}`,
    category: 'correctness',
    severity,
    confidence: 'high',
    source_detector: 'go-review',
    location: { path: 'internal/x.go', start_line: 10, end_line: 10 },
    evidence: 'ev',
    suggested_fix: 'fix',
    suggestion: { applicability: 'not_applicable', state: 'not_applicable', accepted: null },
    duplicate_group: null,
    publish_decision: 'inline',
  };
}

test('trigger matrix: CHANGES_REQUESTED, crit/high ledger, COMMENTED+findings all downgrade', () => {
  assert.equal(shouldDowngradeEmptyApprove([
    { id: 1, state: 'CHANGES_REQUESTED', body: ledgerBody([]) },
  ]).downgrade, true);
  assert.equal(shouldDowngradeEmptyApprove([
    { id: 2, state: 'APPROVED', body: ledgerBody([finding('high')]) },
  ]).downgrade, true);
  assert.equal(shouldDowngradeEmptyApprove([
    { id: 3, state: 'COMMENTED', body: ledgerBody([finding('medium')]) },
  ]).downgrade, true);
});

test('non-triggers: COMMENTED with empty ledger, APPROVED with medium-only ledger, no reviews', () => {
  assert.equal(shouldDowngradeEmptyApprove([
    { id: 4, state: 'COMMENTED', body: ledgerBody([]) },
  ]).downgrade, false);
  assert.equal(shouldDowngradeEmptyApprove([
    { id: 5, state: 'APPROVED', body: ledgerBody([finding('medium')]) },
  ]).downgrade, false);
  assert.equal(shouldDowngradeEmptyApprove([]).downgrade, false);
});

test('ledger ambiguity downgrades: missing, malformed, multiple', () => {
  assert.equal(shouldDowngradeEmptyApprove([
    { id: 6, state: 'COMMENTED', body: 'no ledger at all' },
  ]).downgrade, true);
  assert.equal(shouldDowngradeEmptyApprove([
    { id: 7, state: 'COMMENTED', body: '<!-- headgate-findings-ledger\nnot json\n-->' },
  ]).downgrade, true);
  const two = `${ledgerBody([])}\n${ledgerBody([])}`;
  assert.equal(shouldDowngradeEmptyApprove([
    { id: 8, state: 'COMMENTED', body: two },
  ]).downgrade, true);
});

// resolveEmptyFindingsEvent: the submit-path integration.
function envFor(fn) {
  process.env.GITHUB_REPOSITORY = expected.repository;
  process.env.PR_NUMBER = String(expected.prNumber);
  process.env.HEAD_SHA = expected.headSha;
  try {
    return fn();
  } finally {
    delete process.env.GITHUB_REPOSITORY;
    delete process.env.PR_NUMBER;
    delete process.env.HEAD_SHA;
  }
}

test('empty-findings APPROVE downgrades to COMMENT on a blocking same-head review', () => {
  const event = resolveEmptyFindingsEvent(
    { emptyFindings: true, event: 'APPROVE' },
    expected,
    { fetchReviews: () => [{ id: 9, state: 'CHANGES_REQUESTED', body: ledgerBody([]) }] },
  );
  assert.equal(event, 'COMMENT');
});

test('empty-findings APPROVE posts unchanged when same-head reviews are benign', () => {
  const event = resolveEmptyFindingsEvent(
    { emptyFindings: true, event: 'APPROVE' },
    expected,
    { fetchReviews: () => [{ id: 10, state: 'APPROVED', body: ledgerBody([finding('low')]) }] },
  );
  assert.equal(event, 'APPROVE');
});

test('fetch error downgrades (never APPROVE on unknown state); trigger works on page 2', () => {
  const event = resolveEmptyFindingsEvent(
    { emptyFindings: true, event: 'APPROVE' },
    expected,
    { fetchReviews: () => { throw new Error('boom'); } },
  );
  assert.equal(event, 'COMMENT');
  // page-2 shaped input: many benign reviews first, the trigger past the first 100 entries.
  const benign = Array.from({ length: 120 }, (_, i) => ({ id: i, state: 'COMMENTED', body: ledgerBody([]) }));
  benign.push({ id: 999, state: 'CHANGES_REQUESTED', body: ledgerBody([]) });
  const paged = resolveEmptyFindingsEvent(
    { emptyFindings: true, event: 'APPROVE' },
    expected,
    { fetchReviews: () => benign },
  );
  assert.equal(paged, 'COMMENT');
});

test('non-empty-findings and non-APPROVE submissions never consult same-head state', () => {
  let called = 0;
  const deps = { fetchReviews: () => { called += 1; return []; } };
  assert.equal(resolveEmptyFindingsEvent({ emptyFindings: false, event: 'APPROVE' }, expected, deps), 'APPROVE');
  assert.equal(resolveEmptyFindingsEvent({ emptyFindings: true, event: 'COMMENT' }, expected, deps), 'COMMENT');
  assert.equal(called, 0);
});

test('empty-findings APPROVE downgrades up front when the registry is not ok', () => {
  const os2 = require('node:os');
  const fs2 = require('node:fs');
  const path2 = require('node:path');
  const file = path2.join(os2.tmpdir(), `sh-registry-${process.pid}-${Math.random().toString(36).slice(2)}.json`);
  fs2.writeFileSync(file, JSON.stringify({ status: 'failed', entries: [] }));
  const event = resolveEmptyFindingsEvent(
    { emptyFindings: true, event: 'APPROVE' },
    expected,
    { fetchReviews: () => { throw new Error('must not be called'); }, env: { HEADGATE_FINDING_REGISTRY: file } },
  );
  assert.equal(event, 'COMMENT');
  // ok registry falls through to the same-head check
  fs2.writeFileSync(file, JSON.stringify({ status: 'ok', entries: [] }));
  const ok = resolveEmptyFindingsEvent(
    { emptyFindings: true, event: 'APPROVE' },
    expected,
    { fetchReviews: () => [], env: { HEADGATE_FINDING_REGISTRY: file } },
  );
  assert.equal(ok, 'APPROVE');
});
