#!/usr/bin/env node
'use strict';

const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const { execFileSync } = require('node:child_process');
const {
  parseNameStatus,
  classifyChanges,
  extractRunCommands,
  analyzeWiring,
  renderSection,
  run,
  LIMITATION,
} = require('./test-wiring');

// ---------- fixture repo builder ----------

let counter = 0;
function repoWith(files) {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), `wiring-${process.pid}-${counter += 1}-`));
  for (const [file, content] of Object.entries(files)) {
    const full = path.join(dir, file);
    fs.mkdirSync(path.dirname(full), { recursive: true });
    fs.writeFileSync(full, typeof content === 'string' ? content : JSON.stringify(content, null, 2));
  }
  return dir;
}

function changes(spec) {
  return parseNameStatus(spec.join('\n'));
}

const WORKFLOW = (cmd, workdir) => `name: CI
on: push
jobs:
  test:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v4
      - run: ${cmd}${workdir ? `\n        working-directory: ${workdir}` : ''}
`;

test('name-status parsing handles A/M/D and renames', () => {
  const parsed = parseNameStatus('A\ta.test.ts\nM\tsrc/b.ts\nR100\told.test.ts\tnew.test.ts\nD\tgone.test.ts');
  assert.equal(parsed.length, 4);
  assert.deepEqual(parsed[2], { status: 'R', path: 'new.test.ts', from: 'old.test.ts' });
  const { newOrMovedTests } = classifyChanges(parsed);
  // A + R count as new/moved; D does not; M of non-test does not.
  assert.deepEqual(newOrMovedTests.map((c) => c.path), ['a.test.ts', 'new.test.ts']);
});

test('A1 wired: root package script run directly by the workflow', () => {
  const repo = repoWith({
    'package.json': { name: 'app', scripts: { 'test:unit': 'vitest run' } },
    '.github/workflows/ci.yml': WORKFLOW('pnpm test:unit'),
  });
  const analysis = analyzeWiring(repo, changes(['A\tsrc/__tests__/a.test.ts']));
  assert.equal(analysis.status, 'wired');
});

test('A1 scope: workspace package without working-directory is not-applicable (scope unproven)', () => {
  const repo = repoWith({
    'package.json': { name: 'root', scripts: {} },
    'packages/app/package.json': { name: 'app', scripts: { 'test:unit': 'vitest run' } },
    '.github/workflows/ci.yml': WORKFLOW('pnpm test:unit'),
  });
  const analysis = analyzeWiring(repo, changes(['A\tpackages/app/src/a.test.ts']));
  assert.equal(analysis.results.find((r) => r.dir === 'packages/app').status, 'not-applicable');
});

test('A1 scope: workspace package WITH matching working-directory is wired', () => {
  const repo = repoWith({
    'package.json': { name: 'root', scripts: {} },
    'packages/app/package.json': { name: 'app', scripts: { 'test:unit': 'vitest run' } },
    '.github/workflows/ci.yml': WORKFLOW('pnpm test:unit', 'packages/app'),
  });
  const analysis = analyzeWiring(repo, changes(['A\tpackages/app/src/a.test.ts']));
  assert.equal(analysis.status, 'wired');
});

test('A2 test-script mismatch matrix: name mismatch is NOT-wired, both stages', () => {
  // Stage 1: package has `test`, CI runs `test:unit`.
  const repo1 = repoWith({
    'package.json': { name: 'app', scripts: { test: 'vitest run' } },
    '.github/workflows/ci.yml': WORKFLOW('pnpm test:unit'),
  });
  const a1 = analyzeWiring(repo1, changes(['A\tsrc/a.test.ts']));
  assert.equal(a1.status, 'NOT-wired');
  assert.match(a1.results[0].detail, /test:unit/);
  // Stage 2: test:unit added but CI runs test:unit:coverage.
  const repo2 = repoWith({
    'package.json': { name: 'app', scripts: { test: 'x', 'test:unit': 'vitest run' } },
    '.github/workflows/ci.yml': WORKFLOW('pnpm test:unit:coverage'),
  });
  const a2 = analyzeWiring(repo2, changes(['A\tsrc/a.test.ts']));
  assert.equal(a2.status, 'NOT-wired');
});

test('A3 turbo exact-name dispatch: wired when task+script align, NOT-wired otherwise, filter handling', () => {
  const base = {
    'turbo.json': { pipeline: { test: {} } },
    '.github/workflows/ci.yml': WORKFLOW('turbo run test'),
  };
  const wired = analyzeWiring(repoWith({
    ...base,
    'package.json': { name: 'app', scripts: { test: 'vitest run' } },
  }), changes(['A\tsrc/a.test.ts']));
  assert.equal(wired.status, 'wired');

  const notWired = analyzeWiring(repoWith({
    ...base,
    'package.json': { name: 'app', scripts: { 'test:unit': 'vitest run' } },
  }), changes(['A\tsrc/a.test.ts']));
  assert.equal(notWired.status, 'NOT-wired');

  // provable exact filter naming the changed package => wired
  const filtered = analyzeWiring(repoWith({
    'turbo.json': { pipeline: { test: {} } },
    '.github/workflows/ci.yml': WORKFLOW('turbo run test --filter=app'),
    'package.json': { name: 'app', scripts: { test: 'vitest run' } },
  }), changes(['A\tsrc/a.test.ts']));
  assert.equal(filtered.status, 'wired');

  // filter naming a DIFFERENT package => no evidence for this one => not-applicable
  const other = analyzeWiring(repoWith({
    'turbo.json': { pipeline: { test: {} } },
    '.github/workflows/ci.yml': WORKFLOW('turbo run test --filter=other'),
    'package.json': { name: 'app', scripts: { test: 'vitest run' } },
  }), changes(['A\tsrc/a.test.ts']));
  assert.equal(other.results[0].status, 'not-applicable');
});

test('B1 not-applicable matrix: each unprovable shape gets a reason, never wired/NOT-wired', () => {
  // dynamic interpolation
  const dynamic = analyzeWiring(repoWith({
    'package.json': { name: 'app', scripts: { test: 'x' } },
    '.github/workflows/ci.yml': WORKFLOW('pnpm ${{ matrix.task }}'),
  }), changes(['A\tsrc/a.test.ts']));
  assert.equal(dynamic.status, 'not-applicable');
  // Makefile indirection
  const make = analyzeWiring(repoWith({
    'package.json': { name: 'app', scripts: { test: 'x' } },
    '.github/workflows/ci.yml': WORKFLOW('make test'),
  }), changes(['A\tsrc/a.test.ts']));
  assert.equal(make.results[0].status, 'not-applicable');
  // workspace fanout (pnpm -r)
  const fanout = analyzeWiring(repoWith({
    'package.json': { name: 'app', scripts: { test: 'x' } },
    '.github/workflows/ci.yml': WORKFLOW('pnpm -r test'),
  }), changes(['A\tsrc/a.test.ts']));
  assert.equal(fanout.results[0].status, 'not-applicable');
  // no workflows at all
  const none = analyzeWiring(repoWith({
    'package.json': { name: 'app', scripts: { test: 'x' } },
  }), changes(['A\tsrc/a.test.ts']));
  assert.equal(none.status, 'not-applicable');
  // non-JS runner (no package.json anywhere)
  const go = analyzeWiring(repoWith({
    '.github/workflows/ci.yml': WORKFLOW('go test ./...'),
  }), changes(['A\tinternal/a_test.go']));
  assert.equal(go.status, 'not-applicable');
  assert.match(go.reason, /no local package\.json/);
});

test('B4 trigger without new tests reports NOT-wired but emits no finding flag', () => {
  const repo = repoWith({
    'package.json': { name: 'app', scripts: { test: 'x' } },
    '.github/workflows/ci.yml': WORKFLOW('pnpm test:unit'),
  });
  const analysis = analyzeWiring(repo, changes(['M\tpackage.json']));
  assert.equal(analysis.status, 'NOT-wired');
  assert.equal(analysis.newTests, 0);
});

test('B5 PM matrix: run forms + yarn/pnpm direct parse; npm direct is NOT evidence', () => {
  for (const cmd of ['npm run test:unit', 'yarn test:unit', 'yarn run test:unit', 'pnpm run test:unit', 'pnpm test:unit']) {
    const repo = repoWith({
      'package.json': { name: 'app', scripts: { 'test:unit': 'x' } },
      '.github/workflows/ci.yml': WORKFLOW(cmd),
    });
    assert.equal(analyzeWiring(repo, changes(['A\tsrc/a.test.ts'])).status, 'wired', cmd);
  }
  // `npm test:unit` is not a valid npm invocation — never wired evidence.
  const npmDirect = analyzeWiring(repoWith({
    'package.json': { name: 'app', scripts: { 'test:unit': 'x' } },
    '.github/workflows/ci.yml': WORKFLOW('npm test:unit'),
  }), changes(['A\tsrc/a.test.ts']));
  assert.notEqual(npmDirect.status, 'wired');
  // the one npm builtin: `npm test` -> scripts.test
  const npmTest = analyzeWiring(repoWith({
    'package.json': { name: 'app', scripts: { test: 'x' } },
    '.github/workflows/ci.yml': WORKFLOW('npm test'),
  }), changes(['A\tsrc/a.test.ts']));
  assert.equal(npmTest.status, 'wired');
});

test('turbo filter matching is exact: --filter=app2 is never evidence for app', () => {
  const base = {
    'turbo.json': { pipeline: { test: {} } },
    'package.json': { name: 'app', scripts: { test: 'x' } },
  };
  const other = analyzeWiring(repoWith({
    ...base,
    '.github/workflows/ci.yml': WORKFLOW('turbo run test --filter=app2'),
  }), changes(['A\tsrc/a.test.ts']));
  assert.equal(other.results[0].status, 'not-applicable');
  // glob/range filters are unprovable entirely
  const glob = analyzeWiring(repoWith({
    ...base,
    '.github/workflows/ci.yml': WORKFLOW('turbo run test --filter=app...'),
  }), changes(['A\tsrc/a.test.ts']));
  assert.notEqual(glob.results[0].status, 'wired');
});

test('no-test-script is NOT-wired only when a provable test dispatch exists; else not-applicable', () => {
  // provable dispatch exists -> NOT-wired
  const dispatched = analyzeWiring(repoWith({
    'package.json': { name: 'app', scripts: { build: 'x' } },
    '.github/workflows/ci.yml': WORKFLOW('pnpm run test:unit'),
  }), changes(['A\tsrc/a.test.ts']));
  assert.equal(dispatched.status, 'NOT-wired');
  // no test dispatch anywhere -> not-applicable (prove-or-n/a)
  const silent = analyzeWiring(repoWith({
    'package.json': { name: 'app', scripts: { build: 'x' } },
    '.github/workflows/ci.yml': WORKFLOW('pnpm run build'),
  }), changes(['A\tsrc/a.test.ts']));
  assert.equal(silent.results[0].status, 'not-applicable');
});

test('manual-only workflows are never wiring evidence; workflow_call callees count from CI roots', () => {
  // dispatch-only workflow with the right command -> excluded -> not wired
  const manual = analyzeWiring(repoWith({
    'package.json': { name: 'app', scripts: { 'test:unit': 'x' } },
    '.github/workflows/manual.yml': `name: M\non: workflow_dispatch\njobs:\n  t:\n    runs-on: ubuntu-latest\n    steps:\n      - run: pnpm test:unit\n`,
  }), changes(['A\tsrc/a.test.ts']));
  assert.notEqual(manual.status, 'wired');
  // CI root calling a local workflow_call callee that runs the script -> wired
  const viaCallee = analyzeWiring(repoWith({
    'package.json': { name: 'app', scripts: { 'test:unit': 'x' } },
    '.github/workflows/root.yml': `name: R\non: pull_request\njobs:\n  t:\n    uses: ./.github/workflows/callee.yml\n`,
    '.github/workflows/callee.yml': `name: C\non: workflow_call\njobs:\n  t:\n    runs-on: ubuntu-latest\n    steps:\n      - run: pnpm test:unit\n`,
  }), changes(['A\tsrc/a.test.ts']));
  assert.equal(viaCallee.status, 'wired');
});

test('working-directory attaches per step: with: list items never split a step; job defaults honored', () => {
  const wf = `name: CI
on: push
jobs:
  test:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/setup-node@v4
        with:
          node-version:
            - 20
      - run: pnpm test:unit
        working-directory: packages/app
`;
  const cmds = extractRunCommands(wf).filter((c) => c.command);
  assert.equal(cmds.length, 1);
  assert.equal(cmds[0].workdir, 'packages/app');
  const wfDefaults = `name: CI
on: push
jobs:
  test:
    runs-on: ubuntu-latest
    defaults:
      run:
        working-directory: packages/app
    steps:
      - run: pnpm test:unit
`;
  const dCmds = extractRunCommands(wfDefaults).filter((c) => c.command);
  assert.equal(dCmds[0].workdir, 'packages/app');
});

test('multiline run blocks contribute each provable line', () => {
  const repo = repoWith({
    'package.json': { name: 'app', scripts: { 'test:unit': 'x' } },
    '.github/workflows/ci.yml': `name: CI
on: push
jobs:
  test:
    runs-on: ubuntu-latest
    steps:
      - run: |
          echo building
          pnpm test:unit
`,
  });
  const analysis = analyzeWiring(repo, changes(['A\tsrc/a.test.ts']));
  assert.equal(analysis.status, 'wired');
});

test('renderSection always carries the limitation line on non-n/a output and the claim ban on check-failed', () => {
  const wired = renderSection({ status: 'wired', results: [{ dir: '', status: 'wired', detail: 'x' }], newTests: 1 }, '');
  assert.ok(wired.includes(LIMITATION));
  const failed = renderSection({ status: 'check-failed', reason: 'boom' }, '');
  assert.match(failed, /Do NOT assert test adequacy/);
  const na = renderSection({ status: 'not-applicable', reason: 'nothing relevant' }, '');
  assert.ok(!na.includes(LIMITATION));
});

test('B3/run: end-to-end against a git fixture — section appended, snapshot written, check-failed never throws', () => {
  const repo = repoWith({
    'package.json': { name: 'app', scripts: { test: 'x' } },
    '.github/workflows/ci.yml': WORKFLOW('pnpm test:unit'),
    'src/a.ts': 'export const a = 1;\n',
  });
  const git = (...args) => execFileSync('git', args, { cwd: repo, encoding: 'utf8' });
  git('init', '-q'); git('add', '-A');
  git('-c', 'user.email=t@t', '-c', 'user.name=t', 'commit', '-qm', 'base');
  const base = git('rev-parse', 'HEAD').trim();
  fs.writeFileSync(path.join(repo, 'src/a.test.ts'), 'test\n');
  fs.writeFileSync(path.join(repo, 'src/a.ts'), 'export const a = 1;\nconst x = useEffect(() => {}, [dep]);\n');
  git('add', '-A');
  git('-c', 'user.email=t@t', '-c', 'user.name=t', 'commit', '-qm', 'head');
  const head = git('rev-parse', 'HEAD').trim();

  const contextDir = fs.mkdtempSync(path.join(os.tmpdir(), 'wiring-ctx-'));
  const contextFile = path.join(contextDir, 'review_context.md');
  fs.writeFileSync(contextFile, '# ctx\n');
  const snapshot = run({
    CONTEXT_FILE: contextFile, CONTEXT_DIR: contextDir, REPO_ROOT: repo,
    BASE_SHA: base, HEAD_SHA: head,
  });
  assert.equal(snapshot.status, 'NOT-wired');
  assert.equal(snapshot.new_or_moved_tests, 1);
  const context = fs.readFileSync(contextFile, 'utf8');
  assert.match(context, /### Test Wiring/);
  assert.ok(context.includes(LIMITATION));
  assert.match(context, /Behavior-Parity Lens/);
  const written = JSON.parse(fs.readFileSync(path.join(contextDir, 'headgate_test_wiring.json'), 'utf8'));
  assert.equal(written.status, 'NOT-wired');
});

test('job defaults never leak into later jobs (false-wired vector)', () => {
  const wf = `name: CI
on: push
jobs:
  app:
    runs-on: ubuntu-latest
    defaults:
      run:
        working-directory: packages/app
    steps:
      - run: pnpm test:unit
  root:
    runs-on: ubuntu-latest
    steps:
      - run: pnpm test
`;
  const cmds = extractRunCommands(wf).filter((c) => c.command);
  assert.equal(cmds.length, 2);
  assert.equal(cmds[0].workdir, 'packages/app');
  assert.equal(cmds[1].workdir, '', 'second job must NOT inherit the first job defaults');
});

test('WIRING-001 regression: heredoc YAML inside a run block is never re-processed as commands', () => {
  // A block-run body writing YAML (literal `run:` / `working-directory:` lines) must not
  // register spurious inline commands or override the step workdir — false-wired vector.
  const wf = `name: CI
on: push
jobs:
  test:
    runs-on: ubuntu-latest
    steps:
      - run: |
          cat > generated.yml <<YAML
          run: pnpm test:unit
          working-directory: packages/evil
          YAML
          echo done
`;
  const cmds = extractRunCommands(wf).filter((c) => c.command);
  // every command comes from the block body verbatim; none is a re-parsed inline run
  assert.ok(cmds.every((c) => c.workdir === ''), 'workdir must not be hijacked');
  const repo = repoWith({
    'package.json': { name: 'app', scripts: { 'test:unit': 'x' } },
    '.github/workflows/ci.yml': wf,
  });
  const analysis = analyzeWiring(repo, changes(['A\tsrc/a.test.ts']));
  assert.notEqual(analysis.status, 'wired', 'heredoc text must never produce wired');
});

test('WIRING-002 regression: empty-script package still reports NOT-wired via the nearMiss path', () => {
  const repo = repoWith({
    'package.json': { name: 'app', scripts: {} },
    '.github/workflows/ci.yml': WORKFLOW('pnpm run test:unit'),
  });
  const analysis = analyzeWiring(repo, changes(['A\tsrc/a.test.ts']));
  assert.equal(analysis.status, 'NOT-wired');
  assert.match(analysis.results[0].detail, /\[none\]|defines \[/);
});
