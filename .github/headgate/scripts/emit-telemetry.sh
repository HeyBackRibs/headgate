#!/usr/bin/env bash
set -uo pipefail
notice() { echo "::notice::HeadGate telemetry: $*"; }
[ -z "${HEADGATE_DD_API_KEY:-}" ] && [ "${HEADGATE_TELEMETRY_DRY_RUN:-0}" != "1" ] && { notice "HEADGATE_DD_API_KEY not set; skipping (no-op)"; exit 0; }
command -v jq >/dev/null 2>&1 || { notice "jq unavailable; skipping"; exit 0; }
case "${DD_SITE:-datadoghq.com}" in
  datadoghq.com|datadoghq.eu|us3.datadoghq.com|us5.datadoghq.com|ap1.datadoghq.com|ddog-gov.com) SITE="${DD_SITE:-datadoghq.com}" ;;
  *) SITE="datadoghq.com" ;;
esac
ENDPOINT="https://api.${SITE}/api/v2/series"
[ "${HEADGATE_TELEMETRY_DRY_RUN:-0}" = "1" ] && [ -n "${DD_URL:-}" ] && ENDPOINT="$DD_URL"
tag() { [ -n "${1:-}" ] && printf '%s' "$1" | LC_ALL=C grep -Eq '^[A-Za-z0-9_.:/-]+$' && printf '%s' "$1" || echo "unknown"; }
num() { printf '%s' "${1:-}" | LC_ALL=C grep -Eq '^-?[0-9]+(\.[0-9]+)?$' && printf '%s' "$1" || echo "0"; }
NOW=$(date +%s); START=$(num "${TELEMETRY_STARTED_AT:-}"); DUR=""; [ "$START" != "0" ] && [ "$START" -le "$NOW" ] 2>/dev/null && DUR=$((NOW - START))
JR=$(tag "${TELEMETRY_JOB_RESULT:-}"); TO=0; [ "$JR" != "success" ] && [ "$JR" != "unknown" ] && [ "$JR" != "skipped" ] && TO=1
RF=0; for o in "$(tag "${TELEMETRY_FAST_OUTCOME:-}")" "$(tag "${TELEMETRY_DEEP_OUTCOME:-}")" "$(tag "${TELEMETRY_SECURITY_OUTCOME:-}")"; do [ "$o" = "failure" ] && RF=$((RF + 1)); done
RC=0; [ "$(tag "${TELEMETRY_RECOVERY:-false}")" = "true" ] && RC=1
PAYLOAD=$(jq -n --argjson now "$NOW" \
  --arg repo "$(tag "${TELEMETRY_REPO:-}")" --arg pr "$(tag "${TELEMETRY_PR_NUMBER:-}")" --arg tier "$(tag "${TELEMETRY_RISK_TIER:-}")" \
  --arg route "$(tag "${TELEMETRY_ROUTE:-}")" --arg complexity "$(tag "${TELEMETRY_COMPLEXITY:-}")" --arg model "$(tag "${TELEMETRY_MODEL:-}")" \
  --arg event "$(tag "${TELEMETRY_EVENT_NAME:-}")" --arg gate "$(tag "${TELEMETRY_GATE_STATE:-}")" --arg job_result "$JR" \
  --arg fast "$(tag "${TELEMETRY_FAST_OUTCOME:-}")" --arg deep "$(tag "${TELEMETRY_DEEP_OUTCOME:-}")" --arg security "$(tag "${TELEMETRY_SECURITY_OUTCOME:-}")" \
  --argjson cost "$(num "${TELEMETRY_ESTIMATED_COST_USD:-}")" --argjson diff_lines "$(num "${TELEMETRY_DIFF_LINES:-}")" \
  --argjson review_files "$(num "${TELEMETRY_REVIEW_FILES:-}")" --argjson security_files "$(num "${TELEMETRY_SECURITY_FILES:-}")" \
  --argjson to "$TO" --argjson rf "$RF" --argjson rc "$RC" --arg duration "$DUR" \
  '["repo:"+$repo,"pr_number:"+$pr,"risk_tier:"+$tier,"route:"+$route,"complexity:"+$complexity,"model:"+$model,"event_name:"+$event,"gate_state:"+$gate,"job_result:"+$job_result,"fast_outcome:"+$fast,"deep_outcome:"+$deep,"security_outcome:"+$security] as $t |
   {series: ([{metric:"headgate.review.run",type:1,points:[{timestamp:$now,value:1}],tags:$t},{metric:"headgate.review.estimated_cost_usd",type:3,points:[{timestamp:$now,value:$cost}],tags:$t},{metric:"headgate.review.diff_lines",type:3,points:[{timestamp:$now,value:$diff_lines}],tags:$t},{metric:"headgate.review.review_files",type:3,points:[{timestamp:$now,value:$review_files}],tags:$t},{metric:"headgate.review.security_files",type:3,points:[{timestamp:$now,value:$security_files}],tags:$t},{metric:"headgate.review.timeout",type:1,points:[{timestamp:$now,value:$to}],tags:$t},{metric:"headgate.review.route_failure",type:1,points:[{timestamp:$now,value:$rf}],tags:$t},{metric:"headgate.review.recovery_invoked",type:1,points:[{timestamp:$now,value:$rc}],tags:$t}] + (if $duration == "" then [] else [{metric:"headgate.review.duration_seconds",type:3,points:[{timestamp:$now,value:($duration|tonumber)}],tags:$t}] end))}') || { notice "payload construction failed; skipping"; exit 0; }
[ "${HEADGATE_TELEMETRY_DRY_RUN:-0}" = "1" ] && { printf '%s\n' "$PAYLOAD"; exit 0; }
curl --silent --show-error --fail --max-time 10 -H "Content-Type: application/json" -H "DD-API-KEY: ${HEADGATE_DD_API_KEY}" -X POST "$ENDPOINT" -d "$PAYLOAD" >/dev/null 2>&1 && notice "emitted to ${SITE}" || notice "emit failed (non-blocking); continuing"
exit 0
