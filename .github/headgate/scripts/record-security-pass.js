#!/usr/bin/env node
'use strict';

const { execFileSync } = require('node:child_process');

const BOT_LOGIN = 'headgate-code-reviewer[bot]';
const MARKER_OPEN = '<!-- headgate-security-pass-registry:v1';
const PREAMBLE = 'HeadGate security-pass dedup registry (machine-managed; do not edit).';
const CAP_ENTRIES = 20;
const MAX_BYTES = 60000;
const HASH_RE = /^[0-9a-f]{64}$/;
// JS has no inline (?s); [\s\S] is the dot-all idiom (same as generate-findings-ledger.js).
const REGISTRY_BLOCK_RE = /<!--\s*headgate-security-pass-registry:v1\s*([\s\S]*?)-->/g;

function gh(args, input) {
  return execFileSync('gh', ['api', ...args], {
    input,
    encoding: 'utf8',
    stdio: input === undefined ? ['ignore', 'pipe', 'pipe'] : ['pipe', 'pipe', 'pipe'],
  });
}

// Every gh api read paginates with --slurp (one array of page-arrays) and
// flattens; --paginate alone concatenates one JSON document per page, which
// JSON.parse rejects on >100-item fetches (generate-findings-ledger.js:639-640).
function fetchPaginated(ghApi, path) {
  return JSON.parse(ghApi([path, '--paginate', '--slurp'])).flat();
}

// A body is a valid v1 registry only when it contains EXACTLY ONE block whose
// payload parses as JSON with version === 1 (REQ-011 selection).
function extractRegistry(body) {
  const matches = [...String(body || '').matchAll(REGISTRY_BLOCK_RE)];
  if (matches.length !== 1) {
    return null;
  }
  let parsed;
  try {
    parsed = JSON.parse(matches[0][1]);
  } catch {
    return null;
  }
  if (!parsed || typeof parsed !== 'object' || parsed.version !== 1) {
    return null;
  }
  return parsed;
}

function isValidRegistryComment(comment) {
  return comment?.user?.login === BOT_LOGIN
    && comment?.user?.type === 'Bot'
    && extractRegistry(comment?.body) !== null;
}

// PATCH target: the OLDEST valid registry comment; the rest are never touched
// (never delete, REQ-033) and duplicates converge because PATCH always lands
// on the oldest.
function oldestValidRegistryComment(comments) {
  return (comments || [])
    .filter(isValidRegistryComment)
    .sort((a, b) => String(a.created_at || '').localeCompare(String(b.created_at || '')))[0] || null;
}

function countBotReviewsAtHead(reviews, headSha) {
  return (reviews || []).filter(
    (review) => review?.user?.login === BOT_LOGIN && review?.commit_id === headSha,
  ).length;
}

function renderBody(prNumber, entries) {
  const payload = JSON.stringify({ version: 1, pr: Number(prNumber), entries });
  return `${PREAMBLE}\n\n${MARKER_OPEN}\n${payload}\n-->`;
}

function upsertRegistry({
  comments, repo, prNumber, headSha, baseSha, runId, hash, ghApi, warn, now, retriesLeft,
}) {
  const target = oldestValidRegistryComment(comments);
  const registry = target ? extractRegistry(target.body) : null;
  const entries = registry && Array.isArray(registry.entries) ? registry.entries.slice() : [];

  if (entries.some((entry) => entry && entry.h === hash)) {
    return { action: 'noop', reason: 'already_recorded' };
  }

  entries.push({
    h: hash,
    head_sha: headSha,
    base_sha: baseSha || '',
    run_id: String(runId ?? ''),
    completed_at: now(),
  });
  while (entries.length > CAP_ENTRIES) {
    entries.shift();
  }
  let body = renderBody(prNumber, entries);
  while (Buffer.byteLength(body, 'utf8') > MAX_BYTES && entries.length > 1) {
    entries.shift();
    body = renderBody(prNumber, entries);
  }
  if (Buffer.byteLength(body, 'utf8') > MAX_BYTES) {
    warn('registry body exceeds the 60000-byte cap even with one entry; not recording');
    return { action: 'noop', reason: 'size_cap' };
  }

  if (target) {
    try {
      ghApi(
        [`repos/${repo}/issues/comments/${target.id}`, '--method', 'PATCH', '--input', '-'],
        JSON.stringify({ body }),
      );
    } catch (error) {
      warn(`registry PATCH failed: ${error.message}`);
      return { action: 'noop', reason: 'write_failed' };
    }
    return { action: 'patch', comment_id: target.id };
  }

  // Shrink the concurrent dual-POST window: re-read immediately before POSTing;
  // if a valid registry now exists, restart the upsert against it (single retry).
  if (retriesLeft > 0) {
    let recheck = null;
    try {
      recheck = fetchPaginated(ghApi, `repos/${repo}/issues/${prNumber}/comments`);
    } catch {
      recheck = null;
    }
    if (recheck && recheck.some(isValidRegistryComment)) {
      return upsertRegistry({
        comments: recheck,
        repo,
        prNumber,
        headSha,
        baseSha,
        runId,
        hash,
        ghApi,
        warn,
        now,
        retriesLeft: retriesLeft - 1,
      });
    }
  }

  try {
    ghApi(
      [`repos/${repo}/issues/${prNumber}/comments`, '--method', 'POST', '--input', '-'],
      JSON.stringify({ body }),
    );
  } catch (error) {
    warn(`registry POST failed: ${error.message}`);
    return { action: 'noop', reason: 'write_failed' };
  }
  return { action: 'post' };
}

function record(env, deps = {}) {
  const ghApi = deps.ghApi || gh;
  const warn = deps.warn || ((message) => console.log(`::warning::HeadGate record-security-pass: ${message}`));
  const now = deps.now || (() => new Date().toISOString());

  const repo = env.GITHUB_REPOSITORY;
  const prNumber = env.PR_NUMBER;
  const headSha = env.HEAD_SHA;
  if (!repo || !prNumber || !headSha) {
    warn('GITHUB_REPOSITORY, PR_NUMBER, and HEAD_SHA are required; not recording');
    return { action: 'noop', reason: 'missing_env' };
  }

  const hash = String(env.SECURITY_DIFF_HASH || '');
  if (!HASH_RE.test(hash)) {
    warn('SECURITY_DIFF_HASH is empty or malformed; not recording');
    return { action: 'noop', reason: 'invalid_hash' };
  }
  const precountRaw = String(env.PRECOUNT ?? '').trim();
  if (!/^\d+$/.test(precountRaw)) {
    warn('PRECOUNT does not parse as an integer; not recording');
    return { action: 'noop', reason: 'invalid_precount' };
  }
  const pre = Number(precountRaw);

  // Completion oracle (REQ-031): record only when a NEW bot review exists at
  // this head — post-count must strictly exceed the pre-pass count.
  let reviews;
  try {
    reviews = fetchPaginated(ghApi, `repos/${repo}/pulls/${prNumber}/reviews`);
  } catch (error) {
    warn(`post-count query failed: ${error.message}; not recording`);
    return { action: 'noop', reason: 'postcount_failed' };
  }
  const post = countBotReviewsAtHead(reviews, headSha);
  if (post <= pre) {
    warn('no new security review submitted; not recording');
    return { action: 'noop', reason: 'no_new_review' };
  }

  let comments;
  try {
    comments = fetchPaginated(ghApi, `repos/${repo}/issues/${prNumber}/comments`);
  } catch (error) {
    warn(`comments fetch failed: ${error.message}; not recording`);
    return { action: 'noop', reason: 'comments_fetch_failed' };
  }

  return upsertRegistry({
    comments,
    repo,
    prNumber,
    headSha,
    baseSha: env.BASE_SHA || '',
    runId: env.RUN_ID,
    hash,
    ghApi,
    warn,
    now,
    retriesLeft: 1,
  });
}

function run() {
  try {
    const result = record(process.env);
    if (result.action !== 'noop') {
      const hash = String(process.env.SECURITY_DIFF_HASH || '');
      console.log(`::notice::HeadGate record-security-pass: ${result.action} recorded hash ${hash.slice(0, 12)}`);
    }
  } catch (error) {
    console.log(`::warning::HeadGate record-security-pass failed: ${error.message}`);
  }
  process.exit(0);
}

if (require.main === module) {
  run();
}

module.exports = {
  BOT_LOGIN,
  MARKER_OPEN,
  PREAMBLE,
  CAP_ENTRIES,
  MAX_BYTES,
  extractRegistry,
  isValidRegistryComment,
  oldestValidRegistryComment,
  countBotReviewsAtHead,
  renderBody,
  upsertRegistry,
  record,
};
