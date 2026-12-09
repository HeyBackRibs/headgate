#!/usr/bin/env node
'use strict';

const test = require('node:test');
const assert = require('node:assert/strict');
const path = require('node:path');
const { execFileSync } = require('node:child_process');
const { runLocalReview } = require('./headgate-local-review');

const REPO_ROOT = path.resolve(__dirname, '..');

test('CLI --sample --dry-run runs Rust preflight and xAI budget-plan offline', () => {
  const report = JSON.parse(execFileSync('node', ['scripts/headgate-local-review.js', '--sample', '--dry-run', '--json'], { cwd: REPO_ROOT, encoding: 'utf8' }));
  assert.equal(report.mode, 'dry-run');
  assert.equal(report.provider, 'xai');
  assert.equal(report.model, 'grok-4.3');
  assert.equal(report.riskTier, 'R3');
  assert.equal(report.budgetPlan.provider, 'xai');
  const ruleIds = new Set((report.preflight.findings || []).map((f) => f.rule_id));
  for (const id of ['GO-HTTP-001', 'GOSEC-HTTP-001', 'SEC-SQL-001']) assert.ok(ruleIds.has(id), `expected ${id}`);
});

test('runLocalReview live mode with xAI calls Responses API (store=false) and validates ledger', async () => {
  let calledUrl = '';
  let sentBody = null;
  const result = await runLocalReview({
    sample: true, provider: 'xai', apiKey: 'xai-test-key', env: { XAI_API_KEY: 'xai-test-key' },
    fetchImpl: async (url, init) => {
      calledUrl = url;
      sentBody = JSON.parse(init.body);
      return {
        ok: true, status: 200, headers: { get: () => null },
        text: async () => JSON.stringify({
          id: 'resp_local_demo', status: 'completed',
          output: [{ type: 'message', role: 'assistant', content: [{ type: 'output_text', text: '## Verdict: REQUEST_CHANGES\n\n## Finding GROK-001\n- Path: web/CheckoutBadge.tsx\n- Line: 4\n- Severity: high\n- Category: security\n- Evidence: Renders raw labelHtml via dangerouslySetInnerHTML.\n- Consequence: Stored or reflected XSS.\n- Fix: Sanitize with DOMPurify before rendering.' }] }],
        }),
      };
    },
  });
  assert.equal(calledUrl, 'https://api.x.ai/v1/responses');
  assert.equal(sentBody.store, false);
  assert.equal(sentBody.model, 'grok-4.3');
  assert.equal(result.mode, 'live');
  assert.equal(result.review.event, 'REQUEST_CHANGES');
  assert.equal(result.review.ledger.findings[0].id, 'GROK-001');
  assert.equal(result.review.ledger.findings[0].location.path, 'web/CheckoutBadge.tsx');
});
