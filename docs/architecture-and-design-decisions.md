# Architecture & Engineering Design Decisions

HeadGate treats automated code review as a **policy-enforced control plane**, not a comment generator. Every major subsystem is designed around three engineering constraints:

1. **Deterministic where correctness matters** — Risk classification, preflight static blockers, budget routing, ledger validation, thread reconciliation, and merge gating run in Rust (`tools/headgatectl/`) and pure-stdlib Node.js helpers with 430+ hermetic tests.
2. **Fail closed under ambiguity or failure** — Missing context, unreadable ledgers, truncated LLM responses, contradictory verdicts, or provider outages never silently resolve to `APPROVE` or `headgate/gate = success`.
3. **Untrusted PR diffs cannot weaken their own gate** — Policy and risk rules are loaded from the PR base branch, never from the PR head.

---

## 1. Base-Branch Policy & Risk Classification (`R0`–`R3`)

`headgatectl prepare` inspects the PR's base branch via the GitHub API to read `.headgate.yml` and any repository-owned classifier (`.github/risk-config.yml`, `.github/scripts/classify-risk.mjs`).

- **`R0` (Low risk):** Docs, lockfiles, generated files. Eligible for auto-approval and squash auto-merge once branch protection passes.
- **`R1` / `R2` (Standard / Elevated):** Normal application code and domain paths. Eligible for HeadGate auto-approval when zero blocking findings remain and reconciliation passes.
- **`R3` (Human review required):** Large diffs, security-sensitive paths, or **governance paths** (`.github/**`, `.headgate.yml`, `CODEOWNERS`, `go.mod`). Even if HeadGate leaves a clean review, it posts `COMMENT` and `headgate/gate` remains failed until a human submits an explicit approval via `human-gate.yml`.

Because `auto-approval.loop-controls` and `features` are parsed from the base commit, a PR cannot disable `security: required` or raise its own turn budget.

---

## 2. Deterministic Preflight Before Model Spend

Before invoking an LLM, `headgatectl preflight` scans changed source files in milliseconds (zero API calls, bounded by `--budget-ms`) for high-confidence defect classes including:

- Hardcoded secrets and credentials
- Dynamic SQL interpolation (`SEC-SQL-001`)
- Open redirects and reflected XSS (`SEC-REDIRECT-001`, `SEC-XSS-001`)
- Plaintext HTTP on sensitive paths (`GOSEC-HTTP-001`)
- Missing `http.Client` timeouts (`GO-HTTP-001`), swallowed errors, resource leaks, and unsafe concurrency patterns
- Wildcard CORS with credentials (`GOSEC-CORS-001`)

If preflight finds any `critical` or `high` blocker, `submit-preflight-review.js` posts the structured review immediately and **skips the LLM job entirely**—saving latency and inference cost while guaranteeing deterministic enforcement. Content-based security findings from preflight also promote `security_files` before `budget-plan` runs, ensuring a security bug in an innocently named file still routes through strict security scrutiny.

---

## 3. Multi-Provider Routing & Degraded Fail-Closed Mode

`headgatectl budget-plan` assigns each review a route (`trivial-review`, `fast-review`, `standard-review`, `deep-review`, or `gate-replay`), model, turn cap, token budget, and latency SLO based on provider (`xai`, `anthropic`, or `openai-compatible`):

- **Fast multi-provider lane (`.github/headgate/scripts/run-fast-review.js`):**
  - **xAI Grok (`xai`):** Calls the **Responses API** (`POST /v1/responses`) with `grok-4.3` (trivial/standard) or `grok-4.7` (complex), `temperature: 0`, and `store: false` by default so repository code is never persisted server-side. Checks `status === 'incomplete'` to catch truncated outputs.
  - **Anthropic (`anthropic`):** Calls the **Messages API** (`POST /v1/messages`) with `claude-sonnet-4-6` and checks `stop_reason === 'max_tokens'`.
  - **OpenAI-Compatible (`openai-compatible`):** Calls `/chat/completions` against OpenAI or any compatible endpoint (OpenRouter, LiteLLM, vLLM, Ollama) and checks `finish_reason === 'length'`.
- **Deep agentic lane (`claude-code-action`):** Available for `anthropic` on `standard` / `complex` diffs and independent security passes.
- **Bounded retries & degraded mode:** Transient HTTP statuses (`408, 409, 425, 429, 500, 502, 503, 504, 529`), network errors, and timeouts retry up to 4 attempts honoring `Retry-After` headers with full-jitter backoff. If retries exhaust, HeadGate emits a valid `REQUEST_CHANGES` placeholder carrying an empty findings ledger rather than failing silently or passing the gate.

---

## 4. Two-Channel Review Submission & `gh` PATH-Shim Guard

Earlier iterations hit a classic failure mode when running LLM agents inside restricted sandboxes: prompts instructed the model to pipe multi-line review JSON through shell heredocs (`<<'EOF'`), which the Bash tool sandbox rejected, exhausting the entire turn budget with zero review posted. Similarly, raw JSON comments embedded inside GitHub HTML comments were vulnerable to premature termination when a code snippet inside a finding contained `-->`.

HeadGate solved both with two structural invariants:

1. **Two-channel output contract:**
   - Inline comments channel: `printf '%s' '<JSON>' | gh api repos/.../pulls/.../reviews --input -`
   - Body-only channel: Write `/tmp/headgate-review.md` and run `submit-review.js --body-file /tmp/headgate-review.md` (or `--empty-findings` for clean approvals).
2. **`gh` PATH-shim submission guard (`guard-review-submission.js`):**
   - Prepends a lightweight `gh` wrapper onto `$GITHUB_PATH` during review setup.
   - Intercepts every `pulls/.../reviews` API call before it hits GitHub and rejects:
     - Missing or malformed `headgate-findings-ledger` comments
     - Verdict/state contradictions (e.g. `APPROVE` event with `Needs Work` prose or open `critical`/`high` findings in the ledger)
     - `APPROVE` on `R3` or unclassified PRs
     - Clean `APPROVE` contradicting an active same-head blocker (`same-head-reviews.js`)
3. **Base64-framed Findings Ledger (`ledger-comment.js`):**
   - Encodes the exhaustive `headgate-findings-ledger` JSON as `<!-- headgate-findings-ledger:base64:... -->` so literal `-->` sequences inside finding evidence or diffs cannot corrupt comment parsing.

---

## 5. Cross-Round Finding Registry & Stance-Lock

Without structured memory across commits, LLM reviewers routinely re-post identical comments with different phrasing, flip-flop on severity between rounds, or claim issues originally flagged by human reviewers or peer bots.

`tools/headgatectl/src/finding_registry.rs` compiles a deterministic cross-round digest across prior PR reviews and injects it into `review_context.md`:

- **Carry-forward & deduplication:** Open prior findings must be tracked via `carried_from_round` and `publish_decision: "duplicate_suppressed"` when unchanged, avoiding comment spam while keeping the audit ledger exhaustive.
- **Stance discipline:** Changing severity or resolving a prior finding requires explicit evidence (`json-reconciliation` block verified by `headgatectl reconcile`).
- **Route escalation:** When open `critical`/`high` blockers exist on the current head (or registry state is degraded), `budget-plan --min-complexity standard` blocks the cheap fast lane from silently overwriting prior blockers.

---

## 6. Frontend Review & Submit-Before-Investigation Learnings

Large React/Next.js PRs exposed two distinct failure modes: running out of turns while reading peripheral files before posting a review, and missing subtle UX/contract breaks hidden behind clean TypeScript types.

Those lessons are codified directly into `.github/headgate/prompts/common.md`, `.github/headgate/.claude/rules/frontend-review.md`, and `.github/headgate/RULE_MANIFEST.md`:

- **Submit-before-investigation discipline:** Read the injected diff and context first, and commit to submitting a formal review before turn `N-3` rather than burning the full turn cap exploring tangential files.
- **Frontend safety checklist:**
  - Deletion/refactor safety for exported components, hooks, props, routes, feature flags, `testid` selectors, and GraphQL operations/fragments
  - Full state coverage (`loading`, `error`, `empty`, `unauthorized`, and navigation states)
  - Server/client boundary & hydration safety
  - UX confidence limits: distinguish pattern/correctness bugs (false success, duplicate submits, stale financial displays) from subjective visual aesthetics, noting when UX behavior should be validated by a human reviewer or QA

---

## 7. Open Hardening Roadmap

Three subtle governance areas are documented intentionally as future hardening work rather than speculative runtime hacks:

1. **Base-ref self-review isolation:** When PRs modify HeadGate's own `.github/workflows/review.yml`, running orchestration from the base ref alongside pinned engine actions eliminates split-brain self-review entirely.
2. **Broadened self-edit recovery:** Expanding `headgate-self-edit-recovery.yml` beyond zero-scheduled-job parse failures to also detect missing validated current-head reviews when no terminal `headgate/gate` exists.
3. **Router-job concurrency:** Using a lightweight pre-job router for `issue_comment` events so non-command PR comments cannot cancel in-flight `pull_request` gate runs while `/headgate review` comments still supersede stale runs cleanly.
