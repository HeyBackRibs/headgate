#!/usr/bin/env node
'use strict';

// Test-wiring verification + conditional review lenses (slice 3).
//
// A motivating bug class: HeadGate asserted "tests are adequate, 77 cases pass" across six review rounds
// while the tests never ran in CI — turbo dispatches by exact task name, the package had `test`
// but CI ran `test:unit`, then `test:unit:coverage`. This helper cross-checks, at the REVIEW HEAD
// checkout, the changed packages' script names against the repo's workflow run commands and the
// turbo task graph, and appends a deterministic `### Test Wiring` section to the review context.
//
// PROVE-OR-N/A: `wired` / `NOT-wired` are emitted ONLY when the exact command -> script/task ->
// package-scope mapping is provable locally. Everything else is `not-applicable` with the reason.
// A NOT-wired result with new/moved tests also lands in TEST_WIRING_FILE, which
// generate-findings-ledger.js merges into the final ledger artifact (category tests, severity
// medium — never blocking by itself, never a posted review).
//
// Failure contract: this is enrichment. The whole main is wrapped — any error appends a
// `check-failed` section and exits 0. The review proceeds; the prompts forbid test-adequacy
// claims either way.

const fs = require('node:fs');
const path = require('node:path');
const { execFileSync } = require('node:child_process');

const LIMITATION = 'Name-level CI wiring only; script body, command substance, and test adequacy are not evaluated.';
const LENS_CAP_BYTES = 2048;

const TEST_FILE = /(^|\/)((__tests__|tests?)\/|[^/]+\.(test|spec)\.[jt]sx?$|[^/]+_test\.go$)/;

// ---------- changed-file analysis ----------

function parseNameStatus(text) {
  // git diff --name-status: "M\tpath", "R100\told\tnew", "A\tpath", "D\tpath"
  const changes = [];
  for (const line of String(text || '').split('\n')) {
    if (!line.trim()) continue;
    const parts = line.split('\t');
    const status = parts[0];
    if (status.startsWith('R') || status.startsWith('C')) {
      changes.push({ status: status[0], path: parts[2], from: parts[1] });
    } else {
      changes.push({ status, path: parts[1] });
    }
  }
  return changes.filter((c) => c.path);
}

function classifyChanges(changes) {
  const newOrMovedTests = changes.filter((c) =>
    ('AR'.includes(c.status) && TEST_FILE.test(c.path))
    || (c.status === 'R' && c.from && !TEST_FILE.test(c.from) && TEST_FILE.test(c.path)));
  const packageJsonChanges = changes.filter((c) => path.basename(c.path) === 'package.json' && c.status !== 'D');
  const workflowChanges = changes.filter((c) => c.path.startsWith('.github/workflows/'));
  const turboChanges = changes.filter((c) => path.basename(c.path) === 'turbo.json');
  return { newOrMovedTests, packageJsonChanges, workflowChanges, turboChanges };
}

// ---------- package / workflow / turbo mapping ----------

function readJson(file) {
  try {
    return JSON.parse(fs.readFileSync(file, 'utf8'));
  } catch {
    return null;
  }
}

// Nearest package.json directory for a file path (workspace package detection).
function packageDirFor(repoRoot, filePath) {
  let dir = path.dirname(filePath);
  for (;;) {
    if (fs.existsSync(path.join(repoRoot, dir, 'package.json'))) {
      return dir === '.' ? '' : dir;
    }
    const parent = path.dirname(dir);
    if (parent === dir) {
      return fs.existsSync(path.join(repoRoot, 'package.json')) ? '' : null;
    }
    dir = parent === '.' ? '.' : parent;
    if (dir === '.') {
      return fs.existsSync(path.join(repoRoot, 'package.json')) ? '' : null;
    }
  }
}

// Command provability is per package manager: npm REQUIRES `npm run <script>` (the only direct
// form npm itself maps to a script is `npm test` -> scripts.test); yarn and pnpm accept both
// direct and run forms. Turbo filters must be EXACT package names — anything else (globs,
// `...` ranges, negations, since-refs) is unprovable for a specific package.
function parsePmCommand(command) {
  const npmRun = command.match(/^npm\s+run\s+([A-Za-z0-9:_-]+)\s*$/);
  if (npmRun) return { script: npmRun[1] };
  if (/^npm\s+test\s*$/.test(command)) return { script: 'test' };
  const yarnPnpm = command.match(/^(?:yarn|pnpm)(?:\s+run)?\s+([A-Za-z0-9:_-]+)\s*$/);
  if (yarnPnpm) return { script: yarnPnpm[1] };
  return null;
}

function parseTurboCommand(command) {
  const match = command.match(/^(?:npx\s+)?turbo\s+run\s+([A-Za-z0-9:_-]+)((?:\s+--filter[= ][^\s]+)*)\s*$/);
  if (!match) return null;
  const filters = [...(match[2] || '').matchAll(/--filter[= ]([^\s]+)/g)].map((m) => m[1]);
  if (filters.some((f) => /[.*!\[\]^{}]/.test(f))) {
    return { task: match[1], filters, unprovable: true };
  }
  return { task: match[1], filters, unprovable: false };
}

// Structured-enough workflow scan (no YAML dependency): step boundaries are list items at the
// steps-block indent ONLY (a `- ` inside with:/env: never splits a step); `working-directory:`
// attaches to its OWN step regardless of order; `defaults: -> run: -> working-directory:` is
// honored at any nesting (root or job level). Anything this scanner cannot place precisely is
// marked dynamic (unprovable) rather than guessed.
function extractRunCommands(workflowText) {
  const commands = [];
  const lines = String(workflowText).split('\n');
  let rootDefaultWorkdir = '';
  let jobDefaultWorkdir = '';
  let inDefaults = false;
  let defaultsIndent = -1;
  let defaultsIsJobLevel = false;
  let inDefaultsRun = false;
  let jobsIndent = -1;
  let jobItemIndent = -1;
  let stepsIndent = -1;
  let stepItemIndent = -1;
  let currentStep = null;

  const flushStep = () => {
    if (!currentStep) return;
    for (const cmd of currentStep.commands) {
      commands.push({
        command: cmd.command,
        // Resolution order matches Actions: step > job defaults > root defaults.
        workdir: currentStep.workdir || jobDefaultWorkdir || rootDefaultWorkdir,
        dynamic: cmd.dynamic,
      });
    }
    if (currentStep.localReusable) {
      commands.push({ localReusable: currentStep.localReusable, workdir: '', dynamic: false });
    }
    currentStep = null;
  };

  for (let i = 0; i < lines.length; i += 1) {
    const line = lines[i];
    if (!line.trim()) continue;
    const indent = line.length - line.trimStart().length;

    const jobsKey = line.match(/^(\s*)jobs:\s*$/);
    if (jobsKey) {
      jobsIndent = jobsKey[1].length;
      jobItemIndent = -1;
      continue;
    }
    // New job: a bare `<id>:` mapping key directly under jobs:. Job-scoped state resets here —
    // a previous job's defaults must never leak into the next (false-wired vector).
    if (jobsIndent !== -1 && indent > jobsIndent && /^\s*[A-Za-z0-9_-]+:\s*$/.test(line)
      && (jobItemIndent === -1 || indent === jobItemIndent) && stepsIndent === -1 && !inDefaults) {
      if (jobItemIndent === -1) jobItemIndent = indent;
      if (indent === jobItemIndent) {
        flushStep();
        jobDefaultWorkdir = '';
        stepsIndent = -1;
      }
    }
    if (stepsIndent !== -1 && indent <= stepsIndent && /^\s*[A-Za-z0-9_-]+:\s*$/.test(line) && indent === jobItemIndent) {
      // left the steps block into a new job key (handled above on the next iteration semantics)
      flushStep();
      stepsIndent = -1;
      jobDefaultWorkdir = '';
    }

    const defaultsKey = line.match(/^(\s*)defaults:\s*$/);
    if (defaultsKey) {
      inDefaults = true;
      defaultsIndent = defaultsKey[1].length;
      defaultsIsJobLevel = jobsIndent !== -1 && defaultsIndent > jobsIndent;
      inDefaultsRun = false;
      continue;
    }
    if (inDefaults) {
      if (indent <= defaultsIndent) {
        inDefaults = false;
        inDefaultsRun = false;
      } else if (/^\s*run:\s*$/.test(line)) {
        inDefaultsRun = true;
        continue;
      } else if (inDefaultsRun) {
        const wd = line.match(/^\s*working-directory:\s*(.+?)\s*$/);
        if (wd) {
          const value = wd[1].replace(/^\.\//, '');
          if (defaultsIsJobLevel) {
            jobDefaultWorkdir = value;
          } else {
            rootDefaultWorkdir = value;
          }
          continue;
        }
      }
    }

    const stepsKey = line.match(/^(\s*)steps:\s*$/);
    if (stepsKey) {
      flushStep();
      stepsIndent = stepsKey[1].length;
      stepItemIndent = -1;
      continue;
    }
    if (stepsIndent !== -1 && indent <= stepsIndent && !/^\s*-/.test(line)) {
      flushStep();
      stepsIndent = -1; // left the steps block
    }
    if (stepsIndent === -1) {
      // Job-level reusable workflow call (jobs.<id>.uses: ./...).
      const jobUses = line.match(/^\s*uses:\s*(\.\/.+?\.ya?ml)(?:@\S+)?\s*$/);
      if (jobUses) {
        commands.push({ localReusable: jobUses[1], workdir: '', dynamic: false });
      }
      continue;
    }

    const isListItem = /^(\s*)-\s/.test(line);
    if (isListItem) {
      const itemIndent = line.match(/^(\s*)-/)[1].length;
      if (stepItemIndent === -1) stepItemIndent = itemIndent;
      if (itemIndent === stepItemIndent) {
        flushStep();
        currentStep = { commands: [], workdir: '', localReusable: null };
      }
      // deeper list items (inside with:/env:) never split a step
    }
    if (!currentStep) continue;

    const stripped = line.replace(/^(\s*)-\s+/, '$1  ');
    const wd = stripped.match(/^\s*working-directory:\s*(.+?)\s*$/);
    if (wd) {
      currentStep.workdir = wd[1].replace(/^\.\//, '');
      continue;
    }
    const uses = stripped.match(/^\s*uses:\s*(\.\/[^\s]+)\s*$/);
    if (uses) {
      currentStep.localReusable = uses[1];
      continue;
    }
    const blockRun = stripped.match(/^(\s*)run:\s*[|>][+-]?\s*$/);
    if (blockRun) {
      const runIndent = line.length - line.trimStart().length;
      let j = i + 1;
      for (; j < lines.length; j += 1) {
        const body = lines[j];
        if (body.trim() === '') continue;
        const bodyIndent = body.length - body.trimStart().length;
        if (bodyIndent <= runIndent) break;
        currentStep.commands.push({ command: body.trim(), dynamic: body.includes('${{') });
      }
      // Skip the consumed body lines: re-processing them in the outer loop would let shell text
      // that LOOKS like YAML (a heredoc writing `run: pnpm test:unit` or `working-directory:`)
      // register spurious inline commands or override the step workdir — a false-wired vector.
      i = j - 1;
      continue;
    }
    const inlineRun = stripped.match(/^\s*run:[ \t]*(\S.*?)\s*$/);
    if (inlineRun && !/^[|>]/.test(inlineRun[1])) {
      currentStep.commands.push({ command: inlineRun[1], dynamic: inlineRun[1].includes('${{') });
    }
  }
  flushStep();
  return commands;
}

// Only workflows the PR's CI actually runs count as wiring evidence: triggers must include
// pull_request/push/merge_group, or the file must be a workflow_call callee referenced via
// `uses: ./.github/workflows/...` from an included root. Manual-only workflows are excluded —
// an unrelated dispatch-only file must not make a package look wired.
function workflowTriggers(text) {
  const jobsIndex = text.search(/^jobs:/m);
  const head = jobsIndex === -1 ? text : text.slice(0, jobsIndex);
  return {
    ci: /\b(pull_request|push|merge_group)\b/.test(head),
    callable: /\bworkflow_call\b/.test(head),
  };
}

function collectWorkflowCommands(repoRoot) {
  const dir = path.join(repoRoot, '.github/workflows');
  if (!fs.existsSync(dir)) {
    return { commands: [], reason: 'no local workflow files' };
  }
  const files = fs.readdirSync(dir).filter((f) => /\.ya?ml$/.test(f));
  const parsed = new Map();
  for (const file of files) {
    const text = fs.readFileSync(path.join(dir, file), 'utf8');
    parsed.set(file, { triggers: workflowTriggers(text), commands: extractRunCommands(text) });
  }
  const included = new Set();
  for (const [file, info] of parsed) {
    if (info.triggers.ci) included.add(file);
  }
  // depth-1 local reusable resolution from CI roots only
  for (const file of [...included]) {
    for (const entry of parsed.get(file).commands) {
      if (entry.localReusable) {
        const callee = path.basename(entry.localReusable);
        if (parsed.has(callee) && parsed.get(callee).triggers.callable) {
          included.add(callee);
        }
      }
    }
  }
  const commands = [];
  for (const file of included) {
    for (const entry of parsed.get(file).commands) {
      if (!entry.localReusable) commands.push(entry);
    }
  }
  return { commands, reason: null };
}

function analyzeWiring(repoRoot, changes) {
  const { newOrMovedTests, packageJsonChanges, workflowChanges, turboChanges } = classifyChanges(changes);
  const triggered = newOrMovedTests.length > 0 || packageJsonChanges.length > 0
    || workflowChanges.length > 0 || turboChanges.length > 0;
  if (!triggered) {
    return { status: 'not-applicable', reason: 'no test, package-script, turbo, or workflow changes', newTests: 0 };
  }

  // The packages whose wiring matters: those holding new/moved tests, else changed package.json.
  const targetDirs = new Set();
  for (const change of newOrMovedTests) {
    const dir = packageDirFor(repoRoot, change.path);
    if (dir !== null) targetDirs.add(dir);
  }
  for (const change of packageJsonChanges) {
    targetDirs.add(path.dirname(change.path) === '.' ? '' : path.dirname(change.path));
  }
  if (targetDirs.size === 0) {
    return { status: 'not-applicable', reason: 'changed tests belong to no local package.json (non-JS runner)', newTests: newOrMovedTests.length };
  }

  const { commands, reason } = collectWorkflowCommands(repoRoot);
  if (reason) {
    return { status: 'not-applicable', reason, newTests: newOrMovedTests.length };
  }
  const provable = commands.filter((c) => c.command && !c.dynamic);
  if (provable.length === 0) {
    return { status: 'not-applicable', reason: 'no statically-provable package/turbo run commands in local workflows', newTests: newOrMovedTests.length };
  }

  const turbo = readJson(path.join(repoRoot, 'turbo.json'));
  const turboTasks = new Set(Object.keys(turbo?.pipeline || turbo?.tasks || {}));

  const results = [];
  for (const dir of targetDirs) {
    const pkg = readJson(path.join(repoRoot, dir, 'package.json'));
    if (!pkg) continue;
    const scripts = Object.keys(pkg.scripts || {});
    const testScripts = scripts.filter((s) => /(^|:)test/.test(s));
    let wiredVia = null;
    let nearMiss = null;
    for (const entry of provable) {
      const pm = parsePmCommand(entry.command);
      if (pm) {
        const scopeOk = (entry.workdir || '') === dir || (dir === '' && !entry.workdir);
        if (!scopeOk) continue;
        if (testScripts.includes(pm.script)) {
          wiredVia = `\`${entry.command}\` -> scripts.${pm.script}`;
          break;
        }
        if (/(^|:)test/.test(pm.script)) {
          nearMiss = `CI runs \`${pm.script}\` but the package defines [${testScripts.join(', ') || 'none'}]`;
        }
      }
      const tr = parseTurboCommand(entry.command);
      if (tr) {
        if (tr.unprovable) continue; // globs/ranges/negations: no evidence either way
        // Exact-name filter matching only: '--filter=app2' is never evidence for 'app'.
        if (tr.filters.length > 0 && (!pkg.name || !tr.filters.includes(pkg.name))) {
          continue;
        }
        if (!turboTasks.has(tr.task)) continue;
        if (testScripts.includes(tr.task)) {
          wiredVia = `\`${entry.command}\` -> turbo task \`${tr.task}\` -> scripts.${tr.task}`;
          break;
        }
        if (/(^|:)test/.test(tr.task)) {
          nearMiss = `turbo dispatches \`${tr.task}\` by exact name but the package defines [${testScripts.join(', ') || 'none'}]`;
        }
      }
    }
    if (wiredVia) {
      results.push({ dir, status: 'wired', detail: wiredVia });
    } else if (nearMiss) {
      // NOT-wired requires PROOF of a test-ish dispatch that misses: a name mismatch against an
      // in-scope provable command (the empty-script package is the [none] case of the same
      // message). A package with no provable CI dispatch targeting it is not-applicable, not
      // NOT-wired (prove-or-n/a).
      results.push({ dir, status: 'NOT-wired', detail: nearMiss });
    } else {
      results.push({ dir, status: 'not-applicable', detail: 'no provable command targets this package (workspace fanout, indirection, or external CI)' });
    }
  }
  if (results.length === 0) {
    return { status: 'not-applicable', reason: 'no readable package.json for the changed packages', newTests: newOrMovedTests.length };
  }
  const notWired = results.filter((r) => r.status === 'NOT-wired');
  const wired = results.filter((r) => r.status === 'wired');
  const status = notWired.length > 0 ? 'NOT-wired' : (wired.length > 0 ? 'wired' : 'not-applicable');
  return { status, results, newTests: newOrMovedTests.length };
}

// ---------- conditional review lenses ----------

function changedHunkText(repoRoot, baseSha, headSha, filePath) {
  try {
    const diff = execFileSync('git', ['diff', `${baseSha}..${headSha}`, '--', filePath], {
      cwd: repoRoot, encoding: 'utf8', maxBuffer: 4 * 1024 * 1024,
    });
    return diff.split('\n').filter((l) => l.startsWith('+') && !l.startsWith('+++')).join('\n');
  } catch {
    return '';
  }
}

const LIFECYCLE = /useEffect|useMemo|useCallback|React\.lazy|Suspense|requestIdleCallback|IntersectionObserver|dynamic\(|\bunmount|setTimeout\(.*mount/i;
// Sibling-pair evidence requires PAIR CONTEXT (skeleton/placeholder/loading/stories in the path
// or hunk) — bare Tailwind dimension classes are everywhere and would spam every frontend PR.
const SIBLING_CONTEXT = /skeleton|placeholder|loading\.[jt]sx?|\.stories\./i;
const SIBLING_DIMENSION = /\b[hw]-\d|rounded-/;

function lensSections(repoRoot, baseSha, headSha, changes) {
  const sections = [];
  const frontend = changes.filter((c) => /\.(tsx|jsx|ts|js)$/.test(c.path) && 'AMR'.includes(c.status));
  let lifecycleFiles = [];
  let siblingFiles = [];
  for (const change of frontend.slice(0, 40)) {
    const added = changedHunkText(repoRoot, baseSha, headSha, change.path);
    if (!added) continue;
    if (LIFECYCLE.test(added)) lifecycleFiles.push(change.path);
    const pairContext = SIBLING_CONTEXT.test(change.path) || SIBLING_CONTEXT.test(added);
    if (pairContext && SIBLING_DIMENSION.test(added)) siblingFiles.push(change.path);
    else if (SIBLING_CONTEXT.test(change.path)) siblingFiles.push(change.path);
  }
  lifecycleFiles = lifecycleFiles.slice(0, 10);
  siblingFiles = siblingFiles.slice(0, 10);
  if (lifecycleFiles.length > 0) {
    sections.push([
      '#### Behavior-Parity Lens (lifecycle/data-flow changes detected)',
      `Files: ${lifecycleFiles.join(', ')}`,
      'For each restructured mount/effect/guard, answer explicitly: (a) what happens to in-flight',
      'state when the unit unmounts or a guard newly excludes it; (b) what a user interaction',
      'BEFORE a deferral/idle callback fires looks like; (c) which effects re-run (or stop) under',
      'changed dependencies and what stale state that leaves. Static reachability ("no consumer is',
      'orphaned") is NOT sufficient to clear these.',
    ].join('\n'));
  }
  if (siblingFiles.length > 0) {
    sections.push([
      '#### Sibling-Parity Lens (paired-element changes detected)',
      `Files: ${siblingFiles.join(', ')}`,
      'When one of a recognizable pair changes, check its sibling for the same change: dimension or',
      'spacing classes on a rendered element -> its skeleton/loading variant; a bug-fix in cloned',
      'code -> the twin; a ported file -> the original, including COMMENT/DOC fidelity.',
    ].join('\n'));
  }
  let text = sections.join('\n\n');
  if (text.length > LENS_CAP_BYTES) {
    text = `${text.slice(0, LENS_CAP_BYTES)}\n(lens sections truncated)`;
  }
  return text;
}

// ---------- output ----------

function renderSection(analysis, lensText) {
  const lines = ['\n### Test Wiring'];
  if (analysis.status === 'check-failed') {
    lines.push(`- **Status:** \`check-failed\` — ${analysis.reason}`);
    lines.push('- Do NOT assert test adequacy ("tests pass", "coverage is adequate") in this review: wiring could not be verified.');
  } else if (analysis.status === 'not-applicable') {
    lines.push(`- **Status:** \`not-applicable\` — ${analysis.reason}`);
  } else {
    lines.push(`- **Status:** \`${analysis.status}\``);
    lines.push(`- ${LIMITATION}`);
    for (const result of analysis.results || []) {
      lines.push(`- \`${result.dir || '(root)'}\`: **${result.status}** — ${result.detail}`);
    }
    if (analysis.status === 'NOT-wired') {
      lines.push('- Treat NOT-wired with new/moved tests as a tests finding (>= medium). Never assert the tests run in CI.');
    }
  }
  if (lensText) {
    lines.push('', lensText);
  }
  return `${lines.join('\n')}\n`;
}

function run(env = process.env) {
  const contextFile = env.CONTEXT_FILE;
  const contextDir = env.CONTEXT_DIR || path.dirname(contextFile || '/tmp/x');
  const repoRoot = env.REPO_ROOT || process.cwd();
  const baseSha = env.BASE_SHA;
  const headSha = env.HEAD_SHA;
  if (!contextFile || !fs.existsSync(contextFile)) {
    throw new Error('CONTEXT_FILE is required and must exist');
  }
  let resolvedBase = baseSha;
  if (!resolvedBase && env.PR_NUMBER && env.GITHUB_REPOSITORY) {
    // issue_comment / dispatch events carry no base sha in the event payload.
    resolvedBase = execFileSync('gh', ['pr', 'view', env.PR_NUMBER, '--json', 'baseRefOid', '-q', '.baseRefOid'], {
      encoding: 'utf8',
    }).trim();
  }
  if (!resolvedBase || !headSha) {
    throw new Error('BASE_SHA (or PR_NUMBER for lookup) and HEAD_SHA are required');
  }
  const nameStatus = execFileSync('git', ['diff', '--name-status', `${resolvedBase}..${headSha}`], {
    cwd: repoRoot, encoding: 'utf8', maxBuffer: 16 * 1024 * 1024,
  });
  const changes = parseNameStatus(nameStatus);
  const analysis = analyzeWiring(repoRoot, changes);
  const lensText = lensSections(repoRoot, resolvedBase, headSha, changes);

  fs.appendFileSync(contextFile, renderSection(analysis, lensText));
  const snapshot = {
    schema_version: 1,
    status: analysis.status,
    limitation: LIMITATION,
    new_or_moved_tests: analysis.newTests || 0,
    results: analysis.results || [],
    reason: analysis.reason || null,
  };
  fs.writeFileSync(path.join(contextDir, 'headgate_test_wiring.json'), JSON.stringify(snapshot, null, 2));
  console.log(`::notice::HeadGate test wiring: status=${analysis.status} new_tests=${analysis.newTests || 0}`);
  return snapshot;
}

if (require.main === module) {
  try {
    run();
  } catch (error) {
    // Enrichment never blocks: record check-failed and exit 0.
    try {
      const contextFile = process.env.CONTEXT_FILE;
      if (contextFile && fs.existsSync(contextFile)) {
        fs.appendFileSync(contextFile, renderSection({ status: 'check-failed', reason: error.message }, ''));
      }
      const contextDir = process.env.CONTEXT_DIR;
      if (contextDir) {
        fs.writeFileSync(path.join(contextDir, 'headgate_test_wiring.json'), JSON.stringify({
          schema_version: 1, status: 'check-failed', reason: error.message, results: [],
        }, null, 2));
      }
    } catch {
      // even the failure marker is best-effort
    }
    console.log(`::warning::HeadGate test wiring check failed: ${error.message}`);
  }
}

module.exports = {
  parseNameStatus,
  classifyChanges,
  packageDirFor,
  extractRunCommands,
  analyzeWiring,
  lensSections,
  renderSection,
  run,
  LIMITATION,
};
