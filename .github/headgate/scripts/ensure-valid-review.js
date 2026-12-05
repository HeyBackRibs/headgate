#!/usr/bin/env node
'use strict';

const { spawnSync } = require('node:child_process');
const {
  extractJsonFindingsLedger,
  coerceLegacyFindingsLedger,
  validateFindingsLedger,
  currentHeadHeadGateReviews,
  filterReviewsForCurrentRun,
} = require('./generate-findings-ledger');
const { expectedFromEnv } = require('./submit-review');
const { dumpGhDiagnostics } = require('./gh-diagnostics');

const BOT_LOGIN = 'headgate-code-reviewer[bot]';

function fetchReviews(repository, prNumber) {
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
    dumpGhDiagnostics(`ensure-valid-review: gh ${args.join(' ')}`);
    throw child.error;
  }
  if (child.status !== 0) {
    dumpGhDiagnostics(`ensure-valid-review: gh ${args.join(' ')}`);
    throw new Error(`gh api exited with status ${child.status}: ${child.stderr || ''}`.trim());
  }
  return JSON.parse(child.stdout).flat();
}

function validateReviewLedger(review, expected) {
  const extracted = extractJsonFindingsLedger(review.body);
  if (!extracted.ok) {
    return {
      ok: false,
      harmless: extracted.reason === 'missing'
        && String(review.state || '').toUpperCase() === 'COMMENTED',
      warning: extracted.warning,
    };
  }
  const coerced = coerceLegacyFindingsLedger(extracted.value, expected);
  const validated = validateFindingsLedger(coerced, expected);
  return validated.ok
    ? { ok: true }
    : { ok: false, harmless: false, warning: validated.warning };
}

function latestTerminalReview(reviews) {
  return [...reviews]
    .filter((review) => ['APPROVED', 'CHANGES_REQUESTED'].includes(String(review.state || '').toUpperCase()))
    .sort((a, b) => String(b.submitted_at || '').localeCompare(String(a.submitted_at || '')))[0] || null;
}

function statusDescription(reason) {
  const prefix = 'HeadGate review incomplete';
  const cleanReason = String(reason || '').replace(/\s+/g, ' ').trim();
  const description = cleanReason ? `${prefix}: ${cleanReason}` : prefix;
  return description.length <= 140
    ? description
    : `${description.slice(0, 137)}...`;
}

function setFailureStatus(repository, headSha, reason) {
  const args = [
    'api',
    `repos/${repository}/statuses/${headSha}`,
    '--method',
    'POST',
    '-f',
    'state=failure',
    '-f',
    'context=headgate/gate',
    '-f',
    `description=${statusDescription(reason)}`,
    '--silent',
  ];
  const child = spawnSync('gh', args, {
    encoding: 'utf8',
    stdio: ['ignore', 'inherit', 'pipe'],
  });
  if (child.error) {
    dumpGhDiagnostics(`ensure-valid-review setFailureStatus: gh ${args.join(' ')}`);
    throw child.error;
  }
  if (child.status !== 0) {
    dumpGhDiagnostics(`ensure-valid-review setFailureStatus: gh ${args.join(' ')}`);
    throw new Error(`gh api exited with status ${child.status}: ${child.stderr || ''}`.trim());
  }
}

function decisionForReviews(reviews, expected) {
  if (reviews.length === 0) {
    return {
      action: 'fail',
      reason: 'No current-head HeadGate review was found after the model review steps.',
    };
  }

  const validations = reviews.map((review) => ({
    review,
    validation: validateReviewLedger(review, expected),
  }));
  const validReviews = validations.filter((item) => item.validation.ok);
  const blockingInvalid = validations.filter((item) => !item.validation.ok && !item.validation.harmless);
  const terminal = latestTerminalReview(reviews);
  const terminalValidation = terminal
    ? validations.find((item) => item.review.id === terminal.id)?.validation
    : null;

  if (terminal && terminalValidation && !terminalValidation.ok) {
    return {
      action: 'fail',
      reason: `Latest terminal HeadGate review ${terminal.id} has an invalid findings ledger: ${terminalValidation.warning}`,
    };
  }

  if (blockingInvalid.length > 0 && !terminal) {
    return {
      action: 'fail',
      reason: `HeadGate produced malformed non-terminal review ledger content: ${blockingInvalid[0].validation.warning}`,
    };
  }

  if (validReviews.length === 0) {
    return {
      action: 'fail',
      reason: 'No current-head HeadGate review with a valid findings ledger was found.',
    };
  }

  return { action: 'skip', reason: 'A current-head HeadGate review with a valid findings ledger already exists.' };
}

function ensureValidReview(options = {}) {
  const expected = options.expected || expectedFromEnv();
  const allReviews = options.reviews || fetchReviews(expected.repository, expected.prNumber);
  const reviews = filterReviewsForCurrentRun(
    currentHeadHeadGateReviews(allReviews, expected.headSha, BOT_LOGIN),
    { preflightHasBlocking: options.preflightHasBlocking },
  );
  const decision = decisionForReviews(reviews, expected);
  if (decision.action === 'skip') {
    console.log(`::notice::HeadGate review validation passed: ${decision.reason}`);
    return { ok: true, reason: decision.reason };
  }

  if (options.probeOnly) {
    console.log(`::notice::HeadGate review validation probe missed: ${decision.reason}`);
    return { ok: false, reason: decision.reason };
  }

  const setStatus = options.setFailureStatus || setFailureStatus;
  setStatus(expected.repository, expected.headSha, decision.reason);
  console.error(`::error::HeadGate review incomplete: ${decision.reason}`);
  return { ok: false, reason: decision.reason };
}

function run(argv = process.argv.slice(2)) {
  const probeOnly = argv.includes('--probe');
  const result = ensureValidReview({ probeOnly });
  if (!result.ok && !probeOnly) {
    process.exit(66);
  }
  if (!result.ok) {
    process.exit(1);
  }
}

if (require.main === module) {
  try {
    run();
  } catch (error) {
    console.error(`::error::HeadGate review validation failed: ${error.message}`);
    process.exit(65);
  }
}

module.exports = {
  validateReviewLedger,
  latestTerminalReview,
  statusDescription,
  setFailureStatus,
  decisionForReviews,
  ensureValidReview,
};
