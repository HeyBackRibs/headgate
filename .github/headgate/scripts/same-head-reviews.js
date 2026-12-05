#!/usr/bin/env node
'use strict';

const { spawnSync } = require('node:child_process');
const { extractJsonFindingsLedger } = require('./generate-findings-ledger');

const BOT_LOGIN = 'headgate-code-reviewer[bot]';

// ACTIVE same-head HeadGate reviews: used by the empty-findings APPROVE downgrade check (REQ-3).
// DISMISSED reviews are excluded — a dismissed block is no longer a block. This filter is
// intentionally NOT shared with recovery's dedupe fetch, which must keep dismissed reviews so a
// human-dismissed review is not silently re-posted.
function fetchSameHeadActiveHeadGateReviews(repository, prNumber, headSha) {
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
    throw child.error;
  }
  if (child.status !== 0) {
    throw new Error(`gh api exited with status ${child.status}: ${child.stderr || ''}`.trim());
  }
  return JSON.parse(child.stdout)
    .flat()
    .filter((review) => review?.user?.login === BOT_LOGIN
      && review.commit_id === headSha
      && review.state !== 'DISMISSED');
}

function ledgerHasBlockingFinding(ledger) {
  const findings = Array.isArray(ledger?.findings) ? ledger.findings : [];
  return findings.some((finding) =>
    ['critical', 'high'].includes(String(finding?.severity).toLowerCase()));
}

// Decide whether an empty-findings APPROVE (the aux/security clean pass) must be downgraded to
// COMMENT because a same-head primary review documents blockers. Triggers (e.g., an auxiliary pass
// "Ship It | No findings" posted 2 minutes after a same-commit COMMENT review with findings):
//   - any active same-head review with state CHANGES_REQUESTED
//   - any active same-head ledger carrying a critical/high finding
//   - a COMMENTED review with a non-empty ledger
//   - ledger ambiguity (missing/malformed/multiple) on any active same-head review — an APPROVE
//     must not be authorized past evidence that cannot be read (fail closed)
// Medium/low/info-only APPROVE-state ledgers do NOT trigger: approving with non-blocking
// suggestions is valid policy and keeps R0-R2 auto-merge intact.
function shouldDowngradeEmptyApprove(reviews) {
  for (const review of reviews) {
    if (review.state === 'CHANGES_REQUESTED') {
      return { downgrade: true, reason: `same-head review ${review.id ?? ''} has state CHANGES_REQUESTED` };
    }
    const extracted = extractJsonFindingsLedger(String(review.body || ''));
    if (!extracted.ok) {
      return { downgrade: true, reason: `same-head review ${review.id ?? ''} has an unreadable findings ledger (${extracted.warning})` };
    }
    if (ledgerHasBlockingFinding(extracted.value)) {
      return { downgrade: true, reason: `same-head review ${review.id ?? ''} documents critical/high findings` };
    }
    if (review.state === 'COMMENTED'
      && Array.isArray(extracted.value?.findings)
      && extracted.value.findings.length > 0) {
      return { downgrade: true, reason: `same-head COMMENTED review ${review.id ?? ''} documents findings` };
    }
  }
  return { downgrade: false, reason: null };
}

module.exports = {
  fetchSameHeadActiveHeadGateReviews,
  shouldDowngradeEmptyApprove,
};
