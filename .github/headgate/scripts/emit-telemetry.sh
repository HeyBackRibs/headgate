#!/usr/bin/env bash
# Emits per-review HeadGate telemetry to Datadog (v2 series API).
#
# Fail-open BY DESIGN: telemetry must never fail, delay, or influence the review gate. Every exit
# path is `exit 0`. Without HEADGATE_DD_API_KEY this is a no-op.
#
# Security posture:
#   - The payload is built exclusively with `jq -n --arg` — no env value is ever interpolated into
#     JSON or shell text, so hostile values cannot break the payload or execute.
#   - Tag values are whitelisted to [A-Za-z0-9_.:/-]; anything else becomes "unknown". The tag set
#     is fixed and machine-valued (no branch names, titles, logins, or free text).
#   - The endpoint is constructed from a DD_SITE enum; values outside the enum fall back to the
#     default site. A raw DD_URL override is honored ONLY in dry-run mode (tests), so
#     attacker-influenced env can never redirect the key or payload off-domain.
set -uo pipefail

notice() { echo "::notice::HeadGate telemetry: $*"; }

if [ -z "${HEADGATE_DD_API_KEY:-}" ] && [ "${HEADGATE_TELEMETRY_DRY_RUN:-0}" != "1" ]; then
  notice "HEADGATE_DD_API_KEY not set; skipping (no-op)"
  exit 0
fi

command -v jq >/dev/null 2>&1 || { notice "jq unavailable; skipping"; exit 0; }

# ---- endpoint (site enum -> constructed URL; raw override only in dry-run) ----
case "${DD_SITE:-datadoghq.com}" in
  datadoghq.com|datadoghq.eu|us3.datadoghq.com|us5.datadoghq.com|ap1.datadoghq.com|ddog-gov.com)
    SITE="${DD_SITE:-datadoghq.com}" ;;
  *)
    SITE="datadoghq.com" ;;
esac
ENDPOINT="https://api.${SITE}/api/v2/series"
if [ "${HEADGATE_TELEMETRY_DRY_RUN:-0}" = "1" ] && [ -n "${DD_URL:-}" ]; then
  ENDPOINT="$DD_URL"
fi

# ---- tag sanitization: whitelist or "unknown"; empty stays "unknown" ----
tag() {
  local value="${1:-}"
  if [ -z "$value" ]; then
    echo "unknown"
  elif printf '%s' "$value" | LC_ALL=C grep -Eq '^[A-Za-z0-9_.:/-]+$'; then
    printf '%s' "$value"
  else
    echo "unknown"
  fi
}

# ---- numeric coercion: anything non-numeric becomes 0 ----
num() {
  local value="${1:-}"
  if printf '%s' "$value" | LC_ALL=C grep -Eq '^-?[0-9]+(\.[0-9]+)?$'; then
    printf '%s' "$value"
  else
    echo "0"
  fi
}

NOW=$(date +%s)

REPO=$(tag "${TELEMETRY_REPO:-}")
PR_NUMBER=$(tag "${TELEMETRY_PR_NUMBER:-}")
RISK_TIER=$(tag "${TELEMETRY_RISK_TIER:-}")
ROUTE=$(tag "${TELEMETRY_ROUTE:-}")
COMPLEXITY=$(tag "${TELEMETRY_COMPLEXITY:-}")
MODEL=$(tag "${TELEMETRY_MODEL:-}")
EVENT_NAME=$(tag "${TELEMETRY_EVENT_NAME:-}")
GATE_STATE=$(tag "${TELEMETRY_GATE_STATE:-}")
JOB_RESULT=$(tag "${TELEMETRY_JOB_RESULT:-}")
FAST_OUTCOME=$(tag "${TELEMETRY_FAST_OUTCOME:-}")
DEEP_OUTCOME=$(tag "${TELEMETRY_DEEP_OUTCOME:-}")
SECURITY_OUTCOME=$(tag "${TELEMETRY_SECURITY_OUTCOME:-}")
RECOVERY=$(tag "${TELEMETRY_RECOVERY:-false}")

COST=$(num "${TELEMETRY_ESTIMATED_COST_USD:-}")
DIFF_LINES=$(num "${TELEMETRY_DIFF_LINES:-}")
REVIEW_FILES=$(num "${TELEMETRY_REVIEW_FILES:-}")
SECURITY_FILES=$(num "${TELEMETRY_SECURITY_FILES:-}")

# duration: only when started_at is a plausible epoch (never fabricate)
DURATION=""
STARTED_AT=$(num "${TELEMETRY_STARTED_AT:-}")
if [ "$STARTED_AT" != "0" ] && [ "$STARTED_AT" -le "$NOW" ] 2>/dev/null; then
  DURATION=$((NOW - STARTED_AT))
fi

# counters
TIMEOUT_COUNT=0
[ "$JOB_RESULT" != "success" ] && [ "$JOB_RESULT" != "unknown" ] && [ "$JOB_RESULT" != "skipped" ] && TIMEOUT_COUNT=1
ROUTE_FAILURES=0
for outcome in "$FAST_OUTCOME" "$DEEP_OUTCOME" "$SECURITY_OUTCOME"; do
  [ "$outcome" = "failure" ] && ROUTE_FAILURES=$((ROUTE_FAILURES + 1))
done
RECOVERY_COUNT=0
[ "$RECOVERY" = "true" ] && RECOVERY_COUNT=1

# ---- payload: jq -n only; type enum ints (1=count, 3=gauge); values are numbers ----
PAYLOAD=$(jq -n \
  --argjson now "$NOW" \
  --arg repo "$REPO" --arg pr "$PR_NUMBER" --arg tier "$RISK_TIER" --arg route "$ROUTE" \
  --arg complexity "$COMPLEXITY" --arg model "$MODEL" --arg event "$EVENT_NAME" \
  --arg gate "$GATE_STATE" --arg job_result "$JOB_RESULT" \
  --arg fast "$FAST_OUTCOME" --arg deep "$DEEP_OUTCOME" --arg security "$SECURITY_OUTCOME" \
  --argjson cost "$COST" --argjson diff_lines "$DIFF_LINES" \
  --argjson review_files "$REVIEW_FILES" --argjson security_files "$SECURITY_FILES" \
  --argjson timeout_count "$TIMEOUT_COUNT" --argjson route_failures "$ROUTE_FAILURES" \
  --argjson recovery_count "$RECOVERY_COUNT" \
  --arg duration "${DURATION}" '
  ([
    "repo:" + $repo, "pr_number:" + $pr, "risk_tier:" + $tier, "route:" + $route,
    "complexity:" + $complexity, "model:" + $model, "event_name:" + $event,
    "gate_state:" + $gate, "job_result:" + $job_result,
    "fast_outcome:" + $fast, "deep_outcome:" + $deep, "security_outcome:" + $security
  ]) as $tags |
  {
    series: ([
      { metric: "headgate.review.run",                type: 1, points: [{timestamp: $now, value: 1}],                tags: $tags },
      { metric: "headgate.review.estimated_cost_usd", type: 3, points: [{timestamp: $now, value: $cost}],            tags: $tags },
      { metric: "headgate.review.diff_lines",         type: 3, points: [{timestamp: $now, value: $diff_lines}],      tags: $tags },
      { metric: "headgate.review.review_files",       type: 3, points: [{timestamp: $now, value: $review_files}],    tags: $tags },
      { metric: "headgate.review.security_files",     type: 3, points: [{timestamp: $now, value: $security_files}],  tags: $tags },
      { metric: "headgate.review.timeout",            type: 1, points: [{timestamp: $now, value: $timeout_count}],   tags: $tags },
      { metric: "headgate.review.route_failure",      type: 1, points: [{timestamp: $now, value: $route_failures}],  tags: $tags },
      { metric: "headgate.review.recovery_invoked",   type: 1, points: [{timestamp: $now, value: $recovery_count}],  tags: $tags }
    ] + (if $duration == "" then [] else
      [{ metric: "headgate.review.duration_seconds",  type: 3, points: [{timestamp: $now, value: ($duration|tonumber)}], tags: $tags }]
    end))
  }') || { notice "payload construction failed; skipping"; exit 0; }

if [ "${HEADGATE_TELEMETRY_DRY_RUN:-0}" = "1" ]; then
  printf '%s\n' "$PAYLOAD"
  exit 0
fi

if curl --silent --show-error --fail --max-time 10 \
  -H "Content-Type: application/json" \
  -H "DD-API-KEY: ${HEADGATE_DD_API_KEY}" \
  -X POST "$ENDPOINT" \
  -d "$PAYLOAD" >/dev/null 2>&1; then
  notice "emitted to ${SITE}"
else
  notice "emit failed (non-blocking); continuing"
fi

exit 0
