#!/usr/bin/env node
'use strict';

const test = require('node:test');
const assert = require('node:assert/strict');
const path = require('node:path');
const { spawnSync } = require('node:child_process');
const {
  BOT_LOGIN,
  MARKER_OPEN,
  PREAMBLE,
  CAP_ENTRIES,
  MAX_BYTES,
  extractRegistry,
  isValidRegistryComment,
  oldestValidRegistryComment,
  renderBody,
  record,
} = require('./record-security-pass');

const HASH = 'ab'.repeat(32);
const HEAD_SHA = 'f'.repeat(40);
const NOW = '2026-07-07T00:00:00.000Z';

const BASE_ENV = {
  GITHUB_REPOSITORY: 'octo/repo',
  PR_NUMBER: '5',
  HEAD_SHA,
  SECURITY_DIFF_HASH: HASH,
  PRECOUNT: '1',
  BASE_SHA: 'b'.repeat(40),
  RUN_ID: '12345',
};

function botReview(commitId) {
  return { user: { login: BOT_LOGIN }, commit_id: commitId };
}

// Enough reviews that post-count (2) exceeds the default pre-count (1).
const REVIEWS_PAGES = JSON.stringify([[botReview(HEAD_SHA), botReview(HEAD_SHA)]]);

function registryComment({ id, createdAt, entries, login = BOT_LOGIN, type = 'Bot', body }) {
  return {
    id,
    created_at: createdAt,
    user: { login, type },
    body: body !== undefined ? body : renderBody(5, entries),
  };
}

// Scripted gh seam: dispatches on "<METHOD> <path>", records every call, and
// throws on anything unscripted (so an unexpected write fails the test).
function fakeGh(routes) {
  const calls = [];
  const ghApi = (args, input) => {
    const methodIndex = args.indexOf('--method');
    const method = methodIndex === -1 ? 'GET' : args[methodIndex + 1];
    const key = `${method} ${args[0]}`;
    calls.push({ key, args, input });
    const handler = routes[key];
    if (handler === undefined) {
      throw new Error(`unexpected gh call: ${key}`);
    }
    return typeof handler === 'function' ? handler({ args, input, calls }) : handler;
  };
  ghApi.calls = calls;
  return ghApi;
}

function runRecord(env, routes) {
  const warnings = [];
  const ghApi = fakeGh(routes);
  const result = record(env, { ghApi, warn: (m) => warnings.push(m), now: () => NOW });
  return { result, warnings, calls: ghApi.calls };
}

function patchedBody(calls) {
  const write = calls.find((c) => c.key.startsWith('PATCH ') || c.key.startsWith('POST '));
  assert.ok(write, 'expected a PATCH or POST call');
  return JSON.parse(write.input).body;
}

function entriesOf(body) {
  const registry = extractRegistry(body);
  assert.ok(registry, 'written body must contain exactly one valid registry block');
  return registry.entries;
}

test('completion oracle: post-count <= pre-count records nothing', () => {
  const { result, warnings, calls } = runRecord(
    { ...BASE_ENV, PRECOUNT: '2' },
    { 'GET repos/octo/repo/pulls/5/reviews': REVIEWS_PAGES },
  );
  assert.deepEqual(result, { action: 'noop', reason: 'no_new_review' });
  assert.ok(warnings.some((w) => w.includes('no new security review')));
  assert.equal(calls.length, 1, 'must stop after the reviews query — no comment read or write');
});

test('POSTs a new registry comment when none exists', () => {
  const { result, calls } = runRecord(BASE_ENV, {
    'GET repos/octo/repo/pulls/5/reviews': REVIEWS_PAGES,
    'GET repos/octo/repo/issues/5/comments': JSON.stringify([[]]),
    'POST repos/octo/repo/issues/5/comments': '{}',
  });
  assert.equal(result.action, 'post');
  const body = patchedBody(calls);
  assert.ok(body.startsWith(PREAMBLE));
  assert.ok(body.includes(MARKER_OPEN));
  assert.deepEqual(entriesOf(body), [{
    h: HASH,
    head_sha: HEAD_SHA,
    base_sha: BASE_ENV.BASE_SHA,
    run_id: '12345',
    completed_at: NOW,
  }]);
});

test('PATCHes the oldest valid registry comment', () => {
  const newer = registryComment({ id: 10, createdAt: '2026-01-02T00:00:00Z', entries: [] });
  const older = registryComment({ id: 9, createdAt: '2026-01-01T00:00:00Z', entries: [] });
  const { result, calls } = runRecord(BASE_ENV, {
    'GET repos/octo/repo/pulls/5/reviews': REVIEWS_PAGES,
    'GET repos/octo/repo/issues/5/comments': JSON.stringify([[newer, older]]),
    'PATCH repos/octo/repo/issues/comments/9': '{}',
  });
  assert.deepEqual(result, { action: 'patch', comment_id: 9 });
  assert.equal(entriesOf(patchedBody(calls)).length, 1);
});

test('idempotent no-op when the hash is already recorded', () => {
  const existing = registryComment({
    id: 7,
    createdAt: '2026-01-01T00:00:00Z',
    entries: [{ h: HASH, head_sha: 'x', base_sha: '', run_id: '1', completed_at: NOW }],
  });
  const { result, calls } = runRecord(BASE_ENV, {
    'GET repos/octo/repo/pulls/5/reviews': REVIEWS_PAGES,
    'GET repos/octo/repo/issues/5/comments': JSON.stringify([[existing]]),
  });
  assert.deepEqual(result, { action: 'noop', reason: 'already_recorded' });
  assert.ok(!calls.some((c) => c.key.startsWith('PATCH ') || c.key.startsWith('POST ')));
});

test('evicts the oldest entry beyond the 20-entry cap', () => {
  const full = Array.from({ length: CAP_ENTRIES }, (_, i) => ({
    h: String(i).padStart(64, '0'),
    head_sha: 'x',
    base_sha: '',
    run_id: String(i),
    completed_at: NOW,
  }));
  const existing = registryComment({ id: 7, createdAt: '2026-01-01T00:00:00Z', entries: full });
  const { result, calls } = runRecord(BASE_ENV, {
    'GET repos/octo/repo/pulls/5/reviews': REVIEWS_PAGES,
    'GET repos/octo/repo/issues/5/comments': JSON.stringify([[existing]]),
    'PATCH repos/octo/repo/issues/comments/7': '{}',
  });
  assert.equal(result.action, 'patch');
  const entries = entriesOf(patchedBody(calls));
  assert.equal(entries.length, CAP_ENTRIES);
  assert.equal(entries[0].h, full[1].h, 'oldest entry evicted');
  assert.equal(entries[CAP_ENTRIES - 1].h, HASH, 'new entry appended last');
});

test('evicts oldest entries until the body fits the 60000-byte cap', () => {
  const big = (i) => ({
    h: String(i).padStart(64, '0'),
    head_sha: 'x',
    base_sha: '',
    run_id: 'r'.repeat(25000),
    completed_at: NOW,
  });
  const existing = registryComment({
    id: 7,
    createdAt: '2026-01-01T00:00:00Z',
    entries: [big(0), big(1), big(2)],
  });
  const { result, calls } = runRecord(BASE_ENV, {
    'GET repos/octo/repo/pulls/5/reviews': REVIEWS_PAGES,
    'GET repos/octo/repo/issues/5/comments': JSON.stringify([[existing]]),
    'PATCH repos/octo/repo/issues/comments/7': '{}',
  });
  assert.equal(result.action, 'patch');
  const body = patchedBody(calls);
  assert.ok(Buffer.byteLength(body, 'utf8') <= MAX_BYTES);
  const entries = entriesOf(body);
  assert.equal(entries[entries.length - 1].h, HASH, 'new entry survives eviction');
  assert.ok(!entries.some((e) => e.h === big(0).h), 'oldest big entry evicted');
});

test('does not write when a single entry still exceeds the byte cap', () => {
  const { result, warnings, calls } = runRecord(
    { ...BASE_ENV, RUN_ID: 'x'.repeat(70000) },
    {
      'GET repos/octo/repo/pulls/5/reviews': REVIEWS_PAGES,
      'GET repos/octo/repo/issues/5/comments': JSON.stringify([[]]),
    },
  );
  assert.deepEqual(result, { action: 'noop', reason: 'size_cap' });
  assert.ok(warnings.some((w) => w.includes('60000')));
  assert.ok(!calls.some((c) => c.key.startsWith('PATCH ') || c.key.startsWith('POST ')));
});

test('pre-POST re-read retries the upsert against a racing registry comment', () => {
  const raced = registryComment({ id: 42, createdAt: '2026-01-03T00:00:00Z', entries: [] });
  let commentReads = 0;
  const { result, calls } = runRecord(BASE_ENV, {
    'GET repos/octo/repo/pulls/5/reviews': REVIEWS_PAGES,
    'GET repos/octo/repo/issues/5/comments': () => {
      commentReads += 1;
      return JSON.stringify([commentReads === 1 ? [] : [raced]]);
    },
    'PATCH repos/octo/repo/issues/comments/42': '{}',
  });
  assert.deepEqual(result, { action: 'patch', comment_id: 42 });
  assert.equal(commentReads, 2);
  assert.ok(!calls.some((c) => c.key.startsWith('POST ')));
});

test('guards: malformed or empty hash records nothing and calls gh never', () => {
  for (const bad of ['', 'nothex', 'AB'.repeat(32), `${HASH}0`]) {
    const { result, warnings, calls } = runRecord({ ...BASE_ENV, SECURITY_DIFF_HASH: bad }, {});
    assert.deepEqual(result, { action: 'noop', reason: 'invalid_hash' });
    assert.equal(calls.length, 0);
    assert.equal(warnings.length, 1);
  }
});

test('guards: non-integer PRECOUNT records nothing and calls gh never', () => {
  for (const bad of ['unavailable', '', '-1', '1.5']) {
    const { result, calls } = runRecord({ ...BASE_ENV, PRECOUNT: bad }, {});
    assert.deepEqual(result, { action: 'noop', reason: 'invalid_precount' });
    assert.equal(calls.length, 0);
  }
});

test('forged and non-bot registry comments are never PATCH targets', () => {
  const forgedType = registryComment({
    id: 1, createdAt: '2026-01-01T00:00:00Z', entries: [], type: 'User',
  });
  const forgedLogin = registryComment({
    id: 2, createdAt: '2026-01-01T00:00:00Z', entries: [], login: 'attacker[bot]',
  });
  assert.equal(isValidRegistryComment(forgedType), false);
  assert.equal(isValidRegistryComment(forgedLogin), false);
  const { result, calls } = runRecord(BASE_ENV, {
    'GET repos/octo/repo/pulls/5/reviews': REVIEWS_PAGES,
    'GET repos/octo/repo/issues/5/comments': JSON.stringify([[forgedType, forgedLogin]]),
    'POST repos/octo/repo/issues/5/comments': '{}',
  });
  assert.equal(result.action, 'post');
  assert.ok(!calls.some((c) => c.key.startsWith('PATCH ')));
});

test('a body with more than one registry block is not a valid registry', () => {
  const single = renderBody(5, []);
  const double = `${single}\n${MARKER_OPEN}\n{"version":1,"pr":5,"entries":[]}\n-->`;
  assert.ok(extractRegistry(single));
  assert.equal(extractRegistry(double), null);
  const comment = registryComment({ id: 3, createdAt: '2026-01-01T00:00:00Z', body: double });
  assert.equal(oldestValidRegistryComment([comment]), null);
});

test('malformed JSON or wrong version blocks are not valid registries', () => {
  assert.equal(extractRegistry(`${MARKER_OPEN}\nnot json\n-->`), null);
  assert.equal(extractRegistry(`${MARKER_OPEN}\n{"version":2,"pr":5,"entries":[]}\n-->`), null);
  assert.equal(extractRegistry('no block at all'), null);
});

test('every gh failure path returns a no-op instead of throwing', () => {
  const boom = () => { throw new Error('boom'); };

  const reviewsFail = runRecord(BASE_ENV, { 'GET repos/octo/repo/pulls/5/reviews': boom });
  assert.deepEqual(reviewsFail.result, { action: 'noop', reason: 'postcount_failed' });

  const commentsFail = runRecord(BASE_ENV, {
    'GET repos/octo/repo/pulls/5/reviews': REVIEWS_PAGES,
    'GET repos/octo/repo/issues/5/comments': boom,
  });
  assert.deepEqual(commentsFail.result, { action: 'noop', reason: 'comments_fetch_failed' });

  const existing = registryComment({ id: 7, createdAt: '2026-01-01T00:00:00Z', entries: [] });
  const patchFail = runRecord(BASE_ENV, {
    'GET repos/octo/repo/pulls/5/reviews': REVIEWS_PAGES,
    'GET repos/octo/repo/issues/5/comments': JSON.stringify([[existing]]),
    'PATCH repos/octo/repo/issues/comments/7': boom,
  });
  assert.deepEqual(patchFail.result, { action: 'noop', reason: 'write_failed' });

  const postFail = runRecord(BASE_ENV, {
    'GET repos/octo/repo/pulls/5/reviews': REVIEWS_PAGES,
    'GET repos/octo/repo/issues/5/comments': JSON.stringify([[]]),
    'POST repos/octo/repo/issues/5/comments': boom,
  });
  assert.deepEqual(postFail.result, { action: 'noop', reason: 'write_failed' });
  assert.ok(postFail.warnings.some((w) => w.includes('registry POST failed')));
});

test('CLI exits 0 with a warning when required env is missing (NFR-006)', () => {
  const script = path.join(__dirname, 'record-security-pass.js');
  const proc = spawnSync(process.execPath, [script], {
    env: { PATH: process.env.PATH },
    encoding: 'utf8',
  });
  assert.equal(proc.status, 0);
  assert.ok(proc.stdout.includes('::warning::'));
});
