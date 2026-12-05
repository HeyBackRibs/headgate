# Headgatectl Runtime and Governance

This page documents HeadGate's deterministic Rust CLI (`headgatectl`) and
central runtime layout in `HeyBackRibs/headgate`.

## Source of Truth

Active runtime assets live in this repository:

```text
.github/actions/headgate-auth/
.github/actions/headgate-runtime/
.github/actions/headgate-review-setup/
.github/headgate/**
.github/workflows/review.yml
.github/workflows/feedback.yml
.github/workflows/human-gate.yml
.github/workflows/gate-replay.yml
.headgate.yml
templates/workflows/**
tools/headgatectl/**
```

Consuming repositories keep only wrapper workflows, a repository-owned
`.headgate.yml`, and optional base-branch risk classifier files.

## Runtime Architecture

| Layer | Assets | Responsibility |
| --- | --- | --- |
| Policy | Target repo `.headgate.yml` | Model provider, review focus, exclusions, feature toggles, auto-approval tiers, R0 auto-merge, R3 human-review policy, and loop controls. |
| Workflows | `.github/workflows/review.yml`, `feedback.yml`, `human-gate.yml`, `gate-replay.yml` | PR review orchestration, feedback handling, human gate recovery, and `synchronize` gate replay. |
| Wrapper templates | `templates/workflows/*.yml` | Thin entrypoints that call the central reusable workflows. |
| Runtime assets | `.github/headgate/**` | Role instructions, rulebooks, knowledge packs, multi-provider fast review runner, submission guard, and golden fixtures. |
| Auth | `.github/actions/headgate-auth/action.yml` | GitHub App token minting for HeadGate jobs. Broad PAT fallbacks are forbidden. |
| CLI | `tools/headgatectl/**` | Rust command runner for context prep, deterministic preflight, budgets, reconciliation, gate evaluation, parity, stale cleanup, and dependency checks. |
| Guards | `scripts/check-headgate-runtime-deps.sh` and `headgatectl check-runtime-deps` | Prevent active HeadGate runtime files from introducing external floating `@main` dependencies or `secrets.ACCESS_TOKEN`. |

## Headgatectl Commands

Commands are defined in `tools/headgatectl/src/cli.rs` and implemented under
`tools/headgatectl/src/`.

| Command | Purpose |
| --- | --- |
| `prepare` | Prepare PR review context, risk metadata, review file sets, provider/feature toggles, skip decisions, and workflow outputs. |
| `budget-plan` | Resolve review budget, route, model, turns, and cost from provider, mode, risk tier, file counts, security-sensitive file counts, diff size, language mix, and enabled features. |
| `gate apply` | Apply the `headgate/gate` commit status for branch protection. |
| `preflight` | Run deterministic blocker detection before model review. |
| `build-context` | Build repository context, cross-round finding registry, and prior PR review context. |
| `evaluate-gate` | Evaluate HeadGate verdict inputs, reconciliation, blockers, and approval policy. |
| `cleanup-stale-reviews` | Dismiss stale mirrored reviews when current-head state changes. |
| `reconcile` | Reconcile current HeadGate findings with PR review threads. |
| `check-runtime-deps` | Check the checkout for forbidden external HeadGate runtime dependencies or PAT fallbacks. |
| `parity` | Execute the decision engine against golden fixtures to detect semantic contract drift. |

Common local checks via `Makefile`:

```sh
make headgatectl-fmt
make headgatectl-lint
make headgatectl-test
make headgatectl-parity
make headgatectl-check
make test-all
```

## Fixture and Parity Workflow

Golden fixtures live under `.github/headgate/tests/golden/fixtures/`. Running
`headgatectl parity` (or `make headgatectl-parity`) validates fixture structure
and executes the live classifier, budget planner, and reconciliation engine to
catch semantic drift locally before CI runs.

## Branch Protection and Gate Behavior

Branch protection requires the `headgate/gate` commit status.

`review.yml` prepares context from the PR base branch, classifies risk (`R0`–`R3`),
runs deterministic preflight, routes the review across providers, compiles the
findings ledger, reconciles threads, and writes `headgate/gate`.

Approval behavior is tiered:

- `R0` can auto-approve and squash auto-merge when all required checks pass.
- `R1` and `R2` can mirror HeadGate approval when the review verdict allows it.
- `R3` always requires explicit human review. HeadGate comments remain review
  signal, while human approval is the merge authority.

`human-gate.yml` sets `headgate/gate` to `success` after a valid human approval
on `R3` or blocked PRs.

The gate is **fail-closed**: missing, stale, malformed, or unreconciled review
state fails visibly instead of satisfying branch protection.

## Feedback Re-review

`feedback.yml` handles replies to HeadGate-authored inline comments:

1. Verifies the reply targets a HeadGate comment and ignores bots.
2. Classifies feedback intent (false positive, good catch, question, etc.).
3. Reacts or composes an answer using read-only context (posted by a separate
   deterministic step).
4. Triggers a bounded re-review within loop-control limits when warranted.

Replies are never persisted or learned from automatically; rule updates happen
through reviewed PRs against `.github/headgate/**`.

## Governance Routing

These paths are force-classified `R3` and require explicit human review:

```text
.github/**
.headgate.yml
CODEOWNERS
docs/CODEOWNERS
go.mod
```

Repository-owned risk classifiers (`.github/risk-config.yml` and
`.github/scripts/classify-risk.mjs`) are read strictly from the PR base branch
so a PR cannot lower its own risk tier.
