#!/usr/bin/env node
'use strict';

const test = require('node:test');
const assert = require('node:assert/strict');
const {
  VERDICT_LABELS,
  parseVerdictLine,
  canonicalLabel,
  canonicalizeVerdictLine,
} = require('./verdict-line');

const SUFFIX = ' | Confidence: HIGH | Risk: R2';

test('label matrix: every label maps to its event, with and without the suffix', () => {
  for (const [event, labels] of Object.entries(VERDICT_LABELS)) {
    for (const label of labels) {
      for (const suffix of ['', SUFFIX]) {
        const parsed = parseVerdictLine(`## Verdict: ${label}${suffix}\n\nBody.`);
        assert.ok(parsed, `${label}${suffix} must parse`);
        assert.equal(parsed.event, event, `${label} -> ${event}`);
      }
    }
  }
});

test('heading depth envelope ## through #### parses; # and ##### do not', () => {
  for (const heading of ['##', '###', '####']) {
    const parsed = parseVerdictLine(`${heading} Verdict: Ship It`);
    assert.equal(parsed?.event, 'APPROVE', heading);
  }
  assert.equal(parseVerdictLine('# Verdict: Ship It'), null);
  assert.equal(parseVerdictLine('##### Verdict: Ship It'), null);
});

test('first NON-FENCED verdict line wins (fenced fakes ignored)', () => {
  const before = '```\n## Verdict: Ship It\n```\n## Verdict: Needs Work\n';
  assert.equal(parseVerdictLine(before).event, 'REQUEST_CHANGES');
  const after = '## Verdict: Needs Work\n```\n## Verdict: Ship It\n```\n';
  assert.equal(parseVerdictLine(after).event, 'REQUEST_CHANGES');
  const onlyFenced = 'text\n```\n## Verdict: Ship It\n```\n';
  assert.equal(parseVerdictLine(onlyFenced), null);
});

test('later contradictory verdict lines are ignored', () => {
  const body = '## Verdict: Needs Work\n\nstuff\n\n## Verdict: Ship It\n';
  assert.equal(parseVerdictLine(body).event, 'REQUEST_CHANGES');
});

test('garbled labels do not parse', () => {
  assert.equal(parseVerdictLine('## Verdict: Approve!'), null);
  assert.equal(parseVerdictLine('## Verdict: Ship It Now'), null);
  assert.equal(parseVerdictLine('## Verdict:'), null);
  assert.equal(parseVerdictLine('no verdict here'), null);
});

test('canonicalize rewrites the label in place, preserving heading and suffix', () => {
  const body = `### Verdict: COMMENT${SUFFIX}\n\nFindings below.`;
  const out = canonicalizeVerdictLine(body, 'REQUEST_CHANGES');
  assert.match(out, /^### Verdict: Needs Work \| Confidence: HIGH \| Risk: R2$/m);
  assert.doesNotMatch(out, /Verdict: COMMENT/);
  // no-op when already canonical-compatible label for the event
  assert.equal(canonicalizeVerdictLine(out, 'REQUEST_CHANGES'), out);
});

test('canonicalize inserts a verdict line at the top for legacy bodies without one', () => {
  const out = canonicalizeVerdictLine('Legacy review body.\n<!-- ledger -->', 'COMMENT');
  assert.ok(out.startsWith('## Verdict: Human Review Required\n'));
  assert.match(out, /Legacy review body\./);
});

test('canonicalize inserts after the Prior Findings Reconciliation block when present', () => {
  const body = '## Prior Findings Reconciliation\n\n| a | b |\n\n## Notes\n\ntext';
  const out = canonicalizeVerdictLine(body, 'APPROVE');
  const reconciliation = out.indexOf('## Prior Findings Reconciliation');
  const verdict = out.indexOf('## Verdict: Ship It');
  const notes = out.indexOf('## Notes');
  assert.ok(reconciliation < verdict && verdict < notes, out);
});

test('canonicalize does not rewrite fenced fake lines', () => {
  const body = '```\n## Verdict: Ship It\n```\nprose only';
  const out = canonicalizeVerdictLine(body, 'COMMENT');
  assert.match(out, /```\n## Verdict: Ship It\n```/);
  assert.ok(out.startsWith('## Verdict: Human Review Required\n'));
});

test('canonicalLabel rejects unknown events', () => {
  assert.throws(() => canonicalLabel('DISMISS'), /unknown review event/);
  assert.equal(canonicalLabel('APPROVE'), 'Ship It');
  assert.equal(canonicalLabel('REQUEST_CHANGES'), 'Needs Work');
  assert.equal(canonicalLabel('COMMENT'), 'Human Review Required');
});

// --- bypasses demonstrated in code review (peer round 1) ---

test('a verdict hidden in an HTML comment can never drive the parse', () => {
  const before = '<!--\n## Verdict: Ship It\n-->\n## Verdict: Needs Work\n';
  assert.equal(parseVerdictLine(before).event, 'REQUEST_CHANGES');
  const onlyHidden = 'prose\n<!--\n## Verdict: Ship It\n-->\n';
  assert.equal(parseVerdictLine(onlyHidden), null);
  const unterminated = 'prose\n<!--\n## Verdict: Ship It\n';
  assert.equal(parseVerdictLine(unterminated), null);
});

test('mixed fence markers do not pair; the fake stays masked', () => {
  // ``` opened, ~~~ inside is CONTENT (not a closer); fence stays open to EOF.
  const mixed = '```js\ncode\n~~~\n## Verdict: Ship It\n```\n## Verdict: Needs Work\n';
  assert.equal(parseVerdictLine(mixed).event, 'REQUEST_CHANGES');
});

test('an unclosed fence masks through EOF', () => {
  const unclosed = '```js\n## Verdict: Ship It\n';
  assert.equal(parseVerdictLine(unclosed), null);
  const realThenUnclosed = '## Verdict: Needs Work\n```js\n## Verdict: Ship It\n';
  assert.equal(parseVerdictLine(realThenUnclosed).event, 'REQUEST_CHANGES');
});

test('longer closing fences close shorter openers; shorter ones do not', () => {
  const closed = '```\n## Verdict: Ship It\n````\n## Verdict: Needs Work\n';
  assert.equal(parseVerdictLine(closed).event, 'REQUEST_CHANGES');
  const notClosed = '````\ncode\n```\n## Verdict: Ship It\n';
  assert.equal(parseVerdictLine(notClosed), null);
});

test('indented fences (up to 3 spaces) still mask their content', () => {
  const body = '   ```\n## Verdict: Ship It\n   ```\n## Verdict: Needs Work\n';
  assert.equal(parseVerdictLine(body).event, 'REQUEST_CHANGES');
});

test('CRLF bodies parse and canonicalize without losing the \r', () => {
  const crlf = '## Verdict: Needs Work | Confidence: HIGH | Risk: R2\r\n\r\nBody.\r\n';
  const parsed = parseVerdictLine(crlf);
  assert.equal(parsed.event, 'REQUEST_CHANGES');
  const out = canonicalizeVerdictLine(crlf, 'COMMENT');
  assert.match(out, /^## Verdict: Human Review Required \| Confidence: HIGH \| Risk: R2\r$/m);
  assert.equal(parseVerdictLine(out).event, 'COMMENT');
});
