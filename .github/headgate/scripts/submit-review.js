#!/usr/bin/env node
'use strict';

const { spawnSync } = require('node:child_process');
const fs = require('node:fs');
const {
  validateReviewSubmission,
} = require('./guard-review-submission');
const {
  renderFindingsLedgerComment,
  reframeRawLedgerToBase64,
} = require('./ledger-comment');
const {
  fetchSameHeadActiveHeadGateReviews,
  shouldDowngradeEmptyApprove,
} = require('./same-head-reviews');

const BOOLEAN_OPTIONS = new Set(['emptyFindings', 'bodyStdin']);

function parseArgs(args) {
  const parsed = {};
  for (let i = 0; i < args.length; i += 1) {
    const arg = args[i];
    if (!arg.startsWith('--')) {
      throw new Error(`unexpected argument: ${arg}`);
    }
    const name = arg.slice(2).replace(/-([a-z])/g, (_, letter) => letter.toUpperCase());
    if (BOOLEAN_OPTIONS.has(name)) {
      parsed[name] = true;
      continue;
    }
    const value = args[i + 1];
    if (!value || value.startsWith('--')) {
      throw new Error(`${arg} requires a value`);
    }
    parsed[name] = value;
    i += 1;
  }
  return parsed;
}

function expectedFromEnv() {
  const repository = process.env.GITHUB_REPOSITORY;
  const prNumber = process.env.PR_NUMBER;
  const headSha = process.env.HEAD_SHA;
  if (!repository || !prNumber || !headSha) {
    throw new Error('GITHUB_REPOSITORY, PR_NUMBER, and HEAD_SHA are required');
  }
  return { repository, prNumber, headSha };
}

function decodeBase64(value) {
  if (!/^[A-Za-z0-9+/=]+$/.test(value)) {
    throw new Error('--body-base64 must be standard base64');
  }
  return Buffer.from(value, 'base64').toString('utf8');
}

function emptyFindingsBody(event, expected) {
  if (event === 'REQUEST_CHANGES') {
    throw new Error('--empty-findings cannot be used with REQUEST_CHANGES');
  }
  const prNumber = Number(expected.prNumber);
  if (!Number.isInteger(prNumber) || prNumber <= 0) {
    throw new Error('PR_NUMBER must be a positive integer');
  }
  const verdict = event === 'COMMENT' ? 'Human Review Required' : 'Ship It';
  const riskTier = process.env.RISK_TIER || 'unclassified';
  const ledger = {
    schema_version: 1,
    repository: expected.repository,
    pr_number: prNumber,
    head_sha: expected.headSha,
    findings: [],
  };
  return [
    `## Verdict: ${verdict} | Confidence: HIGH | Risk: ${riskTier}`,
    '',
    'No findings identified in this pass.',
    '',
    renderFindingsLedgerComment(ledger),
  ].join('\n');
}

function buildPayload(options, expected) {
  const event = String(options.event || '').toUpperCase();
  if (!['APPROVE', 'REQUEST_CHANGES', 'COMMENT'].includes(event)) {
    throw new Error('--event must be APPROVE, REQUEST_CHANGES, or COMMENT');
  }
  const bodySources = [
    options.emptyFindings,
    options.bodyBase64,
    options.bodyStdin,
    options.bodyFile,
  ].filter(Boolean).length;
  if (bodySources > 1) {
    throw new Error('use only one of --empty-findings, --body-base64, --body-stdin, or --body-file');
  }
  if (bodySources === 0) {
    throw new Error('--body-base64, --body-stdin, --body-file, or --empty-findings is required');
  }

  let body;
  if (options.emptyFindings) {
    body = emptyFindingsBody(event, expected);
  } else if (options.bodyStdin) {
    body = options.bodyStdin;
  } else if (options.bodyFile) {
    body = options.bodyFile;
  } else {
    body = decodeBase64(options.bodyBase64);
  }

  // SENT-002: model-authored bodies (Channel B / --body-file / --body-stdin) may carry a legacy raw
  // ledger comment; re-frame it to base64 so a `-->` in a field cannot truncate it. No-op when the
  // body is already base64, has no ledger, or has multiple (left for the guard to reject).
  body = reframeRawLedgerToBase64(body);

  return {
    commit_id: expected.headSha,
    event,
    body,
  };
}

function submitReview(repository, prNumber, payload) {
  const child = spawnSync('gh', [
    'api',
    `repos/${repository}/pulls/${prNumber}/reviews`,
    '--method',
    'POST',
    '--input',
    '-',
  ], {
    input: `${JSON.stringify(payload)}\n`,
    encoding: 'utf8',
    stdio: ['pipe', 'inherit', 'inherit'],
  });
  if (child.error) {
    throw child.error;
  }
  if (child.status !== 0) {
    throw new Error(`gh api exited with status ${child.status}`);
  }
}

// Auxiliary pass contradiction guard: an aux pass's clean "Ship It" must not contradict a same-head
// primary review that documents blockers. The same-head check runs IMMEDIATELY before the payload
// build + POST (no network I/O in between) to keep the race window minimal; any fetch error
// downgrades — an APPROVE is never posted on unknown same-head state. Downgrading (COMMENT) is
// always safe: it is strictly weaker and emptyFindingsBody renders the COMMENT-consistent
// "Human Review Required" verdict.
function resolveEmptyFindingsEvent(options, expected, deps = {}) {
  const fetchReviews = deps.fetchReviews || fetchSameHeadActiveHeadGateReviews;
  if (!options.emptyFindings || String(options.event).toUpperCase() !== 'APPROVE') {
    return options.event;
  }
  // Slice 2: a degraded/failed/unreadable finding registry means stance-lock data is incomplete —
  // downgrade the clean APPROVE to COMMENT up front (smoother than letting the guard reject it;
  // same fail-closed outcome). status ok or absent env falls through to the same-head check.
  const env = deps.env || process.env;
  if (env.HEADGATE_FINDING_REGISTRY) {
    try {
      const registry = JSON.parse(fs.readFileSync(env.HEADGATE_FINDING_REGISTRY, 'utf8'));
      if (registry.status !== 'ok') {
        console.log(`::notice::HeadGate empty-findings APPROVE downgraded to COMMENT: finding registry status is "${registry.status}"`);
        return 'COMMENT';
      }
    } catch (error) {
      console.log(`::notice::HeadGate empty-findings APPROVE downgraded to COMMENT: finding registry snapshot unreadable (${error.message})`);
      return 'COMMENT';
    }
  }
  let decision;
  try {
    const reviews = fetchReviews(expected.repository, expected.prNumber, expected.headSha);
    decision = shouldDowngradeEmptyApprove(reviews);
  } catch (error) {
    decision = { downgrade: true, reason: `same-head review state is unknown (${error.message})` };
  }
  if (decision.downgrade) {
    console.log(`::notice::HeadGate empty-findings APPROVE downgraded to COMMENT: ${decision.reason}`);
    return 'COMMENT';
  }
  return options.event;
}

function run(args = process.argv.slice(2), deps = {}) {
  const expected = expectedFromEnv();
  const options = parseArgs(args);
  if (options.bodyStdin === true) {
    options.bodyStdin = fs.readFileSync(0, 'utf8');
  }
  if (typeof options.bodyFile === 'string' && options.bodyFile.length > 0) {
    options.bodyFile = fs.readFileSync(options.bodyFile, 'utf8');
  }
  options.event = resolveEmptyFindingsEvent(options, expected, deps);
  const payload = buildPayload(options, expected);
  validateReviewSubmission(payload, expected);
  (deps.submitReview || submitReview)(expected.repository, expected.prNumber, payload);
}

if (require.main === module) {
  try {
    run();
  } catch (error) {
    console.error(`::error::HeadGate review submission failed: ${error.message}`);
    process.exit(65);
  }
}

module.exports = {
  parseArgs,
  expectedFromEnv,
  decodeBase64,
  emptyFindingsBody,
  buildPayload,
  resolveEmptyFindingsEvent,
  submitReview,
  run,
};
