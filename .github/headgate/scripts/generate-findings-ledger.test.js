#!/usr/bin/env node
'use strict';

const test = require('node:test');
const fs = require('node:fs');
const assert = require('node:assert/strict');
const {
  testWiringFinding,
  extractJsonFindingsLedger,
  validateFindingsLedger,
  coerceLegacyFindingsLedger,
  normalizeLedger,
  renderSummaryMarkdown,
  renderSuggestionAcceptance,
  latestHeadGateReview,
  currentHeadHeadGateReviews,
  filterReviewsForCurrentRun,
  isPreflightReview,
  shouldIgnorePreflightReviews,
  combineReviewLedgers,
} = require('./generate-findings-ledger');

const repository = 'example-org/payments-service';
const prNumber = 154;
const headSha = 'abc123';

function validPayload(overrides = {}) {
  return {
    schema_version: 1,
    repository,
    pr_number: prNumber,
    head_sha: headSha,
    findings: [{
      id: 'HEADGATE-001',
      category: 'correctness',
      severity: 'high',
      confidence: 'high',
      source_detector: 'go-impact-chain',
      location: {
        path: 'internal/commands/example.go',
        start_line: 42,
        end_line: 44,
      },
      evidence: 'The changed command returns before persisting the state transition.',
      suggested_fix: 'Persist the state transition before returning.',
      suggestion: {
        applicability: 'committable',
        state: 'emitted',
        accepted: null,
      },
      duplicate_group: null,
      publish_decision: 'inline',
    }],
    ...overrides,
  };
}

test('extracts a hidden headgate-findings-ledger comment', () => {
  const body = `## Verdict\n\n<!-- headgate-findings-ledger\n${JSON.stringify(validPayload())}\n-->`;

  const result = extractJsonFindingsLedger(body);

  assert.equal(result.ok, true);
  assert.equal(result.value.findings[0].id, 'HEADGATE-001');
});

test('extracts a base64 hidden headgate-findings-ledger comment', () => {
  const encoded = Buffer.from(JSON.stringify(validPayload()), 'utf8').toString('base64');
  const body = `## Verdict\n\n<!-- headgate-findings-ledger:base64:${encoded} -->`;

  const result = extractJsonFindingsLedger(body);

  assert.equal(result.ok, true);
  assert.equal(result.value.findings[0].id, 'HEADGATE-001');
});

test('extracts a legacy json-findings-ledger block', () => {
  const body = `## Verdict\n\n\`\`\`json-findings-ledger\n${JSON.stringify(validPayload())}\n\`\`\``;

  const result = extractJsonFindingsLedger(body);

  assert.equal(result.ok, true);
  assert.equal(result.value.findings[0].id, 'HEADGATE-001');
});

test('filters prior preflight reviews when current preflight is clean', () => {
  const preflight = {
    id: 1,
    body: `## Verdict\n\n<!-- headgate-preflight-review -->\n\n<!-- headgate-findings-ledger\n${JSON.stringify(validPayload())}\n-->`,
  };
  const modelReview = {
    id: 2,
    body: `## Verdict\n\n<!-- headgate-findings-ledger\n${JSON.stringify(validPayload({ findings: [] }))}\n-->`,
  };

  assert.equal(isPreflightReview(preflight), true);
  assert.equal(shouldIgnorePreflightReviews(false), true);
  assert.equal(shouldIgnorePreflightReviews(true), false);
  assert.deepEqual(
    filterReviewsForCurrentRun([preflight, modelReview], { preflightHasBlocking: false })
      .map((review) => review.id),
    [2],
  );
  assert.deepEqual(
    filterReviewsForCurrentRun([preflight, modelReview], { preflightHasBlocking: true })
      .map((review) => review.id),
    [1, 2],
  );
});

test('malformed json-findings-ledger fails closed', () => {
  const result = extractJsonFindingsLedger('<!-- headgate-findings-ledger\n{"findings":\n-->');

  assert.equal(result.ok, false);
  assert.match(result.warning, /malformed/);
});

test('validates and normalizes all required finding fields', () => {
  const result = validateFindingsLedger(validPayload(), { repository, prNumber, headSha });

  assert.equal(result.ok, true);
  assert.equal(result.value.findings[0].severity, 'high');
  assert.equal(result.value.findings[0].publish_decision, 'inline');
  assert.equal(result.value.findings[0].suggestion.applicability, 'committable');
  assert.equal(result.value.findings[0].suggestion.state, 'emitted');
});

test('defaults missing suggestion metadata to not applicable', () => {
  const finding = { ...validPayload().findings[0] };
  delete finding.suggestion;

  const result = validateFindingsLedger(validPayload({ findings: [finding] }), { repository, prNumber, headSha });

  assert.equal(result.ok, true);
  assert.deepEqual(result.value.findings[0].suggestion, {
    applicability: 'not_applicable',
    state: 'not_applicable',
    accepted: null,
  });
});

test('normalizes non-committable emitted guidance to withheld', () => {
  const result = validateFindingsLedger(validPayload({
    findings: [{
      ...validPayload().findings[0],
      suggestion: {
        applicability: 'non_committable_guidance',
        state: 'emitted',
        accepted: null,
      },
    }],
  }), { repository, prNumber, headSha });

  assert.equal(result.ok, true);
  assert.equal(result.value.findings[0].suggestion.applicability, 'non_committable_guidance');
  assert.equal(result.value.findings[0].suggestion.state, 'withheld');
});

test('rejects accepted non-committable emitted guidance after normalization', () => {
  const result = validateFindingsLedger(validPayload({
    findings: [{
      ...validPayload().findings[0],
      suggestion: {
        applicability: 'non_committable_guidance',
        state: 'emitted',
        accepted: true,
      },
    }],
  }), { repository, prNumber, headSha });

  assert.equal(result.ok, false);
  assert.match(result.warning, /accepted can only be set for emitted suggestions/);
});

test('accepts withheld committable suggestions', () => {
  const result = validateFindingsLedger(validPayload({
    findings: [{
      ...validPayload().findings[0],
      suggestion: {
        applicability: 'committable',
        state: 'withheld',
        accepted: null,
      },
      publish_decision: 'artifact_only',
    }],
  }), { repository, prNumber, headSha });

  assert.equal(result.ok, true);
  assert.equal(result.value.findings[0].suggestion.applicability, 'committable');
  assert.equal(result.value.findings[0].suggestion.state, 'withheld');
});

test('rejects stale head sha', () => {
  const result = validateFindingsLedger(validPayload({ head_sha: 'old' }), { repository, prNumber, headSha });

  assert.equal(result.ok, false);
  assert.match(result.warning, /head_sha/);
});

test('rejects duplicate finding ids', () => {
  const finding = validPayload().findings[0];
  const result = validateFindingsLedger(validPayload({ findings: [finding, finding] }), { repository, prNumber, headSha });

  assert.equal(result.ok, false);
  assert.match(result.warning, /duplicate finding id/);
});

test('supports artifact-only and duplicate-suppressed findings in summary counts', () => {
  const payload = validPayload({
    findings: [
      validPayload().findings[0],
      {
        ...validPayload().findings[0],
        id: 'HEADGATE-002',
        severity: 'medium',
        confidence: 'medium',
        duplicate_group: 'root-1',
        publish_decision: 'artifact_only',
      },
      {
        ...validPayload().findings[0],
        id: 'HEADGATE-003',
        severity: 'low',
        confidence: 'low',
        duplicate_group: 'root-1',
        publish_decision: 'duplicate_suppressed',
      },
    ],
  });

  const result = validateFindingsLedger(payload, { repository, prNumber, headSha });
  assert.equal(result.ok, true);

  const ledger = normalizeLedger(result.value, { repository, prNumber, headSha, reviewId: 99, generatedAt: '2026-04-27T00:00:00Z' });
  assert.equal(ledger.summary.total, 3);
  assert.equal(ledger.summary.by_publish_decision.inline, 1);
  assert.equal(ledger.summary.by_publish_decision.artifact_only, 1);
  assert.equal(ledger.summary.by_publish_decision.duplicate_suppressed, 1);
  assert.equal(ledger.summary.by_suggestion_state.emitted, 3);
});

test('summarizes suggestion applicability and acceptance', () => {
  const payload = validPayload({
    findings: [
      {
        ...validPayload().findings[0],
        suggestion: {
          applicability: 'committable',
          state: 'emitted',
          accepted: true,
        },
      },
      {
        ...validPayload().findings[0],
        id: 'HEADGATE-002',
        suggestion: {
          applicability: 'committable',
          state: 'emitted',
          accepted: false,
        },
      },
      {
        ...validPayload().findings[0],
        id: 'HEADGATE-003',
        suggestion: {
          applicability: 'non_committable_guidance',
          state: 'withheld',
          accepted: null,
        },
      },
    ],
  });

  const result = validateFindingsLedger(payload, { repository, prNumber, headSha });
  assert.equal(result.ok, true);

  const ledger = normalizeLedger(result.value, { repository, prNumber, headSha, reviewId: 99 });
  assert.equal(ledger.summary.by_suggestion_applicability.committable, 2);
  assert.equal(ledger.summary.by_suggestion_applicability.non_committable_guidance, 1);
  assert.equal(ledger.summary.by_suggestion_state.emitted, 2);
  assert.equal(ledger.summary.by_suggestion_state.withheld, 1);
  assert.deepEqual(ledger.summary.suggestion_acceptance, {
    emitted: 2,
    known: 2,
    accepted: 1,
    rate: 0.5,
  });
  assert.equal(renderSuggestionAcceptance(ledger.summary.suggestion_acceptance), 'emitted: 2, known: 2, accepted: 1, rate: 50.0%');
});

test('supports empty findings ledger', () => {
  const result = validateFindingsLedger(validPayload({ findings: [] }), { repository, prNumber, headSha });
  assert.equal(result.ok, true);

  const ledger = normalizeLedger(result.value, { repository, prNumber, headSha, reviewId: 99, generatedAt: '2026-04-27T00:00:00Z' });
  assert.equal(ledger.summary.total, 0);
  assert.deepEqual(ledger.findings, []);
});

test('renders concise markdown summary', () => {
  const result = validateFindingsLedger(validPayload(), { repository, prNumber, headSha });
  const ledger = normalizeLedger(result.value, { repository, prNumber, headSha, reviewId: 99, generatedAt: '2026-04-27T00:00:00Z' });

  const summary = renderSummaryMarkdown(ledger);

  assert.match(summary, /HeadGate Findings Ledger/);
  assert.match(summary, /Total findings: 1/);
  assert.match(summary, /Artifact: `headgate-findings-ledger`/);
  assert.match(summary, /By suggestion applicability: committable: 1/);
  assert.match(summary, /Suggestion acceptance: emitted: 1, known: 0, accepted: 0, rate: n\/a/);
});

test('latest HeadGate review is scoped to current head', () => {
  const review = latestHeadGateReview([
    { id: 1, commit_id: 'old', submitted_at: '2026-04-24T10:00:00Z', user: { login: 'headgate-code-reviewer[bot]' } },
    { id: 2, commit_id: headSha, submitted_at: '2026-04-24T09:00:00Z', user: { login: 'headgate-code-reviewer[bot]' } },
    { id: 3, commit_id: headSha, submitted_at: '2026-04-24T11:00:00Z', user: { login: 'headgate-code-reviewer[bot]' } },
  ], headSha);

  assert.equal(review.id, 3);
});

test('combines ledgers from all current-head HeadGate reviews', () => {
  const body = (payload) => `<!-- headgate-findings-ledger\n${JSON.stringify(payload)}\n-->`;
  const reviews = currentHeadHeadGateReviews([
    { id: 1, commit_id: 'old', submitted_at: '2026-04-24T10:00:00Z', user: { login: 'headgate-code-reviewer[bot]' }, body: body(validPayload()) },
    { id: 2, commit_id: headSha, submitted_at: '2026-04-24T09:00:00Z', user: { login: 'headgate-code-reviewer[bot]' }, body: body(validPayload()) },
    {
      id: 3,
      commit_id: headSha,
      submitted_at: '2026-04-24T11:00:00Z',
      user: { login: 'headgate-code-reviewer[bot]' },
      body: body(validPayload({
        findings: [{
          ...validPayload().findings[0],
          id: 'SEC-001',
          category: 'security',
          source_detector: 'security-review',
        }],
      })),
    },
  ], headSha);

  const combined = combineReviewLedgers(reviews, { repository, prNumber, headSha });

  assert.equal(combined.findings.length, 2);
  assert.deepEqual(combined.findings.map((finding) => finding.id), ['HEADGATE-001', 'SEC-001']);
});

test('renames duplicate finding ids across independent review ledgers', () => {
  const body = (payload) => `<!-- headgate-findings-ledger\n${JSON.stringify(payload)}\n-->`;
  const finding = {
    ...validPayload().findings[0],
    id: 'FE-001',
    category: 'correctness',
    source_detector: 'frontend-review',
  };
  const reviews = currentHeadHeadGateReviews([
    { id: 10, commit_id: headSha, submitted_at: '2026-04-24T11:00:00Z', state: 'COMMENTED', user: { login: 'headgate-code-reviewer[bot]' }, body: body(validPayload({ findings: [finding] })) },
    { id: 11, commit_id: headSha, submitted_at: '2026-04-24T11:01:00Z', state: 'COMMENTED', user: { login: 'headgate-code-reviewer[bot]' }, body: body(validPayload({ findings: [finding] })) },
  ], headSha);

  const combined = combineReviewLedgers(reviews, { repository, prNumber, headSha });

  assert.deepEqual(combined.findings.map((item) => item.id), ['FE-001', 'review-11-FE-001']);
  assert.match(combined.warnings[0], /review 11: renamed duplicate finding id FE-001 to review-11-FE-001/);
  assert.equal(validateFindingsLedger(combined, { repository, prNumber, headSha }).ok, true);
});

test('fails closed when an approved review has no ledger block', () => {
  const reviews = currentHeadHeadGateReviews([
    {
      id: 4,
      commit_id: headSha,
      submitted_at: '2026-04-24T11:00:00Z',
      state: 'APPROVED',
      user: { login: 'headgate-code-reviewer[bot]' },
      body: '## Verdict: Ship It | Confidence: HIGH | Risk: R2\n\nClean change.',
    },
  ], headSha);

  assert.throws(
    () => combineReviewLedgers(reviews, { repository, prNumber, headSha }),
    /review 4: HeadGate review has no findings ledger block/,
  );
});

test('skips commented reviews without ledger while preserving valid review ledgers', () => {
  const body = `<!-- headgate-findings-ledger\n${JSON.stringify(validPayload())}\n-->`;
  const reviews = currentHeadHeadGateReviews([
    { id: 5, commit_id: headSha, submitted_at: '2026-04-24T11:00:00Z', state: 'APPROVED', user: { login: 'headgate-code-reviewer[bot]' }, body },
    { id: 6, commit_id: headSha, submitted_at: '2026-04-24T11:01:00Z', state: 'COMMENTED', user: { login: 'headgate-code-reviewer[bot]' }, body: '' },
  ], headSha);

  const combined = combineReviewLedgers(reviews, { repository, prNumber, headSha });

  assert.equal(combined.findings.length, 1);
  assert.match(combined.warnings[0], /skipped COMMENTED HeadGate review/);
});

test('coerces a legacy ledger payload into the canonical schema', () => {
  const legacy = {
    headgate_version: '1.0',
    pr: prNumber,
    commit_id: headSha,
    risk_tier: 'R1',
    verdict: 'APPROVE',
    confidence: 'HIGH',
    findings: [
      {
        id: 'SL-001',
        severity: 'suggestion',
        category: 'correctness',
        file: 'apps/partner/components/layouts/BillDetailsLayout/AlertBanner.tsx',
        line: 414,
        title: 'isVirtualCardReady omits cardStatus === VirtualCardIssued check',
        detail: 'PR description requires VirtualCardIssued in addition to fundingSucceeded.',
        status: 'open',
      },
    ],
  };

  const coerced = coerceLegacyFindingsLedger(legacy, { repository, prNumber, headSha });
  const result = validateFindingsLedger(coerced, { repository, prNumber, headSha });

  assert.equal(result.ok, true, result.warning);
  assert.equal(result.value.schema_version, 1);
  assert.equal(result.value.repository, repository);
  assert.equal(result.value.pr_number, prNumber);
  assert.equal(result.value.head_sha, headSha);
  assert.equal(result.value.findings[0].severity, 'info');
  assert.equal(result.value.findings[0].confidence, 'high');
  assert.equal(result.value.findings[0].source_detector, 'legacy-headgate-review');
  assert.equal(result.value.findings[0].location.path, legacy.findings[0].file);
  assert.equal(result.value.findings[0].location.start_line, legacy.findings[0].line);
  assert.match(result.value.findings[0].evidence, /VirtualCardIssued/);
  assert.equal(result.value.findings[0].publish_decision, 'artifact_only');
});

test('coerces a bare findings-only payload by filling identity from expected', () => {
  const bare = { findings: [] };
  const coerced = coerceLegacyFindingsLedger(bare, { repository, prNumber, headSha });
  const result = validateFindingsLedger(coerced, { repository, prNumber, headSha });

  assert.equal(result.ok, true, result.warning);
  assert.equal(result.value.repository, repository);
  assert.equal(result.value.pr_number, prNumber);
  assert.equal(result.value.head_sha, headSha);
});

test('coerces hidden 1.1 schema review payloads from current HeadGate reviews', () => {
  const legacy = {
    schema_version: '1.1',
    pr: prNumber,
    head_sha: headSha,
    risk_tier: 'R0',
    verdict: 'APPROVED',
    confidence: 'high',
    findings: [],
  };

  const coerced = coerceLegacyFindingsLedger(legacy, { repository, prNumber, headSha });
  const result = validateFindingsLedger(coerced, { repository, prNumber, headSha });

  assert.equal(result.ok, true, result.warning);
  assert.equal(result.value.schema_version, 1);
  assert.equal(result.value.repository, repository);
  assert.equal(result.value.pr_number, prNumber);
});

test('coerces hidden schema 1.1 review payloads from early hidden ledger output', () => {
  const legacy = {
    schema: '1.1',
    pr: prNumber,
    head_sha: headSha,
    risk_tier: 'R0',
    verdict: 'approve',
    confidence: 'high',
    findings: [],
  };

  const coerced = coerceLegacyFindingsLedger(legacy, { repository, prNumber, headSha });
  const result = validateFindingsLedger(coerced, { repository, prNumber, headSha });

  assert.equal(result.ok, true, result.warning);
  assert.equal(result.value.schema_version, 1);
  assert.equal(result.value.repository, repository);
  assert.equal(result.value.pr_number, prNumber);
});

test('combineReviewLedgers accepts legacy ledger payloads', () => {
  const legacyBody = `<!-- headgate-findings-ledger\n${JSON.stringify({
    headgate_version: '1.0',
    pr: prNumber,
    commit_id: headSha,
    confidence: 'HIGH',
    findings: [
      {
        id: 'SL-001',
        severity: 'suggestion',
        category: 'correctness',
        file: 'a.tsx',
        line: 10,
        title: 'Legacy title',
        detail: 'Legacy detail',
      },
    ],
  })}\n-->`;
  const reviews = currentHeadHeadGateReviews([
    { id: 8, commit_id: headSha, submitted_at: '2026-05-04T17:03:07Z', state: 'APPROVED', user: { login: 'headgate-code-reviewer[bot]' }, body: legacyBody },
  ], headSha);

  const combined = combineReviewLedgers(reviews, { repository, prNumber, headSha });

  assert.equal(combined.findings.length, 1);
  assert.equal(combined.findings[0].severity, 'info');
  assert.equal(combined.findings[0].location.path, 'a.tsx');
});

test('legacy ledger identity is realigned to expected even when embedded values are stale', () => {
  // Models the GitHub-repointed-review case: PR 4109's legacy review had its
  // commit_id reassigned by GitHub to a new head, but the embedded ledger
  // still references the old sha. We trust the workflow-supplied identity.
  const stale = {
    headgate_version: '1.0',
    pr: 9999,
    commit_id: 'staleSha',
    confidence: 'HIGH',
    findings: [],
  };

  const coerced = coerceLegacyFindingsLedger(stale, { repository, prNumber, headSha });
  const result = validateFindingsLedger(coerced, { repository, prNumber, headSha });

  assert.equal(result.ok, true, result.warning);
  assert.equal(result.value.pr_number, prNumber);
  assert.equal(result.value.head_sha, headSha);
});

test('coerces hybrid legacy ledger with stringly-typed schema_version and legacy pr key', () => {
  // Models PR 4109 review 4222166986: a third variant emitted by the bot —
  // schema_version stored as the string "1", canonical head_sha but legacy
  // top-level pr/verdict/confidence/risk_tier and per-finding file/line/title/detail/fix.
  const hybrid = {
    schema_version: '1',
    pr: prNumber,
    head_sha: headSha,
    verdict: 'APPROVE',
    confidence: 'HIGH',
    risk_tier: 'R2',
    findings: [
      {
        id: 'F001',
        severity: 'suggestion',
        category: 'correctness',
        file: 'a.tsx',
        line: 460,
        title: 'Hybrid title',
        detail: 'Hybrid detail',
        fix: 'Hybrid fix',
      },
    ],
  };

  const coerced = coerceLegacyFindingsLedger(hybrid, { repository, prNumber, headSha });
  const result = validateFindingsLedger(coerced, { repository, prNumber, headSha });

  assert.equal(result.ok, true, result.warning);
  assert.equal(result.value.schema_version, 1);
  assert.equal(result.value.pr_number, prNumber);
  assert.equal(result.value.findings[0].suggested_fix, 'Hybrid fix');
});

test('canonical ledger with mismatched head_sha still fails closed', () => {
  const stale = {
    schema_version: 1,
    repository,
    pr_number: prNumber,
    head_sha: 'staleSha',
    findings: [],
  };

  const coerced = coerceLegacyFindingsLedger(stale, { repository, prNumber, headSha });
  const result = validateFindingsLedger(coerced, { repository, prNumber, headSha });

  assert.equal(result.ok, false);
  assert.match(result.warning, /head_sha/);
});

test('fails closed when a changes-requested review has no ledger block', () => {
  const reviews = currentHeadHeadGateReviews([
    {
      id: 7,
      commit_id: headSha,
      submitted_at: '2026-04-24T11:00:00Z',
      state: 'CHANGES_REQUESTED',
      user: { login: 'headgate-code-reviewer[bot]' },
      body: '## Verdict: Needs Work | Confidence: HIGH | Risk: R2',
    },
  ], headSha);

  assert.throws(
    () => combineReviewLedgers(reviews, { repository, prNumber, headSha }),
    /review 7: HeadGate review has no findings ledger block/,
  );
});

test('skips superseded terminal reviews without ledgers when latest terminal review is valid', () => {
  const body = `<!-- headgate-findings-ledger\n${JSON.stringify(validPayload())}\n-->`;
  const reviews = currentHeadHeadGateReviews([
    {
      id: 8,
      commit_id: headSha,
      submitted_at: '2026-04-24T11:00:00Z',
      state: 'CHANGES_REQUESTED',
      user: { login: 'headgate-code-reviewer[bot]' },
      body: '## Verdict: Needs Work | Confidence: HIGH | Risk: R2',
    },
    {
      id: 9,
      commit_id: headSha,
      submitted_at: '2026-04-24T11:05:00Z',
      state: 'APPROVED',
      user: { login: 'headgate-code-reviewer[bot]' },
      body,
    },
  ], headSha);

  const combined = combineReviewLedgers(reviews, { repository, prNumber, headSha });

  assert.equal(combined.findings.length, 1);
  assert.match(combined.warnings[0], /skipped superseded CHANGES_REQUESTED HeadGate review/);
});

// --- slice 2: optional provenance / carried_from_round (present-only normalization) ---

test('optional registry fields survive validation when present and valid', () => {
  const finding = {
    id: 'GO-001', category: 'correctness', severity: 'medium', confidence: 'high',
    source_detector: 'go-review',
    location: { path: 'a.go', start_line: 1, end_line: 1 },
    evidence: 'ev', suggested_fix: 'fix',
    suggestion: { applicability: 'not_applicable', state: 'not_applicable', accepted: null },
    duplicate_group: null, publish_decision: 'duplicate_suppressed',
    provenance: 'human', carried_from_round: 2,
  };
  const result = validateFindingsLedger({
    schema_version: 1, repository: 'o/r', pr_number: 1, head_sha: 'abc', findings: [finding],
  }, { repository: 'o/r', prNumber: 1, headSha: 'abc' });
  assert.equal(result.ok, true, result.warning);
  assert.equal(result.value.findings[0].provenance, 'human');
  assert.equal(result.value.findings[0].carried_from_round, 2);
});

test('absent optional fields normalize byte-identically to today (golden)', () => {
  const finding = {
    id: 'GO-001', category: 'correctness', severity: 'medium', confidence: 'high',
    source_detector: 'go-review',
    location: { path: 'a.go', start_line: 1, end_line: 1 },
    evidence: 'ev', suggested_fix: 'fix',
    suggestion: { applicability: 'not_applicable', state: 'not_applicable', accepted: null },
    duplicate_group: null, publish_decision: 'inline',
  };
  const result = validateFindingsLedger({
    schema_version: 1, repository: 'o/r', pr_number: 1, head_sha: 'abc', findings: [finding],
  }, { repository: 'o/r', prNumber: 1, headSha: 'abc' });
  assert.equal(result.ok, true);
  const normalized = result.value.findings[0];
  assert.ok(!('provenance' in normalized), 'provenance must be omitted when absent');
  assert.ok(!('carried_from_round' in normalized), 'carried_from_round must be omitted when absent');
  // byte-identical golden: serialize and pin the exact key set
  assert.deepEqual(Object.keys(normalized).sort(), [
    'category', 'confidence', 'duplicate_group', 'evidence', 'id', 'location',
    'publish_decision', 'severity', 'source_detector', 'suggested_fix', 'suggestion',
  ]);
});

test('invalid optional values reject (never silently dropped)', () => {
  const base = {
    id: 'GO-001', category: 'correctness', severity: 'medium', confidence: 'high',
    source_detector: 'go-review',
    location: { path: 'a.go', start_line: 1, end_line: 1 },
    evidence: 'ev', suggested_fix: 'fix',
    suggestion: { applicability: 'not_applicable', state: 'not_applicable', accepted: null },
    duplicate_group: null, publish_decision: 'inline',
  };
  for (const patch of [{ provenance: 'robot' }, { carried_from_round: 0 }, { carried_from_round: -1 }, { carried_from_round: 1.5 }]) {
    const result = validateFindingsLedger({
      schema_version: 1, repository: 'o/r', pr_number: 1, head_sha: 'abc',
      findings: [{ ...base, ...patch }],
    }, { repository: 'o/r', prNumber: 1, headSha: 'abc' });
    assert.equal(result.ok, false, JSON.stringify(patch));
  }
});

// --- slice 3: TEST_WIRING_FILE merge ---

test('testWiringFinding emits a valid medium tests finding only for NOT-wired + new tests', () => {
  const os3 = require('node:os');
  const path3 = require('node:path');
  const file = path3.join(os3.tmpdir(), `wiring-merge-${process.pid}-${Math.random().toString(36).slice(2)}.json`);
  fs.writeFileSync(file, JSON.stringify({
    status: 'NOT-wired', new_or_moved_tests: 2,
    results: [{ dir: 'packages/app', status: 'NOT-wired', detail: 'CI runs `test:unit` but the package defines [test]' }],
  }));
  const finding = testWiringFinding({ TEST_WIRING_FILE: file });
  assert.equal(finding.id, 'WIRING-001');
  assert.equal(finding.severity, 'medium');
  // must pass the shared validator
  const result = validateFindingsLedger({
    schema_version: 1, repository: 'o/r', pr_number: 1, head_sha: 'abc', findings: [finding],
  }, { repository: 'o/r', prNumber: 1, headSha: 'abc' });
  assert.equal(result.ok, true, result.warning);
  // non-triggers: wired / NOT-wired without new tests / missing file / unreadable file
  fs.writeFileSync(file, JSON.stringify({ status: 'wired', new_or_moved_tests: 2, results: [] }));
  assert.equal(testWiringFinding({ TEST_WIRING_FILE: file }), null);
  fs.writeFileSync(file, JSON.stringify({ status: 'NOT-wired', new_or_moved_tests: 0, results: [] }));
  assert.equal(testWiringFinding({ TEST_WIRING_FILE: file }), null);
  assert.equal(testWiringFinding({ TEST_WIRING_FILE: '/nonexistent.json' }), null);
  fs.writeFileSync(file, 'not json');
  assert.equal(testWiringFinding({ TEST_WIRING_FILE: file }), null);
  assert.equal(testWiringFinding({}), null);
});
