#!/usr/bin/env node
'use strict';

const fs = require('node:fs');
const path = require('node:path');
const { execFileSync } = require('node:child_process');
const { buildPrompt, callProvider, parseFastReviewMarkdown, resolveApiKey } = require('../.github/headgate/scripts/run-fast-review');

const REPO_ROOT = path.resolve(__dirname, '..');
const MANIFEST_PATH = path.join(REPO_ROOT, 'tools', 'headgatectl', 'Cargo.toml');
const RELEASE_BIN = path.join(REPO_ROOT, 'tools', 'headgatectl', 'target', 'release', 'headgatectl');

function parseArgs(argv) {
  const opts = { sample: false, staged: false, dryRun: false, json: false, help: false, diffRange: '', files: [], provider: '', model: '', riskTier: '' };
  for (let i = 0; i < argv.length; i += 1) {
    const a = argv[i];
    if (a === '--sample') opts.sample = true;
    else if (a === '--staged') opts.staged = true;
    else if (a === '--dry-run') opts.dryRun = true;
    else if (a === '--json') opts.json = true;
    else if (a === '-h' || a === '--help') opts.help = true;
    else if (a === '--diff-range') opts.diffRange = argv[++i] || '';
    else if (a === '--files') opts.files = String(argv[++i] || '').split(',').map((s) => s.trim()).filter(Boolean);
    else if (a === '--provider') opts.provider = argv[++i] || '';
    else if (a === '--model') opts.model = argv[++i] || '';
    else if (a === '--risk-tier') opts.riskTier = argv[++i] || '';
    else throw new Error(`Unknown option: ${a} (run with --help for usage)`);
  }
  return opts;
}

function runCtl(args, cwd = REPO_ROOT) {
  const bin = process.env.HEADGATECTL_BIN || (fs.existsSync(RELEASE_BIN) ? RELEASE_BIN : null);
  return execFileSync(bin || 'cargo', bin ? args : ['run', '--quiet', '--manifest-path', MANIFEST_PATH, '--', ...args], { cwd, encoding: 'utf8', maxBuffer: 32 * 1024 * 1024 });
}

function hasKey(p, env) {
  return p === 'xai' ? Boolean(env.XAI_API_KEY || env.HEADGATE_XAI_API_KEY)
    : p === 'openai-compatible' ? Boolean(env.OPENAI_API_KEY || env.HEADGATE_OPENAI_API_KEY || env.HEADGATE_API_KEY)
    : Boolean(env.ANTHROPIC_API_KEY || env.HEADGATE_ANTHROPIC_API_KEY);
}

async function runLocalReview(options = {}) {
  const env = options.env || process.env;
  const cwd = options.cwd || REPO_ROOT;
  const ctlArgs = ['review', '--dry-run', '--json'];
  if (options.sample) ctlArgs.push('--sample');
  if (options.provider) ctlArgs.push('--provider', options.provider);
  if (options.model) ctlArgs.push('--model', options.model);
  if (options.riskTier) ctlArgs.push('--risk-tier', options.riskTier);
  let gitDiff = '';
  let files = options.files ? [...options.files] : [];
  if (!options.sample && files.length === 0) {
    const base = options.staged ? ['diff', '--cached'] : options.diffRange ? ['diff', options.diffRange] : ['diff', 'HEAD'];
    files = execFileSync('git', [...base, '--name-only'], { cwd, encoding: 'utf8' }).split('\n').map((s) => s.trim()).filter(Boolean);
    gitDiff = files.length ? execFileSync('git', base, { cwd, encoding: 'utf8', maxBuffer: 32 * 1024 * 1024 }) : '';
    if (files.length === 0) {
      const plan = JSON.parse(runCtl(['budget-plan', '--provider', options.provider || 'xai', '--mode', 'gate', '--risk-tier', options.riskTier || 'R1', '--review-files', '0', '--diff-lines', '0'], cwd));
      return { mode: 'skipped', provider: options.provider || 'xai', model: 'none', riskTier: options.riskTier || 'R1', files: [], preflight: { status: 'no_files', findings: [] }, budgetPlan: plan, reason: 'No changed files found to review.' };
    }
  }
  for (const f of files) ctlArgs.push('--file', f);
  const dry = JSON.parse(runCtl(ctlArgs, cwd));
  const diffText = gitDiff || dry.diff || '';
  const expected = { repository: options.repository || 'local/preview', prNumber: Number(options.prNumber || 1), headSha: options.headSha || 'local-head' };
  const context = `### Changed Files\n${dry.files.map((f) => `- ${f}`).join('\n')}\n\n### Budget Plan\n- Provider: ${dry.provider} (${dry.model})\n- Route: ${dry.budgetPlan.review_route} (${dry.budgetPlan.complexity})\n\n### Deterministic Preflight Findings\n${(dry.preflight.findings || []).map((f) => `- [${f.rule_id}] (${f.severity}) ${f.path}:${f.line} — ${f.message}`).join('\n') || '- None'}\n\n### Diff\n\`\`\`diff\n${diffText}\n\`\`\``;
  const prompt = buildPrompt({ expected, context, riskTier: dry.riskTier });
  const offline = Boolean(options.dryRun) || (Boolean(options.sample) && !options.apiKey && !hasKey(dry.provider, env) && !options.fetchImpl);
  if (offline) return { mode: 'dry-run', provider: dry.provider, model: dry.model, riskTier: dry.riskTier, files: dry.files, preflight: dry.preflight, budgetPlan: dry.budgetPlan, promptPreview: prompt.slice(0, 1200) };
  const apiKey = resolveApiKey(dry.provider, options, env);
  const raw = await callProvider({ provider: dry.provider, apiKey, model: dry.model, prompt, fetchImpl: options.fetchImpl || fetch, sleep: options.sleep, baseUrl: options.baseUrl, store: options.store, env });
  const parsed = parseFastReviewMarkdown(raw, expected, dry.riskTier);
  return { mode: 'live', provider: dry.provider, model: dry.model, riskTier: dry.riskTier, files: dry.files, preflight: dry.preflight, budgetPlan: dry.budgetPlan, review: { event: parsed.event, ledger: parsed.ledger, markdown: parsed.body } };
}

function formatHumanReport(r) {
  const lines = [`HeadGate Local Review (${r.mode.toUpperCase()})`, `Provider: ${r.provider} | Model: ${r.model} | Risk Tier: ${r.riskTier}`, `Route: ${r.budgetPlan.review_route} (${r.budgetPlan.complexity}) | Est. Cost: $${r.budgetPlan.estimated_cost_usd}`, '', `Deterministic Preflight (${(r.preflight.findings || []).length} finding(s)):`];
  for (const f of r.preflight.findings || []) lines.push(`  - [${f.rule_id}] ${f.severity.toUpperCase()} ${f.path}:${f.line} — ${f.message}`);
  if (r.mode === 'dry-run') lines.push('', 'Model Review: skipped (dry-run / offline preview).');
  else if (r.mode === 'skipped') lines.push('', r.reason);
  else lines.push('', `Model Verdict: ${r.review.event} | Ledger Findings: ${r.review.ledger.findings.length}`, JSON.stringify(r.review.ledger, null, 2));
  return lines.join('\n');
}

async function main() {
  const opts = parseArgs(process.argv.slice(2));
  if (opts.help) return process.stdout.write('Usage: node scripts/headgate-local-review.js [--sample|--staged|--diff-range A..B|--files p1,p2] [--provider P] [--model M] [--risk-tier R] [--dry-run] [--json]\n');
  const res = await runLocalReview(opts);
  process.stdout.write(opts.json ? `${JSON.stringify(res, null, 2)}\n` : `${formatHumanReport(res)}\n`);
}

if (require.main === module) main().catch((e) => { console.error(`Error: ${e.message}`); process.exit(1); });
module.exports = { parseArgs, runLocalReview, formatHumanReport };
