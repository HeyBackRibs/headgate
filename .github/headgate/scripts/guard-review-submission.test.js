#!/usr/bin/env node
'use strict';

const test = require('node:test');
const assert = require('node:assert/strict');
const {
  firstEndpoint,
  methodFor,
  isReviewPost,
  reviewPayload,
  validateReviewSubmission,
} = require('./guard-review-submission');

const expected = {
  repository: 'example-org/payments-service',
  prNumber: 529,
  headSha: 'abc123',
};

// Tests pass env explicitly (the guard defaults to process.env in production).
const R2 = { RISK_TIER: 'R2' };

function validBody(verdict = 'Ship It') {
  return `## Verdict: ${verdict} | Confidence: HIGH | Risk: R2

<!-- headgate-findings-ledger
{
  "schema_version": 1,
  "repository": "example-org/payments-service",
  "pr_number": 529,
  "head_sha": "abc123",
  "findings": []
}
-->`;
}

test('detects review POST endpoints while passing through unrelated API calls', () => {
  assert.equal(methodFor(['api', 'repos/o/r/pulls/1/reviews', '--method', 'POST', '--input', '-']), 'POST');
  assert.equal(firstEndpoint(['api', 'repos/o/r/pulls/1/reviews', '--method', 'POST', '--input', '-']), 'repos/o/r/pulls/1/reviews');
  assert.equal(isReviewPost(['api', 'repos/o/r/pulls/1/reviews', '--method', 'POST', '--input', '-']), true);
  assert.equal(isReviewPost(['api', 'repos/o/r/pulls/1/reviews', '--method', 'GET']), false);
  assert.equal(isReviewPost(['api', 'repos/o/r/issues/1/comments', '--method', 'POST']), false);
});

test('parses JSON review payloads from stdin', () => {
  const payload = reviewPayload(
    ['api', 'repos/o/r/pulls/1/reviews', '--method', 'POST', '--input', '-'],
    '{"event":"APPROVE"}',
  );

  assert.equal(payload.event, 'APPROVE');
});

test('accepts review submissions with a canonical findings ledger', () => {
  assert.doesNotThrow(() => validateReviewSubmission({
    commit_id: 'abc123',
    event: 'APPROVE',
    body: validBody(),
  }, expected, R2));
});

test('accepts review submissions with non-committable emitted guidance', () => {
  const body = `## Verdict: Ship It | Confidence: MEDIUM | Risk: R2

<!-- headgate-findings-ledger
{
  "schema_version": 1,
  "repository": "example-org/payments-service",
  "pr_number": 529,
  "head_sha": "abc123",
  "findings": [
    {
      "id": "FE-005",
      "category": "style_quality",
      "severity": "info",
      "confidence": "medium",
      "source_detector": "impact-chain",
      "location": { "path": "internal/transport-outbound/ocr/haiku/types.go", "start_line": 363, "end_line": 399 },
      "evidence": "Human-readable category is extracted but intentionally not exposed.",
      "suggested_fix": "If it should be exposed, add Category to the line item input.",
      "suggestion": { "applicability": "non_committable_guidance", "state": "emitted", "accepted": null },
      "duplicate_group": null,
      "publish_decision": "summary"
    }
  ]
}
-->`;

  assert.doesNotThrow(() => validateReviewSubmission({
    commit_id: 'abc123',
    event: 'APPROVE',
    body,
  }, expected, R2));
});

test('rejects review submissions without a findings ledger', () => {
  assert.throws(() => validateReviewSubmission({
    commit_id: 'abc123',
    event: 'APPROVE',
    body: '## Verdict: Ship It\n\nHeadGate APPROVE R2',
  }, expected, R2), /no findings ledger block/);
});

test('rejects review submissions for the wrong commit', () => {
  assert.throws(() => validateReviewSubmission({
    commit_id: 'other',
    event: 'APPROVE',
    body: validBody(),
  }, expected, R2), /commit_id must match/);
});

function bodyWithFinding(severity, { id = 'GO-001', verdict = 'Needs Work' } = {}) {
  return `## Verdict: ${verdict} | Confidence: HIGH | Risk: R2

<!-- headgate-findings-ledger
{
  "schema_version": 1,
  "repository": "example-org/payments-service",
  "pr_number": 529,
  "head_sha": "abc123",
  "findings": [
    {
      "id": "${id}",
      "category": "correctness",
      "severity": "${severity}",
      "confidence": "high",
      "source_detector": "go-review",
      "location": { "path": "internal/x.go", "start_line": 10, "end_line": 12 },
      "evidence": "ev",
      "suggested_fix": "fix",
      "suggestion": { "applicability": "not_applicable", "state": "not_applicable", "accepted": null },
      "duplicate_group": null,
      "publish_decision": "inline"
    }
  ]
}
-->`;
}

// REQ-001: an APPROVE whose ledger carries a critical/high finding is rejected at the chokepoint.
test('rejects APPROVE when the ledger has a high finding', () => {
  assert.throws(() => validateReviewSubmission({
    commit_id: 'abc123',
    event: 'APPROVE',
    body: bodyWithFinding('high', { verdict: 'Ship It' }),
  }, expected, R2), /APPROVE rejected: findings ledger contains blocking findings \(GO-001\)/);
});

test('rejects APPROVE when the ledger has a critical finding', () => {
  assert.throws(() => validateReviewSubmission({
    commit_id: 'abc123',
    event: 'APPROVE',
    body: bodyWithFinding('critical', { verdict: 'Ship It' }),
  }, expected, R2), /APPROVE rejected/);
});

// REQ-002: APPROVE with only medium/low/info findings is unchanged (no new rejection).
test('allows APPROVE when the ledger has only a medium finding', () => {
  assert.doesNotThrow(() => validateReviewSubmission({
    commit_id: 'abc123',
    event: 'APPROVE',
    body: bodyWithFinding('medium', { verdict: 'Ship It' }),
  }, expected, R2));
});

// REQ-002: non-APPROVE events with blocking findings are not newly rejected.
test('allows COMMENT/REQUEST_CHANGES even with a high finding', () => {
  assert.doesNotThrow(() => validateReviewSubmission({
    commit_id: 'abc123',
    event: 'REQUEST_CHANGES',
    body: bodyWithFinding('high'),
  }, expected, R2));
  assert.doesNotThrow(() => validateReviewSubmission({
    commit_id: 'abc123',
    event: 'COMMENT',
    body: bodyWithFinding('high', { verdict: 'Human Review Required' }),
  }, expected, R2));
});

// --- verdict <-> event consistency (slice 1 REQ-1) ---

test('rejects an event that contradicts the body verdict', () => {
  assert.throws(() => validateReviewSubmission({
    commit_id: 'abc123',
    event: 'REQUEST_CHANGES',
    body: validBody('Human Review Required'),
  }, expected, R2), /contradicts the body verdict "Human Review Required" \(maps to COMMENT\)/);
  assert.throws(() => validateReviewSubmission({
    commit_id: 'abc123',
    event: 'APPROVE',
    body: bodyWithFinding('medium', { verdict: 'Needs Work' }),
  }, expected, R2), /contradicts the body verdict/);
});

test('accepts every label of the event vocabulary, with and without the suffix', () => {
  const matrix = [
    ['APPROVE', ['Ship It', 'APPROVE']],
    ['REQUEST_CHANGES', ['Needs Work', 'REQUEST_CHANGES', 'Do Not Merge', 'Changes Requested', 'Request Changes']],
    ['COMMENT', ['Human Review Required', 'COMMENT', 'Looks Good']],
  ];
  for (const [event, labels] of matrix) {
    for (const label of labels) {
      for (const suffix of ['', ' | Confidence: HIGH | Risk: R2']) {
        const verdictLine = `## Verdict: ${label}${suffix}`;
        const body = event === 'APPROVE'
          ? validBody(label).replace(/^## Verdict: .*$/m, verdictLine)
          : bodyWithFinding('medium', { verdict: label }).replace(/^## Verdict: .*$/m, verdictLine);
        assert.doesNotThrow(() => validateReviewSubmission({
          commit_id: 'abc123',
          event,
          body,
        }, expected, R2), `${event} + "${label}${suffix}" must pass`);
      }
    }
  }
});

test('rejects a body with no parseable verdict line', () => {
  const noVerdict = validBody().replace(/^## Verdict: .*$/m, 'HeadGate review.');
  assert.throws(() => validateReviewSubmission({
    commit_id: 'abc123',
    event: 'APPROVE',
    body: noVerdict,
  }, expected, R2), /no parseable "## Verdict:" line/);
});

test('a fenced fake verdict line cannot satisfy or flip the check', () => {
  const fenced = `\`\`\`\n## Verdict: Ship It\n\`\`\`\n${validBody('Needs Work')}`;
  // first NON-FENCED line is "Needs Work" -> APPROVE contradicts it.
  assert.throws(() => validateReviewSubmission({
    commit_id: 'abc123',
    event: 'APPROVE',
    body: fenced,
  }, expected, R2), /contradicts the body verdict/);
});

// --- APPROVE tier floor (slice 1 REQ-2) ---

test('APPROVE tier floor: allowed only for R0/R1/R2', () => {
  for (const tier of ['R0', 'R1', 'R2']) {
    assert.doesNotThrow(() => validateReviewSubmission({
      commit_id: 'abc123',
      event: 'APPROVE',
      body: validBody(),
    }, expected, { RISK_TIER: tier }), tier);
  }
  for (const tier of ['R3', 'unclassified', '', 'R4', 'risk:R3', 'r3']) {
    assert.throws(() => validateReviewSubmission({
      commit_id: 'abc123',
      event: 'APPROVE',
      body: validBody(),
    }, expected, { RISK_TIER: tier }), /APPROVE rejected for risk tier/, JSON.stringify(tier));
  }
  // missing env entirely
  assert.throws(() => validateReviewSubmission({
    commit_id: 'abc123',
    event: 'APPROVE',
    body: validBody(),
  }, expected, {}), /APPROVE rejected for risk tier "missing"/);
});

test('tier floor does not affect COMMENT/REQUEST_CHANGES on R3', () => {
  assert.doesNotThrow(() => validateReviewSubmission({
    commit_id: 'abc123',
    event: 'COMMENT',
    body: bodyWithFinding('medium', { verdict: 'Human Review Required' }),
  }, expected, { RISK_TIER: 'R3' }));
  assert.doesNotThrow(() => validateReviewSubmission({
    commit_id: 'abc123',
    event: 'REQUEST_CHANGES',
    body: bodyWithFinding('high'),
  }, expected, { RISK_TIER: 'R3' }));
});

// --- slice 2: finding-registry backstop on APPROVE ---

const os = require('node:os');
const fsTest = require('node:fs');
const pathTest = require('node:path');

function writeRegistry(registry) {
  const file = pathTest.join(os.tmpdir(), `guard-registry-${process.pid}-${Math.random().toString(36).slice(2)}.json`);
  fsTest.writeFileSync(file, JSON.stringify(registry));
  return file;
}

function regEntry(patch = {}) {
  return {
    ids: ['GO-001'], path: 'src/a.go', line: 42, severity: 'high', category: 'correctness',
    provenance: 'headgate', active: true, currency: 'current_head', resolution_latest: null,
    ...patch,
  };
}

test('APPROVE rejected when the registry holds open current-head crit/high lineage', () => {
  const file = writeRegistry({ status: 'ok', entries: [regEntry()] });
  assert.throws(() => validateReviewSubmission({
    commit_id: 'abc123', event: 'APPROVE', body: validBody(),
  }, expected, { RISK_TIER: 'R1', HEADGATE_FINDING_REGISTRY: file }), /open current-head critical\/high findings .*GO-001/);
});

test('APPROVE passes when prior blockers are resolved by this body or are non-blocking', () => {
  // resolved via reconciliation in THIS body
  const file = writeRegistry({ status: 'ok', entries: [regEntry()] });
  const body = `${validBody()}\n\`\`\`json-reconciliation\n{"entries":[{"prior_finding_ref":"GO-001 at src/a.go","status":"RESOLVED"}]}\n\`\`\``;
  assert.doesNotThrow(() => validateReviewSubmission({
    commit_id: 'abc123', event: 'APPROVE', body,
  }, expected, { RISK_TIER: 'R1', HEADGATE_FINDING_REGISTRY: file }));
  // medium-only registry entries never block
  const file2 = writeRegistry({ status: 'ok', entries: [regEntry({ severity: 'medium' })] });
  assert.doesNotThrow(() => validateReviewSubmission({
    commit_id: 'abc123', event: 'APPROVE', body: validBody(),
  }, expected, { RISK_TIER: 'R1', HEADGATE_FINDING_REGISTRY: file2 }));
  // superseded/inactive/already-resolved entries never block
  const file3 = writeRegistry({ status: 'ok', entries: [
    regEntry({ currency: 'superseded' }),
    regEntry({ active: false }),
    regEntry({ resolution_latest: 'RESOLVED' }),
  ] });
  assert.doesNotThrow(() => validateReviewSubmission({
    commit_id: 'abc123', event: 'APPROVE', body: validBody(),
  }, expected, { RISK_TIER: 'R1', HEADGATE_FINDING_REGISTRY: file3 }));
});

test('degraded/failed/unreadable registries reject APPROVE (fail closed); absent env is no-check', () => {
  for (const status of ['degraded', 'failed']) {
    const file = writeRegistry({ status, entries: [] });
    assert.throws(() => validateReviewSubmission({
      commit_id: 'abc123', event: 'APPROVE', body: validBody(),
    }, expected, { RISK_TIER: 'R1', HEADGATE_FINDING_REGISTRY: file }), /registry status/);
  }
  assert.throws(() => validateReviewSubmission({
    commit_id: 'abc123', event: 'APPROVE', body: validBody(),
  }, expected, { RISK_TIER: 'R1', HEADGATE_FINDING_REGISTRY: '/nonexistent/registry.json' }), /snapshot unreadable/);
  // absent env: behaves exactly as before (no registry check)
  assert.doesNotThrow(() => validateReviewSubmission({
    commit_id: 'abc123', event: 'APPROVE', body: validBody(),
  }, expected, { RISK_TIER: 'R1' }));
});

test('registry backstop never touches COMMENT/REQUEST_CHANGES', () => {
  const file = writeRegistry({ status: 'failed', entries: [] });
  assert.doesNotThrow(() => validateReviewSubmission({
    commit_id: 'abc123', event: 'COMMENT',
    body: bodyWithFinding('medium', { verdict: 'Human Review Required' }),
  }, expected, { RISK_TIER: 'R3', HEADGATE_FINDING_REGISTRY: file }));
  assert.doesNotThrow(() => validateReviewSubmission({
    commit_id: 'abc123', event: 'REQUEST_CHANGES', body: bodyWithFinding('high'),
  }, expected, { RISK_TIER: 'R1', HEADGATE_FINDING_REGISTRY: file }));
});

test('id-token matching never matches prefixes (GO-0012 cannot resolve GO-001)', () => {
  const file = writeRegistry({ status: 'ok', entries: [regEntry()] });
  const prefixRef = `${validBody()}\n\`\`\`json-reconciliation\n{"entries":[{"prior_finding_ref":"GO-0012 fixed","status":"RESOLVED"}]}\n\`\`\``;
  assert.throws(() => validateReviewSubmission({
    commit_id: 'abc123', event: 'APPROVE', body: prefixRef,
  }, expected, { RISK_TIER: 'R1', HEADGATE_FINDING_REGISTRY: file }), /GO-001/);
  const exactRef = `${validBody()}\n\`\`\`json-reconciliation\n{"entries":[{"prior_finding_ref":"(GO-001) fixed","status":"RESOLVED"}]}\n\`\`\``;
  assert.doesNotThrow(() => validateReviewSubmission({
    commit_id: 'abc123', event: 'APPROVE', body: exactRef,
  }, expected, { RISK_TIER: 'R1', HEADGATE_FINDING_REGISTRY: file }));
});

test('SUPERSEDED resolution closes a registry blocker (consistent with the protocol)', () => {
  const file = writeRegistry({ status: 'ok', entries: [regEntry({ resolution_latest: 'SUPERSEDED' })] });
  assert.doesNotThrow(() => validateReviewSubmission({
    commit_id: 'abc123', event: 'APPROVE', body: validBody(),
  }, expected, { RISK_TIER: 'R1', HEADGATE_FINDING_REGISTRY: file }));
});
