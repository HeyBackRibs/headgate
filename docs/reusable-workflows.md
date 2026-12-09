# Reusable Workflows & Onboarding

Consumer repositories onboard via thin caller workflows under [`templates/workflows/`](../templates/workflows):

| Caller Template | Trigger | Reusable Target |
| :--- | :--- | :--- |
| `headgate.yml` | `pull_request` (`opened`, `reopened`, `ready_for_review`), `issue_comment`, `workflow_dispatch` | `.github/workflows/review.yml@main` |
| `headgate-human-gate.yml` | `pull_request_review` (`submitted`) | `.github/workflows/human-gate.yml@main` |
| `headgate-feedback.yml` | `pull_request_review_comment` (`created`) | `.github/workflows/feedback.yml@main` |
| `headgate-gate-replay.yml` | `pull_request` (`synchronize`) | `.github/workflows/gate-replay.yml@main` |

- **Secrets & Actions:** Pass `HEADGATE_APP_ID`, `HEADGATE_APP_PRIVATE_KEY`, provider API key (`XAI_API_KEY` / `ANTHROPIC_API_KEY` / `OPENAI_API_KEY`), and optional `HEADGATE_DD_API_KEY` (plus optional scheduled reporting via `.github/workflows/weekly-report.yml`). Shared setup lives in `.github/actions/headgate-{runtime,review-setup,auth,telemetry}`.
- **Push, Replay & Pinning:** Synchronize commits reuse gate replay (`[replay:<sha7>]` / `review_mode=gate-replay` via `headgate-gate-replay.yml`), `human-gate.yml` enforces non-downgrade human overrides, `/headgate review` triggers manual runs, and releases pin `@v1` or `@main`.
