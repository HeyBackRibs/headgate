#!/usr/bin/env node
'use strict';

const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const { reframeRawLedgerToBase64 } = require('./ledger-comment');
const {
  commandsFromMessages,
  writeBodiesFromMessages,
  textBodiesFromMessages,
  parseSubmitReviewCommand,
  inferEventFromBody,
  findRecoveryCandidate,
  findBodyRecoveryCandidate,
  recover,
} = require('./recover-review-from-execution');

const expected = {
  repository: 'example-org/web-app',
  prNumber: 4142,
  headSha: 'abc123',
};

const validBody = `## Verdict: Human Review Required | Confidence: HIGH | Risk: R3

Review body.

<!-- headgate-findings-ledger
{
  "schema_version": 1,
  "repository": "example-org/web-app",
  "pr_number": 4142,
  "head_sha": "abc123",
  "findings": []
}
-->`;

function executionFile(commands) {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'headgate-recovery-'));
  const file = path.join(dir, 'claude-execution-output.json');
  fs.writeFileSync(file, JSON.stringify([
    {
      type: 'assistant',
      message: {
        content: commands.map((command) => ({
          type: 'tool_use',
          name: 'Bash',
          input: { command },
        })),
      },
    },
  ]));
  return file;
}

test('extracts bash commands from Claude execution messages', () => {
  const messages = JSON.parse(fs.readFileSync(executionFile(['node --version']), 'utf8'));

  assert.deepEqual(commandsFromMessages(messages), ['node --version']);
});

test('extracts denied Write tool review bodies from Claude execution messages', () => {
  const messages = [
    {
      type: 'assistant',
      message: {
        content: [
          {
            type: 'tool_use',
            name: 'Write',
            input: {
              file_path: '/tmp/headgate_review_body.md',
              content: validBody,
            },
          },
        ],
      },
    },
  ];

  assert.deepEqual(writeBodiesFromMessages(messages), [validBody]);
  assert.equal(findBodyRecoveryCandidate([validBody], expected, 'R3').payload.body, reframeRawLedgerToBase64(validBody));
});

test('extracts assistant text review bodies from Claude execution messages', () => {
  const messages = [
    {
      type: 'assistant',
      message: {
        content: [
          {
            type: 'text',
            text: validBody,
          },
        ],
      },
    },
  ];

  assert.deepEqual(textBodiesFromMessages(messages), [validBody]);
  assert.equal(findBodyRecoveryCandidate([validBody], expected, 'R3').payload.body, reframeRawLedgerToBase64(validBody));
});

test('parses explicit submit-review body-base64 command', () => {
  const encoded = Buffer.from(validBody, 'utf8').toString('base64');
  const command = `node .github/headgate/scripts/submit-review.js --event COMMENT --body-base64 ${encoded}`;

  assert.deepEqual(parseSubmitReviewCommand(command), {
    event: 'COMMENT',
    bodyBase64: encoded,
    source: 'submit-review-command',
  });
});

test('recovers latest valid explicit submit-review command', () => {
  const encoded = Buffer.from(validBody, 'utf8').toString('base64');
  const recovery = findRecoveryCandidate([
    'node .github/headgate/scripts/submit-review.js --event COMMENT --body-base64 invalid',
    `cd .github/headgate/scripts && node --input-type=commonjs -e "$(cat submit-review.js)" -- --event COMMENT --body-base64 ${encoded} 2>&1`,
  ], expected, 'R3');

  assert.equal(recovery.payload.event, 'COMMENT');
  assert.equal(recovery.payload.body, reframeRawLedgerToBase64(validBody));
});

test('skips when the recovered review body already exists', () => {
  let submitted = 0;
  const encoded = Buffer.from(validBody, 'utf8').toString('base64');
  const result = recover({
    executionFile: executionFile([
      `node .github/headgate/scripts/submit-review.js --event COMMENT --body-base64 ${encoded}`,
    ]),
    expected,
    fetchReviews: () => [{ body: validBody }],
    submitReview: () => { submitted += 1; },
  });

  assert.equal(result.submitted, false);
  assert.equal(result.reason, 'review-body-exists');
  assert.equal(submitted, 0);
});

test('submits recovered valid review and ignores invalid head candidates', () => {
  const wrongHeadBody = validBody.replace('"head_sha": "abc123"', '"head_sha": "oldsha"');
  const wrongEncoded = Buffer.from(wrongHeadBody, 'utf8').toString('base64');
  const encoded = Buffer.from(validBody, 'utf8').toString('base64');
  const file = executionFile([
    `node .github/headgate/scripts/submit-review.js --event COMMENT --body-base64 ${encoded}`,
    `node .github/headgate/scripts/submit-review.js --event COMMENT --body-base64 ${wrongEncoded}`,
  ]);
  let submittedPayload = null;

  const result = recover({
    executionFile: file,
    expected,
    fetchReviews: () => [],
    submitReview: (_repo, _prNumber, payload) => { submittedPayload = payload; },
  });

  assert.equal(result.submitted, true);
  assert.equal(submittedPayload.event, 'COMMENT');
  assert.equal(submittedPayload.commit_id, 'abc123');
});

test('no-ops when no valid review body is recoverable', () => {
  const result = recover({
    executionFile: executionFile(['echo "nothing useful"']),
    expected,
    fetchReviews: () => [],
    submitReview: () => { throw new Error('should not submit'); },
  });

  assert.equal(result.submitted, false);
  assert.equal(result.reason, 'no-valid-candidate');
});

test('recovers valid review bodies from denied Write tool inputs', () => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'headgate-recovery-'));
  const file = path.join(dir, 'claude-execution-output.json');
  fs.writeFileSync(file, JSON.stringify([
    {
      type: 'assistant',
      message: {
        content: [
          {
            type: 'tool_use',
            name: 'Write',
            input: {
              file_path: '/tmp/headgate_review_body.md',
              content: validBody,
            },
          },
        ],
      },
    },
  ]));
  let submittedPayload = null;

  const result = recover({
    executionFile: file,
    expected,
    fetchReviews: () => [],
    submitReview: (_repo, _prNumber, payload) => { submittedPayload = payload; },
  });

  assert.equal(result.submitted, true);
  assert.equal(result.source, 'write-tool-body');
  assert.equal(submittedPayload.body, reframeRawLedgerToBase64(validBody));
});

test('recovers valid review bodies from assistant text', () => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'headgate-recovery-'));
  const file = path.join(dir, 'claude-execution-output.json');
  fs.writeFileSync(file, JSON.stringify([
    {
      type: 'assistant',
      message: {
        content: [
          {
            type: 'text',
            text: validBody,
          },
        ],
      },
    },
  ]));
  let submittedPayload = null;

  const result = recover({
    executionFile: file,
    expected,
    fetchReviews: () => [],
    submitReview: (_repo, _prNumber, payload) => { submittedPayload = payload; },
  });

  assert.equal(result.submitted, true);
  assert.equal(result.source, 'assistant-text');
  assert.equal(submittedPayload.body, reframeRawLedgerToBase64(validBody));
});

function bodyWith(verdict, findingsJson) {
  return `## Verdict: ${verdict}

Body.

<!-- headgate-findings-ledger
{ "schema_version": 1, "repository": "example-org/web-app", "pr_number": 4142, "head_sha": "abc123", "findings": ${findingsJson} }
-->`;
}

// REQ-003 (SENT-001 fix): a "Ship It" prose verdict with a high finding in the ledger must
// recover as REQUEST_CHANGES, not APPROVE — the ledger wins over prose.
test('inferEventFromBody: Ship It prose + high ledger -> REQUEST_CHANGES', () => {
  const body = bodyWith('Ship It', '[{"severity":"high"}]');
  assert.equal(inferEventFromBody(body, 'R1'), 'REQUEST_CHANGES');
});

// REQ-002/no-weakening: any non-empty ledger never recovers as APPROVE, even medium-only + Ship It.
test('inferEventFromBody: Ship It prose + medium ledger -> REQUEST_CHANGES (R1)', () => {
  const body = bodyWith('Ship It', '[{"severity":"medium"}]');
  assert.equal(inferEventFromBody(body, 'R1'), 'REQUEST_CHANGES');
});

// REQ-004: "Needs Work" / "Do Not Merge" prose on an empty ledger -> REQUEST_CHANGES.
test('inferEventFromBody: Needs Work / Do Not Merge empty ledger -> REQUEST_CHANGES', () => {
  assert.equal(inferEventFromBody(bodyWith('Needs Work', '[]'), 'R1'), 'REQUEST_CHANGES');
  assert.equal(inferEventFromBody(bodyWith('Do Not Merge', '[]'), 'R2'), 'REQUEST_CHANGES');
});

// REQ-005: R3 never auto-APPROVEs, even on a clean empty-ledger Ship It.
test('inferEventFromBody: R3 Ship It empty ledger -> COMMENT', () => {
  assert.equal(inferEventFromBody(bodyWith('Ship It', '[]'), 'R3'), 'COMMENT');
  assert.equal(inferEventFromBody(bodyWith('Ship It', '[]'), 'unclassified'), 'COMMENT');
});

// Preserved: a genuinely clean empty-ledger Ship It on R1/R2 still recovers as APPROVE.
test('inferEventFromBody: R1/R2 Ship It empty ledger -> APPROVE (preserved)', () => {
  assert.equal(inferEventFromBody(bodyWith('Ship It', '[]'), 'R1'), 'APPROVE');
  assert.equal(inferEventFromBody(bodyWith('Ship It', '[]'), 'R2'), 'APPROVE');
});
