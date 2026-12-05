#!/usr/bin/env node
'use strict';

const test = require('node:test');
const assert = require('node:assert/strict');
const {
  parseFastReviewMarkdown,
  buildPrompt,
  warnOnLatency,
  run,
  callAnthropic,
  degradedBody,
  retryAfterMs,
  RETRYABLE_STATUS,
} = require('./run-fast-anthropic-review');
const {
  extractJsonFindingsLedger,
} = require('./generate-findings-ledger');

const expected = {
  repository: 'example-org/payments-service',
  prNumber: 351,
  headSha: 'abc123',
};

const cleanMarkdown = `## Verdict: APPROVE

## Findings

No findings.`;

const findingMarkdown = `## Verdict: REQUEST_CHANGES

## Finding FAST-001
- Path: internal/foo.go
- Line: 42
- Severity: high
- Category: correctness
- Evidence: The changed branch returns before persisting state.
- Consequence: The caller observes success while the state change is lost.
- Fix: Persist state before returning.`;

test('buildPrompt requires structured markdown instead of hidden JSON ledger', () => {
  const prompt = buildPrompt({ expected, context: 'diff --git a/foo.go b/foo.go', riskTier: 'R2' });

  assert.match(prompt, /PR #351/);
  assert.match(prompt, /example-org\/payments-service/);
  assert.match(prompt, /abc123/);
  assert.match(prompt, /strict structured markdown only/);
  assert.match(prompt, /Do not wrap it in JSON/);
  assert.match(prompt, /Path: path\/to\/file\.ext/);
  assert.doesNotMatch(prompt, /<!-- headgate-findings-ledger/);
});

test('parseFastReviewMarkdown converts clean structured markdown to a canonical empty ledger', () => {
  const result = parseFastReviewMarkdown(cleanMarkdown, expected, 'R2');

  assert.equal(result.event, 'APPROVE');
  const extracted = extractJsonFindingsLedger(result.body);
  assert.equal(extracted.ok, true);
  assert.equal(extracted.value.repository, expected.repository);
  assert.equal(extracted.value.pr_number, expected.prNumber);
  assert.equal(extracted.value.head_sha, expected.headSha);
  assert.deepEqual(extracted.value.findings, []);
});

test('parseFastReviewMarkdown comments instead of approving clean R3 reviews', () => {
  const result = parseFastReviewMarkdown(cleanMarkdown, expected, 'R3');

  assert.equal(result.event, 'COMMENT');
});

test('parseFastReviewMarkdown converts finding markdown to a valid ledger', () => {
  const result = parseFastReviewMarkdown(findingMarkdown, expected, 'R2');

  assert.equal(result.event, 'REQUEST_CHANGES');
  const extracted = extractJsonFindingsLedger(result.body);
  assert.equal(extracted.ok, true);
  assert.equal(extracted.value.findings.length, 1);
  assert.deepEqual(extracted.value.findings[0], {
    id: 'FAST-001',
    category: 'correctness',
    severity: 'high',
    confidence: 'medium',
    source_detector: 'fast-structured-markdown',
    location: {
      path: 'internal/foo.go',
      start_line: 42,
      end_line: 42,
    },
    evidence: 'The changed branch returns before persisting state. Consequence: The caller observes success while the state change is lost.',
    suggested_fix: 'Persist state before returning.',
    suggestion: {
      applicability: 'non_committable_guidance',
      state: 'withheld',
      accepted: null,
    },
    duplicate_group: null,
    publish_decision: 'summary',
  });
});

test('parseFastReviewMarkdown fails closed on malformed finding markdown', () => {
  assert.throws(
    () => parseFastReviewMarkdown(`## Verdict: REQUEST_CHANGES

## Finding FAST-001
- Path: internal/foo.go
- Line: 42
- Severity: high
- Category: correctness
- Evidence: Evidence exists.
- Consequence: Consequence exists.`, expected, 'R2'),
    /missing fix/,
  );
});

test('parseFastReviewMarkdown rejects legacy hidden ledger output', () => {
  assert.throws(
    () => parseFastReviewMarkdown(`## Verdict: APPROVE

<!-- headgate-findings-ledger
{"findings":[]}
-->`, expected, 'R2'),
    /structured markdown, not a hidden JSON ledger/,
  );
});

test('warnOnLatency warns on SLO misses without failing review flow', () => {
  const warnings = [];

  const warned = warnOnLatency(5_000, 1_000, (message) => warnings.push(message));

  assert.equal(warned, true);
  assert.equal(warnings.length, 1);
  assert.match(warnings[0], /latency SLO missed/);
});

test('warnOnLatency stays quiet inside the SLO', () => {
  const warnings = [];

  const warned = warnOnLatency(900, 1_000, (message) => warnings.push(message));

  assert.equal(warned, false);
  assert.deepEqual(warnings, []);
});

test('run validates and submits clean structured markdown payload', async () => {
  let submitted = null;
  const payload = await run({
    expected,
    context: 'review context',
    apiKey: 'test-key',
    model: 'claude-sonnet-4-6',
    env: {
      ANTHROPIC_API_KEY: 'test-key',
      RISK_TIER: 'R2',
      HEADGATE_FAST_MODEL_TIMEOUT_MS: '1000',
      HEADGATE_FAST_LATENCY_SLO_MS: '1000',
    },
    fetchImpl: async () => ({
      ok: true,
      text: async () => JSON.stringify({
        content: [{ type: 'text', text: cleanMarkdown }],
      }),
    }),
    now: (() => {
      const values = [0, 500];
      return () => values.shift() ?? 500;
    })(),
    submitReview: (_repo, _prNumber, reviewPayload) => {
      submitted = reviewPayload;
    },
  });

  assert.equal(payload.event, 'APPROVE');
  assert.equal(payload.commit_id, 'abc123');
  assert.match(submitted.body, /headgate-findings-ledger/);
});

test('run fails closed on malformed structured markdown', async () => {
  await assert.rejects(
    () => run({
      expected,
      context: 'review context',
      apiKey: 'test-key',
      model: 'claude-sonnet-4-6',
      env: {
        ANTHROPIC_API_KEY: 'test-key',
        RISK_TIER: 'R2',
        HEADGATE_FAST_MODEL_TIMEOUT_MS: '1000',
      },
      fetchImpl: async () => ({
        ok: true,
        text: async () => JSON.stringify({
          content: [{ type: 'text', text: '## Verdict: REQUEST_CHANGES\n\n## Findings\n\nNeeds work.' }],
        }),
      }),
      submitReview: () => {
        throw new Error('submit should not be called');
      },
    }),
    /must include ## Findings with "No findings." or structured findings|requested changes without structured findings/,
  );
});

// --- Slice 2: availability (REQ-101..104, 106) ---

const okResponse = (text) => ({ ok: true, status: 200, text: async () => JSON.stringify({ content: [{ type: 'text', text }] }) });
const errResponse = (status, headers = {}) => ({ ok: false, status, headers: { get: (n) => headers[n.toLowerCase()] }, text: async () => 'err' });
const noSleep = async () => {};

test('retryAfterMs parses numeric seconds, caps, and rejects invalid/past', () => {
  assert.equal(retryAfterMs('2'), 2000);
  assert.equal(retryAfterMs('9999'), 20_000); // capped
  assert.equal(retryAfterMs(undefined), null);
  assert.equal(retryAfterMs('not-a-date'), null);
  assert.equal(retryAfterMs('Thu, 01 Jan 1970 00:00:00 GMT'), null); // past
});

test('RETRYABLE_STATUS covers the documented transient set', () => {
  for (const s of [408, 409, 425, 429, 500, 502, 503, 504, 529]) assert.equal(RETRYABLE_STATUS.has(s), true);
  for (const s of [400, 401, 403, 404, 422]) assert.equal(RETRYABLE_STATUS.has(s), false);
});

test('callAnthropic retries a 429 then succeeds', async () => {
  let calls = 0;
  const text = await callAnthropic({
    apiKey: 'k', model: 'm', prompt: 'p', sleep: noSleep,
    fetchImpl: async () => { calls += 1; return calls === 1 ? errResponse(429) : okResponse('## Verdict: APPROVE\n\n## Findings\n\nNo findings.'); },
  });
  assert.equal(calls, 2);
  assert.match(text, /Verdict: APPROVE/);
});

test('callAnthropic honors Retry-After on a 503 then succeeds (delay applied, not backoff)', async () => {
  let calls = 0;
  const delays = [];
  const text = await callAnthropic({
    apiKey: 'k', model: 'm', prompt: 'p',
    sleep: async (ms) => { delays.push(ms); },
    fetchImpl: async () => { calls += 1; return calls === 1 ? errResponse(503, { 'retry-after': '2' }) : okResponse('## Verdict: APPROVE\n\n## Findings\n\nNo findings.'); },
  });
  assert.equal(calls, 2);
  assert.deepEqual(delays, [2000]); // Retry-After: 2 honored verbatim, not jittered backoff
  assert.match(text, /Verdict: APPROVE/);
});

test('callAnthropic throws availability error after exhausting retries (4 attempts)', async () => {
  let calls = 0;
  await assert.rejects(
    () => callAnthropic({ apiKey: 'k', model: 'm', prompt: 'p', sleep: noSleep, fetchImpl: async () => { calls += 1; return errResponse(503); } }),
    (err) => err.availability === true,
  );
  assert.equal(calls, 4);
});

test('callAnthropic retries transient AbortError then degrades to availability error', async () => {
  let calls = 0;
  await assert.rejects(
    () => callAnthropic({ apiKey: 'k', model: 'm', prompt: 'p', sleep: noSleep, fetchImpl: async () => { calls += 1; const e = new Error('aborted'); e.name = 'AbortError'; throw e; } }),
    (err) => err.availability === true,
  );
  assert.equal(calls, 4);
});

test('callAnthropic fails closed (not availability) on non-retryable 401, no retry', async () => {
  let calls = 0;
  await assert.rejects(
    () => callAnthropic({ apiKey: 'k', model: 'm', prompt: 'p', sleep: noSleep, fetchImpl: async () => { calls += 1; return errResponse(401); } }),
    (err) => err.availability !== true && /failed 401/.test(err.message),
  );
  assert.equal(calls, 1);
});

test('callAnthropic fails closed (not availability) on max_tokens truncation', async () => {
  await assert.rejects(
    () => callAnthropic({
      apiKey: 'k', model: 'm', prompt: 'p', sleep: noSleep,
      fetchImpl: async () => ({ ok: true, status: 200, text: async () => JSON.stringify({ stop_reason: 'max_tokens', content: [{ type: 'text', text: 'partial' }] }) }),
    }),
    (err) => err.availability !== true && /truncated/.test(err.message),
  );
});

test('run() degrades to a REQUEST_CHANGES with a valid empty ledger when the model is unreachable', async () => {
  let submitted = null;
  const payload = await run({
    expected,
    context: 'review context',
    apiKey: 'test-key',
    model: 'claude-sonnet-4-6',
    env: { ANTHROPIC_API_KEY: 'test-key', RISK_TIER: 'R2' },
    sleep: noSleep,
    fetchImpl: async () => errResponse(503),
    submitReview: (_repo, _prNumber, reviewPayload) => { submitted = reviewPayload; },
  });
  assert.equal(payload.event, 'REQUEST_CHANGES');
  assert.equal(submitted.commit_id, 'abc123');
  assert.match(submitted.body, /degraded/i);
  const ledger = extractJsonFindingsLedger(submitted.body);
  assert.equal(ledger.ok, true);
  assert.deepEqual(ledger.value.findings, []);
});

test('degradedBody builds a valid REQUEST_CHANGES body with an empty ledger', () => {
  const body = degradedBody(expected, { RISK_TIER: 'R3' });
  assert.match(body, /Verdict: Needs Work/);
  const ledger = extractJsonFindingsLedger(body);
  assert.equal(ledger.ok, true);
  assert.equal(ledger.value.head_sha, 'abc123');
  assert.deepEqual(ledger.value.findings, []);
});

// --- Tolerant-but-fail-closed parser contract ---

const validFinding = (id, depth = '##') => `${depth} Finding ${id}

- Path: src/x.go
- Line: 12
- Severity: HIGH
- Category: correctness
- Evidence: bad thing
- Consequence: breaks
- Fix: do better`;

test('tolerates ### heading depth + trailing punctuation and parses the finding', () => {
  const md = `### Verdict: REQUEST_CHANGES\n\n${validFinding('FAST-1', '###').replace('Finding FAST-1', 'Finding FAST-1:')}`;
  const { event, ledger } = parseFastReviewMarkdown(md, expected, 'R2');
  assert.equal(event, 'REQUEST_CHANGES');
  assert.equal(ledger.findings.length, 1);
});

test('tolerates * bullets for fields', () => {
  const md = `## Verdict: REQUEST_CHANGES\n\n## Finding FAST-2\n\n* Path: a.go\n* Line: 1\n* Severity: HIGH\n* Category: correctness\n* Evidence: e\n* Consequence: c\n* Fix: f`;
  const { ledger } = parseFastReviewMarkdown(md, expected, 'R2');
  assert.equal(ledger.findings.length, 1);
});

test('garbage review throws (never APPROVE)', () => {
  assert.throws(() => parseFastReviewMarkdown('just some prose, no structure', expected, 'R2'));
});

test('a Finding heading with a missing field throws (no skip-to-empty)', () => {
  const md = `## Verdict: REQUEST_CHANGES\n\n## Finding FAST-3\n\n- Path: a.go\n- Severity: HIGH`;
  assert.throws(() => parseFastReviewMarkdown(md, expected, 'R2'), /missing/);
});

test('REQUEST_CHANGES verdict with zero parseable findings throws', () => {
  const md = `## Verdict: REQUEST_CHANGES\n\n## Findings\n\nNo findings.`;
  assert.throws(() => parseFastReviewMarkdown(md, expected, 'R2'));
});

test('duplicate finding id throws', () => {
  const md = `## Verdict: REQUEST_CHANGES\n\n${validFinding('DUP')}\n\n${validFinding('DUP')}`;
  assert.throws(() => parseFastReviewMarkdown(md, expected, 'R2'), /duplicate/);
});

test('fence-aware: a fenced ## Finding inside Evidence does not create a second section', () => {
  const md = `## Verdict: REQUEST_CHANGES

## Finding REAL

- Path: a.go
- Line: 1
- Severity: HIGH
- Category: correctness
- Evidence: see this snippet:
\`\`\`
## Finding FAKE
not a real finding
\`\`\`
- Consequence: c
- Fix: f`;
  const { ledger } = parseFastReviewMarkdown(md, expected, 'R2');
  assert.equal(ledger.findings.length, 1, 'fenced fake finding must not become a section');
  assert.equal(ledger.findings[0].id, 'REAL');
});

test('tier matrix: clean APPROVE + no findings => APPROVE (R2), COMMENT (R3/unclassified)', () => {
  const clean = '## Verdict: APPROVE\n\n## Findings\n\nNo findings.';
  assert.equal(parseFastReviewMarkdown(clean, expected, 'R2').event, 'APPROVE');
  assert.equal(parseFastReviewMarkdown(clean, expected, 'R3').event, 'COMMENT');
  assert.equal(parseFastReviewMarkdown(clean, expected, 'unclassified').event, 'COMMENT');
});

test('base64 ledger round-trips a finding whose field contains -->', () => {
  const md = `## Verdict: REQUEST_CHANGES

## Finding ARROW

- Path: a.go
- Line: 1
- Severity: HIGH
- Category: correctness
- Evidence: contains --> a comment terminator
- Consequence: c
- Fix: f`;
  const { body } = parseFastReviewMarkdown(md, expected, 'R2');
  const extracted = extractJsonFindingsLedger(body);
  assert.ok(extracted.ok, `ledger must extract despite --> in a field: ${extracted.warning || ''}`);
  assert.equal(extracted.value.findings.length, 1);
});

test('fast prompt static lens rules stay within budget (4 lines, < 400 chars)', () => {
  const prompt = buildPrompt({
    expected: { prNumber: 1, repository: 'o/r', headSha: 'abc' },
    context: 'ctx',
    riskTier: 'R1',
  });
  const start = prompt.indexOf('If the context carries Behavior-Parity');
  assert.ok(start !== -1, 'lens rules present');
  const block = prompt.slice(start, prompt.indexOf('Return strict structured markdown'));
  assert.ok(block.length < 400, `static lens block too large: ${block.length}`);
  assert.ok(block.split('\n').filter((l) => l.trim()).length <= 4);
});
