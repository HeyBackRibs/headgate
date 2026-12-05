#!/usr/bin/env node
'use strict';

const { spawnSync } = require('node:child_process');
const fs = require('node:fs');
const path = require('node:path');
const {
  extractJsonFindingsLedger,
} = require('./generate-findings-ledger');
const {
  buildPayload,
  expectedFromEnv,
  submitReview,
} = require('./submit-review');
const { reframeRawLedgerToBase64 } = require('./ledger-comment');
const { canonicalizeVerdictLine } = require('./verdict-line');
const {
  validateReviewSubmission,
} = require('./guard-review-submission');
const { dumpGhDiagnostics } = require('./gh-diagnostics');

const BOT_LOGIN = 'headgate-code-reviewer[bot]';
const VALID_EVENTS = new Set(['APPROVE', 'REQUEST_CHANGES', 'COMMENT']);

function defaultExecutionFile(env = process.env) {
  if (env.CLAUDE_EXECUTION_FILE) {
    return env.CLAUDE_EXECUTION_FILE;
  }
  if (!env.RUNNER_TEMP) {
    return null;
  }
  return path.join(env.RUNNER_TEMP, 'claude-execution-output.json');
}

function readExecutionMessages(file) {
  return JSON.parse(fs.readFileSync(file, 'utf8'));
}

function commandsFromMessages(messages) {
  const commands = [];
  for (const message of Array.isArray(messages) ? messages : []) {
    const content = message?.message?.content || message?.content || [];
    for (const item of Array.isArray(content) ? content : []) {
      if (
        item?.type === 'tool_use'
        && item?.name === 'Bash'
        && typeof item?.input?.command === 'string'
      ) {
        commands.push(item.input.command);
      }
    }
  }
  return commands;
}

function writeBodiesFromMessages(messages) {
  const bodies = [];
  for (const message of Array.isArray(messages) ? messages : []) {
    const content = message?.message?.content || message?.content || [];
    for (const item of Array.isArray(content) ? content : []) {
      if (
        item?.type === 'tool_use'
        && item?.name === 'Write'
        && typeof item?.input?.content === 'string'
        && item.input.content.includes('headgate-findings-ledger')
      ) {
        bodies.push(item.input.content);
      }
    }
  }
  return bodies;
}

function textBodiesFromMessages(messages) {
  const bodies = [];
  for (const message of Array.isArray(messages) ? messages : []) {
    const content = message?.message?.content || message?.content || [];
    if (typeof content === 'string' && content.includes('headgate-findings-ledger')) {
      bodies.push(content);
      continue;
    }
    for (const item of Array.isArray(content) ? content : []) {
      if (
        item?.type === 'text'
        && typeof item?.text === 'string'
        && item.text.includes('headgate-findings-ledger')
      ) {
        bodies.push(item.text);
      }
    }
  }
  return bodies;
}

function parseSubmitReviewCommand(command) {
  if (!String(command || '').includes('submit-review.js')) {
    return null;
  }
  const eventMatch = command.match(/(?:^|\s)--event\s+([A-Za-z_]+)/);
  const bodyMatch = command.match(/(?:^|\s)--body-base64\s+([A-Za-z0-9+/=]+)/);
  if (!eventMatch || !bodyMatch) {
    return null;
  }
  const event = eventMatch[1].toUpperCase();
  if (!VALID_EVENTS.has(event)) {
    return null;
  }
  return {
    event,
    bodyBase64: bodyMatch[1],
    source: 'submit-review-command',
  };
}

function inferEventFromBody(body, riskTier = process.env.RISK_TIER || '') {
  const isHumanReviewTier = ['R3', 'unclassified'].includes(String(riskTier || '').trim());

  const extracted = extractJsonFindingsLedger(body);
  if (!extracted.ok) {
    // Without a readable ledger we cannot trust prose to approve; leave recovery to another source.
    return null;
  }
  const findings = Array.isArray(extracted.value?.findings)
    ? extracted.value.findings
    : [];

  // Ledger-first (fixes SENT-001): the findings ledger, not the prose verdict, decides the event.
  // A critical/high finding always blocks even if the prose says "Ship It"; any non-empty ledger
  // never recovers as APPROVE (preserves prior behavior). Only an empty ledger consults prose.
  if (findings.some((finding) => ['critical', 'high'].includes(String(finding?.severity).toLowerCase()))) {
    return 'REQUEST_CHANGES';
  }
  if (findings.length > 0) {
    return isHumanReviewTier ? 'COMMENT' : 'REQUEST_CHANGES';
  }

  // Empty ledger -> prose decides. Blocking verdicts win first, then human-review, then ship.
  if (/Verdict:\s*(Changes Requested|Request Changes|Needs Work|Do Not Merge)/i.test(body)) {
    return 'REQUEST_CHANGES';
  }
  if (/Verdict:\s*Human Review Required/i.test(body)) {
    return 'COMMENT';
  }
  // "Ship It" or no recognized verdict on an empty ledger -> clean approval. R3/unclassified
  // never auto-APPROVE (forced to COMMENT) per the human-review contract.
  return isHumanReviewTier ? 'COMMENT' : 'APPROVE';
}

function candidateFromBody(body, riskTier, source) {
  const event = inferEventFromBody(body, riskTier);
  if (!event) {
    return null;
  }
  return {
    event,
    bodyBase64: Buffer.from(body, 'utf8').toString('base64'),
    source,
  };
}

function validateCandidate(candidate, expected) {
  const payload = buildPayload({
    event: candidate.event,
    bodyBase64: candidate.bodyBase64,
  }, expected);
  // Recovery may legitimately change the event away from the body's prose (ledger-first safety:
  // "Ship It" + blocking ledger => REQUEST_CHANGES; R3 clean => COMMENT), and legacy bodies can
  // predate the verdict-line contract entirely. Canonicalize here — AFTER buildPayload so both
  // the command-replay and body-fallback paths are covered — so the guard's verdict<->event
  // check passes on what actually gets posted.
  payload.body = canonicalizeVerdictLine(payload.body, payload.event);
  validateReviewSubmission(payload, expected);
  return payload;
}

function findRecoveryCandidate(commands, expected, _riskTier = process.env.RISK_TIER || '') {
  // Walk Bash commands newest-first, looking for a successful
  // `submit-review.js --event X --body-base64 Y` invocation we can re-issue.
  // The Write-tool body fallback (writeBodiesFromMessages -> findBodyRecoveryCandidate)
  // covers the post-PR #59 submit pattern (Write + --body-file) when the
  // model's actual submit failed at gh api time.
  for (let i = commands.length - 1; i >= 0; i -= 1) {
    const candidate = parseSubmitReviewCommand(commands[i]);
    if (!candidate) {
      continue;
    }
    try {
      return {
        candidate,
        payload: validateCandidate(candidate, expected),
      };
    } catch {
      // Keep looking; Claude can leave earlier malformed attempts in the transcript.
    }
  }
  return null;
}

function findBodyRecoveryCandidate(
  bodies,
  expected,
  riskTier = process.env.RISK_TIER || '',
  source = 'write-tool-body',
) {
  for (let i = bodies.length - 1; i >= 0; i -= 1) {
    const candidate = candidateFromBody(bodies[i], riskTier, source);
    if (!candidate) {
      continue;
    }
    try {
      return {
        candidate,
        payload: validateCandidate(candidate, expected),
      };
    } catch {
      // Keep looking for a valid body.
    }
  }
  return null;
}

function fetchCurrentHeadReviews(repository, prNumber, headSha, botLogin = BOT_LOGIN) {
  const args = [
    'api',
    `repos/${repository}/pulls/${prNumber}/reviews`,
    '--paginate',
    '--slurp',
  ];
  const child = spawnSync('gh', args, {
    encoding: 'utf8',
    stdio: ['ignore', 'pipe', 'pipe'],
  });
  if (child.error) {
    dumpGhDiagnostics(`recover-review-from-execution: gh ${args.join(' ')}`);
    throw child.error;
  }
  if (child.status !== 0) {
    dumpGhDiagnostics(`recover-review-from-execution: gh ${args.join(' ')}`);
    throw new Error(`gh api exited with status ${child.status}: ${child.stderr || ''}`.trim());
  }
  return JSON.parse(child.stdout)
    .flat()
    .filter((review) => review?.user?.login === botLogin && review.commit_id === headSha);
}

function recover(options = {}) {
  const expected = options.expected || expectedFromEnv();
  const executionFile = options.executionFile || defaultExecutionFile(options.env || process.env);
  const fetchReviews = options.fetchReviews || fetchCurrentHeadReviews;
  const submit = options.submitReview || submitReview;
  const riskTier = options.riskTier || process.env.RISK_TIER || '';

  if (!executionFile || !fs.existsSync(executionFile)) {
    console.log('::notice::HeadGate review recovery skipped: no Claude execution file found');
    return { submitted: false, reason: 'missing-execution-file' };
  }

  const messages = readExecutionMessages(executionFile);
  const commands = commandsFromMessages(messages);
  const recovery = findRecoveryCandidate(commands, expected, riskTier)
    || findBodyRecoveryCandidate(writeBodiesFromMessages(messages), expected, riskTier)
    || findBodyRecoveryCandidate(
      textBodiesFromMessages(messages),
      expected,
      riskTier,
      'assistant-text',
    );
  if (!recovery) {
    console.log('::notice::HeadGate review recovery skipped: no valid review body found');
    return { submitted: false, reason: 'no-valid-candidate' };
  }

  const existingReviews = fetchReviews(expected.repository, expected.prNumber, expected.headSha);
  // Compare with the ledger framing normalized to base64 on both sides, so a recovered
  // (base64-reframed) body is correctly recognized as already-posted even when the existing review
  // used the legacy raw framing (SENT-002 dedup robustness).
  const recoveredBody = reframeRawLedgerToBase64(recovery.payload.body);
  if (existingReviews.some((review) => reframeRawLedgerToBase64(review.body) === recoveredBody)) {
    console.log('::notice::HeadGate review recovery skipped: recovered review already exists');
    return { submitted: false, reason: 'review-body-exists' };
  }

  submit(expected.repository, expected.prNumber, recovery.payload);
  console.log(`::notice::HeadGate recovered ${recovery.payload.event} review from ${recovery.candidate.source}`);
  return {
    submitted: true,
    event: recovery.payload.event,
    source: recovery.candidate.source,
  };
}

function run() {
  recover();
}

if (require.main === module) {
  try {
    run();
  } catch (error) {
    console.error(`::error::HeadGate review recovery failed: ${error.message}`);
    process.exit(65);
  }
}

module.exports = {
  commandsFromMessages,
  writeBodiesFromMessages,
  textBodiesFromMessages,
  parseSubmitReviewCommand,
  inferEventFromBody,
  candidateFromBody,
  findRecoveryCandidate,
  findBodyRecoveryCandidate,
  fetchCurrentHeadReviews,
  recover,
};
