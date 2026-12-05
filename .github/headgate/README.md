# HeadGate Runtime Assets and Runbook

This directory contains the central runtime prompts, rulebooks, knowledge packs,
integration scripts, and golden behavioral fixtures for HeadGate (`HeyBackRibs/headgate`).

For the architecture overview, `headgatectl` CLI commands, parity validation,
and branch-protection gate model, see `docs/headgatectl-runtime.md` and
`docs/architecture-and-design-decisions.md`.

## Owned Assets

| Path | Ownership |
| --- | --- |
| `.github/headgate/CLAUDE.md` | HeadGate reviewer role instructions and output contract. |
| `.github/headgate/.claude/rules/**` | Review constitution, severity model, language rules, security rules, and tone. |
| `.github/headgate/knowledge-base/**` | Language, security, frontend, and optional fintech/payments domain knowledge packs. |
| `.github/headgate/prompts/**` | Route-specific prompt fragments (`common.md`, `standard.md`, `deep.md`, `security.md`). |
| `.github/headgate/scripts/**` | Zero-dependency Node.js review runners (`run-fast-review.js`), submission guard, findings ledger, and recovery helpers. |
| `.github/headgate/tests/**` | Golden behavior fixtures, classifier fixtures, and parity runner. |
| `.github/actions/headgate-auth/action.yml` | GitHub App installation token minting action. |
| `.github/actions/headgate-runtime/action.yml` | Resolves the central HeadGate runtime checkout path for reusable workflows. |
| `.github/actions/headgate-review-setup/action.yml` | Installs rule packs, knowledge context, and the `gh` submission guard wrapper. |
| `.github/actions/headgate-telemetry/action.yml` | Optional non-blocking Datadog telemetry emitter. |
| `.github/workflows/review.yml` | Reusable PR review, preflight, multi-provider routing, ledger, reconciliation, and gate workflow. |
| `.github/workflows/feedback.yml` | Reusable inline-comment feedback classifier and bounded re-review workflow. |
| `.github/workflows/human-gate.yml` | Reusable human approval recovery workflow for `headgate/gate`. |
| `.github/workflows/gate-replay.yml` | Reusable `synchronize` gate re-arm workflow (`[replay:<sha7>]`). |
| `.headgate.yml` | Per-repo HeadGate policy: provider, review focus, exclusions, feature toggles, auto-approval, and human-review tiers. |
| `scripts/check-headgate-runtime-deps.sh` | Guard that prevents active HeadGate runtime files from introducing external floating dependencies or broad PAT fallbacks. |

## Secrets and Authentication

HeadGate uses `.github/actions/headgate-auth` to mint scoped GitHub App
installation tokens. The action expects these repository or organization secrets:

- `HEADGATE_APP_ID`
- `HEADGATE_APP_PRIVATE_KEY`

Model provider credentials depend on the configured `provider`:

- `HEADGATE_XAI_API_KEY` (when `provider: xai`)
- `HEADGATE_ANTHROPIC_API_KEY` (when `provider: anthropic`)
- `HEADGATE_OPENAI_API_KEY` (when `provider: openai-compatible`)

Do not commit decoded keys, generated tokens, `.env` files, or temporary secret
material. HeadGate jobs fail closed when the GitHub App token cannot be minted.
Broad PAT fallbacks such as `secrets.ACCESS_TOKEN` are forbidden by the runtime
dependency guard.

## Token Inventory

| Workflow/job | Token source | Job permissions | Purpose |
| --- | --- | --- | --- |
| `review.yml` / `prepare` | `.github/actions/headgate-auth` output | `contents: read`, `pull-requests: write` | Read PR metadata, classify risk, apply risk labels, and build review context. |
| `review.yml` / review steps | `.github/actions/headgate-auth` output | `contents: read`, `pull-requests: write`, `id-token: write` | Post HeadGate reviews and inline comments as the HeadGate App. |
| `review.yml` / `Apply Gate` | `github.token` for commit status and mirror review; App token for auto-merge enablement and stale review cleanup | `contents: read`, `pull-requests: write`, `statuses: write` | Write `headgate/gate`, mirror verdicts, and queue eligible R0 auto-merge. |
| `review.yml` / `Resolve Threads` (`headgatectl reconcile`) | `.github/actions/headgate-auth` output | `contents: read`, `pull-requests: write` | Reconcile current-head HeadGate findings with review threads. |
| `feedback.yml` / GitHub API steps | `.github/actions/headgate-auth` output | Job-local `contents: read` plus `pull-requests: read` or `pull-requests: write` | Detect HeadGate replies, classify feedback, react/reply, and trigger bounded re-review. |
| `human-gate.yml` / `update-gate` | `github.token` for `headgate/gate`; App token for stale review dismissal fallback | `contents: read`, `pull-requests: write`, `statuses: write` | Allow a human approval to recover `headgate/gate` for R3 or blocked PRs. |

## How HeadGate Fits Together

1. `review.yml` prepares context from the PR's **base branch**, reads
   `.headgate.yml`, classifies the PR risk tier (`R0`–`R3`), applies `risk:R0`
   through `risk:R3` labels, and runs deterministic `headgatectl preflight`.
2. If preflight finds blocking issues, HeadGate submits the preflight review
   immediately without spending model budget.
3. Otherwise, `budget-plan` routes the PR to the fast API lane (`xai` Grok,
   `anthropic`, or `openai-compatible` via `run-fast-review.js`) or the
   tool-enabled deep lane (`claude-code-action` for Anthropic).
4. `generate-findings-ledger.js` and `headgatectl reconcile` keep the hidden
   findings ledger and inline PR threads aligned with the current head SHA.
5. `headgatectl gate apply` evaluates active blockers, reconciliation validity,
   and `.headgate.yml` policy, then writes the fail-closed `headgate/gate`
   commit status.
6. `human-gate.yml` sets `headgate/gate` to `success` after a valid human
   approval on R3 or blocked PRs.

## Feedback Policy

`feedback.yml` classifies developer replies, reacts to the comment, answers
questions using `.github/headgate/knowledge-base/**`, and can trigger a bounded
re-review. Replies are never persisted or learned from automatically; rule
changes happen through reviewed PRs against `.github/headgate/**`.

## Governance Paths

`.github/**`, `.headgate.yml`, `CODEOWNERS`, `docs/CODEOWNERS`, and `go.mod` are
governance paths force-classified **R3** by the runtime classifier and always
require explicit human review.

## Self-Containment Dependency Guard

CI runs `scripts/check-headgate-runtime-deps.sh` (and `headgatectl check-runtime-deps`)
to prevent HeadGate runtime workflows and actions from:

- Calling external floating `headgate-*@main` workflows or external `apps/headgate-auth@main`
- Falling back to `secrets.ACCESS_TOKEN`
- Checking out external HeadGate runtime paths via `actions/checkout`

Run locally:

```sh
scripts/check-headgate-runtime-deps.sh
```
