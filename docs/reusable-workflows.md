# HeadGate Reusable Workflows

HeadGate can run centrally from `HeyBackRibs/headgate` while each consuming
repository keeps only thin wrapper workflows and its own `.headgate.yml` policy.

## Consumer Repository Files

Copy these templates into a target repository:

- `templates/workflows/headgate.yml` → `.github/workflows/headgate.yml`
- `templates/workflows/headgate-feedback.yml` → `.github/workflows/headgate-feedback.yml`
- `templates/workflows/headgate-human-gate.yml` → `.github/workflows/headgate-human-gate.yml`
- `templates/workflows/headgate-gate-replay.yml` → `.github/workflows/headgate-gate-replay.yml`

The target repository should also keep its own `.headgate.yml`. That file remains
the repository-owned source for model provider, review focus, exclusions, feature
toggles, auto-approval tiers, and human-review tiers.

## Required Secrets

The target repository or organization must expose GitHub App credentials:

- `HEADGATE_APP_ID`
- `HEADGATE_APP_PRIVATE_KEY`

Plus at least one model provider API key:

- `HEADGATE_XAI_API_KEY` (when `provider: xai`)
- `HEADGATE_ANTHROPIC_API_KEY` (when `provider: anthropic`)
- `HEADGATE_OPENAI_API_KEY` (when `provider: openai-compatible`)

Optional telemetry:

- `HEADGATE_DD_API_KEY` (Datadog API key for non-blocking review metrics)

## Runtime Ownership

When a repository calls `HeyBackRibs/headgate/.github/workflows/review.yml`,
GitHub runs the workflow against the target repository's event context. The
central workflow checks out the target code for review, while loading HeadGate
runtime assets from this repository through central composite actions:

- `.github/actions/headgate-runtime`
- `.github/actions/headgate-auth`
- `.github/actions/headgate-review-setup`
- `.github/headgate/**`
- `tools/headgatectl/**`

This keeps workflow orchestration, prompts, knowledge packs, GitHub integration
scripts, and Rust runtime binaries in one place.

The reusable review workflow exposes the `HeadGate` job plus a non-blocking
`telemetry` job. Internally, `prepare`, `preflight`, the selected model review
route, findings ledger generation, thread reconciliation, and gate application
are steps of the `HeadGate` job. The `telemetry` job never gates: branch
protection must require the `headgate/gate` commit status.

## Push Behavior and Gate Re-Arm

Pushes to an open PR (`pull_request: synchronize`) do not trigger a new LLM
review run by default: the caller workflow fires on `opened`, `reopened`, and
`ready_for_review`. Because `headgate/gate` is a commit status keyed to a
specific head SHA, a push leaves the new head with no gate status until one of
three paths re-arms it:

- **Marked replay** — the `headgate-gate-replay.yml` caller runs on
  `synchronize` and copies the last applied HeadGate verdict onto the new
  head as a commit status whose description carries the `[replay:<sha7>]`
  prefix (`<sha7>` = the reviewed source head).
- **Human approval** — an approving human review stamps the head via
  `human-gate.yml`.
- **`/headgate review`** — an on-demand comment run producing a fresh
  current-head verdict.

If a push lands while the initial review is still in flight, the replay finds
no completed source verdict and writes nothing; that head self-heals on the
next push once the pending review completes, or by re-running the replay job
from the Actions UI.

Draft PRs are reviewed only when marked `ready_for_review` or when a review
is explicitly requested (`/headgate review`, `@headgate`, or
`workflow_dispatch`).

Note: the `headgate-gate-replay.yml` workflow is distinct from the `gate-replay`
**budget mode** (`review_mode=gate-replay`), which reuses a valid current-head
review ledger inside the review pipeline without calling an LLM.

## Versioning

Use `@main` while tracking latest changes, or pin consumers to a tagged release
(e.g., `@v1`) or commit SHA for strict supply-chain pinning.
