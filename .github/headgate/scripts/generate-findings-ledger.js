#!/usr/bin/env node
'use strict';

const { execFileSync } = require('node:child_process');
const fs = require('node:fs');

const BOT_LOGIN = 'headgate-code-reviewer[bot]';
const PREFLIGHT_MARKER = '<!-- headgate-preflight-review -->';
const VALID_SEVERITIES = new Set(['critical', 'high', 'medium', 'low', 'info']);
const VALID_PROVENANCE = new Set(['headgate', 'peer', 'human']);
const VALID_CONFIDENCE = new Set(['high', 'medium', 'low']);
const VALID_PUBLISH_DECISIONS = new Set([
  'inline',
  'summary',
  'artifact_only',
  'duplicate_suppressed',
  'not_published',
]);
const VALID_SUGGESTION_APPLICABILITY = new Set([
  'committable',
  'non_committable_guidance',
  'not_applicable',
]);
const VALID_SUGGESTION_STATES = new Set([
  'emitted',
  'withheld',
  'not_applicable',
]);

function parseJsonFindingsLedger(raw, label) {
  try {
    return { ok: true, value: JSON.parse(String(raw || '').trim()) };
  } catch (error) {
    return { ok: false, warning: `malformed ${label}: ${error.message}` };
  }
}

function extractJsonFindingsLedger(body) {
  const text = String(body || '');
  const hiddenMatches = [
    ...text.matchAll(/<!--\s*headgate-findings-ledger\s+([\s\S]*?)-->/g),
  ].map((match) => ({
    payload: match[1],
    label: 'headgate-findings-ledger comment',
  }));
  const hiddenBase64Matches = [
    ...text.matchAll(/<!--\s*headgate-findings-ledger:base64:([A-Za-z0-9+/=]+)\s*-->/g),
  ].map((match) => ({
    payload: Buffer.from(match[1], 'base64').toString('utf8'),
    label: 'headgate-findings-ledger base64 comment',
  }));
  const fencedMatches = [
    ...text.matchAll(/```json-findings-ledger\s*([\s\S]*?)```/g),
  ].map((match) => ({
    payload: match[1],
    label: 'json-findings-ledger block',
  }));
  const matches = [...hiddenMatches, ...hiddenBase64Matches, ...fencedMatches];
  if (matches.length === 0) {
    return { ok: false, reason: 'missing', warning: 'HeadGate review has no findings ledger block' };
  }
  if (matches.length > 1) {
    return { ok: false, warning: 'latest HeadGate review has multiple findings ledger blocks' };
  }
  return parseJsonFindingsLedger(matches[0].payload, matches[0].label);
}

const LEGACY_SEVERITY_MAP = new Map([
  ['suggestion', 'info'],
  ['nit', 'info'],
  ['note', 'info'],
  ['warning', 'medium'],
  ['error', 'high'],
]);

function coerceString(value) {
  if (value == null) return '';
  const trimmed = String(value).trim();
  return trimmed;
}

function coerceLegacyFinding(finding, topLevelConfidence) {
  if (!finding || typeof finding !== 'object' || Array.isArray(finding)) {
    return finding;
  }
  const coerced = { ...finding };

  if (typeof coerced.severity === 'string') {
    const normalized = coerced.severity.trim().toLowerCase();
    if (!VALID_SEVERITIES.has(normalized) && LEGACY_SEVERITY_MAP.has(normalized)) {
      coerced.severity = LEGACY_SEVERITY_MAP.get(normalized);
    }
  }

  if (typeof coerced.confidence !== 'string' || coerced.confidence.trim() === '') {
    if (typeof topLevelConfidence === 'string' && topLevelConfidence.trim() !== '') {
      coerced.confidence = topLevelConfidence.trim().toLowerCase();
    } else {
      coerced.confidence = 'medium';
    }
  }

  if (coerceString(coerced.source_detector) === '') {
    coerced.source_detector = 'legacy-headgate-review';
  }

  const hasLocation = coerced.location && typeof coerced.location === 'object' && !Array.isArray(coerced.location);
  if (!hasLocation) {
    const path = coerceString(coerced.file) || coerceString(coerced.path);
    const lineRaw = coerced.line ?? coerced.start_line;
    const line = Number.isInteger(lineRaw) && lineRaw > 0 ? lineRaw : null;
    coerced.location = {
      path: path === '' ? null : path,
      start_line: line,
      end_line: line,
    };
  }

  const detail = coerceString(coerced.detail) || coerceString(coerced.message) || coerceString(coerced.description);
  const title = coerceString(coerced.title);
  if (coerceString(coerced.evidence) === '') {
    coerced.evidence = detail || title || 'Legacy ledger entry; original review omitted evidence text.';
  }
  if (coerceString(coerced.suggested_fix) === '') {
    coerced.suggested_fix = coerceString(coerced.remediation)
      || coerceString(coerced.fix)
      || (title && detail ? `${title}: ${detail}` : title || detail || 'Address the legacy finding (no suggested fix recorded).');
  }

  if (typeof coerced.publish_decision !== 'string' || coerced.publish_decision.trim() === '') {
    coerced.publish_decision = 'artifact_only';
  }

  return coerced;
}

function isLegacyLedgerPayload(payload) {
  if (!payload || typeof payload !== 'object' || Array.isArray(payload)) {
    return false;
  }
  return (
    payload.headgate_version != null
    || (payload.pr != null && payload.pr_number == null)
    || (typeof payload.commit_id === 'string' && payload.head_sha == null)
    || typeof payload.verdict === 'string'
  );
}

function coerceLegacyFindingsLedger(payload, expected) {
  if (!payload || typeof payload !== 'object' || Array.isArray(payload)) {
    return payload;
  }
  const coerced = { ...payload };
  const legacy = isLegacyLedgerPayload(payload);

  if (coerced.schema_version == null) {
    coerced.schema_version = 1;
  } else if (typeof coerced.schema_version === 'string') {
    const trimmed = coerced.schema_version.trim();
    if (trimmed === '1' || trimmed === '1.0' || trimmed === '1.1') {
      coerced.schema_version = 1;
    }
  }
  if (coerced.schema != null && String(coerced.schema).trim() === '1.1') {
    coerced.schema_version = 1;
  }

  if (legacy) {
    if (expected?.repository) coerced.repository = expected.repository;
    if (expected?.prNumber != null) coerced.pr_number = Number(expected.prNumber);
    if (expected?.headSha) coerced.head_sha = expected.headSha;
  } else {
    if (coerced.repository == null && expected?.repository) {
      coerced.repository = expected.repository;
    }
    if (coerced.pr_number == null) {
      if (coerced.pr != null) {
        coerced.pr_number = Number(coerced.pr);
      } else if (expected?.prNumber != null) {
        coerced.pr_number = Number(expected.prNumber);
      }
    }
    if (coerced.head_sha == null) {
      if (typeof coerced.commit_id === 'string') {
        coerced.head_sha = coerced.commit_id;
      } else if (expected?.headSha) {
        coerced.head_sha = expected.headSha;
      }
    }
  }

  const topLevelConfidence = typeof coerced.confidence === 'string' ? coerced.confidence : null;
  if (Array.isArray(coerced.findings)) {
    coerced.findings = coerced.findings.map((finding) => coerceLegacyFinding(finding, topLevelConfidence));
  }

  return coerced;
}

function requireString(value, path, errors) {
  if (typeof value !== 'string' || value.trim() === '') {
    errors.push(`${path} must be a non-empty string`);
    return '';
  }
  return value.trim();
}

function normalizeEnum(value, allowed, path, errors) {
  if (typeof value !== 'string') {
    errors.push(`${path} must be a string`);
    return '';
  }
  const normalized = value.trim().toLowerCase();
  if (!allowed.has(normalized)) {
    errors.push(`${path} has invalid value ${JSON.stringify(value)}`);
    return '';
  }
  return normalized;
}

function normalizeNullableLine(value, path, errors) {
  if (value === null || value === undefined || value === '') {
    return null;
  }
  if (!Number.isInteger(value) || value < 1) {
    errors.push(`${path} must be a positive integer or null`);
    return null;
  }
  return value;
}

function normalizeNullableBoolean(value, path, errors) {
  if (value === null || value === undefined) {
    return null;
  }
  if (typeof value !== 'boolean') {
    errors.push(`${path} must be a boolean or null`);
    return null;
  }
  return value;
}

function normalizeSuggestion(value, path, errors) {
  if (value == null) {
    return {
      applicability: 'not_applicable',
      state: 'not_applicable',
      accepted: null,
    };
  }
  if (!value || typeof value !== 'object' || Array.isArray(value)) {
    errors.push(`${path} must be an object`);
    return {
      applicability: 'not_applicable',
      state: 'not_applicable',
      accepted: null,
    };
  }

  const normalized = {
    applicability: normalizeEnum(
      value.applicability,
      VALID_SUGGESTION_APPLICABILITY,
      `${path}.applicability`,
      errors,
    ),
    state: normalizeEnum(value.state, VALID_SUGGESTION_STATES, `${path}.state`, errors),
    accepted: normalizeNullableBoolean(value.accepted, `${path}.accepted`, errors),
  };

  if (
    normalized.applicability === 'non_committable_guidance'
    && normalized.state === 'emitted'
  ) {
    normalized.state = 'withheld';
  }

  if (
    normalized.applicability === 'committable'
    && !['emitted', 'withheld'].includes(normalized.state)
  ) {
    errors.push(`${path}.state must be emitted or withheld when applicability is committable`);
  }
  if (normalized.state === 'emitted' && normalized.applicability !== 'committable') {
    errors.push(`${path}.applicability must be committable when state is emitted`);
  }
  if (normalized.accepted !== null && normalized.state !== 'emitted') {
    errors.push(`${path}.accepted can only be set for emitted suggestions`);
  }

  return normalized;
}

function validateFinding(finding, index, errors) {
  const path = `findings[${index}]`;
  if (!finding || typeof finding !== 'object' || Array.isArray(finding)) {
    errors.push(`${path} must be an object`);
    return null;
  }

  const location = finding.location || {};
  if (!location || typeof location !== 'object' || Array.isArray(location)) {
    errors.push(`${path}.location must be an object`);
  }

  const normalized = {
    id: requireString(finding.id, `${path}.id`, errors),
    category: requireString(finding.category, `${path}.category`, errors).toLowerCase(),
    severity: normalizeEnum(finding.severity, VALID_SEVERITIES, `${path}.severity`, errors),
    confidence: normalizeEnum(finding.confidence, VALID_CONFIDENCE, `${path}.confidence`, errors),
    source_detector: requireString(finding.source_detector, `${path}.source_detector`, errors),
    location: {
      path: location.path == null ? null : requireString(location.path, `${path}.location.path`, errors),
      start_line: normalizeNullableLine(location.start_line, `${path}.location.start_line`, errors),
      end_line: normalizeNullableLine(location.end_line, `${path}.location.end_line`, errors),
    },
    evidence: requireString(finding.evidence, `${path}.evidence`, errors),
    suggested_fix: requireString(finding.suggested_fix, `${path}.suggested_fix`, errors),
    suggestion: normalizeSuggestion(finding.suggestion, `${path}.suggestion`, errors),
    duplicate_group: finding.duplicate_group == null ? null : requireString(finding.duplicate_group, `${path}.duplicate_group`, errors),
    publish_decision: normalizeEnum(finding.publish_decision, VALID_PUBLISH_DECISIONS, `${path}.publish_decision`, errors),
  };

  // Optional cross-round registry fields (slice 2). PRESENT-ONLY normalization: when absent they
  // are omitted entirely so legacy ledgers normalize byte-identically; when present they must be
  // valid (invalid values reject — never silently dropped).
  if (finding.provenance != null) {
    normalized.provenance = normalizeEnum(finding.provenance, VALID_PROVENANCE, `${path}.provenance`, errors);
  }
  if (finding.carried_from_round != null) {
    const round = finding.carried_from_round;
    if (!Number.isInteger(round) || round <= 0) {
      errors.push(`${path}.carried_from_round must be a positive integer`);
    } else {
      normalized.carried_from_round = round;
    }
  }

  if (normalized.location.end_line != null && normalized.location.start_line == null) {
    errors.push(`${path}.location.end_line requires start_line`);
  }
  if (
    normalized.location.start_line != null
    && normalized.location.end_line != null
    && normalized.location.end_line < normalized.location.start_line
  ) {
    errors.push(`${path}.location.end_line must be >= start_line`);
  }

  return normalized;
}

function countBy(items, keyFn) {
  return items.reduce((counts, item) => {
    const key = keyFn(item);
    counts[key] = (counts[key] || 0) + 1;
    return counts;
  }, {});
}

function validateFindingsLedger(payload, expected) {
  const errors = [];
  if (!payload || typeof payload !== 'object' || Array.isArray(payload)) {
    return { ok: false, warning: 'findings ledger must be an object' };
  }

  if (payload.schema_version !== 1) {
    errors.push('schema_version must be 1');
  }
  if (payload.repository !== expected.repository) {
    errors.push(`repository mismatch: expected ${expected.repository}, got ${payload.repository}`);
  }
  if (Number(payload.pr_number) !== Number(expected.prNumber)) {
    errors.push(`pr_number mismatch: expected ${expected.prNumber}, got ${payload.pr_number}`);
  }
  if (payload.head_sha !== expected.headSha) {
    errors.push('head_sha does not match current HEAD');
  }
  if (!Array.isArray(payload.findings)) {
    errors.push('findings must be an array');
  }

  const seen = new Set();
  const findings = Array.isArray(payload.findings)
    ? payload.findings.map((finding, index) => validateFinding(finding, index, errors)).filter(Boolean)
    : [];

  for (const finding of findings) {
    if (seen.has(finding.id)) {
      errors.push(`duplicate finding id ${finding.id}`);
    }
    seen.add(finding.id);
  }

  if (errors.length > 0) {
    return { ok: false, warning: errors.join('; ') };
  }

  return { ok: true, value: { ...payload, findings } };
}

function summarizeLedger(ledger) {
  const findings = ledger.findings || [];
  const emittedSuggestions = findings.filter((finding) => finding.suggestion?.state === 'emitted');
  const knownAcceptance = emittedSuggestions.filter((finding) => finding.suggestion.accepted !== null);
  const acceptedSuggestions = knownAcceptance.filter((finding) => finding.suggestion.accepted === true);
  return {
    total: findings.length,
    by_severity: countBy(findings, (finding) => finding.severity),
    by_category: countBy(findings, (finding) => finding.category),
    by_publish_decision: countBy(findings, (finding) => finding.publish_decision),
    by_suggestion_applicability: countBy(findings, (finding) => finding.suggestion?.applicability || 'not_applicable'),
    by_suggestion_state: countBy(findings, (finding) => finding.suggestion?.state || 'not_applicable'),
    suggestion_acceptance: {
      emitted: emittedSuggestions.length,
      known: knownAcceptance.length,
      accepted: acceptedSuggestions.length,
      rate: knownAcceptance.length === 0 ? null : acceptedSuggestions.length / knownAcceptance.length,
    },
  };
}

function normalizeLedger(payload, context) {
  const summary = summarizeLedger(payload);
  return {
    schema_version: 1,
    repository: context.repository,
    pr_number: Number(context.prNumber),
    head_sha: context.headSha,
    review_id: context.reviewId == null ? null : context.reviewId,
    review_ids: context.reviewIds || (context.reviewId == null ? [] : [context.reviewId]),
    generated_at: context.generatedAt || new Date().toISOString(),
    warnings: payload.warnings || [],
    findings: payload.findings,
    summary,
  };
}

function renderCounts(counts) {
  const entries = Object.entries(counts || {}).sort(([a], [b]) => a.localeCompare(b));
  if (entries.length === 0) {
    return 'none';
  }
  return entries.map(([key, value]) => `${key}: ${value}`).join(', ');
}

function renderSummaryMarkdown(ledger) {
  const lines = [
    '## HeadGate Findings Ledger',
    '',
    `Artifact: \`headgate-findings-ledger\``,
    `Total findings: ${ledger.summary.total}`,
    `By severity: ${renderCounts(ledger.summary.by_severity)}`,
    `By category: ${renderCounts(ledger.summary.by_category)}`,
    `By publish decision: ${renderCounts(ledger.summary.by_publish_decision)}`,
    `By suggestion applicability: ${renderCounts(ledger.summary.by_suggestion_applicability)}`,
    `By suggestion state: ${renderCounts(ledger.summary.by_suggestion_state)}`,
    `Suggestion acceptance: ${renderSuggestionAcceptance(ledger.summary.suggestion_acceptance)}`,
    '',
  ];
  if (ledger.warnings?.length) {
    lines.push('Warnings:');
    lines.push(...ledger.warnings.map((warning) => `- ${warning}`));
    lines.push('');
  }
  return lines.join('\n');
}

function renderSuggestionAcceptance(acceptance) {
  if (!acceptance || acceptance.known === 0 || acceptance.rate == null) {
    return `emitted: ${acceptance?.emitted || 0}, known: 0, accepted: 0, rate: n/a`;
  }
  return `emitted: ${acceptance.emitted}, known: ${acceptance.known}, accepted: ${acceptance.accepted}, rate: ${(acceptance.rate * 100).toFixed(1)}%`;
}

function latestHeadGateReview(reviews, headSha, botLogin = BOT_LOGIN) {
  return reviews
    .filter((review) => review?.user?.login === botLogin && review.commit_id === headSha)
    .sort((a, b) => String(b.submitted_at || '').localeCompare(String(a.submitted_at || '')))[0] || null;
}

function currentHeadHeadGateReviews(reviews, headSha, botLogin = BOT_LOGIN) {
  return reviews
    .filter((review) => review?.user?.login === botLogin && review.commit_id === headSha)
    .sort((a, b) => String(a.submitted_at || '').localeCompare(String(b.submitted_at || '')));
}

function isPreflightReview(review) {
  return String(review?.body || '').includes(PREFLIGHT_MARKER);
}

function shouldIgnorePreflightReviews(preflightHasBlocking = process.env.PREFLIGHT_HAS_BLOCKING) {
  const value = String(preflightHasBlocking ?? '').trim().toLowerCase();
  return value === 'false' || value === '0';
}

function filterReviewsForCurrentRun(reviews, options = {}) {
  const preflightHasBlocking = Object.hasOwn(options, 'preflightHasBlocking')
    ? options.preflightHasBlocking
    : process.env.PREFLIGHT_HAS_BLOCKING;
  if (!shouldIgnorePreflightReviews(preflightHasBlocking)) {
    return reviews;
  }
  return reviews.filter((review) => !isPreflightReview(review));
}

function findingIdForReviewDuplicate(review, findingId, usedFindingIds) {
  const reviewId = review.id == null ? 'unknown' : String(review.id).replace(/[^A-Za-z0-9_-]/g, '-');
  const base = `review-${reviewId}-${findingId}`;
  let candidate = base;
  let suffix = 2;
  while (usedFindingIds.has(candidate)) {
    candidate = `${base}-${suffix}`;
    suffix += 1;
  }
  return candidate;
}

function combineReviewLedgers(reviews, expected) {
  if (reviews.length === 0) {
    throw new Error('no current-head HeadGate review found');
  }

  const findings = [];
  const warnings = [];
  const usedFindingIds = new Set();
  const latestTerminalReview = [...reviews]
    .filter((review) => ['APPROVED', 'CHANGES_REQUESTED'].includes(String(review.state || '').toUpperCase()))
    .sort((a, b) => String(b.submitted_at || '').localeCompare(String(a.submitted_at || '')))[0] || null;
  for (const review of reviews) {
    const extracted = extractJsonFindingsLedger(review.body);
    if (!extracted.ok) {
      const state = String(review.state || '').toUpperCase();
      if (extracted.reason === 'missing' && state === 'COMMENTED') {
        warnings.push(`review ${review.id}: skipped COMMENTED HeadGate review without findings ledger block`);
        continue;
      }
      if (latestTerminalReview && review.id !== latestTerminalReview.id) {
        warnings.push(`review ${review.id}: skipped superseded ${state || 'UNKNOWN'} HeadGate review with invalid findings ledger (${extracted.warning})`);
        continue;
      }
      throw new Error(`review ${review.id}: ${extracted.warning}`);
    }

    const coerced = coerceLegacyFindingsLedger(extracted.value, expected);
    const validated = validateFindingsLedger(coerced, expected);
    if (!validated.ok) {
      if (latestTerminalReview && review.id !== latestTerminalReview.id) {
        warnings.push(`review ${review.id}: skipped superseded ${String(review.state || 'UNKNOWN').toUpperCase()} HeadGate review with invalid findings ledger (${validated.warning})`);
        continue;
      }
      throw new Error(`review ${review.id}: ${validated.warning}`);
    }
    for (const finding of validated.value.findings) {
      if (!usedFindingIds.has(finding.id)) {
        usedFindingIds.add(finding.id);
        findings.push(finding);
        continue;
      }

      const renamedId = findingIdForReviewDuplicate(review, finding.id, usedFindingIds);
      usedFindingIds.add(renamedId);
      warnings.push(`review ${review.id}: renamed duplicate finding id ${finding.id} to ${renamedId}`);
      findings.push({ ...finding, id: renamedId });
    }
  }

  const combined = {
    schema_version: 1,
    repository: expected.repository,
    pr_number: Number(expected.prNumber),
    head_sha: expected.headSha,
    warnings,
    findings,
  };
  const validated = validateFindingsLedger(combined, expected);
  if (!validated.ok) {
    throw new Error(validated.warning);
  }
  return validated.value;
}


// Test-wiring merge (slice 3): a deterministic NOT-wired result with new/moved tests becomes a
// synthetic finding in the FINAL ledger artifact. This is the deterministic channel — the
// preflight review is rendered and submitted during prepare (before the wiring step runs) and
// only carries blocking severities, so it cannot host this. Severity medium: documented,
// non-blocking. Absent/unreadable wiring files are a no-op (the helper itself records
// check-failed in the context).
function testWiringFinding(env = process.env) {
  const file = env.TEST_WIRING_FILE;
  if (!file || !fs.existsSync(file)) {
    return null;
  }
  let wiring;
  try {
    wiring = JSON.parse(fs.readFileSync(file, 'utf8'));
  } catch {
    return null;
  }
  if (wiring.status !== 'NOT-wired' || !(wiring.new_or_moved_tests > 0)) {
    return null;
  }
  const notWired = (wiring.results || []).filter((r) => r.status === 'NOT-wired');
  const first = notWired[0] || {};
  const detail = notWired
    .map((r) => `${r.dir || '(root)'}: ${r.detail}`)
    .join('; ')
    .slice(0, 600);
  return {
    id: 'WIRING-001',
    category: 'tests',
    severity: 'medium',
    confidence: 'high',
    source_detector: 'test-wiring',
    location: {
      path: first.dir ? `${first.dir}/package.json` : 'package.json',
      start_line: 1,
      end_line: 1,
    },
    evidence: `New or moved tests are NOT wired into CI (name-level check): ${detail}. ${LIMITATION_NOTE}`,
    suggested_fix: 'Align the package test script name with the exact command/turbo task CI dispatches, or wire the new task into the workflow.',
    suggestion: { applicability: 'non_committable_guidance', state: 'withheld', accepted: null },
    duplicate_group: null,
    publish_decision: 'artifact_only',
  };
}

const LIMITATION_NOTE = 'Script body and test adequacy are not evaluated.';

function gh(args) {
  return execFileSync('gh', ['api', ...args], {
    encoding: 'utf8',
    stdio: ['ignore', 'pipe', 'pipe'],
  });
}

function fetchReviews(repo, prNumber) {
  const output = gh([`repos/${repo}/pulls/${prNumber}/reviews`, '--paginate', '--slurp']);
  return JSON.parse(output).flat();
}

function run() {
  const repository = process.env.GITHUB_REPOSITORY;
  const prNumber = process.env.PR_NUMBER;
  const headSha = process.env.HEAD_SHA;
  const ledgerOutput = process.env.LEDGER_OUTPUT || 'headgate-findings-ledger.json';
  const summaryOutput = process.env.SUMMARY_OUTPUT || 'headgate-findings-ledger.md';

  if (!repository || !prNumber || !headSha) {
    throw new Error('GITHUB_REPOSITORY, PR_NUMBER, and HEAD_SHA are required');
  }

  const reviews = filterReviewsForCurrentRun(
    currentHeadHeadGateReviews(fetchReviews(repository, prNumber), headSha),
  );
  const combined = combineReviewLedgers(reviews, { repository, prNumber, headSha });

  const wiringFinding = testWiringFinding();
  if (wiringFinding && !combined.findings.some((f) => f.id === 'WIRING-001')) {
    combined.findings.push(wiringFinding);
  }

  const ledger = normalizeLedger(combined, {
    repository,
    prNumber,
    headSha,
    reviewId: reviews[reviews.length - 1]?.id || null,
    reviewIds: reviews.map((review) => review.id),
  });

  fs.writeFileSync(ledgerOutput, `${JSON.stringify(ledger, null, 2)}\n`);
  fs.writeFileSync(summaryOutput, renderSummaryMarkdown(ledger));
  console.log(`::notice::HeadGate findings ledger: ${ledger.summary.total} finding(s)`);
}

if (require.main === module) {
  run();
}

module.exports = {
  testWiringFinding,
  extractJsonFindingsLedger,
  validateFindingsLedger,
  coerceLegacyFindingsLedger,
  normalizeLedger,
  summarizeLedger,
  renderSummaryMarkdown,
  latestHeadGateReview,
  currentHeadHeadGateReviews,
  isPreflightReview,
  shouldIgnorePreflightReviews,
  filterReviewsForCurrentRun,
  combineReviewLedgers,
  renderSuggestionAcceptance,
};
