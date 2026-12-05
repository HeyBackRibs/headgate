pub const PREPARE_SCRIPT: &str = r####"
set -euo pipefail

# Single source of truth for the staged context payload. We write the six
# staged context files directly here so no later cp roundtrip is needed:
#   1. HEADGATE_CONTEXT_DIR if explicitly set (test override or future opt-in).
#   2. $RUNNER_TEMP/headgate-context inside GitHub Actions (matches the path
#      the review-setup composite action and the preflight step expect).
#   3. /tmp when running outside both (unit tests, ad-hoc local invocations).
if [ -n "${HEADGATE_CONTEXT_DIR:-}" ]; then
  CONTEXT_DIR="$HEADGATE_CONTEXT_DIR"
elif [ -n "${RUNNER_TEMP:-}" ]; then
  CONTEXT_DIR="$RUNNER_TEMP/headgate-context"
else
  CONTEXT_DIR="/tmp"
fi
mkdir -p "$CONTEXT_DIR"
export HEADGATE_CONTEXT_DIR="$CONTEXT_DIR"

PR_NUMBER="${INPUT_PR_NUMBER:-${EVENT_PR_NUMBER:-${EVENT_ISSUE_NUMBER:-}}}"
EXCLUDE="*.pb.go,*_grpc.pb.go,*_generated.go,*_gen.go,*_mock.go,go.sum,package-lock.json,yarn.lock,pnpm-lock.yaml,vendor/**,node_modules/**,*.min.js,*.min.css,*.lock"
SEC_PATTERN="(auth/|payment/|billing/|payout/|transfer/|transaction/|security/|middleware/auth|crypto/|secret)|((^|/)(token|jwt|oauth|oidc|saml|permission|rbac|acl|session|credential|password|passwd|login|signin|apikey|api_key|api-key|private_key|private-key|signing|hmac|x509|tls|mtls|cert|certificate|auth|authz|key|keyring|keystore|kms|vault)s?([._/-]|$))"

if [ "$EVENT_NAME" = "workflow_dispatch" ]; then
  echo "::notice::HeadGate recovery dispatch for PR #$PR_NUMBER: $RECOVERY_REASON"
fi

# Resolve SHAs (may be empty for issue_comment triggers)
BASE_SHA="$EVENT_BASE_SHA"
HEAD_SHA="$EVENT_HEAD_SHA"

# For issue_comment triggers, resolve SHAs from the PR
if [ -z "$BASE_SHA" ] || [ -z "$HEAD_SHA" ]; then
  BASE_SHA=$(gh pr view "$PR_NUMBER" --json baseRefOid -q '.baseRefOid' 2>/dev/null || echo "")
  HEAD_SHA=$(gh pr view "$PR_NUMBER" --json headRefOid -q '.headRefOid' 2>/dev/null || echo "")
fi

# ------ Auto-approval opt-in check ------------------------------------------------------------------------------------------------------------
# Read .headgate.yml from the PR's BASE ref (via GitHub API, not the
# workspace). This prevents a PR from self-authorizing by adding the
# file in the same change that would receive auto-approval.
# Fail-closed: fetch/parse error, missing file, missing key, null,
# or any ambiguity --- opt_in=false.
OPT_IN=false
if [ -n "$BASE_SHA" ]; then
  if HEADGATE_BASE=$(gh api "repos/$GITHUB_REPOSITORY/contents/.headgate.yml?ref=$BASE_SHA" --jq '.content' 2>/dev/null | tr -d '\n' | base64 -d 2>/dev/null); then
    if ENABLED=$(printf '%s' "$HEADGATE_BASE" | yq eval '.auto-approval.enabled // false' - 2>/dev/null); then
      if [ "$ENABLED" = "true" ]; then
        OPT_IN=true
      fi
    else
      echo "::warning::HeadGate: .headgate.yml at base exists but yq failed to parse auto-approval.enabled; treating as opt-out"
    fi
  fi
fi
{
  echo "opt_in=$OPT_IN"
} >> "$GITHUB_OUTPUT"
echo "::notice::HeadGate opt_in=$OPT_IN (base=$BASE_SHA)"

# ------ Auto-approval tier configuration ------------------------------------------------------------------
# Parse tier-driven auto-merge, auto-approve, and human-review
# configuration from the same .headgate.yml at BASE SHA. All values
# fail-closed: missing or malformed config --- conservative defaults.
# Tier arrays are normalized to canonical JSON arrays via jq,
# case-insensitive, and filtered to the {R0,R1,R2,R3} enum.
AUTO_MERGE_ENABLED=false
AUTO_MERGE_STRATEGY=squash
AUTO_MERGE_TIERS=null
AUTO_APPROVE_TIERS=null
HUMAN_REVIEW_TIERS=null

if [ "$OPT_IN" = "true" ] && [ -n "${HEADGATE_BASE:-}" ]; then
  RAW_ENABLED=$(printf '%s' "$HEADGATE_BASE" | yq eval '.auto-approval.auto-merge.enabled // false' - 2>/dev/null || echo "false")
  [ "$RAW_ENABLED" = "true" ] && AUTO_MERGE_ENABLED=true

  RAW_STRATEGY=$(printf '%s' "$HEADGATE_BASE" | yq eval '.auto-approval.auto-merge.strategy // "squash"' - 2>/dev/null || echo "squash")
  case "$RAW_STRATEGY" in
    squash|merge|rebase) AUTO_MERGE_STRATEGY="$RAW_STRATEGY" ;;
    *)
      echo "::warning::HeadGate: invalid auto-merge.strategy '$RAW_STRATEGY'; defaulting to squash"
      AUTO_MERGE_STRATEGY=squash
      ;;
  esac

  # Parse tier arrays: emit JSON, validate array type, uppercase,
  # filter to valid enum values. Missing --- "null"; empty --- "[]".
  for PATH_KEY in "auto-merge.tiers:AUTO_MERGE_TIERS" "auto-approve.tiers:AUTO_APPROVE_TIERS" "human-review.tiers:HUMAN_REVIEW_TIERS"; do
    YAML_PATH="${PATH_KEY%%:*}"
    VAR_NAME="${PATH_KEY##*:}"
    RAW=$(printf '%s' "$HEADGATE_BASE" | yq eval -o=json ".auto-approval.${YAML_PATH} // null" - 2>/dev/null || echo "null")
    if [ -z "$RAW" ] || [ "$RAW" = "null" ]; then
      NORMALIZED=null
    else
      NORMALIZED=$(echo "$RAW" | jq -c 'if type != "array" then null else [.[] | tostring | ascii_upcase | select(test("^R[0-3]$"))] end' 2>/dev/null || echo "null")
      [ -z "$NORMALIZED" ] && NORMALIZED=null
    fi
    # Org constitution floor: HeadGate never auto-approves R3 (review-protocol.md Verdict
    # Criteria), and the submission guard enforces it. Sanitize R3 out of auto-approve.tiers
    # loudly so a per-repo config cannot create an impossible (always-guard-rejected) policy.
    if [ "$VAR_NAME" = "AUTO_APPROVE_TIERS" ] && [ "$NORMALIZED" != "null" ] && echo "$NORMALIZED" | jq -e 'index("R3") != null' >/dev/null 2>&1; then
      echo "::warning::HeadGate: auto-approve.tiers includes R3, which the org policy forbids (never approve R3); ignoring R3"
      NORMALIZED=$(echo "$NORMALIZED" | jq -c '[.[] | select(. != "R3")]')
    fi
    eval "$VAR_NAME=\"\$NORMALIZED\""
  done
fi

{
  echo "auto_merge_enabled=$AUTO_MERGE_ENABLED"
  echo "auto_merge_strategy=$AUTO_MERGE_STRATEGY"
  echo "auto_merge_tiers=$AUTO_MERGE_TIERS"
  echo "auto_approve_tiers=$AUTO_APPROVE_TIERS"
  echo "human_review_tiers=$HUMAN_REVIEW_TIERS"
} >> "$GITHUB_OUTPUT"
echo "::notice::HeadGate tier config: auto_merge_enabled=$AUTO_MERGE_ENABLED strategy=$AUTO_MERGE_STRATEGY auto_merge=$AUTO_MERGE_TIERS auto_approve=$AUTO_APPROVE_TIERS human_review=$HUMAN_REVIEW_TIERS"

# ------ Feature-family toggles ---------------------------------------------------------------------------------------------
# Resolve a compact, auditable feature set. Security fails closed:
# normal config and PR labels cannot disable it.
FEATURE_SOURCE=""
if [ -n "${HEADGATE_BASE:-}" ]; then
  FEATURE_SOURCE="$HEADGATE_BASE"
elif [ -f ".headgate.yml" ]; then
  FEATURE_SOURCE="$(cat .headgate.yml)"
fi

DEFAULT_FEATURES='{"security":"required","correctness":"on","concurrency":"on","missing_tests":"on","style_quality":"warn","repo_context":"on","suggestions":"safe_only","exhaustive_ledger":"on"}'
FEATURE_OVERRIDE_NOTES="[]"
RAW_FEATURES="{}"
if [ -n "$FEATURE_SOURCE" ]; then
  RAW_FEATURES=$(printf '%s' "$FEATURE_SOURCE" | yq eval -o=json '.features // {}' - 2>/dev/null || echo "{}")
fi
RAW_FEATURES=$(jq -c 'if type == "object" then . else {} end' <<< "$RAW_FEATURES" 2>/dev/null || echo "{}")

RESOLVED_FEATURES=$(jq -nc --argjson defaults "$DEFAULT_FEATURES" --argjson raw "$RAW_FEATURES" '
  def pick($key; $allowed; $default):
    ($raw[$key] // $default | tostring | ascii_downcase) as $value
    | if ($allowed | index($value)) then $value else $default end;
  {
    security: pick("security"; ["required","on","warn"]; $defaults.security),
    correctness: pick("correctness"; ["on","warn","off"]; $defaults.correctness),
    concurrency: pick("concurrency"; ["on","warn","off"]; $defaults.concurrency),
    missing_tests: pick("missing_tests"; ["on","warn","off"]; $defaults.missing_tests),
    style_quality: pick("style_quality"; ["on","warn","off"]; $defaults.style_quality),
    repo_context: pick("repo_context"; ["on","warn","off"]; $defaults.repo_context),
    suggestions: pick("suggestions"; ["safe_only","on","warn","off"]; $defaults.suggestions),
    exhaustive_ledger: pick("exhaustive_ledger"; ["on","warn","off"]; $defaults.exhaustive_ledger)
  }')

INVALID_FEATURES=$(jq -nc --argjson defaults "$DEFAULT_FEATURES" --argjson raw "$RAW_FEATURES" '
  def allowed:
    {
      security: ["required","on","warn"],
      correctness: ["on","warn","off"],
      concurrency: ["on","warn","off"],
      missing_tests: ["on","warn","off"],
      style_quality: ["on","warn","off"],
      repo_context: ["on","warn","off"],
      suggestions: ["safe_only","on","warn","off"],
      exhaustive_ledger: ["on","warn","off"]
    };
  [($raw | keys_unsorted[]) as $key
    | ($raw[$key] | tostring | ascii_downcase) as $value
    | select(($defaults | has($key) | not) or ((allowed[$key] // []) | index($value) | not))
    | "\($key)=\($value)"
  ]')
if [ "$INVALID_FEATURES" != "[]" ]; then
  echo "::warning::HeadGate: ignored invalid feature modes $INVALID_FEATURES"
  FEATURE_OVERRIDE_NOTES=$(jq -nc --argjson notes "$FEATURE_OVERRIDE_NOTES" --argjson invalid "$INVALID_FEATURES" '$notes + ["ignored_invalid_config=" + ($invalid | join(","))]')
fi

apply_feature_override() {
  local key="$1" value="$2" source="$3"
  [ -z "$value" ] && return 0
  value="$(printf '%s' "$value" | tr '[:upper:]' '[:lower:]')"
  case "$key:$value" in
    security:*)
      echo "::warning::HeadGate: ignoring $source override for security=$value; security is fail-closed"
      FEATURE_OVERRIDE_NOTES=$(jq -nc --argjson notes "$FEATURE_OVERRIDE_NOTES" --arg src "$source" --arg val "$value" '$notes + ["rejected_security_override=" + $src + ":" + $val]')
      ;;
    missing_tests:on|missing_tests:warn|missing_tests:off|style_quality:on|style_quality:warn|style_quality:off)
      RESOLVED_FEATURES=$(jq -c --arg key "$key" --arg value "$value" '.[$key] = $value' <<< "$RESOLVED_FEATURES")
      FEATURE_OVERRIDE_NOTES=$(jq -nc --argjson notes "$FEATURE_OVERRIDE_NOTES" --arg key "$key" --arg value "$value" --arg src "$source" '$notes + ["applied=" + $key + ":" + $value + "@" + $src]')
      ;;
    *)
      echo "::warning::HeadGate: ignoring unsupported $source override $key=$value"
      FEATURE_OVERRIDE_NOTES=$(jq -nc --argjson notes "$FEATURE_OVERRIDE_NOTES" --arg key "$key" --arg value "$value" --arg src "$source" '$notes + ["ignored_override=" + $key + ":" + $value + "@" + $src]')
      ;;
  esac
}

PR_LABELS=$(gh pr view "$PR_NUMBER" --json labels -q '.labels[].name' 2>/dev/null || true)
while IFS= read -r label; do
  case "$label" in
    headgate:missing-tests:on) apply_feature_override "missing_tests" "on" "label" ;;
    headgate:missing-tests:warn) apply_feature_override "missing_tests" "warn" "label" ;;
    headgate:missing-tests:off) apply_feature_override "missing_tests" "off" "label" ;;
    headgate:style-quality:on) apply_feature_override "style_quality" "on" "label" ;;
    headgate:style-quality:warn) apply_feature_override "style_quality" "warn" "label" ;;
    headgate:style-quality:off) apply_feature_override "style_quality" "off" "label" ;;
    headgate:security:*) apply_feature_override "security" "${label##*:}" "label" ;;
  esac
done <<< "$PR_LABELS"

{
  echo "resolved_features=$RESOLVED_FEATURES"
  echo "feature_override_notes=$FEATURE_OVERRIDE_NOTES"
} >> "$GITHUB_OUTPUT"
jq -n \
  --argjson resolved_features "$RESOLVED_FEATURES" \
  --argjson feature_override_notes "$FEATURE_OVERRIDE_NOTES" \
  '{resolved_features: $resolved_features, feature_override_notes: $feature_override_notes}' \
  > "$CONTEXT_DIR/headgate_features.json"
echo "::notice::HeadGate features resolved: $RESOLVED_FEATURES notes=$FEATURE_OVERRIDE_NOTES"

# ------ Parse .headgate.yml (if present) ------
# BASE-REF SEMANTICS (slice 3): all review-shaping config — conventions, focus, exclude and
# security patterns — comes from the PR BASE ref ($HEADGATE_BASE, fetched via the API above), the
# same source the tier/feature config already uses. A PR must never be able to weaken its own
# review rules by editing .headgate.yml in the same PR; convention changes apply to subsequent
# PRs once merged. The workspace file is the fallback ONLY when no base config could be fetched
# (local/test runs without a base ref).
REVIEW_FOCUS=""
ADDITIONAL_RULES=""
REPO_PROVIDER=""
REPO_MODEL=""
if [ -n "$HEADGATE_BASE" ]; then
  echo "::notice::HeadGate: found .headgate.yml, merging per-repo configuration (base ref)"
  REPO_EXCLUDE=$(printf '%s' "$HEADGATE_BASE" | yq eval '.exclude_patterns // ""' - 2>/dev/null) || REPO_EXCLUDE=""
  REPO_SEC=$(printf '%s' "$HEADGATE_BASE" | yq eval '.security_patterns // ""' - 2>/dev/null) || REPO_SEC=""
  REVIEW_FOCUS=$(printf '%s' "$HEADGATE_BASE" | yq eval '.review_focus // ""' - 2>/dev/null) || REVIEW_FOCUS=""
  ADDITIONAL_RULES=$(printf '%s' "$HEADGATE_BASE" | yq eval '.additional_rules // ""' - 2>/dev/null) || ADDITIONAL_RULES=""
  REPO_PROVIDER=$(printf '%s' "$HEADGATE_BASE" | yq eval '.provider // ""' - 2>/dev/null) || REPO_PROVIDER=""
  REPO_MODEL=$(printf '%s' "$HEADGATE_BASE" | yq eval '.model // ""' - 2>/dev/null) || REPO_MODEL=""
elif [ -f ".headgate.yml" ]; then
  echo "::notice::HeadGate: found .headgate.yml, merging per-repo configuration (workspace fallback — no base ref)"
  REPO_EXCLUDE=$(yq eval '.exclude_patterns // ""' .headgate.yml 2>/dev/null) || REPO_EXCLUDE=""
  REPO_SEC=$(yq eval '.security_patterns // ""' .headgate.yml 2>/dev/null) || REPO_SEC=""
  REVIEW_FOCUS=$(yq eval '.review_focus // ""' .headgate.yml 2>/dev/null) || REVIEW_FOCUS=""
  ADDITIONAL_RULES=$(yq eval '.additional_rules // ""' .headgate.yml 2>/dev/null) || ADDITIONAL_RULES=""
  REPO_PROVIDER=$(yq eval '.provider // ""' .headgate.yml 2>/dev/null) || REPO_PROVIDER=""
  REPO_MODEL=$(yq eval '.model // ""' .headgate.yml 2>/dev/null) || REPO_MODEL=""
fi
if [ -n "$HEADGATE_BASE" ] || [ -f ".headgate.yml" ]; then

  # Merge exclude patterns (append to workflow defaults)
  if [ -n "$REPO_EXCLUDE" ]; then
    EXCLUDE="${EXCLUDE},${REPO_EXCLUDE}"
  fi
  # Merge security patterns (OR with workflow defaults)
  if [ -n "$REPO_SEC" ]; then
    SEC_PATTERN="${SEC_PATTERN}|${REPO_SEC}"
  fi
fi

PROVIDER="${INPUT_PROVIDER:-${HEADGATE_PROVIDER:-${REPO_PROVIDER:-}}}"
if [ -z "$PROVIDER" ]; then
  if [ "${HAS_XAI_KEY:-false}" = "true" ] && [ "${HAS_ANTHROPIC_KEY:-false}" != "true" ]; then
    PROVIDER="xai"
  elif [ "${HAS_OPENAI_KEY:-false}" = "true" ] && [ "${HAS_ANTHROPIC_KEY:-false}" != "true" ]; then
    PROVIDER="openai-compatible"
  else
    PROVIDER="anthropic"
  fi
fi
MODEL_OVERRIDE="${HEADGATE_MODEL_OVERRIDE:-${REPO_MODEL:-}}"

# ------ Get changed files ------
# Try gh first (works for PRs), fall back to git diff
if ! gh pr diff "$PR_NUMBER" --name-only > /tmp/all_files.txt 2>/dev/null; then
  git diff --name-only "$BASE_SHA".."$HEAD_SHA" > /tmp/all_files.txt
fi

# Remove empty lines
sed -i '/^$/d' /tmp/all_files.txt

# ------ Build exclusion regex from glob patterns ------
GREP_EXCLUDE=""
IFS=',' read -ra PATTERNS <<< "$EXCLUDE"
for p in "${PATTERNS[@]}"; do
  p=$(echo "$p" | xargs)  # trim whitespace
  [ -z "$p" ] && continue
  # Convert glob to regex: . -> \., ** -> .*, * -> [^/]*
  p=$(echo "$p" | sed 's/\./\\./g' | sed 's/\*\*/.*/g' | sed 's/\*/[^\/]*/g')
  [ -n "$GREP_EXCLUDE" ] && GREP_EXCLUDE="$GREP_EXCLUDE|$p" || GREP_EXCLUDE="$p"
done

# ------ Filter files ------
# Phase 1: Path-based exclusion (lock files, vendor, node_modules, etc.)
if [ -n "$GREP_EXCLUDE" ]; then
  grep -vE "$GREP_EXCLUDE" /tmp/all_files.txt > /tmp/review_files.txt 2>/dev/null || touch /tmp/review_files.txt
  grep -E "$GREP_EXCLUDE" /tmp/all_files.txt > /tmp/path_excluded.txt 2>/dev/null || touch /tmp/path_excluded.txt
else
  cp /tmp/all_files.txt /tmp/review_files.txt
  touch /tmp/path_excluded.txt
fi

# Phase 2: Content-based rescue -- files excluded by path pattern but
# NOT actually generated (no "Code generated" header) get rescued back
# into the review set. This prevents blind spots on hand-written code
# that lives near generated code (e.g., repository/, handler/ files
# matched by overly broad globs like *_gen.go).
touch /tmp/skipped_files.txt
if [ -s /tmp/path_excluded.txt ]; then
  while IFS= read -r file; do
    [ -z "$file" ] && continue
    # Check if file exists and has a "Code generated" marker in first 5 lines
    if [ -f "$file" ] && head -5 "$file" 2>/dev/null | grep -qiE '(Code generated|DO NOT EDIT|auto-generated|GENERATED FILE)'; then
      # Truly generated -- keep excluded
      echo "$file" >> /tmp/skipped_files.txt
    else
      # Not generated (or can't determine) -- rescue into review set
      echo "$file" >> /tmp/review_files.txt
      echo "::notice::HeadGate: rescued $file from exclusion (no generated-code header found)"
    fi
  done < /tmp/path_excluded.txt
fi

REVIEW_COUNT=$(wc -l < /tmp/review_files.txt | xargs)
SKIPPED_COUNT=$(wc -l < /tmp/skipped_files.txt | xargs)
SECURITY_COUNT=$(grep -cE "$SEC_PATTERN" /tmp/review_files.txt 2>/dev/null) || SECURITY_COUNT=0
SEC_FILENAME_COUNT="$SECURITY_COUNT"

# Payment-domain detector. Two layers:
#   - path-segment match: code organized under payment/, billing/, etc.
#   - filename-keyword match: payment-domain code that lives outside those
#     directories (e.g. internal/commands/switch_virtual_card_to_ach.go,
#     internal/domain/funding_attempt.go). Filename keywords cover the
#     concrete AP nouns: bills, funding attempts, payments/charges/refunds,
#     virtual cards, ACH, payouts, transfers, transactions, chargebacks,
#     disputes, and vendor card OTPs.
# Drives:
#   - conditional knowledge-base loading (financial-data, payment-state-
#     machines, payment-security, financial-ui)
#   - risk-tier promotion in the auto-classifier (R1 -> R2 floor when the
#     PR touches payment code)
PAYMENT_PATTERN="(payment/|billing/|payout/|transfer/|transaction/|funding|virtual_card|card_transfer|chargeback|refund|dispute|/bill_|/payment_|/billing_|/payout_|/transfer_|/transaction_|/ach_|_ach|vendor_card_otp)"
PAYMENT_COUNT=$(grep -cE "$PAYMENT_PATTERN" /tmp/review_files.txt 2>/dev/null) || PAYMENT_COUNT=0

# Treat payment-domain touches as security-equivalent for routing. The deep
# review pack already loads payment knowledge via has_payment_paths; bumping
# SECURITY_COUNT here also raises the auto-classified risk tier so a small
# payment change doesn't auto-approve at R1.
if [ "$PAYMENT_COUNT" -gt 0 ] && [ "$SECURITY_COUNT" -eq 0 ]; then
  SECURITY_COUNT="$PAYMENT_COUNT"
  echo "::notice::HeadGate: payment paths promoted security_files=$SECURITY_COUNT (PAYMENT_COUNT=$PAYMENT_COUNT)"
fi

# ------ Language detection ------
HAS_GO=$(grep -cE '\.go$' /tmp/review_files.txt 2>/dev/null) || HAS_GO=0
HAS_TS=$(grep -cE '\.(ts|tsx|jsx)$' /tmp/review_files.txt 2>/dev/null) || HAS_TS=0
{
  echo "review_files=$REVIEW_COUNT"
  echo "skipped_files=$SKIPPED_COUNT"
  echo "security_files=$SECURITY_COUNT"
  echo "has_go=$( [ "$HAS_GO" -gt 0 ] && echo true || echo false )"
  echo "has_frontend=$( [ "$HAS_TS" -gt 0 ] && echo true || echo false )"
  echo "has_payment_paths=$( [ "$PAYMENT_COUNT" -gt 0 ] && echo true || echo false )"
} >> "$GITHUB_OUTPUT"

# ------ Build filtered diff ------
: > /tmp/filtered_diff.patch
while IFS= read -r file; do
  [ -z "$file" ] && continue
  git diff "$BASE_SHA".."$HEAD_SHA" -- "$file" >> /tmp/filtered_diff.patch 2>/dev/null || true
done < /tmp/review_files.txt

DIFF_LINES=$(wc -l < /tmp/filtered_diff.patch | xargs)
{
  echo "diff_lines=$DIFF_LINES"
} >> "$GITHUB_OUTPUT"

# ------ Risk tier detection & auto-classification ------
# Risk-tier resolution. We always re-classify on each HeadGate run so the
# tier tracks the current diff. The previous behavior respected any
# `risk:R[0-3]` label, but HeadGate itself sets that label via the Risk
# Label step -- so a stale label from a prior run (different diff size,
# pre-fix routing) would silently stick on subsequent runs.
#
# Humans can still pin the tier via a separate label namespace,
# `risk-override:R[0-3]`. That label is human-only -- HeadGate never sets
# it -- so it expresses an intentional override rather than a side effect.
# An override at any tier is honored; the governance R3 force below still
# applies.
RISK_TIER=""
RISK_OVERRIDE=$(gh pr view "$PR_NUMBER" --json labels -q '.labels[].name' 2>/dev/null | grep -E '^risk-override:R[0-3]$' | head -1 || true)
if [ -n "$RISK_OVERRIDE" ]; then
  RISK_TIER=$(echo "$RISK_OVERRIDE" | sed 's/risk-override://')
  echo "::notice::HeadGate risk override applied: $RISK_TIER (label=$RISK_OVERRIDE)"
else
  # Prefer a repository-owned risk classifier when the base branch provides
  # the standard classifier structure. The policy is read from BASE_SHA so a PR
  # cannot lower its own tier by editing .github/risk-config.yml or the script.
  if [ -n "$BASE_SHA" ] \
    && git cat-file -e "$BASE_SHA:.github/risk-config.yml" 2>/dev/null \
    && git cat-file -e "$BASE_SHA:.github/scripts/classify-risk.mjs" 2>/dev/null; then
    REPO_CLASSIFIER_CONFIG="/tmp/headgate_repo_risk_config.yml"
    REPO_CLASSIFIER_SCRIPT="/tmp/headgate_repo_classify_risk.mjs"
    REPO_CLASSIFIER_RESULT="/tmp/headgate_repo_risk_result.json"
    REPO_CLASSIFIER_STDERR="/tmp/headgate_repo_risk_stderr.log"

    git show "$BASE_SHA:.github/risk-config.yml" > "$REPO_CLASSIFIER_CONFIG"
    git show "$BASE_SHA:.github/scripts/classify-risk.mjs" > "$REPO_CLASSIFIER_SCRIPT"

    if node "$REPO_CLASSIFIER_SCRIPT" \
      --config "$REPO_CLASSIFIER_CONFIG" \
      --changed-files /tmp/all_files.txt \
      --base-ref "$BASE_SHA" \
      --repo-root . \
      > "$REPO_CLASSIFIER_RESULT" 2> "$REPO_CLASSIFIER_STDERR"; then
      REPO_CLASSIFIER_RISK=$(jq -r '.risk // empty' "$REPO_CLASSIFIER_RESULT" 2>/dev/null || true)
      if [[ "$REPO_CLASSIFIER_RISK" =~ ^R[0-3]$ ]]; then
        RISK_TIER="$REPO_CLASSIFIER_RISK"
        echo "::notice::HeadGate repo risk classifier applied: $RISK_TIER (base=$BASE_SHA)"
      else
        echo "::warning::HeadGate repo risk classifier returned invalid risk '$REPO_CLASSIFIER_RISK'; falling back to heuristic"
      fi
    else
      REPO_CLASSIFIER_ERROR=$(tr '\n' ' ' < "$REPO_CLASSIFIER_STDERR" | cut -c1-500)
      echo "::warning::HeadGate repo risk classifier failed; falling back to heuristic. $REPO_CLASSIFIER_ERROR"
    fi
  fi

  if [ -z "${RISK_TIER:-}" ]; then
    # Auto-classify based on diff size, security files, and file types.
    # R0: docs-only, deps-only, or config-only changes
    # R1: small diff (<200 lines), no security files
    # R2: non-security diff 200-2999 lines, OR any security diff <1500 lines (floor)
    # R3: security diff >=1500 lines, OR any non-security diff >=3000 lines
    # Security floor: any SECURITY_COUNT>0 is at least R2 (never R0/R1). This is an
    # explicit, ordering-robust branch; previously it was implicit via the final else.
    DOCS_ONLY=true
    while IFS= read -r file; do
      [ -z "$file" ] && continue
      case "$file" in
        *.md|*.txt|*.rst|LICENSE*|CHANGELOG*|CODEOWNERS|.gitignore|.editorconfig) ;;
        go.sum|go.mod|package-lock.json|yarn.lock|pnpm-lock.yaml|Gemfile.lock|*.lock) ;;
        .github/workflows/*|.headgate.yml|*.yml|*.yaml|*.toml|*.json) ;;
        *) DOCS_ONLY=false ;;
      esac
    done < /tmp/review_files.txt

    if [ "$DOCS_ONLY" = "true" ]; then
      RISK_TIER="R0"
    elif [ "$SECURITY_COUNT" -gt 0 ]; then
      # Explicit security floor: security-touching code is never R0/R1.
      if [ "$DIFF_LINES" -ge 1500 ]; then
        RISK_TIER="R3"
      else
        RISK_TIER="R2"
      fi
    elif [ "$DIFF_LINES" -lt 200 ]; then
      RISK_TIER="R1"
    elif [ "$DIFF_LINES" -ge 3000 ]; then
      RISK_TIER="R3"
    else
      RISK_TIER="R2"
    fi

    echo "::notice::HeadGate auto-classified risk tier: $RISK_TIER (diff=$DIFF_LINES, security=$SECURITY_COUNT)"
  fi
fi

# ------ Governance denylist ------------------------------------------------------------------------------------------------------------
# Files that control CI/runtime governance, dependency graph, or reviewer
# ownership are forced to R3.
GOVERNANCE_TOUCHED=false
while IFS= read -r file; do
  [ -z "$file" ] && continue
  case "$file" in
    .github/*|.headgate.yml|CODEOWNERS|docs/CODEOWNERS|go.mod)
      GOVERNANCE_TOUCHED=true; break ;;
  esac
done < /tmp/all_files.txt
if [ "$GOVERNANCE_TOUCHED" = "true" ] && [ "$RISK_TIER" != "R3" ]; then
  echo "::notice::HeadGate: governance file touched --- forcing risk_tier=R3 (was $RISK_TIER)"
  RISK_TIER="R3"
fi

{
  echo "risk_tier=$RISK_TIER"
} >> "$GITHUB_OUTPUT"

# ------ Budget mode controller ------
BUDGET_MODE="${INPUT_REVIEW_MODE:-gate}"
if [ "$BUDGET_MODE" = "gate" ] && [ "$EVENT_NAME" != "issue_comment" ] && [ "$REVIEW_COUNT" -gt 0 ]; then
  PROBE_LOG="/tmp/headgate_gate_replay_probe.log"
  if GITHUB_REPOSITORY="$GITHUB_REPOSITORY" \
    PR_NUMBER="$PR_NUMBER" \
    HEAD_SHA="$HEAD_SHA" \
    PREFLIGHT_HAS_BLOCKING=false \
    node "$HEADGATE_RUNTIME/.github/headgate/scripts/ensure-valid-review.js" --probe > "$PROBE_LOG" 2>&1; then
    BUDGET_MODE="gate-replay"
    echo "::notice::HeadGate auto-selected gate-replay: existing current-head valid review ledger found"
  else
    sed 's/^/::debug::/' "$PROBE_LOG" || true
  fi
fi

# ------ Deterministic preflight ------
# Run before budget planning so content-based security findings can promote a
# generic path like internal/api/*.go into the deeper security review route.
PREFLIGHT_FILE="$CONTEXT_DIR/headgate_preflight.json"
if [ "$REVIEW_COUNT" -eq 0 ]; then
  cat > "$PREFLIGHT_FILE" <<'EOF'
{"status":"passed","duration_ms":0,"findings":[],"covered_paths":[],"analyzers":[{"id":"headgate-custom-go-security","status":"passed","duration_ms":0}]}
EOF
  PREFLIGHT_STATUS="passed"
  PREFLIGHT_FINDINGS="0"
  PREFLIGHT_DURATION="0"
elif [ "$BUDGET_MODE" = "gate-replay" ]; then
  cat > "$PREFLIGHT_FILE" <<'EOF'
{"status":"skipped_gate_replay","duration_ms":0,"findings":[],"covered_paths":[],"analyzers":[{"id":"headgate-custom-go-security","status":"skipped_gate_replay","duration_ms":0}]}
EOF
  PREFLIGHT_STATUS="skipped_gate_replay"
  PREFLIGHT_FINDINGS="0"
  PREFLIGHT_DURATION="0"
  echo "::notice::HeadGate preflight skipped for gate-replay mode"
elif "$HEADGATECTL_BIN" preflight --paths-file /tmp/review_files.txt --budget-ms 5000 > "$PREFLIGHT_FILE"; then
  PREFLIGHT_STATUS=$(jq -r '.status // "unknown"' "$PREFLIGHT_FILE" 2>/dev/null || echo "unknown")
  PREFLIGHT_FINDINGS=$(jq -r '.findings | length' "$PREFLIGHT_FILE" 2>/dev/null || echo "0")
  PREFLIGHT_DURATION=$(jq -r '.duration_ms // 0' "$PREFLIGHT_FILE" 2>/dev/null || echo "0")
  echo "::notice::HeadGate preflight: status=$PREFLIGHT_STATUS findings=$PREFLIGHT_FINDINGS duration_ms=$PREFLIGHT_DURATION"
else
  cat > "$PREFLIGHT_FILE" <<'EOF'
{"status":"tool_unavailable","duration_ms":0,"findings":[],"covered_paths":[],"analyzers":[{"id":"headgate-custom-go-security","status":"tool_unavailable","duration_ms":0,"message":"headgatectl preflight failed"}]}
EOF
  PREFLIGHT_STATUS="tool_unavailable"
  PREFLIGHT_FINDINGS="0"
  PREFLIGHT_DURATION="0"
  echo "::warning::HeadGate preflight failed; continuing with LLM review"
fi

PREFLIGHT_SECURITY_FINDINGS=$(jq -r '[.findings[]? | select((.severity | ascii_downcase) == "critical" or (.severity | ascii_downcase) == "high") | select((.rule_id | test("^(SEC|GOSEC)-")) or ((.category // "") == "security"))] | length' "$PREFLIGHT_FILE" 2>/dev/null || echo "0")
if [ "$BUDGET_MODE" != "gate-replay" ] && [ "$PREFLIGHT_SECURITY_FINDINGS" -gt 0 ] && [ "$SECURITY_COUNT" -eq 0 ]; then
  SECURITY_COUNT="$PREFLIGHT_SECURITY_FINDINGS"
  echo "::notice::HeadGate: content security preflight promoted security_files=$SECURITY_COUNT"
fi
echo "security_files=$SECURITY_COUNT" >> "$GITHUB_OUTPUT"

# Slice B defaults (REQ-006): every exit path leaves all four outputs defined;
# the decision block after budget-plan re-emits final values (last-wins).
{
  echo "security_pass_dedup=run"
  echo "security_dedup_reason=none"
  echo "security_diff_hash="
  echo "security_content_gate=not_evaluated"
} >> "$GITHUB_OUTPUT"

# ------ Budget controller ------
BUDGET_ARGS=(
  --mode "$BUDGET_MODE"
  --risk-tier "$RISK_TIER"
  --review-files "$REVIEW_COUNT"
  --skipped-files "$SKIPPED_COUNT"
  --security-files "$SECURITY_COUNT"
  --diff-lines "$DIFF_LINES"
  --resolved-features "$RESOLVED_FEATURES"
  --provider "$PROVIDER"
)
if [ -n "$MODEL_OVERRIDE" ]; then
  BUDGET_ARGS+=(--model-override "$MODEL_OVERRIDE")
fi
if [ "$HAS_GO" -gt 0 ]; then
  BUDGET_ARGS+=(--has-go)
fi
if [ "$HAS_TS" -gt 0 ]; then
  BUDGET_ARGS+=(--has-frontend)
fi

BUDGET_FILE="$CONTEXT_DIR/headgate_budget.json"
"$HEADGATECTL_BIN" --github-output "$GITHUB_OUTPUT" budget-plan "${BUDGET_ARGS[@]}" > "$BUDGET_FILE"

COMPLEXITY=$(jq -r '.complexity' "$BUDGET_FILE")
SHOULD_REVIEW=$(jq -r '.should_review' "$BUDGET_FILE")
MODEL=$(jq -r '.model' "$BUDGET_FILE")
TURNS=$(jq -r '.turns' "$BUDGET_FILE")
TOKEN_BUDGET=$(jq -r '.token_budget' "$BUDGET_FILE")
ESTIMATED_COST_USD=$(jq -r '.estimated_cost_usd' "$BUDGET_FILE")
LATENCY_BUDGET_SECONDS=$(jq -r '.latency_budget_seconds' "$BUDGET_FILE")
REVIEW_TIMEOUT_MINUTES=$(jq -r '.review_timeout_minutes' "$BUDGET_FILE")
LEDGER=$(jq -r '.ledger' "$BUDGET_FILE")
ROUTING_REASONS=$(jq -r '.routing_reasons | join(",")' "$BUDGET_FILE")
if [ "$SHOULD_REVIEW" = "false" ]; then
  SKIP_REASON="no_reviewable_files"
else
  SKIP_REASON="none"
fi

{
  echo "skip_reason=$SKIP_REASON"
  echo "head_sha=$HEAD_SHA"
  echo "pr_number=$PR_NUMBER"
} >> "$GITHUB_OUTPUT"

# ================= Security-pass dedup + content-gate decision (Slice B) =================
# Precedence (§5.6): audit -> promoted -> hash_unavailable -> content-gate -> marker lookup.
# Only hash_match and content-gate `suppress` skip the pass; everything else RUNS.
if [ "$SHOULD_REVIEW" = "true" ] && [ "$BUDGET_MODE" != "gate-replay" ]; then
  SPD_DECISION="run"
  SPD_REASON="none"
  SPD_HASH=""
  SPD_GATE="not_evaluated"

  if [ "$SECURITY_COUNT" -eq 0 ]; then
    # No security pass will fire (security_files == 0); nothing to dedup.
    SPD_REASON="not_applicable"

  elif [ "$BUDGET_MODE" = "audit" ]; then                         # §5.6 order 1 (REQ-014)
    SPD_REASON="audit_mode"

  elif [ "$SEC_FILENAME_COUNT" -eq 0 ]; then                      # §5.6 order 2 (REQ-005, §3.3)
    SPD_REASON="promoted_trigger"

  else
    # ---- Filename-triggered pass: build the sorted trigger-file set (REQ-001) ----
    SEC_TRIGGER_FILES_FILE=/tmp/headgate_sec_trigger_files.txt
    LC_ALL=C grep -E "$SEC_PATTERN" /tmp/review_files.txt 2>/dev/null \
      | LC_ALL=C sort > "$SEC_TRIGGER_FILES_FILE" || : > "$SEC_TRIGGER_FILES_FILE"

    # ---- Compute security_diff_hash (REQ-002/003/004) ----
    HASH_OK=0
    if [ -z "$BASE_SHA" ] || [ -z "$HEAD_SHA" ]; then
      echo "::warning::HeadGate dedup: hash unavailable (empty BASE_SHA/HEAD_SHA)"        # E-HASH-REFS
    elif [ ! -s "$SEC_TRIGGER_FILES_FILE" ]; then
      echo "::warning::HeadGate dedup: hash unavailable (empty trigger set)"              # E-HASH-EMPTYSET
    elif ! command -v sha256sum >/dev/null 2>&1; then
      echo "::warning::HeadGate dedup: hash unavailable (sha256sum missing)"              # E-HASH-TOOL
    else
      # Single pipeline, no swallowed exit codes: build preimage then hash it.
      # errexit-safe capture (script-established idiom): the `|| SPD_DIFF_RC=$?` guard
      # makes the failing group a tested command, so a git failure (e.g. missing fork
      # objects, exit 128) records the code instead of killing the whole prepare step.
      SPD_PREIMAGE=/tmp/headgate_sec_preimage.bin
      SPD_DIFF_RC=0
      {
        printf 'headgate-security-pass:v1\n'
        cat "$SEC_TRIGGER_FILES_FILE"; printf '\n'
        printf -- '--\n'
        # REQ-003: exactly one pinned diff invocation over all trigger paths (sorted).
        # readarray keeps paths as literal pathspecs (no word-splitting / glob).
        readarray -t SPD_PATHS < "$SEC_TRIGGER_FILES_FILE"
        git -c core.quotePath=false -c diff.algorithm=myers \
            -c diff.mnemonicPrefix=false -c diff.noprefix=false \
            diff --no-color --no-ext-diff --full-index --unified=3 \
            "$BASE_SHA".."$HEAD_SHA" -- "${SPD_PATHS[@]}"
      } > "$SPD_PREIMAGE" 2>/dev/null || SPD_DIFF_RC=$?
      if [ "$SPD_DIFF_RC" -ne 0 ]; then
        echo "::warning::HeadGate dedup: hash unavailable (git diff exit $SPD_DIFF_RC)"   # E-HASH-OBJECTS
      elif ! SPD_HASH=$(sha256sum "$SPD_PREIMAGE" 2>/dev/null | cut -d' ' -f1) \
             || ! printf '%s' "$SPD_HASH" | grep -qE '^[0-9a-f]{64}$'; then
        echo "::warning::HeadGate dedup: hash unavailable (sha256 pipeline failure)"      # E-HASH-TOOL
        SPD_HASH=""
      else
        HASH_OK=1
      fi
    fi

    if [ "$HASH_OK" -ne 1 ]; then
      SPD_HASH=""
      SPD_REASON="hash_unavailable"                                # §5.6 order 3 (REQ-004)
    else
      # =========== CONTENT-GATE evaluation (REQ-051..054, §3.5 guardrails) ===========
      SPD_GATE="unavailable"   # fail-open default; a positive suppress must be earned
      if [ "$EVENT_NAME" != "pull_request" ]; then
        :                                                          # E-CGATE-EVENT (REQ-051 g1)
      elif [ ! -f "$PREFLIGHT_FILE" ]; then
        :                                                          # E-CGATE-SCHEMA (report missing)
      else
        SPD_PF_STATUS=$(jq -r '.status // "missing"' "$PREFLIGHT_FILE" 2>/dev/null || echo "__ERR__")
        SPD_HAS_COV=$(jq -e '(.covered_paths | type) == "array"' "$PREFLIGHT_FILE" >/dev/null 2>&1 && echo yes || echo no)
        if [ "$SPD_PF_STATUS" != "passed" ] && [ "$SPD_PF_STATUS" != "completed_with_findings" ]; then
          :                                                        # E-CGATE-ENGINE (REQ-051 g2)
        elif [ "$SPD_HAS_COV" != "yes" ]; then
          :                                                        # E-CGATE-SCHEMA: stale runtime (REQ-051 g3/g4, SC-026)
        else
          # subset check: every trigger file must be in covered_paths (REQ-052, exact string)
          SPD_UNCOV=$(jq -r --rawfile trig "$SEC_TRIGGER_FILES_FILE" '
            (.covered_paths // []) as $cov
            | ($trig | rtrimstr("\n") | split("\n") | map(select(length>0))) as $t
            | [ $t[] | select(. as $p | ($cov | index($p)) | not) ] | length
          ' "$PREFLIGHT_FILE" 2>/dev/null) || SPD_UNCOV="__ERR__"
          # any-severity SEC-/GOSEC- finding on a trigger file (REQ-053, stricter than promotion filter)
          SPD_FIND=$(jq -r --rawfile trig "$SEC_TRIGGER_FILES_FILE" '
            ($trig | rtrimstr("\n") | split("\n") | map(select(length>0))) as $t
            | [ .findings[]?
                | select((.rule_id // "") | test("^(SEC|GOSEC)-"))
                | select(.path as $p | $t | index($p)) ] | length
          ' "$PREFLIGHT_FILE" 2>/dev/null) || SPD_FIND="__ERR__"

          if [ "$SPD_UNCOV" = "__ERR__" ] || [ "$SPD_FIND" = "__ERR__" ]; then
            SPD_GATE="unavailable"                                 # E-CGATE-EVAL (REQ-059)
            echo "::warning::HeadGate content-gate: evaluation error; falling through to dedup"
          elif [ "$SPD_UNCOV" -ne 0 ]; then
            SPD_GATE="uncovered"                                   # E-CGATE-UNCOVERED (REQ-052)
          elif [ "$SPD_FIND" -ne 0 ]; then
            SPD_GATE="findings"                                    # E-CGATE-FINDINGS (REQ-053)
          else
            SPD_GATE="suppress"                                    # every guardrail holds (REQ-054)
          fi
        fi
      fi

      if [ "$SPD_GATE" = "suppress" ]; then                        # §5.6 order 4 (REQ-054)
        SPD_DECISION="skip"; SPD_REASON="content_gated"
        echo "::notice::HeadGate content-gate: suppressing Opus security pass (verdict=suppress, trigger_files=$(wc -l < "$SEC_TRIGGER_FILES_FILE" | xargs), status=$PREFLIGHT_STATUS)"
        {
          echo "## HeadGate Security Pass: suppressed (content-gate)"
          echo "All $(wc -l < "$SEC_TRIGGER_FILES_FILE" | xargs) filename-triggered file(s) are covered production Go with zero deterministic SEC-/GOSEC- findings; Opus pass skipped."
        } >> "$GITHUB_STEP_SUMMARY"
        # NO marker lookup — the API call is saved (§5.6 order 4).
      else
        # ---- Marker lookup (REQ-010..013), only when not suppressed ----
        SPD_COMMENTS=/tmp/headgate_pr_comments.json
        if ! timeout 30 gh api "repos/$GITHUB_REPOSITORY/issues/$PR_NUMBER/comments" \
               --paginate > "$SPD_COMMENTS" 2>/dev/null; then
          SPD_REASON="lookup_failed"                               # §5.6 order 6 (REQ-013, E-LOOKUP-API)
          echo "::warning::HeadGate dedup: marker lookup failed (gh api error/timeout)"
        else
          # Find the matched entry (compact JSON) from a VALID bot registry (REQ-011).
          # Attacker-adjacent input (comment bodies) is parsed entirely inside jq:
          #   - author + type gate; exactly one v1 block ("g" flag collects ALL matches so
          #     the length==1 rule actually enforces itself); fromjson? (no throw); version==1;
          #   - each entry's .h type-guarded (non-string .h would make test() raise ->
          #     permanent lookup_failed) THEN validated against ^[0-9a-f]{64}$ before
          #     comparison to --arg h.
          SPD_MATCH=$(jq -c -r --arg h "$SPD_HASH" '
            [ .[]
              | select(.user.login == "headgate-code-reviewer[bot]" and .user.type == "Bot")
              | .body
              | [ match("(?s)<!--\\s*headgate-security-pass-registry:v1\\s*(.*?)-->"; "g") ] as $blk
              | select(($blk | length) == 1)
              | ($blk[0].captures[0].string | fromjson?)
              | select(type == "object" and .version == 1)
              | .entries[]?
              | select((.h | type) == "string")
              | select(.h | test("^[0-9a-f]{64}$"))
              | select(.h == $h)
            ] | (first // empty)
          ' "$SPD_COMMENTS" 2>/dev/null) || SPD_MATCH="__JQERR__"

          if [ "$SPD_MATCH" = "__JQERR__" ]; then
            SPD_REASON="lookup_failed"                             # E-LOOKUP-API (jq/parse execution error)
            echo "::warning::HeadGate dedup: marker lookup failed (registry parse error)"
          elif [ -n "$SPD_MATCH" ]; then                          # §5.6 order 5 (REQ-012)
            SPD_DECISION="skip"; SPD_REASON="hash_match"
            SPD_RUN=$(printf '%s' "$SPD_MATCH" | jq -r '.run_id // "?"' 2>/dev/null || echo "?")
            SPD_AT=$(printf '%s' "$SPD_MATCH" | jq -r '.completed_at // "?"' 2>/dev/null || echo "?")
            echo "::notice::HeadGate dedup: skipping Opus security pass (hash=${SPD_HASH:0:12} run_id=$SPD_RUN completed_at=$SPD_AT)"
            {
              echo "## HeadGate Security Pass: skipped (dedup)"
              echo "Identical security diff (hash \`${SPD_HASH:0:12}\`) already reviewed in run \`$SPD_RUN\` at \`$SPD_AT\`."
            } >> "$GITHUB_STEP_SUMMARY"
          elif [ "$SPD_GATE" = "uncovered" ]; then                # §5.6 order 7 (REQ-015)
            SPD_REASON="uncovered_domain"
          else                                                    # §5.6 order 8 (REQ-015)
            SPD_REASON="no_marker"
          fi
        fi
      fi
    fi
  fi

  {                                                                # last-wins re-emit (REQ-006)
    echo "security_pass_dedup=$SPD_DECISION"
    echo "security_dedup_reason=$SPD_REASON"
    echo "security_diff_hash=$SPD_HASH"
    echo "security_content_gate=$SPD_GATE"
  } >> "$GITHUB_OUTPUT"
fi
# ================= end Slice B decision block =================

# ------ Observability: step summary + notice annotation ------
echo "::notice::HeadGate budget: mode=$BUDGET_MODE complexity=$COMPLEXITY model=$MODEL turns=$TURNS cost=$ESTIMATED_COST_USD latency=${LATENCY_BUDGET_SECONDS}s timeout=${REVIEW_TIMEOUT_MINUTES}m tokens=$TOKEN_BUDGET reasons=$ROUTING_REASONS"

{
  echo "## HeadGate Prepare"
  echo ""
  echo "| Metric | Value |"
  echo "|--------|-------|"
  echo "| Complexity | \`$COMPLEXITY\` |"
  echo "| Model | \`$MODEL\` |"
  echo "| Turn budget | $TURNS |"
  echo "| Token budget | $TOKEN_BUDGET |"
  echo "| Estimated cost | \`$ESTIMATED_COST_USD\` |"
  echo "| Latency budget | ${LATENCY_BUDGET_SECONDS}s |"
  echo "| Review timeout | ${REVIEW_TIMEOUT_MINUTES}m |"
  echo "| Ledger | \`$LEDGER\` |"
  echo "| Files to review | $REVIEW_COUNT |"
  echo "| Files skipped | $SKIPPED_COUNT |"
  echo "| Security-sensitive files | $SECURITY_COUNT |"
  echo "| Filtered diff lines | $DIFF_LINES |"
  echo "| Risk tier | \`$RISK_TIER\` |"
  echo "| Resolved features | \`$RESOLVED_FEATURES\` |"
  echo "| Feature override notes | \`$FEATURE_OVERRIDE_NOTES\` |"
  if [ -f ".headgate.yml" ]; then
    echo "| Config | \`.headgate.yml\` found |"
  else
    echo "| Config | defaults (no .headgate.yml) |"
  fi
} >> "$GITHUB_STEP_SUMMARY"

# ------ Build structured context document ------
if [ "$SHOULD_REVIEW" = "false" ]; then
  echo "All files excluded. No context document needed."
  exit 0
fi

if [ "$COMPLEXITY" = "replay" ]; then
  CONTEXT_FILE="$CONTEXT_DIR/review_context.md"
  {
    echo "## HeadGate Gate Replay"
    echo ""
    echo "Gate replay skips model review and reuses existing current-head HeadGate reviews for ledger and gate evaluation."
    echo ""
    echo "- **PR:** #${PR_NUMBER}"
    echo "- **HEAD SHA:** \`${HEAD_SHA}\`"
    echo "- **Risk Tier:** \`$RISK_TIER\`"
    echo "- **Files to review:** $REVIEW_COUNT"
  } > "$CONTEXT_FILE"
  echo '{"prior_review_context":{"findings":[],"reconciliation_failed":false}}' > "$CONTEXT_DIR/prior_headgate_context.json"
  echo '{}' > "$CONTEXT_DIR/headgate_repo_context.json"
  echo "::notice::HeadGate gate-replay selected; skipping PR context expansion and model review setup"
  exit 0
fi

CONTEXT_FILE="$CONTEXT_DIR/review_context.md"

# Resolve PR title and author (may need gh for issue_comment triggers)
PR_TITLE="$EVENT_PR_TITLE"
PR_AUTHOR="$EVENT_PR_AUTHOR"
PR_BASE="$EVENT_PR_BASE"
if [ -z "$PR_TITLE" ]; then
  PR_TITLE=$(gh pr view "$PR_NUMBER" --json title -q '.title' 2>/dev/null || echo "Unknown")
  PR_AUTHOR=$(gh pr view "$PR_NUMBER" --json author -q '.author.login' 2>/dev/null || echo "Unknown")
  PR_BASE=$(gh pr view "$PR_NUMBER" --json baseRefName -q '.baseRefName' 2>/dev/null || echo "main")
fi

{
  echo "## PR #${PR_NUMBER}: ${PR_TITLE}"
  echo "**Author:** @${PR_AUTHOR}"
  echo "**Base:** \`${PR_BASE}\`"
  echo "**Complexity:** $COMPLEXITY | **Files:** $REVIEW_COUNT to review, $SKIPPED_COUNT skipped"
  echo "**Risk Tier:** \`$RISK_TIER\`"
  echo "**Security-sensitive files:** $SECURITY_COUNT"
  echo "**Resolved Features:** \`$RESOLVED_FEATURES\`"
  echo "**Feature Override Notes:** \`$FEATURE_OVERRIDE_NOTES\`"
  echo "**Deterministic Preflight:** \`$PREFLIGHT_STATUS\` ($PREFLIGHT_FINDINGS findings, ${PREFLIGHT_DURATION}ms)"
} > "$CONTEXT_FILE"

# PR description (fetch via gh for proper formatting)
PR_BODY=$(gh pr view "$PR_NUMBER" --json body -q '.body' 2>/dev/null || echo "No description provided.")
{
  printf '\n### PR Description\n%s\n' "$PR_BODY"
} >> "$CONTEXT_FILE"

{
  printf '\n### Deterministic Preflight Findings\n'
  jq -r '
    if (.findings | length) == 0 then
      "- No deterministic preflight findings. Status: `" + (.status // "unknown") + "`, duration_ms: `" + ((.duration_ms // 0) | tostring) + "`."
    else
      (.findings[] | "- [`" + .rule_id + "`] " + (.severity | ascii_upcase) + " " + .path + ":" + (.line | tostring) + " - " + .message + " Remediation: " + .remediation + " Confidence: `" + .confidence + "`.")
    end
  ' "$PREFLIGHT_FILE"
} >> "$CONTEXT_FILE"

REPO_CONTEXT_MODE=$(jq -r '.repo_context // "on"' <<< "$RESOLVED_FEATURES" 2>/dev/null || echo "on")
CONTEXT_FILE="$CONTEXT_FILE" PR_NUMBER="$PR_NUMBER" HEAD_SHA="$HEAD_SHA" REPO_CONTEXT_MODE="$REPO_CONTEXT_MODE" \
  "$HEADGATECTL_BIN" build-context

# ------ Finding-registry route escalation (slice 2) ------
# The registry is built inside build-context (after the budget first ran). When it carries open
# current-head critical/high blockers — or is degraded/truncated and stance-lock data is
# incomplete — the review must take the deep route: the fast route cannot express carried
# ledger entries. budget-plan is re-run with a complexity floor; GITHUB_OUTPUT same-key writes
# are last-wins, so the re-emitted route coherently replaces the earlier one. The snapshot path
# is exported for the submission guard.
REGISTRY_FILE="$CONTEXT_DIR/headgate_finding_registry.json"
if [ -f "$REGISTRY_FILE" ]; then
  echo "HEADGATE_FINDING_REGISTRY=$REGISTRY_FILE" >> "$GITHUB_ENV"
  REGISTRY_STATUS=$(jq -r '.status // "failed"' "$REGISTRY_FILE" 2>/dev/null || echo "failed")
  REGISTRY_OPEN_BLOCKERS=$(jq -r '.counts.open_current_blockers // 0' "$REGISTRY_FILE" 2>/dev/null || echo "0")
  if [ "$BUDGET_MODE" != "gate-replay" ] && { [ "$REGISTRY_OPEN_BLOCKERS" -gt 0 ] || [ "$REGISTRY_STATUS" != "ok" ]; }; then
    echo "::notice::HeadGate finding registry: escalating to the deep route (status=$REGISTRY_STATUS open_blockers=$REGISTRY_OPEN_BLOCKERS)"
    "$HEADGATECTL_BIN" --github-output "$GITHUB_OUTPUT" budget-plan "${BUDGET_ARGS[@]}" --min-complexity standard > "$BUDGET_FILE"
    BUDGET_MODE=$(jq -r '.budget_mode' "$BUDGET_FILE")
    COMPLEXITY=$(jq -r '.complexity' "$BUDGET_FILE")
    MODEL=$(jq -r '.model' "$BUDGET_FILE")
    TURNS=$(jq -r '.turns' "$BUDGET_FILE")
    TOKEN_BUDGET=$(jq -r '.token_budget' "$BUDGET_FILE")
    ESTIMATED_COST_USD=$(jq -r '.estimated_cost_usd' "$BUDGET_FILE")
    LATENCY_BUDGET_SECONDS=$(jq -r '.latency_budget_seconds' "$BUDGET_FILE")
    REVIEW_TIMEOUT_MINUTES=$(jq -r '.review_timeout_minutes' "$BUDGET_FILE")
    ROUTING_REASONS=$(jq -r '.routing_reasons | join(",")' "$BUDGET_FILE")
    echo "::notice::HeadGate budget: mode=$BUDGET_MODE complexity=$COMPLEXITY model=$MODEL turns=$TURNS cost=$ESTIMATED_COST_USD latency=${LATENCY_BUDGET_SECONDS}s timeout=${REVIEW_TIMEOUT_MINUTES}m tokens=$TOKEN_BUDGET reasons=$ROUTING_REASONS"
  fi
fi

{
  # Changed files with +/- stats
  printf '\n### Changed Files\n'
  while IFS= read -r file; do
    [ -z "$file" ] && continue
    ADD=$(git diff "$BASE_SHA".."$HEAD_SHA" -- "$file" 2>/dev/null | grep -c '^+[^+]') || ADD=0
    DEL=$(git diff "$BASE_SHA".."$HEAD_SHA" -- "$file" 2>/dev/null | grep -c '^-[^-]') || DEL=0
    SEC=""
    echo "$file" | grep -qE "$SEC_PATTERN" && SEC=" **[SECURITY]**"
    echo "- \`$file\` (+$ADD/-$DEL)$SEC"
  done < /tmp/review_files.txt
} >> "$CONTEXT_FILE"

{
  printf '\n### Impact-Chain Context\n'
  echo "- **Pass scope:** standard and deep reviewers trace changed functions plus deterministic preflight hints before broader exploration."
  echo "- **Cost cap:** use this context, the injected diff, and targeted Read/Grep/Git only when extra context can change a finding. Existing job timeouts and turn budgets remain authoritative."
  echo "- **Evidence trail:** logic findings must identify input, state transition, affected lines, consequence, and fix direction."
  echo "- **Deduplication:** do not publish a second author-facing comment for the same root cause as deterministic preflight or the security pass; keep duplicates in the ledger with \`duplicate_suppressed\` when coverage needs the audit trail."

  printf '\n#### Analyzer Hints\n'
  jq -r '
    if (.findings | length) == 0 then
      "- No deterministic preflight hints. Use changed-function tracing for logic-impact review."
    else
      (.findings[] | "- [`" + .rule_id + "`] " + (.path // "unknown") + ":" + ((.line // 0) | tostring) + " " + (.message // "finding") + " -> " + (.remediation // "review manually"))
    end
  ' "$PREFLIGHT_FILE"

  printf '\n#### Changed Function Candidates\n'
  impact_candidates=0
  : > /tmp/impact_chain_candidates_all.txt
  while IFS= read -r file; do
    [ -z "$file" ] && continue
    case "$file" in
      *.go|*.ts|*.tsx|*.js|*.jsx|*.py|*.rb|*.rs|*.java|*.kt) ;;
      *) continue ;;
    esac
    git diff -U0 "$BASE_SHA".."$HEAD_SHA" -- "$file" 2>/dev/null \
      | awk -v file="$file" '
          /^@@ / {
            start = "?"
            end = "?"
            context = $0
            sub(/^.*@@[[:space:]]*/, "", context)
            if (match($0, /\+[0-9]+(,[0-9]+)?/)) {
              range = substr($0, RSTART + 1, RLENGTH - 1)
              split(range, parts, ",")
              start = parts[1]
              span = (parts[2] == "" ? 1 : parts[2])
              end = start + span - 1
            }
            if (context == "") {
              context = "changed hunk"
            }
            printf "- `%s` lines %s-%s: %s\n", file, start, end, context
          }
        '
  done < /tmp/review_files.txt > /tmp/impact_chain_candidates_all.txt
  head -120 /tmp/impact_chain_candidates_all.txt
  impact_candidates=$(wc -l < /tmp/impact_chain_candidates_all.txt | xargs)
  if [ "$impact_candidates" -eq 0 ]; then
    echo "- No function-like hunks detected; trace the changed files listed above."
  elif [ "$impact_candidates" -gt 120 ]; then
    echo "- Candidate list capped at 120 hunks; inspect the diff for additional changed functions only if needed."
  fi
} >> "$CONTEXT_FILE"

# Skipped files
if [ -s /tmp/skipped_files.txt ]; then
  {
    printf '\n### Skipped Files (excluded by pattern)\n'
    while IFS= read -r file; do
      [ -z "$file" ] && continue
      echo "- \`$file\`"
    done < /tmp/skipped_files.txt
  } >> "$CONTEXT_FILE"
fi

# Review focus and additional rules from .headgate.yml
if [ -n "$REVIEW_FOCUS" ]; then
  printf '\n### Review Focus\n%s\n' "$REVIEW_FOCUS" >> "$CONTEXT_FILE"
fi
if [ -n "$ADDITIONAL_RULES" ]; then
  printf '\n### Additional Rules\n%s\n' "$ADDITIONAL_RULES" >> "$CONTEXT_FILE"
fi

# Diff content (truncate if too large for prompt injection)
{
  printf '\n### Diff\n\n'
  if [ "$DIFF_LINES" -gt 4000 ]; then
    echo '```diff'
    head -4000 /tmp/filtered_diff.patch
    printf '\n... [TRUNCATED at 4000 of %s lines. Use the Read tool to examine specific files for full context.]\n' "$DIFF_LINES"
    echo '```'
  else
    echo '```diff'
    cat /tmp/filtered_diff.patch
    echo '```'
  fi
} >> "$CONTEXT_FILE"
"####;

#[cfg(test)]
mod tests {
    use super::PREPARE_SCRIPT;

    #[test]
    fn prepare_script_injects_impact_chain_context() {
        assert!(PREPARE_SCRIPT.contains("### Impact-Chain Context"));
        assert!(PREPARE_SCRIPT.contains("#### Analyzer Hints"));
        assert!(PREPARE_SCRIPT.contains("#### Changed Function Candidates"));
        assert!(PREPARE_SCRIPT.contains("head -120 /tmp/impact_chain_candidates_all.txt"));
        assert!(PREPARE_SCRIPT.contains("duplicate_suppressed"));
    }

    #[test]
    fn prepare_script_promotes_preflight_security_before_budget() {
        let preflight_index = PREPARE_SCRIPT
            .find("# ------ Deterministic preflight ------")
            .expect("prepare script should run deterministic preflight");
        let budget_index = PREPARE_SCRIPT
            .find("# ------ Budget controller ------")
            .expect("prepare script should plan budget");

        assert!(
            preflight_index < budget_index,
            "preflight must run before budget so content security findings can affect routing"
        );
        assert!(PREPARE_SCRIPT.contains("content security preflight promoted security_files"));
        assert!(PREPARE_SCRIPT.contains("PREFLIGHT_SECURITY_FINDINGS"));
    }
}
