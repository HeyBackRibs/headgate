# HeadGate

<p align="center">
  <strong>Fail-closed, policy-aware AI code review runtime — powered by a deterministic Rust engine and pluggable LLMs (xAI Grok, Anthropic, OpenAI-compatible).</strong>
</p>

<p align="center">
  <a href="https://github.com/HeyBackRibs/headgate/actions/workflows/headgatectl-rust.yml"><img alt="CI" src="https://github.com/HeyBackRibs/headgate/actions/workflows/headgatectl-rust.yml/badge.svg"></a>
  <a href="https://github.com/HeyBackRibs/headgate/actions/workflows/headgate-runtime-guard.yml"><img alt="Runtime Guard" src="https://github.com/HeyBackRibs/headgate/actions/workflows/headgate-runtime-guard.yml/badge.svg"></a>
  <a href="https://github.com/HeyBackRibs/headgate/actions/workflows/headgate-parity.yml"><img alt="Parity" src="https://github.com/HeyBackRibs/headgate/actions/workflows/headgate-parity.yml/badge.svg"></a>
  <a href="LICENSE"><img alt="License: MIT" src="https://img.shields.io/badge/License-MIT-blue.svg"></a>
</p>

Most AI code reviewers optimize for comment volume. **HeadGate** anchors your branch-protection gate (`headgate/gate`) strictly to each pull request's verified Git `HEAD` SHA so teams can trust every merge decision.

It separates **deterministic enforcement** (in a tested Rust CLI, [`headgatectl`](tools/headgatectl/)) from **LLM reasoning** (xAI Grok via the Responses API, Anthropic Claude, or any OpenAI-compatible model), enforcing fail-closed status checks, base-branch tamper resistance, and cross-round finding tracking.

---

## Try It Locally in 30 Seconds

No GitHub App, no cloud secrets, and **zero `npm install`** required.

### 1. Run the Offline Review Demo (Rust Preflight + Grok Budget Planner)

```sh
git clone https://github.com/HeyBackRibs/headgate.git
cd headgate

node scripts/headgate-local-review.js --sample --dry-run
```

This scans a realistic Go + TypeScript fixture with Rust `headgatectl preflight` (catching dynamic SQL interpolation, plaintext HTTP on a payment path, and an unbounded `http.Client{}` without a timeout), classifies risk (`R3`), and plans an xAI Grok review budget (`grok-4.3`).

### 2. Run a Live Review with xAI Grok

```sh
XAI_API_KEY=<your-xai-key> node scripts/headgate-local-review.js --sample --provider xai
```

Or review your own staged git changes before opening a PR:

```sh
XAI_API_KEY=<your-xai-key> node scripts/headgate-local-review.js --staged --provider xai --model grok-4.7
```

### 3. Run the Full Hermetic Test Suite (430+ Tests)

```sh
make test-all
```

Runs `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, all Rust unit/CLI/executed-golden tests, `headgatectl parity`, all zero-dep Node.js tests, and the runtime dependency guard.

---

## Architecture

<p align="center">
  <img src="assets/headgate-architecture.svg" alt="HeadGate architecture diagram" width="100%">
</p>

### Engineering Highlights

| Capability | Design Guarantee |
| --- | --- |
| **Deterministic Preflight (`headgatectl preflight`)** | Catches SQL injection, open redirects, reflected XSS, hardcoded secrets, plaintext HTTP, missing timeouts, and concurrency bugs in milliseconds *before* spending LLM tokens. |
| **Tamper-Resistant Base-Branch Policy** | `.headgate.yml`, feature toggles, budgets, and repo risk classifiers are read strictly from the PR **base branch** — a PR cannot weaken its own gate or lower its risk tier. |
| **Tiered Risk Routing (`R0`–`R3`)** | `R0` docs/lockfiles can auto-approve and squash-merge; `R1`/`R2` code PRs auto-approve only when verified clean; `R3` governance/security changes (`.github/**`, `.headgate.yml`, `CODEOWNERS`, `go.mod`) always require human approval. |
| **xAI Grok & Multi-Provider Fast Engine** | First-class support for the **xAI Responses API** (`grok-4.3` / `grok-4.7` with `store: false` diff privacy), **Anthropic Messages/Claude Code**, and **OpenAI-compatible** endpoints, with `Retry-After` jittered backoff and fail-closed degraded mode. |
| **Submission Guard & Base64 Findings Ledger** | A `gh` PATH-shim (`guard-review-submission.js`) blocks malformed ledgers, verdict/event contradictions, and `R3` auto-approvals before they hit GitHub; ledgers are base64-framed to prevent HTML-comment truncation. |
| **Cross-Round Finding Registry & Reconciliation** | Compiles prior PR rounds in Rust (`finding_registry.rs`, `reconcile.rs`) to carry open findings, enforce stance-lock, suppress duplicate spam, and auto-resolve addressed threads. |
| **Fail-Closed `headgate/gate`** | Missing reviews, unreadable ledgers, truncated model responses, or broken reconciliation close the branch-protection gate (`failure`) rather than passing silently. |

---

## Multi-Provider Support

HeadGate runs identically across three model backends:

| Provider | API / Runtime | Default Models | Key Env / GitHub Secret |
| --- | --- | --- | --- |
| **`xai` (Grok)** | xAI Responses API (`POST /v1/responses`, `store: false`) | `grok-4.3` (trivial/standard), `grok-4.7` (complex) | `XAI_API_KEY` / `HEADGATE_XAI_API_KEY` |
| **`anthropic`** | Anthropic Messages API + `claude-code-action` deep lane | `claude-sonnet-4-6`, `claude-opus-4-6` | `ANTHROPIC_API_KEY` / `HEADGATE_ANTHROPIC_API_KEY` |
| **`openai-compatible`** | Chat Completions (`/v1/chat/completions`) | `gpt-5.4` (or `model:` override) | `OPENAI_API_KEY` / `HEADGATE_OPENAI_API_KEY` |

See [docs/grok-and-providers.md](docs/grok-and-providers.md) for configuration details, custom base URLs (OpenRouter, vLLM, Ollama), and routing overrides.

---

## Add HeadGate to a Repository

Consuming repositories stay minimal: they keep only thin workflow wrappers and a `.headgate.yml` policy file while pulling the runtime from `HeyBackRibs/headgate`.

1. **Configure Secrets:** Add GitHub App credentials (`HEADGATE_APP_ID`, `HEADGATE_APP_PRIVATE_KEY`) and at least one provider key (`HEADGATE_XAI_API_KEY`, `HEADGATE_ANTHROPIC_API_KEY`, or `HEADGATE_OPENAI_API_KEY`).
2. **Copy Wrapper Workflows:**
   - `templates/workflows/headgate.yml` → `.github/workflows/headgate.yml`
   - `templates/workflows/headgate-feedback.yml` → `.github/workflows/headgate-feedback.yml`
   - `templates/workflows/headgate-human-gate.yml` → `.github/workflows/headgate-human-gate.yml`
   - `templates/workflows/headgate-gate-replay.yml` → `.github/workflows/headgate-gate-replay.yml`
3. **Add `.headgate.yml`:** Define `provider`, `review_focus`, `additional_rules`, `features`, and `auto-approval` tiers.
4. **Require `headgate/gate` in Branch Protection:** Pair with `headgate-human-gate.yml` so human approvals cleanly unblock `R3` PRs.

---

## `headgatectl` Rust CLI

[`tools/headgatectl/`](tools/headgatectl/) owns all deterministic workflow logic and is independently testable via `cargo test` and golden parity fixtures:

| Command | Responsibility |
| --- | --- |
| `prepare` | Fetch base-branch `.headgate.yml`, compute changed files, classify `R0`–`R3`, resolve provider & features, and emit review context. |
| `budget-plan` | Compute model, turn cap, token budget, latency SLO, and estimated cost by provider (`xai`, `anthropic`, `openai-compatible`). |
| `preflight` | Run deterministic AST-light/pattern blocker detection in Rust before calling an LLM. |
| `build-context` | Assemble repository context, cross-round finding registry, and prior review state. |
| `evaluate-gate` | Pure gate decision engine with no-downgrade human-approval protection and reconciliation enforcement. |
| `gate apply` | Execute gate evaluation, mirror eligible `R0`–`R2` approvals, and write `headgate/gate`. |
| `reconcile` | Resolve HeadGate-authored PR threads when findings are verified fixed on the current head. |
| `cleanup-stale-reviews` | Dismiss obsolete automated mirror reviews on superseded commits. |
| `check-runtime-deps` | Enforce zero broad PAT fallbacks and no external floating `@main` HeadGate runtime refs. |
| `parity` | Execute the decision engine against `.github/headgate/tests/golden/fixtures/` to prevent semantic drift. |

---

## Configuration (`.headgate.yml`)

```yaml
provider: xai # xai | anthropic | openai-compatible

features:
  security: required
  correctness: on
  concurrency: on
  missing_tests: on
  style_quality: warn
  repo_context: on
  suggestions: safe_only
  exhaustive_ledger: on

auto-approval:
  enabled: true
  loop-controls:
    synchronize-review:
      enabled: false
    feedback-rereview:
      enabled: true
      max-rounds-per-pr: 3
      debounce-minutes: 10
  auto-merge:
    enabled: true
    strategy: squash
    tiers: [R0]
  auto-approve:
    tiers: [R0, R1, R2]
  human-review:
    tiers: [R3]
```

---

## Repository Layout

```text
.github/
  actions/                    # Composite GitHub Actions (auth, runtime resolution, setup, telemetry)
  headgate/
    .claude/rules/            # Reviewer constitution, severity calibration, tone, language & security rules
    knowledge-base/           # Go, frontend, security, and optional fintech/payments domain packs
    prompts/                  # Route prompt fragments (common, standard, deep, security)
    scripts/                  # Zero-dep Node.js review engine, guard, ledger, wiring & recovery helpers
    tests/golden/             # Golden behavioral & classifier fixtures + parity runner
  workflows/                  # Reusable workflows (review, feedback, human-gate, gate-replay) & CI
docs/                         # Architecture decisions, Grok provider guide, runtime & workflow docs
scripts/                      # Local CLI diff-review demo + runtime dependency guard
templates/workflows/          # Thin wrapper templates for consuming repositories
tools/headgatectl/            # Rust CLI owning deterministic review & gate logic
.headgate.yml                 # Repository policy, provider selection, and approval tiers
```

---

## Documentation

- [Architecture & Engineering Design Decisions](docs/architecture-and-design-decisions.md) — Deep dive into fail-closed invariants, base-ref policy isolation, `gh` PATH-shim guard, finding registry, and open roadmap
- [xAI Grok & Multi-Provider Guide](docs/grok-and-providers.md) — Setup for Grok (`grok-4.3` / `grok-4.7`), Anthropic, and OpenAI-compatible endpoints
- [Headgatectl Runtime & Governance](docs/headgatectl-runtime.md) — CLI reference, parity contract, and governance paths
- [Reusable Workflows Guide](docs/reusable-workflows.md) — Multi-repo setup, `synchronize` gate replay, and versioning
- [Security Policy](SECURITY.md) — Threat model, diff privacy (`store: false`), and vulnerability disclosure
- [Contributing](CONTRIBUTING.md) — Local test suite and guidelines for adding preflight rules or providers

## License

MIT License — see [LICENSE](LICENSE).
