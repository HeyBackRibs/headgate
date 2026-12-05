#!/usr/bin/env node
'use strict';

const { execFileSync, spawnSync } = require('node:child_process');
const fs = require('node:fs');
const { renderFindingsLedgerComment } = require('./ledger-comment');
const { validateReviewSubmission } = require('./guard-review-submission');

const BOT_LOGIN = 'headgate-code-reviewer[bot]';
const MARKER = '<!-- headgate-preflight-review -->';
const LEDGER_MARKER = '<!-- headgate-findings-ledger';
const BLOCKING_SEVERITIES = new Set(['critical', 'high']);
const MAX_INLINE_COMMENTS = 12;

function readJson(path) {
  return JSON.parse(fs.readFileSync(path, 'utf8'));
}

function writeOutputs(outputs, outputPath = process.env.GITHUB_OUTPUT) {
  if (!outputPath) {
    return;
  }

  const lines = Object.entries(outputs).map(([key, value]) => `${key}=${value ?? ''}`);
  fs.appendFileSync(outputPath, `${lines.join('\n')}\n`);
}

function writePreflightOutputs(
  { blockingCount, submittedReview, reviewReused },
  outputPath = process.env.GITHUB_OUTPUT,
) {
  writeOutputs({
    has_blocking: blockingCount > 0 ? 'true' : 'false',
    blocking_count: String(blockingCount),
    submitted_review: submittedReview ? 'true' : 'false',
    review_reused: reviewReused ? 'true' : 'false',
  }, outputPath);
}

function severity(value) {
  return String(value || '').trim().toLowerCase();
}

function isBlocking(finding) {
  return BLOCKING_SEVERITIES.has(severity(finding.severity));
}

function categoryFor(ruleId) {
  const id = String(ruleId || '');
  if (id.startsWith('SEC-') || id.startsWith('GOSEC-')) {
    return 'security';
  }
  if (['GO-RACE-', 'GO-GLOBAL-', 'GO-GOROUTINE-'].some((prefix) => id.startsWith(prefix))) {
    return 'concurrency';
  }
  if (['GO-FUNC-', 'GO-TYPED-', 'GO-DEPRECATED-'].some((prefix) => id.startsWith(prefix))) {
    return 'quality';
  }
  return 'correctness';
}

function stableId(index, finding) {
  const rule = String(finding.rule_id || 'UNKNOWN')
    .replace(/[^A-Za-z0-9-]+/g, '-')
    .replace(/^-+|-+$/g, '');
  const line = Number(finding.line || 0);
  return `PF-${String(index + 1).padStart(3, '0')}-${rule}-${line || 'NA'}`;
}

function toLedgerFinding(finding, index) {
  const path = finding.path ? String(finding.path) : null;
  const line = Number.isInteger(finding.line) && finding.line > 0 ? finding.line : null;
  const title = String(finding.title || finding.rule_id || 'Preflight finding');
  const message = String(finding.message || title);
  const remediation = String(finding.remediation || 'Review and fix the deterministic finding.');
  const confidence = ['high', 'medium', 'low'].includes(severity(finding.confidence))
    ? severity(finding.confidence)
    : 'medium';

  return {
    id: stableId(index, finding),
    category: categoryFor(finding.rule_id),
    severity: severity(finding.severity),
    confidence,
    source_detector: `deterministic-preflight:${finding.rule_id || 'unknown'}`,
    location: {
      path,
      start_line: line,
      end_line: line,
    },
    evidence: `${title}: ${message}`,
    suggested_fix: remediation,
    suggestion: {
      applicability: 'non_committable_guidance',
      state: 'withheld',
      accepted: null,
    },
    duplicate_group: finding.rule_id || null,
    publish_decision: 'summary',
  };
}

function buildLedger(preflight, { repository, prNumber, headSha }) {
  const blocking = (preflight.findings || []).filter(isBlocking);
  return {
    schema_version: 1,
    repository,
    pr_number: Number(prNumber),
    head_sha: headSha,
    findings: blocking.map(toLedgerFinding),
  };
}

function filterLedgerToDiffVisible(ledger, files) {
  const byPath = diffLineIndex(files);
  return {
    ...ledger,
    findings: (ledger.findings || []).filter((finding) => {
      const path = finding.location?.path;
      const line = finding.location?.start_line;
      return path && Number.isInteger(line) && byPath.get(path)?.has(line);
    }),
  };
}

function renderFindingLine(finding) {
  const location = finding.location?.path
    ? `${finding.location.path}:${finding.location.start_line || '?'}`
    : 'unknown location';
  return `- ${finding.severity.toUpperCase()} ${location} - ${finding.evidence}`;
}

function renderLedgerComment(ledger) {
  return renderFindingsLedgerComment(ledger);
}

function buildBody(ledger, { riskTier }) {
  const findings = ledger.findings || [];
  const preview = findings.slice(0, 12).map(renderFindingLine);
  const remaining = findings.length - preview.length;

  const lines = [
    `## Verdict: Needs Work | Confidence: HIGH | Risk: ${riskTier || 'unclassified'}`,
    '',
    `Deterministic HeadGate preflight found ${findings.length} blocking finding(s) before the model review finished.`,
    'This current-head review is intentionally concise so ledger and gate have a real HeadGate decision even if deeper analysis times out.',
    '',
    'Blocking preflight summary:',
    ...preview,
  ];

  if (remaining > 0) {
    lines.push(`- ... ${remaining} more in the ledger`);
  }

  lines.push(
    '',
    'The model review may add more findings, but these deterministic blockers are already enough to stop automation.',
    '',
    renderLedgerComment(ledger),
    '',
    MARKER,
  );

  return lines.join('\n');
}

function parseDiffVisibleRightLines(patch) {
  const lines = new Set();
  let newLine = null;

  for (const rawLine of String(patch || '').split('\n')) {
    const header = rawLine.match(/^@@ -\d+(?:,\d+)? \+(\d+)(?:,\d+)? @@/);
    if (header) {
      newLine = Number(header[1]);
      continue;
    }

    if (newLine === null || rawLine.startsWith('\\')) {
      continue;
    }

    if (rawLine.startsWith('+') && !rawLine.startsWith('+++')) {
      lines.add(newLine);
      newLine += 1;
      continue;
    }

    if (rawLine.startsWith(' ')) {
      lines.add(newLine);
      newLine += 1;
      continue;
    }

    if (!rawLine.startsWith('-')) {
      newLine += 1;
    }
  }

  return lines;
}

function diffLineIndex(files) {
  const index = new Map();
  for (const file of files || []) {
    if (!file?.filename || !file.patch) {
      continue;
    }
    index.set(file.filename, parseDiffVisibleRightLines(file.patch));
  }
  return index;
}

function buildInlineComment(finding) {
  return [
    `(${finding.severity.toUpperCase()}) ${finding.evidence}`,
    '',
    `Fix: ${finding.suggested_fix}`,
    '',
    `_Source: ${finding.source_detector}_`,
  ].join('\n');
}

function buildInlineComments(ledger, files, maxComments = MAX_INLINE_COMMENTS) {
  const byPath = diffLineIndex(files);
  const comments = [];
  const seen = new Set();

  for (const finding of ledger.findings || []) {
    const path = finding.location?.path;
    const line = finding.location?.start_line;
    if (!path || !Number.isInteger(line) || line <= 0) {
      continue;
    }

    if (!byPath.get(path)?.has(line)) {
      continue;
    }

    const key = `${path}:${line}:${finding.duplicate_group || finding.id}`;
    if (seen.has(key)) {
      continue;
    }
    seen.add(key);

    comments.push({
      path,
      line,
      side: 'RIGHT',
      body: buildInlineComment(finding),
    });

    if (comments.length >= maxComments) {
      break;
    }
  }

  return comments;
}

function ghApi(args, input) {
  const result = spawnSync('gh', ['api', ...args], {
    input,
    encoding: 'utf8',
    stdio: ['pipe', 'pipe', 'pipe'],
  });
  if (result.status !== 0) {
    throw new Error(result.stderr || result.stdout || `gh api failed with status ${result.status}`);
  }
  return result.stdout;
}

function fetchReviews(repository, prNumber) {
  const output = execFileSync(
    'gh',
    ['api', `repos/${repository}/pulls/${prNumber}/reviews`, '--paginate', '--slurp'],
    { encoding: 'utf8', stdio: ['ignore', 'pipe', 'pipe'] },
  );
  return JSON.parse(output).flat();
}

function fetchPullFiles(repository, prNumber) {
  const output = execFileSync(
    'gh',
    ['api', `repos/${repository}/pulls/${prNumber}/files`, '--paginate', '--slurp'],
    { encoding: 'utf8', stdio: ['ignore', 'pipe', 'pipe'] },
  );
  return JSON.parse(output).flat();
}

function fetchPullFilesForInlineComments(
  repository,
  prNumber,
  fetcher = fetchPullFiles,
  log = console.log,
) {
  try {
    return fetcher(repository, prNumber);
  } catch (error) {
    log(`::warning::HeadGate preflight review: failed to fetch PR files for inline comments: ${error.message}`);
    return [];
  }
}

function hasCurrentHeadLedgerReview(reviews, headSha) {
  return reviews.some((review) => (
    review?.commit_id === headSha
    && review?.user?.login === BOT_LOGIN
    && (
      String(review.body || '').includes(LEDGER_MARKER)
      || String(review.body || '').includes('```json-findings-ledger')
    )
  ));
}

function hasCurrentHeadPreflightReview(reviews, headSha) {
  return reviews.some((review) => (
    review?.commit_id === headSha
    && review?.user?.login === BOT_LOGIN
    && String(review.body || '').includes(MARKER)
  ));
}

function submitReview({ repository, prNumber, headSha, body, comments }) {
  const review = {
    commit_id: headSha,
    event: 'REQUEST_CHANGES',
    body,
  };
  if (comments?.length) {
    review.comments = comments;
  }
  // Preflight runs BEFORE headgate-review-setup installs the guarded `gh` wrapper, so this is the
  // one review channel the PATH guard cannot cover — validate directly. (Preflight only ever
  // posts REQUEST_CHANGES, so the APPROVE tier floor never applies here.)
  validateReviewSubmission(review, { repository, prNumber, headSha });
  const payload = JSON.stringify(review);

  ghApi(
    [`repos/${repository}/pulls/${prNumber}/reviews`, '--method', 'POST', '--input', '-', '--silent'],
    payload,
  );
}

function run() {
  const repository = process.env.GITHUB_REPOSITORY;
  const prNumber = process.env.PR_NUMBER;
  const headSha = process.env.HEAD_SHA;
  const riskTier = process.env.RISK_TIER || 'unclassified';
  const preflightPath = process.env.PREFLIGHT_FILE || 'headgate_preflight.json';

  if (!repository || !prNumber || !headSha) {
    throw new Error('GITHUB_REPOSITORY, PR_NUMBER, and HEAD_SHA are required');
  }

  const preflight = readJson(preflightPath);
  const blocking = (preflight.findings || []).filter(isBlocking);
  if (blocking.length === 0) {
    writePreflightOutputs({ blockingCount: 0, submittedReview: false, reviewReused: false });
    console.log('::notice::HeadGate preflight review: no blocking deterministic findings');
    return;
  }

  const files = fetchPullFilesForInlineComments(repository, prNumber);
  const ledger = filterLedgerToDiffVisible(
    buildLedger(preflight, { repository, prNumber, headSha }),
    files,
  );
  if (ledger.findings.length === 0) {
    writePreflightOutputs({ blockingCount: 0, submittedReview: false, reviewReused: false });
    console.log('::notice::HeadGate preflight review: no blocking deterministic findings on PR diff lines');
    return;
  }

  const reviews = fetchReviews(repository, prNumber);
  if (hasCurrentHeadLedgerReview(reviews, headSha) || hasCurrentHeadPreflightReview(reviews, headSha)) {
    writePreflightOutputs({
      blockingCount: ledger.findings.length,
      submittedReview: false,
      reviewReused: true,
    });
    console.log('::notice::HeadGate preflight review: current-head ledger review already exists');
    return;
  }

  const body = buildBody(ledger, { riskTier });
  const comments = buildInlineComments(ledger, files);
  submitReview({ repository, prNumber, headSha, body, comments });
  writePreflightOutputs({
    blockingCount: ledger.findings.length,
    submittedReview: true,
    reviewReused: false,
  });
  console.log(`::notice::HeadGate preflight review: submitted ${ledger.findings.length} blocking finding(s)`);
}

if (require.main === module) {
  run();
}

module.exports = {
  BLOCKING_SEVERITIES,
  LEDGER_MARKER,
  MARKER,
  buildBody,
  buildInlineComments,
  buildLedger,
  categoryFor,
  diffLineIndex,
  fetchPullFiles,
  fetchPullFilesForInlineComments,
  filterLedgerToDiffVisible,
  hasCurrentHeadLedgerReview,
  hasCurrentHeadPreflightReview,
  isBlocking,
  parseDiffVisibleRightLines,
  toLedgerFinding,
  writeOutputs,
  writePreflightOutputs,
};
