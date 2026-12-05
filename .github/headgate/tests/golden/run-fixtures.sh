#!/usr/bin/env bash
set -euo pipefail

# Thin wrapper over `headgatectl parity` (the single source of truth). The Rust parity command now
# subsumes every check this script used to perform (id kebab-case, source PR/url match, expected enum
# membership, required coverage incl. workflow_load_recovery) AND executes the decision engine /
# emits the ownership + documentation manifest. Keeping the validation in two places would let them
# drift, so the shell no longer re-implements it. Fails closed: if neither an installed headgatectl
# nor cargo is available, this exits non-zero rather than silently passing.

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
FIXTURES_DIR="$ROOT/fixtures"
REPO_ROOT="$(cd "$ROOT/../../../.." && pwd)"
MANIFEST="$REPO_ROOT/tools/headgatectl/Cargo.toml"

# Accept (and ignore) a legacy --json flag; parity always emits JSON now.
if [ "${1:-}" != "" ] && [ "${1:-}" != "--json" ]; then
  echo "FAIL: unknown argument: $1" >&2
  exit 2
fi

[ -d "$FIXTURES_DIR" ] || { echo "FAIL: missing fixtures directory: $FIXTURES_DIR" >&2; exit 2; }

run_parity() {
  # Prefer building from THIS worktree (cargo + manifest) so we never run a stale installed
  # headgatectl that could carry an older parity implementation. Fall back to an installed
  # headgatectl only when there is no manifest (running outside a repo checkout).
  if command -v cargo >/dev/null 2>&1 && [ -f "$MANIFEST" ]; then
    cargo run --quiet --manifest-path "$MANIFEST" -- parity --fixtures "$FIXTURES_DIR"
  elif command -v headgatectl >/dev/null 2>&1; then
    headgatectl parity --fixtures "$FIXTURES_DIR"
  else
    echo "FAIL: neither 'cargo' (with $MANIFEST) nor 'headgatectl' is available to run parity (failing closed)" >&2
    return 2
  fi
}

# Propagate the parity exit code (no `|| true`); a parity failure fails this script.
if ! run_parity; then
  echo "FAIL: headgatectl parity rejected the golden fixtures" >&2
  exit 1
fi

echo "PASS: headgatectl parity validated the HeadGate golden behavior fixtures"
