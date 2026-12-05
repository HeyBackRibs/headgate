#!/usr/bin/env node
'use strict';

const test = require('node:test');
const assert = require('node:assert/strict');
const {
  parseArgs,
  decodeBase64,
  emptyFindingsBody,
  buildPayload,
} = require('./submit-review');

const expected = {
  repository: 'example-org/payments-service',
  prNumber: 529,
  headSha: 'abc123',
};

const validBody = `HeadGate APPROVE R2

<!-- headgate-findings-ledger
{"schema_version":1,"repository":"example-org/payments-service","pr_number":529,"head_sha":"abc123","findings":[]}
-->`;

function assertBase64LedgerBody(body) {
  assert.match(body, /HeadGate APPROVE R2/);
  const m = body.match(/<!-- headgate-findings-ledger:base64:([A-Za-z0-9+/=]+) -->/);
  assert.ok(m, 'body must carry a base64-framed ledger after reframe');
  const ledger = JSON.parse(Buffer.from(m[1], 'base64').toString('utf8'));
  assert.equal(ledger.repository, 'example-org/payments-service');
  assert.deepEqual(ledger.findings, []);
}

test('parses long-option arguments', () => {
  assert.deepEqual(parseArgs(['--event', 'APPROVE', '--body-base64', 'abc=']), {
    event: 'APPROVE',
    bodyBase64: 'abc=',
  });
  assert.deepEqual(parseArgs(['--event', 'APPROVE', '--empty-findings']), {
    event: 'APPROVE',
    emptyFindings: true,
  });
  assert.deepEqual(parseArgs(['--event', 'COMMENT', '--body-stdin']), {
    event: 'COMMENT',
    bodyStdin: true,
  });
});

test('rejects malformed arguments', () => {
  assert.throws(() => parseArgs(['APPROVE']), /unexpected argument/);
  assert.throws(() => parseArgs(['--event']), /requires a value/);
});

test('decodes standard base64 review bodies', () => {
  const encoded = Buffer.from(validBody, 'utf8').toString('base64');

  assert.equal(decodeBase64(encoded), validBody);
});

test('builds a validated GitHub review payload', () => {
  const bodyBase64 = Buffer.from(validBody, 'utf8').toString('base64');
  const payload = buildPayload({ event: 'APPROVE', bodyBase64 }, expected);

  assert.equal(payload.commit_id, 'abc123');
  assert.equal(payload.event, 'APPROVE');
  // SENT-002: a raw ledger in a model-authored body is re-framed to base64 before submit.
  assertBase64LedgerBody(payload.body);
});

test('builds review payloads from stdin bodies', () => {
  const payload = buildPayload({ event: 'COMMENT', bodyStdin: validBody }, expected);

  assert.equal(payload.commit_id, 'abc123');
  assert.equal(payload.event, 'COMMENT');
  assertBase64LedgerBody(payload.body);
});

test('builds a clean review body with a base64 findings ledger', () => {
  const body = emptyFindingsBody('APPROVE', expected);

  assert.match(body, /## Verdict: Ship It/);
  // SENT-002: the ledger is base64-framed so a `-->` in any field can't truncate the comment.
  const m = body.match(/<!-- headgate-findings-ledger:base64:([A-Za-z0-9+/=]+) -->/);
  assert.ok(m, 'body must carry a base64-framed findings ledger');
  const ledger = JSON.parse(Buffer.from(m[1], 'base64').toString('utf8'));
  assert.equal(ledger.repository, 'example-org/payments-service');
  assert.equal(ledger.pr_number, 529);
  assert.equal(ledger.head_sha, 'abc123');
  assert.deepEqual(ledger.findings, []);
});

test('builds clean approval payloads without base64 review bodies', () => {
  const payload = buildPayload({ event: 'APPROVE', emptyFindings: true }, expected);

  assert.equal(payload.commit_id, 'abc123');
  assert.equal(payload.event, 'APPROVE');
  assert.match(payload.body, /headgate-findings-ledger/);
});

test('rejects invalid events and missing body', () => {
  assert.throws(() => buildPayload({ event: 'DISMISS', bodyBase64: 'abc=' }, expected), /--event/);
  assert.throws(() => buildPayload({ event: 'APPROVE' }, expected), /--body-base64, --body-stdin, --body-file, or --empty-findings/);
  assert.throws(() => buildPayload({ event: 'APPROVE', bodyBase64: 'abc=', emptyFindings: true }, expected), /use only one/);
  assert.throws(() => buildPayload({ event: 'REQUEST_CHANGES', emptyFindings: true }, expected), /REQUEST_CHANGES/);
});

test('builds review payloads from --body-file content', () => {
  // run() resolves --body-file to file contents before calling buildPayload,
  // so by the time the payload is built, options.bodyFile holds the body text
  // (not the path). buildPayload should accept it and produce a valid payload.
  const payload = buildPayload({ event: 'COMMENT', bodyFile: validBody }, expected);

  assert.equal(payload.commit_id, 'abc123');
  assert.equal(payload.event, 'COMMENT');
  assertBase64LedgerBody(payload.body);
});

test('rejects multiple body sources including --body-file', () => {
  assert.throws(
    () => buildPayload({ event: 'COMMENT', bodyFile: validBody, bodyBase64: 'abc=' }, expected),
    /use only one/
  );
  assert.throws(
    () => buildPayload({ event: 'COMMENT', bodyFile: validBody, emptyFindings: true }, expected),
    /use only one/
  );
});
