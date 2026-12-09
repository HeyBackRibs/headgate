#!/usr/bin/env node
'use strict';

const { execFileSync } = require('node:child_process');

const BOTS = { hg: 'headgate-code-reviewer[bot]', claude: 'claude[bot]', cr: 'coderabbitai[bot]' };
const BUDGET = /HeadGate budget: mode=(\S+) complexity=(\S+) model=(\S+) turns=(\d+) cost=([\d.]+)/;
const gh = (args) => execFileSync('gh', args, { encoding: 'utf8', maxBuffer: 64 * 1024 * 1024 });
const ghJson = (path) => JSON.parse(gh(['api', path]));
const pct = (n) => `${(n * 100).toFixed(1)}%`;

function searchPrs(org, q, sinceDate) {
  const out = [];
  for (let p = 1; p <= 10; p += 1) {
    const d = ghJson(`search/issues?q=${encodeURIComponent(`org:${org} is:pr ${q} updated:>=${sinceDate}`)}&per_page=100&page=${p}`);
    for (const i of d.items || []) out.push({ repo: i.repository_url.split('/').pop(), number: i.number, url: i.html_url });
    if (!d.items || d.items.length < 100) break;
  }
  return out;
}

function reviewsInWindow(org, prs, bot, sinceIso) {
  const out = [];
  for (const pr of prs) {
    for (const r of ghJson(`repos/${org}/${pr.repo}/pulls/${pr.number}/reviews?per_page=100`)) {
      if (r.user?.login === bot && (r.submitted_at || '') >= sinceIso) {
        out.push({ repo: pr.repo, number: pr.number, url: pr.url, state: r.state, sha: r.commit_id, at: r.submitted_at });
      }
    }
  }
  return out;
}

function fleetStats(actions) {
  const states = {};
  const prs = new Set();
  const blocked = new Set();
  const byRepo = {};
  const byRepoBlk = {};
  for (const a of actions) {
    states[a.state] = (states[a.state] || 0) + 1;
    const k = `${a.repo}#${a.number}`;
    prs.add(k);
    (byRepo[a.repo] ||= new Set()).add(k);
    if (a.state === 'CHANGES_REQUESTED') { blocked.add(k); (byRepoBlk[a.repo] ||= new Set()).add(k); }
  }
  const active = Object.entries(byRepo).map(([repo, s]) => ({ repo, prs: s.size })).sort((a, b) => b.prs - a.prs);
  const gated = active.map((e) => ({ repo: e.repo, prs: e.prs, blocked: (byRepoBlk[e.repo] || new Set()).size }))
    .filter((e) => e.prs >= 2 && e.blocked > 0).map((e) => ({ ...e, rate: e.blocked / e.prs })).sort((a, b) => b.rate - a.rate);
  return { actions: actions.length, states, prs: prs.size, blockedPrs: blocked.size, blockRate: prs.size ? blocked.size / prs.size : 0, active, gated };
}

function overlap(hgActions, claudeActions) {
  const worst = (s) => ['CHANGES_REQUESTED', 'COMMENTED', 'APPROVED', 'DISMISSED'].find((k) => s.includes(k)) || null;
  const group = (xs) => xs.reduce((m, a) => {
    const k = `${a.repo}#${a.number}`;
    if (!m.has(k)) m.set(k, { states: [], url: a.url });
    m.get(k).states.push(a.state);
    return m;
  }, new Map());
  const hm = group(hgActions);
  const cm = group(claudeActions);
  const both = [...hm.keys()].filter((k) => cm.has(k));
  const matrix = {};
  const divergent = [];
  for (const k of both) {
    const [s, c] = [worst(hm.get(k).states), worst(cm.get(k).states)];
    matrix[`${s} / ${c}`] = (matrix[`${s} / ${c}`] || 0) + 1;
    if ((s === 'CHANGES_REQUESTED') !== (c === 'CHANGES_REQUESTED')) divergent.push({ key: k, headgate: s, claude: c, url: hm.get(k).url });
  }
  return { both: both.length, matrix, divergent };
}

function renderReport({ sinceDate, headgate: h, claude: c, coderabbitPrs, runs, budget, cross }) {
  const fmt = (obj, sep = ', ', sfx = '') => Object.entries(obj).map(([k, v]) => `${v}${sfx} ${k}`).join(sep) || 'none';
  const lines = [
    `# HeadGate Weekly Report — since ${sinceDate}`, '',
    '## HeadGate fleet',
    `- **${h.prs} PRs reviewed, ${h.actions} review actions**`,
    `- ${h.states.APPROVED || 0} approved, ${h.states.CHANGES_REQUESTED || 0} changes requested, ${h.states.COMMENTED || 0} commented${h.states.DISMISSED ? `, ${h.states.DISMISSED} dismissed` : ''}`,
    `- **${pct(h.blockRate)} block rate** (${h.blockedPrs}/${h.prs} PRs)`,
    `- Most active: ${h.active.slice(0, 5).map((e) => `${e.repo} (${e.prs})`).join(', ') || 'none'}`, '',
    '## Cost & routing',
    `- ${runs.total} workflow runs — ${fmt(runs.conclusions)}`,
    `- Tiers (${budget.covered}/${budget.heads} reviewed heads with budget data): ${fmt(budget.tiers)}`,
    `- Models: ${fmt(budget.models, ', ', '×')}`,
    `- **~$${budget.cost.toFixed(2)} estimated cost**${budget.covered ? ` (~$${(budget.cost / budget.covered).toFixed(2)}/review)` : ''}`, '',
    '## Top gated repos (min 2 PRs)',
    ...(h.gated.length ? h.gated.slice(0, 6).map((e) => `- ${e.repo}: **${pct(e.rate)}** (${e.blocked}/${e.prs})`) : ['- none this week']), '',
    '## claude[bot] fleet (legacy Claude PR Review)',
    `- ${c.prs} PRs, ${c.actions} actions, ${pct(c.blockRate)} block rate`,
    `- Most active: ${c.active.slice(0, 5).map((e) => `${e.repo} (${e.prs})`).join(', ') || 'none'}`, '',
    '## Cross-tool overlap (HeadGate ∩ claude[bot])', `- ${cross.both} PRs reviewed by both`,
  ];
  if (cross.both > 0) {
    lines.push('', '| HeadGate / claude[bot] | PRs |', '| --- | --- |', ...Object.entries(cross.matrix).sort((a, b) => b[1] - a[1]).map(([k, v]) => `| ${k} | ${v} |`));
    if (cross.divergent.length) lines.push('', `**Blocking-verdict divergence (${cross.divergent.length}):**`, ...cross.divergent.slice(0, 15).map((d) => `- [${d.key}](${d.url}) — headgate ${d.headgate}, claude ${d.claude}`));
  }
  return [...lines, '', '## CodeRabbit', `- Formal PR reviews in the window: ${coderabbitPrs} (free-tier walkthroughs are comment-only and excluded)`, '', '---', '_Deterministic report (gh API + budget annotations)._'].join('\n');
}

function run(env = process.env) {
  const org = env.REPORT_ORG || (env.GITHUB_REPOSITORY ? env.GITHUB_REPOSITORY.split('/')[0] : '');
  if (!org) throw new Error('REPORT_ORG (or GITHUB_REPOSITORY) is required');
  const sinceDate = new Date(Date.now() - Number(env.REPORT_DAYS || 7) * 86400_000).toISOString().slice(0, 10);
  const sinceIso = `${sinceDate}T00:00:00Z`;
  const hgActs = reviewsInWindow(org, searchPrs(org, 'reviewed-by:app/headgate-code-reviewer', sinceDate), BOTS.hg, sinceIso);
  const clActs = reviewsInWindow(org, searchPrs(org, 'reviewed-by:app/claude', sinceDate), BOTS.claude, sinceIso);
  const crActs = reviewsInWindow(org, searchPrs(org, 'reviewed-by:app/coderabbitai', sinceDate), BOTS.cr, sinceIso);
  const repos = JSON.parse(gh(['repo', 'list', org, '--limit', '400', '--json', 'name,isArchived'])).filter((r) => !r.isArchived).map((r) => r.name);
  const consumers = [];
  for (const repo of repos) {
    try { const w = (ghJson(`repos/${org}/${repo}/actions/workflows?per_page=100`).workflows || []).find((x) => x.name === 'HeadGate' || x.path.endsWith('/headgate.yml')); if (w) consumers.push({ repo, id: w.id }); } catch {}
  }
  const runs = { total: 0, conclusions: {} };
  for (const { repo, id } of consumers) {
    for (let p = 1; p <= 10; p += 1) {
      const xs = ghJson(`repos/${org}/${repo}/actions/workflows/${id}/runs?per_page=100&page=${p}&created=${encodeURIComponent(`>=${sinceDate}`)}`).workflow_runs || [];
      for (const r of xs) { runs.total += 1; const c = r.conclusion || r.status || 'unknown'; runs.conclusions[c] = (runs.conclusions[c] || 0) + 1; }
      if (xs.length < 100) break;
    }
  }
  const heads = new Map(hgActs.filter((a) => a.sha).map((a) => [`${a.repo}@${a.sha}`, a]));
  const budget = { tiers: {}, models: {}, cost: 0, covered: 0, heads: heads.size };
  for (const a of heads.values()) {
    try {
      const cr = (ghJson(`repos/${org}/${a.repo}/commits/${a.sha}/check-runs?per_page=50`).check_runs || []).find((r) => r.name === 'HeadGate' || r.name.endsWith('/ HeadGate'));
      if (!cr) continue;
      for (const ann of ghJson(`repos/${org}/${a.repo}/check-runs/${cr.id}/annotations?per_page=100`)) {
        const m = BUDGET.exec(ann.message || '');
        if (m) { budget.tiers[m[2]] = (budget.tiers[m[2]] || 0) + 1; budget.models[m[3]] = (budget.models[m[3]] || 0) + 1; budget.cost += Number(m[5]); budget.covered += 1; break; }
      }
    } catch {}
  }
  return renderReport({
    sinceDate, headgate: fleetStats(hgActs), claude: fleetStats(clActs),
    coderabbitPrs: new Set(crActs.map((a) => `${a.repo}#${a.number}`)).size, runs, budget, cross: overlap(hgActs, clActs),
  });
}

if (require.main === module) process.stdout.write(`${run()}\n`);
module.exports = { fleetStats, overlap, renderReport, run };
