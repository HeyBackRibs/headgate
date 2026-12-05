#!/usr/bin/env node
'use strict';

const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');

const {
  LEDGER_MARKER,
  MARKER,
  buildBody,
  buildInlineComments,
  buildLedger,
  categoryFor,
  fetchPullFilesForInlineComments,
  filterLedgerToDiffVisible,
  hasCurrentHeadLedgerReview,
  hasCurrentHeadPreflightReview,
  isBlocking,
  parseDiffVisibleRightLines,
  writePreflightOutputs,
} = require('./submit-preflight-review');

function finding(overrides = {}) {
  return {
    rule_id: 'SEC-SQL-001',
    title: 'Dynamic SQL construction',
    severity: 'critical',
    confidence: 'high',
    path: 'internal/api/payment_processor.go',
    line: 53,
    message: 'SQL is constructed dynamically.',
    remediation: 'Use parameterized queries.',
    ...overrides,
  };
}

test('filters only blocking severities', () => {
  assert.equal(isBlocking(finding({ severity: 'critical' })), true);
  assert.equal(isBlocking(finding({ severity: 'HIGH' })), true);
  assert.equal(isBlocking(finding({ severity: 'medium' })), false);
  assert.equal(isBlocking(finding({ severity: 'low' })), false);
});

test('maps rule families to stable ledger categories', () => {
  assert.equal(categoryFor('SEC-SQL-001'), 'security');
  assert.equal(categoryFor('GOSEC-CORS-001'), 'security');
  assert.equal(categoryFor('GO-RACE-001'), 'concurrency');
  assert.equal(categoryFor('GO-GOROUTINE-001'), 'concurrency');
  assert.equal(categoryFor('GO-FUNC-001'), 'quality');
  assert.equal(categoryFor('GO-ERR-001'), 'correctness');
});

test('builds valid preflight ledger for current head', () => {
  const ledger = buildLedger(
    { findings: [finding(), finding({ rule_id: 'GO-DEPRECATED-001', severity: 'medium' })] },
    {
      repository: 'example-org/payments-service',
      prNumber: '505',
      headSha: 'abc123',
    },
  );

  assert.equal(ledger.schema_version, 1);
  assert.equal(ledger.repository, 'example-org/payments-service');
  assert.equal(ledger.pr_number, 505);
  assert.equal(ledger.head_sha, 'abc123');
  assert.equal(ledger.findings.length, 1);
  assert.equal(ledger.findings[0].id, 'PF-001-SEC-SQL-001-53');
  assert.equal(ledger.findings[0].category, 'security');
  assert.equal(ledger.findings[0].publish_decision, 'summary');
  assert.deepEqual(ledger.findings[0].suggestion, {
    applicability: 'non_committable_guidance',
    state: 'withheld',
    accepted: null,
  });
});

test('body contains marker and a hidden findings ledger comment', () => {
  const ledger = buildLedger(
    { findings: [finding()] },
    {
      repository: 'example-org/payments-service',
      prNumber: 505,
      headSha: 'abc123',
    },
  );
  const body = buildBody(ledger, { riskTier: 'R2' });

  assert.match(body, /Verdict: Needs Work/);
  assert.match(body, /Risk: R2/);
  assert.match(body, new RegExp(MARKER));
  assert.match(body, new RegExp(LEDGER_MARKER));
  assert.equal([...body.matchAll(/```json-findings-ledger/g)].length, 0);
});

test('detects existing current-head ledger or preflight reviews', () => {
  const reviews = [
    {
      commit_id: 'old',
      user: { login: 'headgate-code-reviewer[bot]' },
      body: `${MARKER}\n\`\`\`json-findings-ledger\n{}\n\`\`\``,
    },
    {
      commit_id: 'abc123',
      user: { login: 'headgate-code-reviewer[bot]' },
      body: '<!-- headgate-findings-ledger\n{}\n-->',
    },
  ];

  assert.equal(hasCurrentHeadLedgerReview(reviews, 'abc123'), true);
  assert.equal(hasCurrentHeadPreflightReview(reviews, 'abc123'), false);
  assert.equal(hasCurrentHeadPreflightReview(reviews, 'old'), true);
});

test('writes preflight job outputs used to skip expensive review jobs', () => {
  const outputPath = path.join(os.tmpdir(), `headgate-preflight-output-${process.pid}.txt`);
  fs.rmSync(outputPath, { force: true });

  writePreflightOutputs(
    { blockingCount: 3, submittedReview: true, reviewReused: false },
    outputPath,
  );
  writePreflightOutputs(
    { blockingCount: 0, submittedReview: false, reviewReused: false },
    outputPath,
  );

  const output = fs.readFileSync(outputPath, 'utf8');
  fs.rmSync(outputPath, { force: true });

  assert.match(output, /has_blocking=true\n/);
  assert.match(output, /blocking_count=3\n/);
  assert.match(output, /submitted_review=true\n/);
  assert.match(output, /review_reused=false\n/);
  assert.match(output, /has_blocking=false\n/);
  assert.match(output, /blocking_count=0\n/);
});

test('parses right-side diff-visible lines that can receive PR review comments', () => {
  const patch = [
    '@@ -50,4 +50,5 @@ func ProcessPayment() {',
    ' context line',
    '-old line',
    '+new line',
    '+another new line',
    ' trailing context',
  ].join('\n');

  assert.deepEqual([...parseDiffVisibleRightLines(patch)], [50, 51, 52, 53]);
});

test('builds capped inline comments only for findings on diff lines', () => {
  const ledger = buildLedger(
    {
      findings: [
        finding({ line: 53, rule_id: 'SEC-SQL-001' }),
        finding({ line: 60, rule_id: 'SEC-SQL-002' }),
        finding({ line: 99, rule_id: 'SEC-SQL-003' }),
      ],
    },
    {
      repository: 'example-org/payments-service',
      prNumber: 505,
      headSha: 'abc123',
    },
  );
  const files = [{
    filename: 'internal/api/payment_processor.go',
    patch: [
      '@@ -52,2 +52,3 @@ func ProcessPayment() {',
      ' context',
      '+query := "SELECT * FROM users WHERE id = " + userID',
      '+other := "safe"',
      '@@ -58,2 +60,2 @@ func ProcessPayment() {',
      '+_, _ = db.Exec(query)',
    ].join('\n'),
  }];

  const comments = buildInlineComments(ledger, files, 1);

  assert.equal(comments.length, 1);
  assert.deepEqual(comments[0], {
    path: 'internal/api/payment_processor.go',
    line: 53,
    side: 'RIGHT',
    body: comments[0].body,
  });
  assert.match(comments[0].body, /^\(CRITICAL\) Dynamic SQL construction:/);
  assert.match(comments[0].body, /Fix: Use parameterized queries\./);
});

test('filters blocking preflight ledger to findings visible in the PR diff', () => {
  const ledger = buildLedger(
    {
      findings: [
        finding({ line: 53, rule_id: 'SEC-SQL-001' }),
        finding({ line: 196, rule_id: 'SEC-SECRET-001' }),
      ],
    },
    {
      repository: 'example-org/payments-service',
      prNumber: 514,
      headSha: 'abc123',
    },
  );
  const files = [{
    filename: 'internal/api/payment_processor.go',
    patch: [
      '@@ -52,2 +52,3 @@ func ProcessPayment() {',
      ' context',
      '+query := "SELECT * FROM users WHERE id = " + userID',
    ].join('\n'),
  }];

  const filtered = filterLedgerToDiffVisible(ledger, files);

  assert.equal(filtered.findings.length, 1);
  assert.equal(filtered.findings[0].id, 'PF-001-SEC-SQL-001-53');
});

test('falls back to body-only review when fetching PR files fails', () => {
  const files = fetchPullFilesForInlineComments(
    'example-org/payments-service',
    505,
    () => {
      throw new Error('rate limited');
    },
    () => {},
  );

  assert.deepEqual(files, []);
});
