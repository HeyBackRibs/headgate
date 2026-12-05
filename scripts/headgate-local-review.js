#!/usr/bin/env node
'use strict';

const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const { execFileSync } = require('node:child_process');

const {
  DEFAULT_MODELS,
  buildPrompt,
  callProvider,
  parseFastReviewMarkdown,
  resolveApiKey,
  resolveProvider,
} = require('../.github/headgate/scripts/run-fast-review');

const REPO_ROOT = path.resolve(__dirname, '..');
const MANIFEST_PATH = path.join(REPO_ROOT, 'tools', 'headgatectl', 'Cargo.toml');
const SEC_PATH_RE = /(auth\/|payment\/|billing\/|payout\/|transfer\/|transaction\/|security\/|middleware\/auth|crypto\/|secret)|((^|\/)(token|jwt|oauth|oidc|saml|permission|rbac|acl|session|credential|password|passwd|login|signin|apikey|api_key|api-key|private_key|private-key|signing|hmac|x509|tls|mtls|cert|certificate|auth|authz|key|keyring|keystore|kms|vault)s?([._/-]|$))/i;

const SAMPLE_FILES = {
  'internal/payment/client.go': `package payment

import (
\t"database/sql"
\t"fmt"
\t"net/http"
)

const gatewayEndpoint = "http://payments.internal/v1/capture"

func NewGatewayClient() *http.Client {
\treturn &http.Client{}
}

func FindInvoice(db *sql.DB, invoiceID string) (*sql.Rows, error) {
\tquery := fmt.Sprintf("SELECT id, amount_cents FROM invoices WHERE id = '%s'", invoiceID)
\treturn db.Query(query)
}
`,
  'web/CheckoutBadge.tsx': `import React from 'react';

export function CheckoutBadge({ labelHtml }: { labelHtml: string }) {
  return <span dangerouslySetInnerHTML={{ __html: labelHtml }} />;
}
`,
};

const SAMPLE_DIFF = `diff --git a/internal/payment/client.go b/internal/payment/client.go
new file mode 100644
index 0000000..1111111
--- /dev/null
+++ b/internal/payment/client.go
@@ -0,0 +1,18 @@
+package payment
+
+import (
+\t"database/sql"
+\t"fmt"
+\t"net/http"
+)
+
+const gatewayEndpoint = "http://payments.internal/v1/capture"
+
+func NewGatewayClient() *http.Client {
+\treturn &http.Client{}
+}
+
+func FindInvoice(db *sql.DB, invoiceID string) (*sql.Rows, error) {
+\tquery := fmt.Sprintf("SELECT id, amount_cents FROM invoices WHERE id = '%s'", invoiceID)
+\treturn db.Query(query)
+}
diff --git a/web/CheckoutBadge.tsx b/web/CheckoutBadge.tsx
new file mode 100644
index 0000000..2222222
--- /dev/null
+++ b/web/CheckoutBadge.tsx
@@ -0,0 +1,5 @@
+import React from 'react';
+
+export function CheckoutBadge({ labelHtml }: { labelHtml: string }) {
+  return <span dangerouslySetInnerHTML={{ __html: labelHtml }} />;
+}
`;

function parseArgs(argv) {
  const opts = {
    sample: false,
    staged: false,
    dryRun: false,
    json: false,
    help: false,
    diffRange: '',
    files: [],
    provider: '',
    model: '',
    riskTier: '',
  };

  for (let i = 0; i < argv.length; i += 1) {
    const arg = argv[i];
    switch (arg) {
      case '--sample':
        opts.sample = true;
        break;
      case '--staged':
        opts.staged = true;
        break;
      case '--dry-run':
        opts.dryRun = true;
        break;
      case '--json':
        opts.json = true;
        break;
      case '-h':
      case '--help':
        opts.help = true;
        break;
      case '--diff-range':
        opts.diffRange = argv[++i] || '';
        break;
      case '--files':
        opts.files = String(argv[++i] || '')
          .split(',')
          .map((s) => s.trim())
          .filter(Boolean);
        break;
      case '--provider':
        opts.provider = argv[++i] || '';
        break;
      case '--model':
        opts.model = argv[++i] || '';
        break;
      case '--risk-tier':
        opts.riskTier = argv[++i] || '';
        break;
      default:
        throw new Error(`Unknown option: ${arg} (run with --help for usage)`);
    }
  }
  return opts;
}

function usage() {
  return `HeadGate Local Review CLI (multi-provider: xAI Grok, Anthropic, OpenAI-compatible)

Usage:
  node scripts/headgate-local-review.js [options]

Options:
  --sample                  Run against a built-in Go + TypeScript fixture (works offline)
  --diff-range <A..B>       Review git diff between two refs (e.g. main..HEAD)
  --staged                  Review staged git changes (git diff --cached)
  --files <p1,p2,...>       Review explicit file paths in the workspace
  --provider <name>         Provider: xai (Grok), anthropic, or openai-compatible
  --model <id>              Override model ID (e.g. grok-4.7, grok-4.3, claude-sonnet-4-6)
  --risk-tier <R0..R3>      Override inferred risk tier
  --dry-run                 Run Rust preflight + budget-plan only (no LLM API call)
  --json                    Print structured JSON output
  -h, --help                Show this help

Examples:
  node scripts/headgate-local-review.js --sample --dry-run
  XAI_API_KEY=... node scripts/headgate-local-review.js --sample --provider xai
  XAI_API_KEY=... node scripts/headgate-local-review.js --staged --provider xai --model grok-4.7
`;
}

function runHeadgatectl(args, cwd = REPO_ROOT) {
  const explicitBin = process.env.HEADGATECTL_BIN;
  const cmd = explicitBin || 'cargo';
  const fullArgs = explicitBin
    ? args
    : ['run', '--quiet', '--manifest-path', MANIFEST_PATH, '--', ...args];
  return execFileSync(cmd, fullArgs, {
    cwd,
    encoding: 'utf8',
    maxBuffer: 32 * 1024 * 1024,
  });
}

function gitText(args, cwd = REPO_ROOT) {
  return execFileSync('git', args, {
    cwd,
    encoding: 'utf8',
    maxBuffer: 32 * 1024 * 1024,
  });
}

function hasAnyProviderKey(provider, env) {
  if (provider === 'xai') return Boolean(env.XAI_API_KEY || env.HEADGATE_XAI_API_KEY);
  if (provider === 'openai-compatible') {
    return Boolean(env.OPENAI_API_KEY || env.HEADGATE_OPENAI_API_KEY || env.HEADGATE_API_KEY);
  }
  return Boolean(env.ANTHROPIC_API_KEY || env.HEADGATE_ANTHROPIC_API_KEY);
}

function resolveLocalProvider(options, env) {
  if (options.provider || env.HEADGATE_PROVIDER || options.model || env.HEADGATE_MODEL) {
    return resolveProvider(options, env);
  }
  if (env.XAI_API_KEY || env.HEADGATE_XAI_API_KEY) return 'xai';
  if (env.ANTHROPIC_API_KEY || env.HEADGATE_ANTHROPIC_API_KEY) return 'anthropic';
  if (env.OPENAI_API_KEY || env.HEADGATE_OPENAI_API_KEY || env.HEADGATE_API_KEY) return 'openai-compatible';
  return 'xai';
}

function inferRiskTier(files, diffLines, securityFiles, override) {
  if (override) {
    return override.toUpperCase();
  }
  const hasGovernance = files.some((f) => (
    f.startsWith('.github/')
    || f === '.headgate.yml'
    || f === 'CODEOWNERS'
    || f === 'docs/CODEOWNERS'
    || f === 'go.mod'
  ));
  if (hasGovernance || securityFiles > 0) return 'R3';
  const docsOnly = files.length > 0 && files.every((f) => /\.(md|txt|rst)$/i.test(f) || f.startsWith('docs/'));
  if (docsOnly) return 'R0';
  if (diffLines > 400 || files.length > 8) return 'R2';
  return 'R1';
}

function collectDiffInput(options, cwd) {
  if (options.sample) {
    const tmpDir = fs.mkdtempSync(path.join(os.tmpdir(), 'headgate-sample-'));
    const paths = [];
    for (const [relPath, content] of Object.entries(SAMPLE_FILES)) {
      const fullPath = path.join(tmpDir, relPath);
      fs.mkdirSync(path.dirname(fullPath), { recursive: true });
      fs.writeFileSync(fullPath, content, 'utf8');
      paths.push({ relPath, fullPath });
    }
    return {
      files: paths.map((p) => p.relPath),
      preflightPaths: paths.map((p) => p.fullPath),
      diffText: SAMPLE_DIFF,
      cleanup: () => fs.rmSync(tmpDir, { recursive: true, force: true }),
    };
  }

  let files = options.files ? [...options.files] : [];
  let diffText = '';

  if (files.length > 0) {
    diffText = files
      .map((f) => {
        const abs = path.resolve(cwd, f);
        const content = fs.existsSync(abs) ? fs.readFileSync(abs, 'utf8') : '';
        return `--- ${f}\n${content}`;
      })
      .join('\n\n');
  } else {
    const gitArgsBase = options.staged
      ? ['diff', '--cached']
      : options.diffRange
        ? ['diff', options.diffRange]
        : ['diff', 'HEAD'];
    files = gitText([...gitArgsBase, '--name-only'], cwd)
      .split('\n')
      .map((s) => s.trim())
      .filter(Boolean);
    diffText = gitText(gitArgsBase, cwd);
  }

  const existingPaths = files
    .map((f) => path.resolve(cwd, f))
    .filter((p) => fs.existsSync(p) && fs.statSync(p).isFile());

  return {
    files,
    preflightPaths: existingPaths,
    diffText,
    cleanup: () => {},
  };
}

function buildLocalContext({ files, diffText, preflightReport, budgetPlan }) {
  const preflightLines = (preflightReport.findings || []).length === 0
    ? ['- No deterministic preflight findings.']
    : preflightReport.findings.map(
      (f) => `- [${f.rule_id}] (${f.severity}) ${f.path}:${f.line} — ${f.message}. Fix: ${f.remediation}`,
    );

  return [
    '### Changed Files',
    ...(files.length ? files.map((f) => `- ${f}`) : ['- (none)']),
    '',
    '### Budget Plan',
    `- Provider: ${budgetPlan.provider} (${budgetPlan.model})`,
    `- Route: ${budgetPlan.review_route} (${budgetPlan.complexity})`,
    '',
    '### Deterministic Preflight Findings',
    ...preflightLines,
    '',
    '### Diff',
    '```diff',
    diffText || '(empty diff)',
    '```',
  ].join('\n');
}

async function runLocalReview(options = {}) {
  const env = options.env || process.env;
  const cwd = options.cwd || REPO_ROOT;
  const provider = resolveLocalProvider(options, env);
  const input = collectDiffInput(options, cwd);

  try {
    const diffLines = input.diffText ? input.diffText.split('\n').length : 0;
    const hasGo = input.files.some((f) => f.endsWith('.go'));
    const hasFrontend = input.files.some((f) => /\.(ts|tsx|js|jsx)$/i.test(f));

    let preflightReport = { status: 'no_files', files_scanned: 0, findings: [] };
    if (input.preflightPaths.length > 0) {
      const preflightArgs = ['preflight'];
      for (const p of input.preflightPaths) {
        preflightArgs.push('--path', p);
      }
      const rawPreflight = runHeadgatectl(preflightArgs, cwd);
      preflightReport = JSON.parse(rawPreflight);
      if (options.sample) {
        for (const f of preflightReport.findings || []) {
          const idx = input.preflightPaths.findIndex((p) => p === f.path);
          if (idx !== -1) {
            f.path = input.files[idx];
          }
        }
      }
    }

    const pathSecurityCount = input.files.filter((f) => SEC_PATH_RE.test(f)).length;
    const preflightSecurityCount = (preflightReport.findings || []).filter(
      (f) => /^(SEC|GOSEC)-/.test(String(f.rule_id || ''))
        && ['critical', 'high'].includes(String(f.severity || '').toLowerCase()),
    ).length;
    const securityFiles = pathSecurityCount > 0 ? pathSecurityCount : preflightSecurityCount;
    const riskTier = inferRiskTier(input.files, diffLines, securityFiles, options.riskTier);

    const budgetArgs = [
      'budget-plan',
      '--provider',
      provider,
      '--mode',
      'gate',
      '--risk-tier',
      riskTier,
      '--review-files',
      String(input.files.length),
      '--security-files',
      String(securityFiles),
      '--diff-lines',
      String(diffLines),
    ];
    if (options.model) {
      budgetArgs.push('--model-override', options.model);
    }
    if (hasGo) budgetArgs.push('--has-go');
    if (hasFrontend) budgetArgs.push('--has-frontend');

    const budgetPlan = JSON.parse(runHeadgatectl(budgetArgs, cwd));
    const model = options.model || budgetPlan.model || DEFAULT_MODELS[provider];

    const expected = {
      repository: options.repository || 'local/preview',
      prNumber: Number(options.prNumber || 1),
      headSha: options.headSha || 'local-head',
    };
    const context = buildLocalContext({
      files: input.files,
      diffText: input.diffText,
      preflightReport,
      budgetPlan,
    });
    const prompt = buildPrompt({ expected, context, riskTier });

    const apiKeyPresent = Boolean(options.apiKey) || hasAnyProviderKey(provider, env);
    const offlineFallback = Boolean(options.dryRun)
      || (Boolean(options.sample) && !apiKeyPresent && !options.fetchImpl);

    if (offlineFallback) {
      return {
        mode: 'dry-run',
        provider,
        model,
        riskTier,
        files: input.files,
        preflight: preflightReport,
        budgetPlan,
        promptPreview: prompt.slice(0, 1200),
      };
    }

    if (input.files.length === 0) {
      return {
        mode: 'skipped',
        provider,
        model: 'none',
        riskTier,
        files: [],
        preflight: preflightReport,
        budgetPlan,
        reason: 'No changed files found to review.',
      };
    }

    const apiKey = resolveApiKey(provider, options, env);
    const rawResponse = await callProvider({
      provider,
      apiKey,
      model,
      prompt,
      fetchImpl: options.fetchImpl || fetch,
      sleep: options.sleep,
      baseUrl: options.baseUrl,
      store: options.store,
      env,
    });
    const parsed = parseFastReviewMarkdown(rawResponse, expected, riskTier);

    return {
      mode: 'live',
      provider,
      model,
      riskTier,
      files: input.files,
      preflight: preflightReport,
      budgetPlan,
      review: {
        event: parsed.event,
        ledger: parsed.ledger,
        markdown: parsed.body,
      },
    };
  } finally {
    input.cleanup();
  }
}

function formatHumanReport(result) {
  const lines = [];
  lines.push(`HeadGate Local Review (${result.mode.toUpperCase()})`);
  lines.push(`Provider: ${result.provider} | Model: ${result.model} | Risk Tier: ${result.riskTier}`);
  lines.push(`Route: ${result.budgetPlan.review_route} (${result.budgetPlan.complexity}) | Est. Cost: $${result.budgetPlan.estimated_cost_usd}`);
  lines.push('');

  const preflightFindings = result.preflight.findings || [];
  lines.push(`Deterministic Preflight (${preflightFindings.length} finding(s)):`);
  if (preflightFindings.length === 0) {
    lines.push('  - None');
  } else {
    for (const f of preflightFindings) {
      lines.push(`  - [${f.rule_id}] ${f.severity.toUpperCase()} ${f.path}:${f.line} — ${f.message}`);
      lines.push(`    Fix: ${f.remediation}`);
    }
  }
  lines.push('');

  if (result.mode === 'dry-run') {
    lines.push('Model Review: skipped (dry-run / offline preview).');
    lines.push('To run live with xAI Grok:');
    lines.push('  XAI_API_KEY=<your-key> node scripts/headgate-local-review.js --sample --provider xai');
  } else if (result.mode === 'skipped') {
    lines.push(result.reason);
  } else {
    lines.push(`Model Verdict: ${result.review.event}`);
    lines.push(`Ledger Findings: ${result.review.ledger.findings.length}`);
    for (const f of result.review.ledger.findings) {
      lines.push(`  - [${f.id}] ${f.severity.toUpperCase()} (${f.category}) ${f.location.path}:${f.location.start_line}`);
      lines.push(`    Evidence: ${f.evidence}`);
      lines.push(`    Fix: ${f.suggested_fix}`);
    }
    lines.push('');
    lines.push('Validated Findings Ledger JSON:');
    lines.push(JSON.stringify(result.review.ledger, null, 2));
  }

  return lines.join('\n');
}

async function main() {
  const opts = parseArgs(process.argv.slice(2));
  if (opts.help) {
    process.stdout.write(usage());
    return;
  }
  const result = await runLocalReview(opts);
  if (opts.json) {
    process.stdout.write(`${JSON.stringify(result, null, 2)}\n`);
  } else {
    process.stdout.write(`${formatHumanReport(result)}\n`);
  }
}

if (require.main === module) {
  main().catch((err) => {
    console.error(`Error: ${err.message}`);
    process.exit(1);
  });
}

module.exports = {
  SAMPLE_FILES,
  SAMPLE_DIFF,
  parseArgs,
  runLocalReview,
  formatHumanReport,
};
