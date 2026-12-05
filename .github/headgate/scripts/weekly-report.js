#!/usr/bin/env node
'use strict';

// Weekly HeadGate usage + cross-tool comparison report.
//
// Deterministic only (gh API + parsing — no model calls): review actions/verdicts/block rate and
// top gated repos for the HeadGate fleet, workflow-run outcomes, per-review complexity/model/cost
// from the `HeadGate budget:` check-run annotations, the claude[bot] fleet's equivalents, and a
// verdict-agreement overlap table linking every divergent PR. Posted as a GitHub issue by the
// weekly-report workflow (optional Slack mirror there). The deep qualitative comparison
// (who-was-better, miss classes) needs model judgment and intentionally stays out of CI.

const { execFileSync } = require('node:child_process');

const HEADGATE_BOT = 'headgate-code-reviewer[bot]';
const CLAUDE_BOT = 'claude[bot]';
const CODERABBIT_BOT = 'coderabbitai[bot]';
const BUDGET = /HeadGate budget: mode=(\S+) complexity=(\S+) model=(\S+) turns=(\d+) cost=([\d.]+)/;

function gh(args) {
  return execFileSync('gh', args, { encoding: 'utf8', maxBuffer: 64 * 1024 * 1024 });
}

function ghJson(path) {
  return JSON.parse(gh(['api', path]));
}

function searchPrs(org, qualifier, sinceDate) {
  // Search caps at 1000 results; a 7-day org window sits far below that.
  const prs = [];
  for (let page = 1; page <= 10; page += 1) {
    const q = encodeURIComponent(`org:${org} is:pr ${qualifier} updated:>=${sinceDate}`);
    const data = ghJson(`search/issues?q=${q}&per_page=100&page=${page}`);
    for (const item of data.items || []) {
      prs.push({ repo: item.repository_url.split('/').pop(), number: item.number, url: item.html_url });
    }
    if (!data.items || data.items.length < 100) break;
  }
  return prs;
}

function reviewsInWindow(org, prs, botLogin, sinceIso) {
  const actions = [];
  for (const pr of prs) {
    const reviews = ghJson(`repos/${org}/${pr.repo}/pulls/${pr.number}/reviews?per_page=100`);
    for (const review of reviews) {
      if (review.user?.login !== botLogin) continue;
      if ((review.submitted_at || '') < sinceIso) continue;
      actions.push({
        repo: pr.repo, number: pr.number, url: pr.url,
        state: review.state, sha: review.commit_id, at: review.submitted_at,
      });
    }
  }
  return actions;
}

function fleetStats(actions) {
  const states = {};
  const prSet = new Set();
  const blockedPrs = new Set();
  const perRepoPrs = {};
  const perRepoBlocked = {};
  for (const action of actions) {
    states[action.state] = (states[action.state] || 0) + 1;
    const key = `${action.repo}#${action.number}`;
    prSet.add(key);
    (perRepoPrs[action.repo] = perRepoPrs[action.repo] || new Set()).add(key);
    if (action.state === 'CHANGES_REQUESTED') {
      blockedPrs.add(key);
      (perRepoBlocked[action.repo] = perRepoBlocked[action.repo] || new Set()).add(key);
    }
  }
  const gated = Object.entries(perRepoPrs)
    .map(([repo, set]) => ({
      repo,
      prs: set.size,
      blocked: (perRepoBlocked[repo] || new Set()).size,
    }))
    .filter((entry) => entry.prs >= 2 && entry.blocked > 0)
    .map((entry) => ({ ...entry, rate: entry.blocked / entry.prs }))
    .sort((a, b) => b.rate - a.rate);
  const active = Object.entries(perRepoPrs)
    .map(([repo, set]) => ({ repo, prs: set.size }))
    .sort((a, b) => b.prs - a.prs);
  return {
    actions: actions.length,
    states,
    prs: prSet.size,
    blockedPrs: blockedPrs.size,
    blockRate: prSet.size ? blockedPrs.size / prSet.size : 0,
    active,
    gated,
  };
}

function headgateConsumers(org) {
  // Active repos with a HeadGate caller workflow.
  const repos = JSON.parse(gh(['repo', 'list', org, '--limit', '400', '--json', 'name,isArchived']))
    .filter((repo) => !repo.isArchived)
    .map((repo) => repo.name);
  const consumers = [];
  for (const repo of repos) {
    let workflows;
    try {
      workflows = ghJson(`repos/${org}/${repo}/actions/workflows?per_page=100`).workflows || [];
    } catch {
      continue;
    }
    const headgate = workflows.find((w) => w.name === 'HeadGate' || w.path.endsWith('/headgate.yml'));
    if (headgate) consumers.push({ repo, workflowId: headgate.id });
  }
  return consumers;
}

function runStats(org, consumers, sinceDate) {
  const conclusions = {};
  let total = 0;
  for (const { repo, workflowId } of consumers) {
    for (let page = 1; page <= 10; page += 1) {
      const data = ghJson(
        `repos/${org}/${repo}/actions/workflows/${workflowId}/runs?per_page=100&page=${page}&created=${encodeURIComponent(`>=${sinceDate}`)}`,
      );
      const runs = data.workflow_runs || [];
      for (const run of runs) {
        total += 1;
        const conclusion = run.conclusion || run.status || 'unknown';
        conclusions[conclusion] = (conclusions[conclusion] || 0) + 1;
      }
      if (runs.length < 100) break;
    }
  }
  return { total, conclusions };
}

function budgetForHeads(org, actions) {
  // One budget annotation per executed review head (the `HeadGate budget:` notice).
  const heads = new Map();
  for (const action of actions) {
    if (action.sha) heads.set(`${action.repo}@${action.sha}`, action);
  }
  const tiers = {};
  const models = {};
  let cost = 0;
  let covered = 0;
  for (const [, action] of heads) {
    let checkRuns;
    try {
      checkRuns = ghJson(`repos/${org}/${action.repo}/commits/${action.sha}/check-runs?per_page=50`).check_runs || [];
    } catch {
      continue;
    }
    const headgateRun = checkRuns.find((run) => run.name === 'HeadGate' || run.name.endsWith('/ HeadGate'));
    if (!headgateRun) continue;
    let annotations;
    try {
      annotations = ghJson(`repos/${org}/${action.repo}/check-runs/${headgateRun.id}/annotations?per_page=100`);
    } catch {
      continue;
    }
    for (const annotation of annotations) {
      const match = BUDGET.exec(annotation.message || '');
      if (match) {
        tiers[match[2]] = (tiers[match[2]] || 0) + 1;
        models[match[3]] = (models[match[3]] || 0) + 1;
        cost += Number(match[5]);
        covered += 1;
        break;
      }
    }
  }
  return { tiers, models, cost, covered, heads: heads.size };
}

function overlap(headgateActions, claudeActions) {
  const worst = (states) => {
    for (const state of ['CHANGES_REQUESTED', 'COMMENTED', 'APPROVED', 'DISMISSED']) {
      if (states.includes(state)) return state;
    }
    return null;
  };
  const byPr = (actions) => {
    const map = new Map();
    for (const action of actions) {
      const key = `${action.repo}#${action.number}`;
      if (!map.has(key)) map.set(key, { states: [], url: action.url });
      map.get(key).states.push(action.state);
    }
    return map;
  };
  const headgatePrs = byPr(headgateActions);
  const claudePrs = byPr(claudeActions);
  const both = [...headgatePrs.keys()].filter((key) => claudePrs.has(key));
  const matrix = {};
  const divergent = [];
  for (const key of both) {
    const s = worst(headgatePrs.get(key).states);
    const c = worst(claudePrs.get(key).states);
    const cell = `${s} / ${c}`;
    matrix[cell] = (matrix[cell] || 0) + 1;
    if ((s === 'CHANGES_REQUESTED') !== (c === 'CHANGES_REQUESTED')) {
      divergent.push({ key, headgate: s, claude: c, url: headgatePrs.get(key).url });
    }
  }
  return { both: both.length, matrix, divergent };
}

function pct(n) {
  return `${(n * 100).toFixed(1)}%`;
}

function renderReport({ org, sinceDate, headgate, claude, coderabbitPrs, runs, budget, cross }) {
  const lines = [];
  lines.push(`# HeadGate Weekly Report — since ${sinceDate}`);
  lines.push('');
  lines.push('## HeadGate fleet');
  lines.push(`- **${headgate.prs} PRs reviewed, ${headgate.actions} review actions**`);
  lines.push(`- ${headgate.states.APPROVED || 0} approved, ${headgate.states.CHANGES_REQUESTED || 0} changes requested, ${headgate.states.COMMENTED || 0} commented${headgate.states.DISMISSED ? `, ${headgate.states.DISMISSED} dismissed` : ''}`);
  lines.push(`- **${pct(headgate.blockRate)} block rate** (${headgate.blockedPrs}/${headgate.prs} PRs)`);
  lines.push(`- Most active: ${headgate.active.slice(0, 5).map((entry) => `${entry.repo} (${entry.prs})`).join(', ') || 'none'}`);
  lines.push('');
  lines.push('## Cost & routing');
  lines.push(`- ${runs.total} workflow runs — ${Object.entries(runs.conclusions).map(([k, v]) => `${v} ${k}`).join(', ')}`);
  const tierText = Object.entries(budget.tiers).map(([k, v]) => `${v} ${k}`).join(', ') || 'none';
  lines.push(`- Tiers (${budget.covered}/${budget.heads} reviewed heads with budget data): ${tierText}`);
  lines.push(`- Models: ${Object.entries(budget.models).map(([k, v]) => `${v}× ${k}`).join(', ') || 'none'}`);
  lines.push(`- **~$${budget.cost.toFixed(2)} estimated cost**${budget.covered ? ` (~$${(budget.cost / budget.covered).toFixed(2)}/review)` : ''}`);
  lines.push('');
  lines.push('## Top gated repos (min 2 PRs)');
  for (const entry of headgate.gated.slice(0, 6)) {
    lines.push(`- ${entry.repo}: **${pct(entry.rate)}** (${entry.blocked}/${entry.prs})`);
  }
  if (headgate.gated.length === 0) lines.push('- none this week');
  lines.push('');
  lines.push('## claude[bot] fleet (legacy Claude PR Review)');
  lines.push(`- ${claude.prs} PRs, ${claude.actions} actions, ${pct(claude.blockRate)} block rate`);
  lines.push(`- Most active: ${claude.active.slice(0, 5).map((entry) => `${entry.repo} (${entry.prs})`).join(', ') || 'none'}`);
  lines.push('');
  lines.push('## Cross-tool overlap (HeadGate ∩ claude[bot])');
  lines.push(`- ${cross.both} PRs reviewed by both`);
  if (cross.both > 0) {
    lines.push('');
    lines.push('| HeadGate / claude[bot] | PRs |');
    lines.push('| --- | --- |');
    for (const [cell, count] of Object.entries(cross.matrix).sort((a, b) => b[1] - a[1])) {
      lines.push(`| ${cell} | ${count} |`);
    }
    if (cross.divergent.length > 0) {
      lines.push('');
      lines.push(`**Blocking-verdict divergence (${cross.divergent.length}):**`);
      for (const item of cross.divergent.slice(0, 15)) {
        lines.push(`- [${item.key}](${item.url}) — headgate ${item.headgate}, claude ${item.claude}`);
      }
    }
  }
  lines.push('');
  lines.push(`## CodeRabbit`);
  lines.push(`- Formal PR reviews in the window: ${coderabbitPrs} (free-tier walkthroughs are comment-only and excluded)`);
  lines.push('');
  lines.push('---');
  lines.push('_Deterministic report (gh API + budget annotations). The deep qualitative comparison (who-was-better, miss classes) requires model judgment and runs separately/monthly._');
  return lines.join('\n');
}

function run(env = process.env) {
  const org = env.REPORT_ORG || (env.GITHUB_REPOSITORY ? env.GITHUB_REPOSITORY.split('/')[0] : '');
  if (!org) {
    throw new Error('REPORT_ORG (or GITHUB_REPOSITORY) is required');
  }
  const days = Number(env.REPORT_DAYS || 7);
  const since = new Date(Date.now() - days * 24 * 3600 * 1000);
  const sinceDate = since.toISOString().slice(0, 10);
  const sinceIso = `${sinceDate}T00:00:00Z`;

  const headgatePrs = searchPrs(org, 'reviewed-by:app/headgate-code-reviewer', sinceDate);
  const headgateActions = reviewsInWindow(org, headgatePrs, HEADGATE_BOT, sinceIso);
  const claudePrs = searchPrs(org, 'reviewed-by:app/claude', sinceDate);
  const claudeActions = reviewsInWindow(org, claudePrs, CLAUDE_BOT, sinceIso);
  const coderabbitPrs = searchPrs(org, 'reviewed-by:app/coderabbitai', sinceDate);
  const coderabbitActions = reviewsInWindow(org, coderabbitPrs, CODERABBIT_BOT, sinceIso);

  const consumers = headgateConsumers(org);
  const runs = runStats(org, consumers, sinceDate);
  const budget = budgetForHeads(org, headgateActions);
  const report = renderReport({
    org,
    sinceDate,
    headgate: fleetStats(headgateActions),
    claude: fleetStats(claudeActions),
    coderabbitPrs: new Set(coderabbitActions.map((a) => `${a.repo}#${a.number}`)).size,
    runs,
    budget,
    cross: overlap(headgateActions, claudeActions),
  });
  return report;
}

if (require.main === module) {
  process.stdout.write(`${run()}\n`);
}

module.exports = { fleetStats, overlap, renderReport, run };
