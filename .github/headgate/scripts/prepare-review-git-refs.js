#!/usr/bin/env node
'use strict';

const { spawnSync } = require('node:child_process');

function runCommand(command, args, options = {}) {
  const child = spawnSync(command, args, {
    encoding: 'utf8',
    stdio: options.capture ? ['ignore', 'pipe', 'pipe'] : 'inherit',
  });
  if (child.error) {
    throw child.error;
  }
  if (child.status !== 0) {
    const stderr = child.stderr ? `: ${child.stderr}` : '';
    throw new Error(`${command} ${args.join(' ')} exited with status ${child.status}${stderr}`);
  }
  return child.stdout || '';
}

function expectedFromEnv() {
  const repository = process.env.GITHUB_REPOSITORY;
  const prNumber = process.env.PR_NUMBER;
  const headSha = process.env.HEAD_SHA;
  if (!repository || !prNumber || !headSha) {
    throw new Error('GITHUB_REPOSITORY, PR_NUMBER, and HEAD_SHA are required');
  }
  return { repository, prNumber, headSha };
}

function fetchBaseRefName(expected, gh = (args) => runCommand('gh', args, { capture: true })) {
  return gh([
    'pr',
    'view',
    String(expected.prNumber),
    '--repo',
    expected.repository,
    '--json',
    'baseRefName',
    '-q',
    '.baseRefName',
  ]).trim();
}

function validateBaseRefName(baseRef, git = (args) => runCommand('git', args, { capture: true })) {
  if (!baseRef || typeof baseRef !== 'string') {
    throw new Error('PR base ref is required');
  }
  if (baseRef.startsWith('-')) {
    throw new Error(`invalid PR base ref ${JSON.stringify(baseRef)}`);
  }
  git(['check-ref-format', '--branch', baseRef]);
}

function assertHead(expected, git = (args) => runCommand('git', args, { capture: true })) {
  const actual = git(['rev-parse', '--verify', 'HEAD^{commit}']).trim();
  if (actual !== expected.headSha) {
    throw new Error(`review checkout HEAD mismatch: expected ${expected.headSha}, got ${actual}`);
  }
}

function prepareReviewGitRefs(options = {}) {
  const expected = options.expected || expectedFromEnv();
  const git = options.git || ((args, opts = {}) => runCommand('git', args, opts));
  const gh = options.gh || ((args) => runCommand('gh', args, { capture: true }));
  const baseRef = options.baseRef || process.env.BASE_REF || fetchBaseRefName(expected, gh);

  validateBaseRefName(baseRef, (args) => git(args, { capture: true }));
  assertHead(expected, (args) => git(args, { capture: true }));

  git([
    'fetch',
    '--no-tags',
    'origin',
    `+refs/heads/${baseRef}:refs/remotes/origin/${baseRef}`,
  ]);
  git(['update-ref', `refs/heads/${baseRef}`, `refs/remotes/origin/${baseRef}`]);

  console.log(`::notice::HeadGate review git refs prepared: ${baseRef}, origin/${baseRef}, HEAD=${expected.headSha}`);
  return { baseRef };
}

function run() {
  prepareReviewGitRefs();
}

if (require.main === module) {
  try {
    run();
  } catch (error) {
    console.error(`::error::HeadGate review git ref preparation failed: ${error.message}`);
    process.exit(65);
  }
}

module.exports = {
  runCommand,
  expectedFromEnv,
  fetchBaseRefName,
  validateBaseRefName,
  assertHead,
  prepareReviewGitRefs,
};
