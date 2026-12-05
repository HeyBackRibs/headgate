#!/usr/bin/env node
'use strict';

const test = require('node:test');
const assert = require('node:assert/strict');
const { staleActionsChangeRequests } = require('./cleanup-stale-actions-reviews');

test('finds only stale github-actions change-request reviews', () => {
  const reviews = [
    {
      id: 1,
      state: 'CHANGES_REQUESTED',
      commit_id: 'old',
      user: { login: 'github-actions[bot]' },
    },
    {
      id: 2,
      state: 'CHANGES_REQUESTED',
      commit_id: 'head',
      user: { login: 'github-actions[bot]' },
    },
    {
      id: 3,
      state: 'APPROVED',
      commit_id: 'old',
      user: { login: 'github-actions[bot]' },
    },
    {
      id: 4,
      state: 'CHANGES_REQUESTED',
      commit_id: 'old',
      user: { login: 'headgate-code-reviewer[bot]' },
    },
  ];

  assert.deepEqual(staleActionsChangeRequests(reviews, 'head').map((review) => review.id), [1]);
});
