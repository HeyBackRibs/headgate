#!/usr/bin/env bash
set -euo pipefail

ROOT="${CHECK_HEADGATE_RUNTIME_ROOT:-$(git rev-parse --show-toplevel 2>/dev/null || pwd)}"

runtime_files=(
  ".github/workflows/headgate.yml"
  ".github/workflows/headgate-feedback.yml"
  ".github/workflows/headgate-human-gate.yml"
  ".github/workflows/review.yml"
  ".github/workflows/feedback.yml"
  ".github/workflows/human-gate.yml"
  ".github/actions/headgate-auth/action.yml"
  ".github/actions/headgate-review-setup/action.yml"
  ".github/actions/headgate-runtime/action.yml"
)

violations=0

check_pattern() {
  local file="$1"
  local pattern="$2"
  local message="$3"
  local allow_pattern="${4:-}"

  if grep -nE "$pattern" "$ROOT/$file" >/tmp/headgate-runtime-deps-match.$$ 2>/dev/null; then
    while IFS= read -r match; do
      if [ -n "$allow_pattern" ] && printf '%s\n' "$match" | grep -qE "$allow_pattern"; then
        continue
      fi
      printf '%s:%s: %s\n' "$file" "$match" "$message" >&2
      violations=$((violations + 1))
    done < /tmp/headgate-runtime-deps-match.$$
  fi
  rm -f /tmp/headgate-runtime-deps-match.$$
}

check_remote_runtime_checkout() {
  local file="$1"

  awk '
    /^[[:space:]]*-[[:space:]]*(name|uses):/ {
      flush()
      start = NR
      block = $0 "\n"
      next
    }
    {
      if (block != "") {
        block = block $0 "\n"
      }
    }
    END {
      flush()
    }
    function flush() {
      if (block ~ /repository:[[:space:]]*[A-Za-z0-9_.-]+\/[A-Za-z0-9_.-]+/ &&
          block !~ /repository:[[:space:]]*HeyBackRibs\/headgate([[:space:]]|$)/ &&
          (block ~ /sparse-checkout:[[:space:]]*apps\/headgate/ ||
           block ~ /path:[[:space:]]*\.headgate-src/ ||
           block ~ /path:[[:space:]]*headgate([[:space:]]|$)/)) {
        printf "%d:%s", start, block
      }
      block = ""
    }
  ' "$ROOT/$file" >/tmp/headgate-runtime-deps-checkout.$$

  if [ -s /tmp/headgate-runtime-deps-checkout.$$ ]; then
    printf '%s: remote HeadGate runtime checkout from external repository is forbidden\n' "$file" >&2
    cat /tmp/headgate-runtime-deps-checkout.$$ >&2
    violations=$((violations + 1))
  fi
  rm -f /tmp/headgate-runtime-deps-checkout.$$
}

for file in "${runtime_files[@]}"; do
  [ -f "$ROOT/$file" ] || continue

  check_pattern \
    "$file" \
    'uses:[[:space:]]*[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+/\.github/workflows/headgate-[^[:space:]]*@main' \
    "HeadGate runtime must not call external floating headgate-* workflows at @main" \
    'uses:[[:space:]]*HeyBackRibs/headgate/'

  check_pattern \
    "$file" \
    'uses:[[:space:]]*[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+/apps/headgate-auth@main' \
    "HeadGate runtime must use the local .github/actions/headgate-auth or HeyBackRibs/headgate action" \
    'uses:[[:space:]]*HeyBackRibs/headgate/'

  check_pattern \
    "$file" \
    'secrets\.ACCESS_TOKEN' \
    "HeadGate runtime must not fall back to broad ACCESS_TOKEN credentials"

  check_remote_runtime_checkout "$file"
done

if [ "$violations" -gt 0 ]; then
  printf 'Forbidden HeadGate runtime dependency references found: %d\n' "$violations" >&2
  exit 1
fi

printf 'HeadGate runtime dependency guard passed.\n'
