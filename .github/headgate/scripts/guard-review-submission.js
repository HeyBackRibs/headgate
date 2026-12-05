#!/usr/bin/env node
'use strict';

const { spawnSync } = require('node:child_process');
const fs = require('node:fs');
const {
  extractJsonFindingsLedger,
  validateFindingsLedger,
} = require('./generate-findings-ledger');
const { parseVerdictLine } = require('./verdict-line');

// Org constitution floor (review-protocol.md Verdict Criteria): HeadGate never APPROVEs R3 or
// unclassified PRs. Missing/malformed tier counts as unclassified — fail closed.
const APPROVE_ALLOWED_TIERS = new Set(['R0', 'R1', 'R2']);

function firstEndpoint(args) {
  for (let i = 1; i < args.length; i += 1) {
    const arg = args[i];
    if (arg === '--method' || arg === '-X' || arg === '--input' || arg === '--jq') {
      i += 1;
      continue;
    }
    if (arg === '--paginate' || arg === '--slurp' || arg === '--silent') {
      continue;
    }
    if (!arg.startsWith('-')) {
      return arg;
    }
  }
  return null;
}

function methodFor(args) {
  const index = args.findIndex((arg) => arg === '--method' || arg === '-X');
  return index >= 0 ? String(args[index + 1] || '').toUpperCase() : 'GET';
}

function isReviewPost(args) {
  if (args[0] !== 'api' || methodFor(args) !== 'POST') {
    return false;
  }
  const endpoint = firstEndpoint(args);
  return /^repos\/[^/]+\/[^/]+\/pulls\/\d+\/reviews$/.test(endpoint || '');
}

function reviewPayload(args, stdin) {
  const inputIndex = args.findIndex((arg) => arg === '--input');
  if (inputIndex >= 0 && args[inputIndex + 1] === '-') {
    return JSON.parse(stdin || '{}');
  }
  throw new Error('HeadGate review submissions must use `gh api ... --input -` with a JSON payload');
}

function validateReviewSubmission(payload, expected, env = process.env) {
  if (!payload || typeof payload !== 'object') {
    throw new Error('review payload must be a JSON object');
  }
  if (payload.commit_id !== expected.headSha) {
    throw new Error(`review commit_id must match HEAD_SHA ${expected.headSha}`);
  }
  if (!payload.body || typeof payload.body !== 'string') {
    throw new Error('review body is required');
  }

  const extracted = extractJsonFindingsLedger(payload.body);
  if (!extracted.ok) {
    throw new Error(extracted.warning);
  }
  const validated = validateFindingsLedger(extracted.value, expected);
  if (!validated.ok) {
    throw new Error(validated.warning);
  }

  // An APPROVE whose ledger carries a critical/high finding is a verdict that contradicts its own
  // evidence. The gate keys off the GitHub review state, so a mis-calibrated APPROVE would
  // authorize a merge the findings say to block. Reject it at the single submission chokepoint.
  if (String(payload.event).toUpperCase() === 'APPROVE') {
    const findings = Array.isArray(extracted.value && extracted.value.findings)
      ? extracted.value.findings
      : [];
    const blocking = findings
      .filter((finding) => ['critical', 'high'].includes(String(finding && finding.severity).toLowerCase()))
      .map((finding) => (finding && finding.id) || '(unnamed)');
    if (blocking.length > 0) {
      throw new Error(
        `APPROVE rejected: findings ledger contains blocking findings (${blocking.join(', ')}); use REQUEST_CHANGES`,
      );
    }
  }

  // The GitHub review state is what the gate consumes; the body verdict is what humans read.
  // They must agree (a prior bug class shipped CHANGES_REQUESTED states whose bodies said
  // "Verdict: COMMENT"). The emitters canonicalize forced events before submitting, so a mismatch
  // here is a real defect, not a tolerated drift. No parseable verdict line rejects too: the
  // protocol requires one in every body.
  const verdict = parseVerdictLine(payload.body);
  if (!verdict) {
    throw new Error(
      'review body has no parseable "## Verdict:" line (required by review-protocol.md)',
    );
  }
  const event = String(payload.event).toUpperCase();
  if (verdict.event !== event) {
    throw new Error(
      `review event ${event} contradicts the body verdict "${verdict.label}" (maps to ${verdict.event}); align them before submitting`,
    );
  }

  // Org constitution floor: APPROVE only on R0/R1/R2. R3, unclassified, and missing/malformed
  // tiers all reject — the prompt rule (never approve R3/unclassified) is now enforced, not
  // advisory. The Rust gate mirror bypasses this wrapper via HEADGATE_REAL_GH and is unaffected.
  if (event === 'APPROVE') {
    const tier = String(env.RISK_TIER || '').trim();
    if (!APPROVE_ALLOWED_TIERS.has(tier)) {
      throw new Error(
        `APPROVE rejected for risk tier "${tier || 'missing'}": only R0/R1/R2 may be approved; use COMMENT (Human Review Required)`,
      );
    }

    // Cross-round registry backstop (slice 2): the prompts forbid collapsing/approving past open
    // prior blockers or on incomplete registry data, but prompts are advisory — this is the
    // deterministic floor. Only applies when build-context exported the snapshot (absent env =
    // non-CI invocation, no check). Fail closed: an unreadable snapshot, a degraded/failed
    // registry, or open current-head critical/high lineage not resolved by THIS body's
    // reconciliation all reject the APPROVE (COMMENT remains available — never an outage).
    const registryBlock = registryBlocksApprove(env, payload.body);
    if (registryBlock) {
      throw new Error(`APPROVE rejected by the finding registry: ${registryBlock}; use COMMENT or resolve the prior findings`);
    }
  }
}

// ID-token containment: non-ID characters (outside [A-Za-z0-9_-]) or string edges must bound the
// match — "GO-0012" never resolves "GO-001". Mirrors the Rust registry matcher.
function containsIdToken(haystack, id) {
  if (!id) {
    return false;
  }
  const isIdChar = (ch) => /[A-Za-z0-9_-]/.test(ch);
  let start = 0;
  let index;
  while ((index = haystack.indexOf(id, start)) !== -1) {
    const leftOk = index === 0 || !isIdChar(haystack[index - 1]);
    const end = index + id.length;
    const rightOk = end === haystack.length || !isIdChar(haystack[end]);
    if (leftOk && rightOk) {
      return true;
    }
    start = index + 1;
  }
  return false;
}

function bodyResolvesIds(body, ids) {
  // Reconciliation entries resolve a registry lineage only by id-token match with a resolving
  // status — the same never-guess rule the registry itself uses.
  const resolved = new Set();
  let rest = String(body || '');
  let index;
  while ((index = rest.indexOf('```json-reconciliation')) !== -1) {
    const after = rest.slice(index + 22);
    const end = after.indexOf('```');
    if (end === -1) {
      break;
    }
    try {
      const parsed = JSON.parse(after.slice(0, end).trim());
      for (const entry of parsed.entries || []) {
        const status = String(entry.status || '').toUpperCase();
        if (status === 'RESOLVED' || status === 'RETRACTED' || status === 'SUPERSEDED') {
          for (const id of ids) {
            if (containsIdToken(String(entry.prior_finding_ref || ''), id)) {
              resolved.add(id);
            }
          }
        }
      }
    } catch {
      // unreadable reconciliation cannot resolve anything
    }
    rest = after.slice(end + 3);
  }
  return resolved;
}

function registryBlocksApprove(env, body) {
  const file = env.HEADGATE_FINDING_REGISTRY;
  if (!file) {
    return null;
  }
  let registry;
  try {
    registry = JSON.parse(fs.readFileSync(file, 'utf8'));
  } catch (error) {
    return `snapshot unreadable (${error.message})`;
  }
  if (registry.status !== 'ok') {
    return `registry status is "${registry.status}" (stance-lock data incomplete)`;
  }
  const openBlockers = (registry.entries || []).filter((entry) =>
    entry.active === true
    && entry.currency === 'current_head'
    && ['critical', 'high'].includes(String(entry.severity).toLowerCase())
    && !['RESOLVED', 'RETRACTED', 'SUPERSEDED'].includes(String(entry.resolution_latest || '').toUpperCase()));
  if (openBlockers.length === 0) {
    return null;
  }
  const ids = openBlockers.flatMap((entry) => entry.ids || []);
  const resolvedNow = bodyResolvesIds(body, ids);
  const remaining = openBlockers.filter((entry) =>
    !(entry.ids || []).some((id) => resolvedNow.has(id)));
  if (remaining.length > 0) {
    const names = remaining.flatMap((entry) => entry.ids || []).join(', ');
    return `open current-head critical/high findings from prior rounds (${names}) are not resolved by this review`;
  }
  return null;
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

function run() {
  const realGh = process.env.HEADGATE_REAL_GH;
  if (!realGh) {
    throw new Error('HEADGATE_REAL_GH is required');
  }

  const args = process.argv.slice(2);
  const readsStdin = args.some((arg, index) => arg === '--input' && args[index + 1] === '-');
  const stdin = readsStdin ? fs.readFileSync(0, 'utf8') : '';

  if (isReviewPost(args)) {
    validateReviewSubmission(reviewPayload(args, stdin), expectedFromEnv());
  }

  const child = spawnSync(realGh, args, {
    input: stdin,
    stdio: [readsStdin ? 'pipe' : 'inherit', 'inherit', 'inherit'],
  });
  if (child.error) {
    throw child.error;
  }
  process.exit(child.status == null ? 1 : child.status);
}

if (require.main === module) {
  try {
    run();
  } catch (error) {
    console.error(`::error::HeadGate review submission rejected: ${error.message}`);
    process.exit(65);
  }
}

module.exports = {
  firstEndpoint,
  methodFor,
  isReviewPost,
  reviewPayload,
  validateReviewSubmission,
};
