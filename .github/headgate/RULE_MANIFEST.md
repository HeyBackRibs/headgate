# HeadGate Rule Manifest

This manifest maps required HeadGate review behavior to the surviving source
that owns it. When prompt text is compacted, the behavior must remain available
through one of these files.

## Common Rule Pack

| Rule area | Required behavior | Surviving source | Notes |
| --- | --- | --- | --- |
| Reviewer role | HeadGate is a direct peer code reviewer that finds concrete problems, explains impact, and gives fixes. | `.github/headgate/CLAUDE.md` -> `Role` | Role summary only; detailed rules live below. |
| Operating sequence | Read injected diff first, map impact, focus on material findings, submit one formal review. | `.github/headgate/CLAUDE.md` -> `Review Sequence`; `.github/headgate/.claude/rules/review-protocol.md` | `CLAUDE.md` keeps the route overview; protocol owns submission details. |
| Governance path policy | `.github/**`, `.headgate.yml`, `CODEOWNERS`, `go.mod` are governance paths force-classified R3. Security/workflow bypass bugs always block. | `.github/headgate/CLAUDE.md` -> `Governance Path Policy` | Matches the live classifier (governance R3). |
| Voice and tone | Use direct senior-review voice, contractions, Conventional Comments labels, no hedging, no praise sandwich, no banned words/phrases. | `.github/headgate/.claude/rules/voice-and-tone.md` | Duplicate voice bullets removed from route prompts. |
| Review submission | Submit exactly one guarded GitHub review via one of two channels: `printf '%s' … | gh api …/reviews --input -` for inline comments (body carries the ledger), or `submit-review.js --body-file`/`--empty-findings` (Write tool) for body-only. No heredocs or shell redirection; the Write tool is allowed. | `.github/headgate/.claude/rules/review-protocol.md`; `.github/headgate/prompts/common.md` | Two-channel output contract. |
| Verdict contract | CRITICAL/HIGH request changes; R0-R2 without blockers approve; R3/unclassified comment; include confidence and risk. | `.github/headgate/.claude/rules/review-protocol.md`; `.github/headgate/.claude/rules/severity.md` | Severity owns calibration; protocol owns API event mapping. |
| Prior finding reconciliation | Prior findings require Markdown table plus `json-reconciliation` block; fail closed on missing or failed context. | `.github/headgate/.claude/rules/review-protocol.md` | Required for automated thread resolution. |
| Budget discipline | Use tools only when they can change findings; reserve final turns for submission; partial submitted review beats no review. | `.github/headgate/.claude/rules/budget-management.md` | Loaded for review routes with turn budgets. |
| Impact-chain reasoning | Standard/deep reviews trace changed-function value and state transitions after deterministic preflight, require compact evidence trails, and suppress duplicate author-facing findings. | `.github/headgate/.claude/rules/impact-chain.md`; `.github/headgate/CLAUDE.md` -> `Impact-Chain Pass`; `tools/headgatectl/src/workflow_scripts.rs` -> `Impact-Chain Context` | Added for subtle cross-line logic bug coverage. |

## Immutable Review Rules

| Rule IDs | Required behavior | Surviving source | Notes |
| --- | --- | --- | --- |
| `SEC-001` through `SEC-007` | Block injection, secrets, auth bypass, XSS, plaintext password storage, disabled TLS verification, and tenant isolation gaps. | `.github/headgate/.claude/rules/constitution.md` -> `Layer 1`; `.github/headgate/.claude/rules/security-review.md` | Security route repeats the SEC IDs as its checklist. |
| `COR-001` through `COR-005` | Block swallowed errors, data races, resource leaks, unbounded growth, and reachable nil dereferences. | `.github/headgate/.claude/rules/constitution.md` -> `Layer 1` | Go route links to these through the constitution. |
| `DAT-001` through `DAT-003` | Block double-processing, missing idempotency, and cross-aggregate transactions without a saga/process manager. | `.github/headgate/.claude/rules/constitution.md` -> `Layer 1` | Financial correctness stays non-negotiable. |
| `BIZ-001` through `BIZ-003` | Flag silent financial coercion, client-side financial timestamps, and unlogged discarded post-payment errors. | `.github/headgate/.claude/rules/constitution.md` -> `Layer 1`; route-specific financial sections | Go/frontend/security files include route examples only. |
| `ARC-001` through `ARC-003` | Block domain-to-infrastructure imports, business logic in handlers/consumers, and domain coupling to ORM/protobuf/HTTP types. | `.github/headgate/.claude/rules/constitution.md` -> `Layer 1`; `.github/headgate/.claude/rules/go-review.md` | Go route provides DDD review prompts. |
| `TST-*`, `PAT-*`, `FRN-*`, `STY-*` | Enforce configurable testing, pattern, frontend, and style guidance according to severity. | `.github/headgate/.claude/rules/constitution.md` -> `Layer 2/3`; route-specific rule files | Route files keep practical checklists. |

## Route-Specific Rule Packs

| Route | Required behavior | Surviving source | Knowledge loaded |
| --- | --- | --- | --- |
| Trivial review | Diff-only review with common role, voice, severity, protocol, budget, and constitution. | `.github/headgate/CLAUDE.md`; common rule pack; `.github/actions/headgate-review-setup/action.yml` profile `basic` | No knowledge base by default. |
| Standard/deep Go review | Map impact radius, check domain safety, Go DDD boundaries, errors, resources, concurrency, Postgres, type safety, and tests. | `.github/headgate/.claude/rules/go-review.md`; setup action profile `full` with `has_go=true` | `domain`, `security`, and `go` when `has_go=true`. |
| Standard/deep frontend review | Check design system use, server/client boundary, hydration, Apollo/GraphQL, route and UX states, deletion/refactor safety for exports/props/flags/testids, financial UI, security, code hygiene, and UX confidence limits. | `.github/headgate/.claude/rules/frontend-review.md`; setup action profile `full` with `has_frontend=true` | `domain`, `security`, and `frontend` when `has_frontend=true`. |
| Security review | Focus only on exploitable injection, authn/authz, input validation, secrets, crypto, data exposure, and financial transaction safety. | `.github/headgate/.claude/rules/security-review.md`; setup action profile `security` | `security` only. |

## Compaction Rationale

| Removed duplicate | Surviving source | Rationale |
| --- | --- | --- |
| Detailed voice bullets in `.github/headgate/CLAUDE.md` | `voice-and-tone.md` | One canonical tone file prevents drift in banned words and examples. |
| Detailed submission examples in route-specific files | `review-protocol.md` | One canonical API contract prevents inconsistent review posting instructions. |
| Duplicate verdict summaries in route-specific files | `review-protocol.md` and `severity.md` | Severity and API event mapping already define the behavior. |
| Repeated knowledge-base descriptions in `.github/headgate/CLAUDE.md` | `CLAUDE.md` rule-pack map plus workflow install steps | The workflow controls what is loaded; the prompt only needs the routing map. |
| Historical inline workflow prompt text | `frontend-review.md`; `docs/architecture-and-design-decisions.md` | Preserves React/Next.js review learnings without reintroducing duplicated workflow prompts. |
