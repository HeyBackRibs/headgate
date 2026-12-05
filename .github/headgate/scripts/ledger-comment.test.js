#!/usr/bin/env node
'use strict';

const test = require('node:test');
const assert = require('node:assert/strict');
const { renderFindingsLedgerComment, reframeRawLedgerToBase64 } = require('./ledger-comment');
const { extractJsonFindingsLedger } = require('./generate-findings-ledger');

const ledger = () => ({
  schema_version: 1,
  repository: 'example-org/payments-service',
  pr_number: 7,
  head_sha: 'abc123',
  findings: [],
});

test('helper emits base64 framing and the reader round-trips it', () => {
  const comment = renderFindingsLedgerComment(ledger());
  assert.match(comment, /^<!-- headgate-findings-ledger:base64:[A-Za-z0-9+/=]+ -->$/);
  const extracted = extractJsonFindingsLedger(`## Verdict\n\n${comment}`);
  assert.ok(extracted.ok, extracted.warning);
  assert.equal(extracted.value.repository, 'example-org/payments-service');
});

test('a field containing --> survives base64 framing (SENT-002)', () => {
  const l = ledger();
  l.findings = [{ id: 'X', evidence: 'has --> terminator', fix: 'a --> b' }];
  const extracted = extractJsonFindingsLedger(`x\n${renderFindingsLedgerComment(l)}`);
  assert.ok(extracted.ok, extracted.warning);
  assert.equal(extracted.value.findings[0].evidence, 'has --> terminator');
});

test('legacy RAW ledger still parses (back-compat)', () => {
  const raw = `## Verdict\n\n<!-- headgate-findings-ledger\n${JSON.stringify(ledger())}\n-->`;
  const extracted = extractJsonFindingsLedger(raw);
  assert.ok(extracted.ok, extracted.warning);
});

test('mixed raw + base64 ledgers are rejected (fail closed)', () => {
  const body = `<!-- headgate-findings-ledger\n${JSON.stringify(ledger())}\n-->\n\n${renderFindingsLedgerComment(ledger())}`;
  const extracted = extractJsonFindingsLedger(body);
  assert.equal(extracted.ok, false, 'two ledger blocks must not silently pick one');
});

test('reframeRawLedgerToBase64 converts a single raw ledger and is a no-op otherwise', () => {
  const raw = `## Verdict\n\n<!-- headgate-findings-ledger\n${JSON.stringify(ledger())}\n-->`;
  const reframed = reframeRawLedgerToBase64(raw);
  assert.match(reframed, /<!-- headgate-findings-ledger:base64:[A-Za-z0-9+/=]+ -->/);
  assert.doesNotMatch(reframed, /headgate-findings-ledger\n/);
  // already-base64 body: unchanged
  const b64body = `x\n${renderFindingsLedgerComment(ledger())}`;
  assert.equal(reframeRawLedgerToBase64(b64body), b64body);
  // no ledger: unchanged
  assert.equal(reframeRawLedgerToBase64('just prose'), 'just prose');
  // the reframed comment is readable and round-trips the payload
  const back = require('./generate-findings-ledger').extractJsonFindingsLedger(reframed);
  assert.ok(back.ok, back.warning);
  assert.equal(back.value.repository, 'example-org/payments-service');
});
