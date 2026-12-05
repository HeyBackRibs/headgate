#!/usr/bin/env node
'use strict';

const { spawnSync } = require('node:child_process');

// Captures the current gh auth identity, scopes, and the GitHub API rate-limit
// snapshot. Used after any gh api failure so a future 403 / 401 / 429 isn't
// just an opaque "Resource not accessible by integration" line in the log --
// the next maintainer sees which token was used (App vs PAT vs GITHUB_TOKEN)
// and whether secondary rate-limits are in play.
//
// All output is emitted as ::warning:: annotations so it surfaces in the
// GitHub Actions UI without failing the step.
function dumpGhDiagnostics(label = 'gh diagnostics') {
  const lines = [`::group::${label}`];

  const authStatus = spawnSync('gh', ['auth', 'status', '--show-token=false'], {
    encoding: 'utf8',
    stdio: ['ignore', 'pipe', 'pipe'],
  });
  lines.push('--- gh auth status ---');
  // gh auth status writes to stderr by design.
  lines.push((authStatus.stderr || authStatus.stdout || '').trim() || '(no output)');

  const rateLimit = spawnSync('gh', ['api', '/rate_limit'], {
    encoding: 'utf8',
    stdio: ['ignore', 'pipe', 'pipe'],
  });
  lines.push('--- gh api /rate_limit ---');
  if (rateLimit.status === 0) {
    try {
      const parsed = JSON.parse(rateLimit.stdout);
      lines.push(JSON.stringify(parsed.resources || parsed, null, 2));
    } catch {
      lines.push(rateLimit.stdout.trim() || '(unparseable JSON)');
    }
  } else {
    lines.push(`gh api /rate_limit failed with status ${rateLimit.status}`);
    lines.push((rateLimit.stderr || '').trim() || '(no stderr)');
  }

  lines.push('::endgroup::');
  // ::warning:: annotations stop at the first newline, so emit one notice
  // pointing at the group above plus the group itself.
  console.error(`::warning::${label}: see grouped log below for gh auth + rate-limit snapshot`);
  for (const line of lines) {
    console.error(line);
  }
}

// Wraps a gh api spawn result with breadcrumb logging on non-zero exit.
// Returns the (presumed-success) child unchanged, throws with the original
// stderr message on failure after dumping diagnostics.
function ghApiWithDiagnostics(args, label) {
  const child = spawnSync('gh', args, {
    encoding: 'utf8',
    stdio: ['ignore', 'pipe', 'pipe'],
  });
  if (child.error) {
    dumpGhDiagnostics(label || `gh api ${args.join(' ')}`);
    throw child.error;
  }
  if (child.status !== 0) {
    dumpGhDiagnostics(label || `gh api ${args.join(' ')}`);
    throw new Error(
      `gh api exited with status ${child.status}: ${(child.stderr || '').trim()}`.trim()
    );
  }
  return child;
}

module.exports = {
  dumpGhDiagnostics,
  ghApiWithDiagnostics,
};
