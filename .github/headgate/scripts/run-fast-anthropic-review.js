#!/usr/bin/env node
'use strict';

// Backwards-compatible shim preserving the legacy entrypoint and module exports.
// New callers should use ./run-fast-review.js directly.
const fastReview = require('./run-fast-review');

if (require.main === module) {
  fastReview.run({ provider: 'anthropic' }).catch((error) => {
    console.error(`::error::HeadGate fast review failed: ${error.message}`);
    process.exit(65);
  });
}

module.exports = fastReview;
