#!/usr/bin/env node
'use strict';

const test = require('node:test');
const assert = require('node:assert/strict');
const { fleetStats, overlap, renderReport } = require('./weekly-report');

const action = (repo, number, state) => ({ repo, number, state, url: `https://x/${repo}/${number}`, sha: 'abc', at: '2026-06-11T00:00:00Z' });

test('fleetStats computes distinct PRs, block rate, and gated repos (min 2 PRs)', () => {
  const stats = fleetStats([
    action('a', 1, 'APPROVED'),
    action('a', 1, 'CHANGES_REQUESTED'), // same PR, blocked
    action('a', 2, 'APPROVED'),
    action('b', 3, 'CHANGES_REQUESTED'), // single-PR repo: excluded from gated
    action('a', 4, 'COMMENTED'),
  ]);
  assert.equal(stats.prs, 4);
  assert.equal(stats.actions, 5);
  assert.equal(stats.blockedPrs, 2);
  assert.equal(stats.blockRate, 0.5);
  assert.deepEqual(stats.gated.map((g) => g.repo), ['a']); // b has only 1 PR
  assert.equal(stats.gated[0].blocked, 1);
  assert.equal(stats.gated[0].prs, 3);
});

test('overlap builds the agreement matrix and flags blocking divergence only', () => {
  const headgate = [action('a', 1, 'CHANGES_REQUESTED'), action('a', 2, 'APPROVED'), action('a', 3, 'COMMENTED')];
  const claude = [action('a', 1, 'CHANGES_REQUESTED'), action('a', 2, 'CHANGES_REQUESTED'), action('a', 3, 'APPROVED')];
  const cross = overlap(headgate, claude);
  assert.equal(cross.both, 3);
  assert.equal(cross.matrix['CHANGES_REQUESTED / CHANGES_REQUESTED'], 1);
  // PR2 diverges (A vs CR); PR3 (COMMENTED vs APPROVED) is NOT a blocking divergence
  assert.deepEqual(cross.divergent.map((d) => d.key), ['a#2']);
});

test('renderReport produces the full section set from fixture data', () => {
  const report = renderReport({
    org: 'o',
    sinceDate: '2026-06-04',
    headgate: fleetStats([action('a', 1, 'APPROVED'), action('a', 2, 'CHANGES_REQUESTED')]),
    claude: fleetStats([action('a', 1, 'APPROVED')]),
    coderabbitPrs: 0,
    runs: { total: 10, conclusions: { success: 6, skipped: 4 } },
    budget: { tiers: { standard: 2 }, models: { 'claude-sonnet-4-6': 2 }, cost: 0.44, covered: 2, heads: 2 },
    cross: overlap([action('a', 1, 'APPROVED')], [action('a', 1, 'APPROVED')]),
  });
  for (const section of ['## HeadGate fleet', '## Cost & routing', '## Top gated repos', '## claude[bot] fleet', '## Cross-tool overlap', '## CodeRabbit']) {
    assert.ok(report.includes(section), section);
  }
  assert.match(report, /50\.0% block rate/);
  assert.match(report, /\$0\.44 estimated cost/);
});
