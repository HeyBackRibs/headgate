#!/usr/bin/env bash
set -euo pipefail

# `run-fixtures.sh` is the single source of truth for parity: it builds and runs `headgatectl
# parity` from this worktree, fails closed, and emits the ownership + documentation manifest.
# This wrapper used to diff a SECOND `headgatectl parity` run against run-fixtures.sh's output,
# but since #70 made run-fixtures.sh a thin wrapper over the same binary that comparison became
# tautological — the two outputs only ever differed by run-fixtures.sh's trailing PASS banner, so
# the diff (and this check) failed on every PR. Delegate to the single source of truth instead.
exec "$(cd "$(dirname "${BASH_SOURCE[0]}")/../golden" && pwd)/run-fixtures.sh"
