'use strict';

const test = require('node:test');
const assert = require('node:assert/strict');

const diagnostics = require('./gh-diagnostics');

test('module exports the diagnostics helper functions', () => {
  assert.equal(typeof diagnostics.dumpGhDiagnostics, 'function');
  assert.equal(typeof diagnostics.ghApiWithDiagnostics, 'function');
});

test('dumpGhDiagnostics never throws even when gh is missing', () => {
  // Force PATH to a directory where gh definitely doesn't exist so
  // spawnSync('gh', ...) fails. The helper must still complete cleanly --
  // it's called after a failure has already happened and must not mask
  // the original error.
  const originalPath = process.env.PATH;
  process.env.PATH = '/nonexistent';
  try {
    assert.doesNotThrow(() => diagnostics.dumpGhDiagnostics('test label'));
  } finally {
    process.env.PATH = originalPath;
  }
});
