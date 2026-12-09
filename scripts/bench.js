#!/usr/bin/env node
'use strict';
const { execFileSync } = require('node:child_process');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');

const ROOT = path.resolve(__dirname, '..');
const BIN = process.env.HEADGATECTL_BIN || path.join(ROOT, 'tools/headgatectl/target/release/headgatectl');
const args = process.argv.slice(2);
const asJson = args.includes('--json');
const rIdx = args.indexOf('--runs');
const RUNS = Math.max(1, rIdx >= 0 ? Number(args[rIdx + 1]) || 10 : 10);

const median = (arr) => { const s = [...arr].sort((a, b) => a - b); const m = s.length >> 1; return s.length % 2 ? s[m] : (s[m - 1] + s[m]) / 2; };
const round = (n) => Math.round(n * 100) / 100;

function bench(label, cmdArgs, extractInternal = false) {
  execFileSync(BIN, cmdArgs, { cwd: ROOT, stdio: 'pipe' });
  const wall = [], internal = [];
  for (let i = 0; i < RUNS; i++) {
    const t0 = process.hrtime.bigint();
    const out = execFileSync(BIN, cmdArgs, { cwd: ROOT, encoding: 'utf8', stdio: ['ignore', 'pipe', 'pipe'] });
    wall.push(Number(process.hrtime.bigint() - t0) / 1e6);
    if (extractInternal) {
      try {
        const d = JSON.parse(out);
        const v = d.elapsedMs ?? d.elapsed_ms ?? d.durationMs ?? d.duration_ms;
        if (typeof v === 'number') internal.push(v);
      } catch {}
    }
  }
  const row = { label, medianMs: round(median(wall)), minMs: round(Math.min(...wall)), maxMs: round(Math.max(...wall)) };
  if (internal.length) row.internalMedianMs = round(median(internal));
  return row;
}

function makeCorpus(dir, funcHeavy) {
  fs.mkdirSync(dir, { recursive: true });
  const cleanHead = 'package service\nimport (\n\t"context"\n\t"errors"\n)\nvar ErrNotFound = errors.New("not found")\ntype Record struct { ID, Tenant string }\n';
  const filler = Array.from({ length: 170 }, (_, i) => `// FieldDoc${i}: neutral metadata line preserving ~180 LOC per Go file`).join('\n');
  const heavyBody = 'package handler\nimport (\n\t"context"\n\t"fmt"\n)\n' + Array.from({ length: 29 }, (_, i) =>
    `func Helper${i}(ctx context.Context, x int) (int, error) {\n\tif ctx.Err() != nil {\n\t\treturn 0, fmt.Errorf("err: %w", ctx.Err())\n\t}\n\treturn x + ${i}, nil\n}`
  ).join('\n');
  const paths = [];
  for (let i = 0; i < 500; i++) {
    const p = path.join(dir, `file_${String(i).padStart(3, '0')}.go`);
    fs.writeFileSync(p, (funcHeavy ? heavyBody : `${cleanHead}\n${filler}`) + '\n');
    paths.push(p);
  }
  const list = path.join(dir, 'paths.txt');
  fs.writeFileSync(list, paths.join('\n') + '\n');
  return list;
}

const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'hg-bench-'));
try {
  const results = [
    bench('headgatectl review --sample --dry-run', ['review', '--sample', '--dry-run']),
    bench('headgatectl check-runtime-deps --root .', ['check-runtime-deps', '--root', '.']),
    bench('headgatectl parity --fixtures ...', ['parity', '--fixtures', '.github/headgate/tests/golden/fixtures']),
    bench('headgatectl preflight --path .../main.rs', ['preflight', '--path', 'tools/headgatectl/src/main.rs'], true),
    bench('500-file Go preflight (clean ~90k LOC)', ['preflight', '--paths-file', makeCorpus(path.join(tmp, 'clean'), false)], true),
    bench('500-file Go preflight (func-heavy ~92.5k LOC)', ['preflight', '--paths-file', makeCorpus(path.join(tmp, 'heavy'), true)], true),
  ];
  if (asJson) console.log(JSON.stringify(results, null, 2));
  else {
    console.log('| Benchmark | Median | Min | Max | Inner |');
    console.log('| :--- | :---: | :---: | :---: | :---: |');
    for (const r of results) console.log(`| ${r.label} | ${r.medianMs.toFixed(2)} ms | ${r.minMs.toFixed(2)} ms | ${r.maxMs.toFixed(2)} ms | ${r.internalMedianMs !== undefined ? r.internalMedianMs.toFixed(2) + ' ms' : '—'} |`);
  }
} finally {
  fs.rmSync(tmp, { recursive: true, force: true });
}
