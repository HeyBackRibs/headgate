#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
SCRIPT="$SCRIPT_DIR/check-headgate-runtime-deps.sh"

TMPDIR="$(mktemp -d)"
trap 'rm -rf "$TMPDIR"' EXIT

write_base_tree() {
  rm -rf "$TMPDIR/repo"
  mkdir -p \
    "$TMPDIR/repo/.github/workflows" \
    "$TMPDIR/repo/.github/actions/headgate-auth" \
    "$TMPDIR/repo/docs"

  cat > "$TMPDIR/repo/.github/workflows/headgate.yml" <<'YAML'
name: HeadGate
jobs:
  review:
    uses: ./.github/workflows/review.yml
  auth-check:
    steps:
      - uses: HeyBackRibs/headgate/.github/actions/headgate-auth@main
YAML

  cat > "$TMPDIR/repo/.github/workflows/headgate-feedback.yml" <<'YAML'
name: HeadGate Feedback
jobs:
  detect:
    steps:
      - uses: ./.github/actions/headgate-auth
YAML

  cat > "$TMPDIR/repo/.github/workflows/headgate-human-gate.yml" <<'YAML'
name: HeadGate Human Gate
jobs:
  gate:
    steps:
      - uses: actions/checkout@v6.0.2
YAML

  cat > "$TMPDIR/repo/.github/workflows/deploy.yml" <<'YAML'
name: Deploy
jobs:
  deploy:
    uses: example-org/shared-workflows/.github/workflows/deploy.yml@main
YAML

  cat > "$TMPDIR/repo/.github/actions/headgate-auth/action.yml" <<'YAML'
name: HeadGate Auth
YAML

  cat > "$TMPDIR/repo/docs/headgate-history.md" <<'MD'
Documentation note: example-org/shared-workflows/.github/workflows/headgate-review.yml@main
Documentation note: example-org/shared-workflows/apps/headgate-auth@main
Documentation note: repository: example-org/shared-workflows
MD
}

run_guard() {
  CHECK_HEADGATE_RUNTIME_ROOT="$TMPDIR/repo" "$SCRIPT" >"$TMPDIR/stdout" 2>"$TMPDIR/stderr"
}

expect_fail() {
  local name="$1"
  if run_guard; then
    echo "expected failure: $name" >&2
    exit 1
  fi
}

write_base_tree
run_guard

write_base_tree
cat > "$TMPDIR/repo/.github/workflows/headgate.yml" <<'YAML'
name: HeadGate
jobs:
  review:
    uses: example-org/shared-workflows/.github/workflows/headgate-review.yml@main
YAML
expect_fail "external shared headgate reusable workflow"
grep -q 'headgate-review.yml@main' "$TMPDIR/stderr"

write_base_tree
cat >> "$TMPDIR/repo/.github/workflows/headgate-feedback.yml" <<'YAML'
      - uses: example-org/shared-workflows/apps/headgate-auth@main
YAML
expect_fail "external shared headgate-auth at main"
grep -q 'headgate-auth@main' "$TMPDIR/stderr"

write_base_tree
cat >> "$TMPDIR/repo/.github/workflows/headgate-feedback.yml" <<'YAML'
      env:
        FALLBACK_TOKEN: ${{ secrets.ACCESS_TOKEN }}
YAML
expect_fail "broad PAT fallback"
grep -q 'ACCESS_TOKEN' "$TMPDIR/stderr"

write_base_tree
cat >> "$TMPDIR/repo/.github/workflows/headgate-feedback.yml" <<'YAML'
      - uses: actions/checkout@v6.0.2
        with:
          repository: example-org/shared-workflows
          path: .headgate-src
          sparse-checkout: apps/headgate/knowledge-base
YAML
expect_fail "remote headgate runtime checkout"
grep -q 'repository: example-org/shared-workflows' "$TMPDIR/stderr"

echo "check-headgate-runtime-deps tests passed."
