#!/usr/bin/env node
'use strict';

// Prompt-surface consistency (slice 3): the lens + wiring + convention rules must not drift
// between the files each route actually reads (fast = buildPrompt only; standard/deep = common +
// their own file; conventions ride review_context for every route).

const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');

const read = (p) => fs.readFileSync(path.join(__dirname, '..', p), 'utf8');

test('every deep-route surface carries the lens and wiring rules', () => {
  const common = read('prompts/common.md');
  assert.match(common, /static reachability is not\s+sufficient/i);
  assert.match(common, /Never assert test adequacy/);
  assert.match(read('prompts/standard.md'), /Coverage Lenses/);
  const deep = read('prompts/deep.md');
  assert.match(deep, /Behavior parity/);
  assert.match(deep, /Sibling parity/);
  assert.match(deep, /Test wiring/);
  assert.match(read('.claude/rules/impact-chain.md'), /lifecycle restructures/);
});

test('the fast route carries its own short rules (it reads no prompt files)', () => {
  const fast = fs.readFileSync(path.join(__dirname, 'run-fast-review.js'), 'utf8');
  assert.match(fast, /Behavior-Parity or Sibling-Parity lens sections/);
  assert.match(fast, /Never assert test adequacy/);
});

test('conventions are documented as context-carried for every round and route', () => {
  const protocol = read('.claude/rules/review-protocol.md');
  assert.match(protocol, /## Org Conventions \(every round, every route\)/);
  assert.match(protocol, /additional_rules/);
});
