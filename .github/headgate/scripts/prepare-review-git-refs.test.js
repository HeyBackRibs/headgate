#!/usr/bin/env node
'use strict';

const test = require('node:test');
const assert = require('node:assert/strict');
const {
  fetchBaseRefName,
  prepareReviewGitRefs,
} = require('./prepare-review-git-refs');

const expected = {
  repository: 'example-org/web-app',
  prNumber: 4142,
  headSha: '2984df7788344d8e9d8752c95c2ab67894294aa7',
};

test('fetches the PR base ref with gh', () => {
  const calls = [];
  const baseRef = fetchBaseRefName(expected, (args) => {
    calls.push(args);
    return 'main\n';
  });

  assert.equal(baseRef, 'main');
  assert.deepEqual(calls[0], [
    'pr',
    'view',
    '4142',
    '--repo',
    'example-org/web-app',
    '--json',
    'baseRefName',
    '-q',
    '.baseRefName',
  ]);
});

test('prepares local base refs for common Claude git commands', () => {
  const calls = [];
  const result = prepareReviewGitRefs({
    expected,
    gh: () => 'main\n',
    git: (args) => {
      calls.push(args);
      if (args.join(' ') === 'rev-parse --verify HEAD^{commit}') {
        return `${expected.headSha}\n`;
      }
      return '';
    },
  });

  assert.equal(result.baseRef, 'main');
  assert.deepEqual(calls, [
    ['check-ref-format', '--branch', 'main'],
    ['rev-parse', '--verify', 'HEAD^{commit}'],
    ['fetch', '--no-tags', 'origin', '+refs/heads/main:refs/remotes/origin/main'],
    ['update-ref', 'refs/heads/main', 'refs/remotes/origin/main'],
  ]);
});

test('supports base branch names with slashes', () => {
  const calls = [];
  prepareReviewGitRefs({
    expected,
    gh: () => 'release/2026-05\n',
    git: (args) => {
      calls.push(args);
      if (args.join(' ') === 'rev-parse --verify HEAD^{commit}') {
        return `${expected.headSha}\n`;
      }
      return '';
    },
  });

  assert(calls.some((args) => args.includes('+refs/heads/release/2026-05:refs/remotes/origin/release/2026-05')));
  assert(calls.some((args) => args.join(' ') === 'update-ref refs/heads/release/2026-05 refs/remotes/origin/release/2026-05'));
});

test('fails before fetching when the checkout HEAD is wrong', () => {
  assert.throws(() => prepareReviewGitRefs({
    expected,
    gh: () => 'main\n',
    git: (args) => {
      if (args.join(' ') === 'rev-parse --verify HEAD^{commit}') {
        return 'wrong\n';
      }
      return '';
    },
  }), /review checkout HEAD mismatch/);
});
