#!/usr/bin/env node
'use strict';

const test = require('node:test');
const assert = require('node:assert/strict');
const {
  resolveProvider,
  resolveApiKey,
  callProvider,
  callXai,
  callOpenAICompatible,
  parseFastReviewMarkdown,
  run,
} = require('./run-fast-review');
const { extractJsonFindingsLedger } = require('./generate-findings-ledger');

const expected = {
  repository: 'example-org/payments-service',
  prNumber: 77,
  headSha: 'deadbeef1234',
};

const cleanMarkdown = `## Verdict: APPROVE

## Findings

No findings.`;

const findingMarkdown = `## Verdict: REQUEST_CHANGES

## Finding GROK-001
- Path: internal/client.go
- Line: 18
- Severity: high
- Category: reliability
- Evidence: Uses &http.Client{} without a timeout.
- Consequence: Slow upstream sockets exhaust worker goroutines.
- Fix: Configure Timeout: 10 * time.Second on http.Client.`;

const noSleep = async () => {};

test('resolveProvider honors explicit HEADGATE_PROVIDER, model prefix, and API key order', () => {
  assert.equal(resolveProvider({ provider: 'xAI' }, {}), 'xai');
  assert.equal(resolveProvider({}, { HEADGATE_PROVIDER: 'openai-compatible' }), 'openai-compatible');
  assert.equal(resolveProvider({ model: 'grok-4.7' }, {}), 'xai');
  assert.equal(resolveProvider({}, { HEADGATE_MODEL: 'grok-4.3' }), 'xai');
  assert.equal(resolveProvider({}, { HEADGATE_MODEL: 'claude-sonnet-4-6' }), 'anthropic');
  assert.equal(resolveProvider({}, { XAI_API_KEY: 'xai-test' }), 'xai');
  assert.equal(resolveProvider({}, { HEADGATE_XAI_API_KEY: 'xai-test' }), 'xai');
  assert.equal(resolveProvider({}, { ANTHROPIC_API_KEY: 'ant-test' }), 'anthropic');
  assert.equal(resolveProvider({}, { OPENAI_API_KEY: 'oa-test' }), 'openai-compatible');
  assert.throws(() => resolveProvider({ provider: 'bogus' }, {}), /Unsupported provider/);
});

test('resolveApiKey resolves provider-specific env keys and fails closed when missing', () => {
  assert.equal(resolveApiKey('xai', {}, { XAI_API_KEY: 'x1' }), 'x1');
  assert.equal(resolveApiKey('xai', {}, { HEADGATE_XAI_API_KEY: 'x2' }), 'x2');
  assert.equal(resolveApiKey('openai-compatible', {}, { HEADGATE_API_KEY: 'o1' }), 'o1');
  assert.throws(() => resolveApiKey('xai', {}, {}), /XAI_API_KEY/);
  assert.throws(() => resolveApiKey('openai-compatible', {}, {}), /OPENAI_API_KEY/);
});

test('callXai posts to Responses API with store=false by default and extracts output_text', async () => {
  let capturedUrl = '';
  let capturedInit = null;
  const text = await callXai({
    apiKey: 'xai-secret',
    model: 'grok-4.7',
    prompt: 'Review this diff',
    env: {},
    fetchImpl: async (url, init) => {
      capturedUrl = url;
      capturedInit = init;
      return {
        ok: true,
        status: 200,
        headers: { get: () => null },
        text: async () => JSON.stringify({
          id: 'resp_1',
          status: 'completed',
          output: [
            {
              type: 'message',
              role: 'assistant',
              content: [{ type: 'output_text', text: cleanMarkdown }],
            },
          ],
        }),
      };
    },
  });

  assert.equal(capturedUrl, 'https://api.x.ai/v1/responses');
  assert.equal(capturedInit.headers.Authorization, 'Bearer xai-secret');
  const body = JSON.parse(capturedInit.body);
  assert.equal(body.model, 'grok-4.7');
  assert.equal(body.store, false);
  assert.equal(body.max_output_tokens, 4096);
  assert.equal(body.input[0].role, 'system');
  assert.equal(body.input[1].content, 'Review this diff');
  assert.match(text, /## Verdict: APPROVE/);
});

test('callXai fails closed (non-availability) when status is incomplete', async () => {
  await assert.rejects(
    () => callXai({
      apiKey: 'xai-secret',
      model: 'grok-4.3',
      prompt: 'p',
      sleep: noSleep,
      env: {},
      fetchImpl: async () => ({
        ok: true,
        status: 200,
        text: async () => JSON.stringify({
          status: 'incomplete',
          incomplete_details: { reason: 'max_output_tokens' },
          output: [{ type: 'message', content: [{ type: 'output_text', text: 'partial' }] }],
        }),
      }),
    }),
    (err) => err.availability !== true && /truncated.*incomplete/i.test(err.message),
  );
});

test('callXai retries 429 and run() degrades to fail-closed REQUEST_CHANGES when unreachable', async () => {
  let calls = 0;
  let submitted = null;
  const payload = await run({
    provider: 'xai',
    expected,
    context: 'diff --git a/a.go b/a.go',
    env: { XAI_API_KEY: 'xai-key', RISK_TIER: 'R2' },
    sleep: noSleep,
    fetchImpl: async () => {
      calls += 1;
      return {
        ok: false,
        status: 429,
        headers: { get: () => null },
        text: async () => 'rate limited',
      };
    },
    submitReview: (_repo, _pr, reviewPayload) => {
      submitted = reviewPayload;
    },
  });

  assert.equal(calls, 4);
  assert.equal(payload.event, 'REQUEST_CHANGES');
  assert.match(submitted.body, /degraded/i);
  const ledger = extractJsonFindingsLedger(submitted.body);
  assert.equal(ledger.ok, true);
  assert.deepEqual(ledger.value.findings, []);
});

test('callOpenAICompatible hits custom baseUrl /chat/completions and guards finish_reason=length', async () => {
  let seenUrl = '';
  const text = await callOpenAICompatible({
    apiKey: 'compat-key',
    model: 'qwen-2.5-coder',
    prompt: 'Review',
    baseUrl: 'https://llm.internal.example/v1/',
    fetchImpl: async (url) => {
      seenUrl = url;
      return {
        ok: true,
        status: 200,
        text: async () => JSON.stringify({
          choices: [{ finish_reason: 'stop', message: { content: cleanMarkdown } }],
        }),
      };
    },
  });
  assert.equal(seenUrl, 'https://llm.internal.example/v1/chat/completions');
  assert.match(text, /## Verdict: APPROVE/);

  await assert.rejects(
    () => callProvider({
      provider: 'openai-compatible',
      apiKey: 'compat-key',
      model: 'gpt-5.4',
      prompt: 'Review',
      sleep: noSleep,
      fetchImpl: async () => ({
        ok: true,
        status: 200,
        text: async () => JSON.stringify({
          choices: [{ finish_reason: 'length', message: { content: 'partial' } }],
        }),
      }),
    }),
    (err) => err.availability !== true && /finish_reason=length/.test(err.message),
  );
});

test('run() end-to-end with xAI Grok produces validated findings ledger', async () => {
  let submitted = null;
  const payload = await run({
    expected,
    context: 'diff --git a/internal/client.go b/internal/client.go',
    env: {
      HEADGATE_PROVIDER: 'xai',
      HEADGATE_MODEL: 'grok-4.3',
      XAI_API_KEY: 'xai-live-mock',
      RISK_TIER: 'R2',
    },
    fetchImpl: async () => ({
      ok: true,
      status: 200,
      text: async () => JSON.stringify({
        status: 'completed',
        output_text: findingMarkdown,
      }),
    }),
    submitReview: (_repo, _pr, reviewPayload) => {
      submitted = reviewPayload;
    },
  });

  assert.equal(payload.event, 'REQUEST_CHANGES');
  const parsed = parseFastReviewMarkdown(findingMarkdown, expected, 'R2');
  assert.equal(parsed.ledger.findings[0].id, 'GROK-001');
  const extracted = extractJsonFindingsLedger(submitted.body);
  assert.equal(extracted.ok, true);
  assert.equal(extracted.value.findings.length, 1);
});
