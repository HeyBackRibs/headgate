# HeadGate

<p align="center">
  <strong>Deterministic-first AI pull request review and merge-gate engine — Rust control plane, zero-dependency Node.js runner, first-class xAI Grok support.</strong>
</p>

<p align="center">
  <a href="https://github.com/HeyBackRibs/headgate/actions/workflows/headgatectl-rust.yml"><img alt="CI" src="https://github.com/HeyBackRibs/headgate/actions/workflows/headgatectl-rust.yml/badge.svg"></a>
  <a href="https://github.com/HeyBackRibs/headgate/actions/workflows/headgate-runtime-guard.yml"><img alt="Runtime Guard" src="https://github.com/HeyBackRibs/headgate/actions/workflows/headgate-runtime-guard.yml/badge.svg"></a>
  <a href="https://github.com/HeyBackRibs/headgate/actions/workflows/headgate-parity.yml"><img alt="Parity" src="https://github.com/HeyBackRibs/headgate/actions/workflows/headgate-parity.yml/badge.svg"></a>
  <img alt="Rust 2021 (3 deps)" src="https://img.shields.io/badge/Rust-2021%20%283%20deps%29-orange.svg">
  <img alt="Node.js 22 (0 npm deps)" src="https://img.shields.io/badge/Node.js-22%20%280%20npm%20deps%29-339933.svg">
  <img alt="xAI Grok Responses API" src="https://img.shields.io/badge/xAI%20Grok-Responses%20API-000000.svg">
  <a href="LICENSE"><img alt="License: MIT" src="https://img.shields.io/badge/License-MIT-blue.svg"></a>
</p>

<p align="center">
  <a href="#quickstart">Quickstart</a> &middot;
  <a href="#why-headgate">Why HeadGate</a> &middot;
  <a href="#architecture">Architecture</a> &middot;
  <a href="#fail-closed-security-model">Security Model</a> &middot;
  <a href="#grok--multi-provider-routing">Grok &amp; Providers</a> &middot;
  <a href="#headgatectl-rust-cli--preflight-engine">CLI &amp; Rules</a> &middot;
  <a href="#testing--behavioral-parity">Testing</a> &middot;
  <a href="#add-headgate-to-a-repository">Deploy</a>
</p>

---

## Why HeadGate

Most AI PR reviewers optimize for comment volume. **HeadGate** separates the **deterministic control plane** ([`headgatectl`](tools/headgatectl/), written in Rust with 3 direct crate dependencies) from the **LLM reasoning plane** (zero-dependency Node.js runners supporting xAI Grok, Anthropic Claude, and OpenAI-compatible endpoints) so branch-protection verdicts (`headgate/gate`) stay anchored to each pull request's verified Git `HEAD` SHA and fail closed when evidence is missing, contradictory, or tampered with.

| Dimension | Typical AI PR Bot | HeadGate |
| --- | --- | --- |
| **Verdict Authority** | Markdown prose decides pass/fail | Deterministic Rust state machine (`evaluate-gate`) + base64 findings ledger govern `headgate/gate` |
| **Policy Tamper Resistance** | Reads repo config from the PR head branch | `.headgate.yml` & repo risk classifiers load strictly from the **base branch** (`BASE_SHA`); `.github/*`, `.headgate.yml`, `CODEOWNERS`, and `go.mod` force `R3` |
| **Pre-LLM Screening** | Sends every diff directly to an LLM | Rust preflight scans diffs for 21 security, concurrency, and reliability rules before spending model tokens |
| **Multi-Round & Stale State** | Re-posts duplicate findings or leaves stale green checks | Compiles a cross-round finding registry (`finding_registry.rs`), reconciles fixed threads on `HEAD`, and dismisses stale bot approvals |
| **Provider Outage Behavior** | Errors out, skips silently, or leaves check green | `Retry-After` jittered backoff followed by a fail-closed degraded `REQUEST_CHANGES` review closing `headgate/gate` |
| **Runtime Footprint** | SaaS webhook + heavy JS dependency tree | Self-hosted GitHub Actions + `cargo` CLI (`clap`, `serde`, `serde_json`) + **zero-`npm-install`** Node.js 22 scripts |

---

## Quickstart

Run locally on any machine with Rust and Node.js 22 — no GitHub App, cloud secrets, or `npm install` required.

### 1. Offline Review Demo (Rust Preflight + xAI Grok Budget Planner)

```sh
git clone https://github.com/HeyBackRibs/headgate.git
cd headgate

node scripts/headgate-local-review.js --sample --dry-run
```

Sample output:

```text
HeadGate Local Review (DRY-RUN)
Provider: xai | Model: grok-4.3 | Risk Tier: R3
Route: standard-review (standard) | Est. Cost: $0.25

Deterministic Preflight (3 finding(s)):
  - [SEC-SQL-001] CRITICAL internal/payment/client.go:16 — SQL is constructed dynamically from string interpolation or concatenation.
    Fix: Use parameterized queries and allowlist dynamic identifiers such as ORDER BY columns.
  - [GOSEC-HTTP-001] HIGH internal/payment/client.go:9 — Sensitive service path uses plaintext HTTP.
    Fix: Use HTTPS or an internal transport with authenticated encryption.
  - [GO-HTTP-001] HIGH internal/payment/client.go:12 — HTTP client has no timeout and can hang indefinitely.
    Fix: Set a non-zero Timeout or use a client factory that enforces deadlines.

Model Review: skipped (dry-run / offline preview).
To run live with xAI Grok:
  XAI_API_KEY=<your-key> node scripts/headgate-local-review.js --sample --provider xai
```

### 2. Live Review with xAI Grok (`store: false` Diff Privacy)

HeadGate defaults to `store: false` against `POST https://api.x.ai/v1/responses` so repository diffs are not retained server-side:

```sh
# Live review of the built-in payment client sample with grok-4.3
XAI_API_KEY=<your-xai-key> node scripts/headgate-local-review.js --sample --provider xai

# Live review of your staged git changes with grok-4.7 before opening a PR
XAI_API_KEY=<your-xai-key> node scripts/headgate-local-review.js --staged --provider xai --model grok-4.7
```

### 3. Run the Full Hermetic Test Suite (436 Tests)

```sh
make test-all
```

Runs `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, all `220` Rust tests, `headgatectl parity`, all `216` zero-dependency Node.js tests, and the runtime dependency guard.

---

## Architecture

<p align="center">
  <img src="assets/headgate-architecture.svg" alt="HeadGate architecture diagram" width="100%">
</p>

1. **Control Plane ([`tools/headgatectl/`](tools/headgatectl/)):** Fetches base-branch policy, runs deterministic diff preflight (`preflight`), computes risk tier & model budgets (`prepare`, `budget-plan`), builds sanitized cross-round context (`build-context`), evaluates `headgate/gate` (`evaluate-gate`, `gate apply`), reconciles fixed threads (`reconcile`), and verifies parity fixtures (`parity`).
2. **Reasoning Plane ([`.github/headgate/scripts/`](.github/headgate/scripts/run-fast-review.js)):** Executes fast single-pass reviews (`run-fast-review.js`) across xAI Grok, Anthropic, or OpenAI-compatible endpoints, or deep agentic reviews via Claude Code, then enforces ledger structure and verdict consistency through a `gh` PATH-shim (`guard-review-submission.js`).

### Risk Tier & Merge Policy Matrix (`R0`–`R3`)

| Tier | Classification Trigger | Default `xai` Route & Model | `headgate/gate` & Merge Policy |
| --- | --- | --- | --- |
| **`R0`** | Docs, lockfiles, and non-governance configs only | `trivial-review` (`grok-4.3`, `$0.01`) | Can mirror `APPROVE` on clean ledger and trigger `squash` auto-merge |
| **`R1`** | Non-security code diff `< 200` lines | `trivial-review` (`grok-4.3`, `$0.01`) | Can mirror `APPROVE` on clean ledger; manual merge required |
| **`R2`** | Non-security `200–2,999` lines, or security/payment diff `< 1,500` lines | `fast-review` / `standard-review` (`grok-4.3`, `$0.08–$0.25`) + security pass | Can mirror `APPROVE` on clean ledger; escalates cleanly on blockers |
| **`R3`** | Security diff `>= 1,500` lines, code `>= 3,000` lines, or governance paths (`.github/*`, `.headgate.yml`, `CODEOWNERS`, `go.mod`) | `standard-review` (`grok-4.3`, `$0.12–$0.25`) or `deep-review` `> 3,000` lines (`grok-4.7`, `$0.65`) | Bot `APPROVE` forbidden (`COMMENT` / `REQUEST_CHANGES` only); requires explicit human approval (`headgate-human-gate.yml`) |

---

## Fail-Closed Security Model

| Attack / Failure Vector | Fail-Closed Invariant | Enforced By |
| --- | --- | --- |
| PR edits `.headgate.yml` or `.github/*` to weaken checks or lower risk | Policy & repo classifiers read from `BASE_SHA` only; governance paths force `R3` | [`workflow_scripts.rs`](tools/headgatectl/src/workflow_scripts.rs), [`classify_harness.rs`](tools/headgatectl/src/classify_harness.rs) |
| Model writes `"## Verdict: Ship It"` while logging a `high`/`critical` finding | `gh` PATH-shim blocks `APPROVE` if the findings ledger is missing, contradictory, or `R3` | [`guard-review-submission.js`](.github/headgate/scripts/guard-review-submission.js), [`submit-review.js`](.github/headgate/scripts/submit-review.js) |
| Finding text contains `-->` to break HTML parsing or inject prompt instructions | Base64-framed `headgate-findings-ledger` prevents truncation; registry neutralizes payloads | [`ledger-comment.js`](.github/headgate/scripts/ledger-comment.js), [`finding_registry.rs`](tools/headgatectl/src/finding_registry.rs) |
| Automation reruns after a human already approved an `R3` PR | No-downgrade guard preserves valid current-head human approvals unless new blockers appear | [`evaluate_gate.rs`](tools/headgatectl/src/evaluate_gate.rs), [`workflow.rs`](tools/headgatectl/src/workflow.rs) |
| Author pushes new commits after an old review approved the PR | Reviews, ledgers, and human overrides scope strictly to `HEAD_SHA`; stale bot reviews dismiss | [`same-head-reviews.js`](.github/headgate/scripts/same-head-reviews.js), [`cleanup_stale_reviews.rs`](tools/headgatectl/src/cleanup_stale_reviews.rs) |
| Model API returns `429`/`5xx` or times out | Bounded `Retry-After` jittered backoff, then degraded `REQUEST_CHANGES` failing `headgate/gate` | [`run-fast-review.js`](.github/headgate/scripts/run-fast-review.js) |
| Workflow adds `secrets.ACCESS_TOKEN` or external floating `@main` refs | Rejected in CI by dual bash + Rust runtime dependency guards | [`check-headgate-runtime-deps.sh`](scripts/check-headgate-runtime-deps.sh), [`runtime_deps.rs`](tools/headgatectl/src/runtime_deps.rs) |

---

## Grok & Multi-Provider Routing

HeadGate selects models and token/turn budgets per provider using `headgatectl budget-plan` (set `provider:` in `.headgate.yml` or auto-detected in [`review.yml`](.github/workflows/review.yml)):

| Provider | Wire Protocol / Runtime | Default Models & Estimated Cost | Env Var / GitHub Secret |
| --- | --- | --- | --- |
| **`xai` (Grok)** | xAI Responses API (`POST /v1/responses`, `store: false`) | `grok-4.3` (`$0.01–$0.25` trivial/standard) &middot; `grok-4.7` (`$0.65` complex) | `XAI_API_KEY` / `HEADGATE_XAI_API_KEY` |
| **`anthropic`** | Anthropic Messages API + `claude-code-action` deep lane | `claude-sonnet-4-6` (`$0.02–$0.45`) &middot; `claude-opus-4-6` (`$1.50` complex) | `ANTHROPIC_API_KEY` / `HEADGATE_ANTHROPIC_API_KEY` |
| **`openai-compatible`** | Chat Completions (`/v1/chat/completions`) | `gpt-5.4` (`$0.02–$0.90`) or custom `model:` (OpenRouter, vLLM, Ollama) | `OPENAI_API_KEY` / `HEADGATE_OPENAI_API_KEY` + `HEADGATE_OPENAI_BASE_URL` |

Inspect any routing decision locally in JSON:

```sh
cargo run --quiet --manifest-path tools/headgatectl/Cargo.toml -- \
  budget-plan --provider xai --mode gate --risk-tier R2 --review-files 4 --diff-lines 350
```

See [docs/grok-and-providers.md](docs/grok-and-providers.md) for custom endpoints, model overrides, and retry configuration.

---

## `headgatectl` Rust CLI & Preflight Engine

[`tools/headgatectl/`](tools/headgatectl/Cargo.toml) compiles to a standalone Rust binary with **3 direct dependencies** (`clap`, `serde`, `serde_json`):

| Command | Responsibility |
| --- | --- |
| `prepare` | Fetch base-branch `.headgate.yml`, filter changed files, classify `R0`–`R3`, resolve provider & features, and emit outputs. |
| `budget-plan` | Compute route, model, turn limit, token budget, latency SLO, and cost estimate by provider (`xai`, `anthropic`, `openai-compatible`). |
| `preflight` | Scan changed files deterministically in Rust across 21 security, concurrency, and reliability rules before calling an LLM. |
| `build-context` | Assemble repository policy context, sanitized cross-round finding registry, and test-wiring analysis. |
| `evaluate-gate` | Pure gate state machine enforcing current-head reviews, no-downgrade human overrides, and fail-closed reconciliation. |
| `gate apply` | Execute `evaluate-gate`, mirror eligible `R0`–`R2` approvals via GitHub App auth, and write `headgate/gate`. |
| `reconcile` | Auto-resolve HeadGate-authored review threads verified addressed on `HEAD`. |
| `cleanup-stale-reviews` | Dismiss obsolete automated mirror reviews from superseded commits. |
| `check-runtime-deps` | Fail CI on `secrets.ACCESS_TOKEN` or external floating `@main` HeadGate workflow/action refs. |
| `parity` | Execute the live classifier and gate decision engine against `.github/headgate/tests/golden/` to prevent behavior drift. |

<details>
<summary><strong>Deterministic Preflight Rules Catalog (21 Rust Rules in <code>preflight_rules.rs</code>)</strong></summary>

| Category | Rule IDs & Default Severity |
| --- | --- |
| **Security (7)** | `SEC-SECRET-001` (`critical` hardcoded credential), `SEC-SQL-001` (`critical` dynamic SQL), `GOSEC-CORS-001` (`critical` wildcard CORS + credentials), `SEC-REDIRECT-001` (`critical` open redirect), `SEC-XSS-001` (`critical` reflected response output), `GOSEC-HTTP-001` (`high` plaintext internal/payment HTTP), `GOSEC-FILE-001` (`high` permissive sensitive file mode) |
| **Concurrency (3)** | `GO-GOROUTINE-001` (`critical` unbounded goroutine loop), `GO-RACE-001` (`high` unsynchronized global mutation), `GO-GLOBAL-001` (`high` mutable package-level state) |
| **Reliability & Resources (7)** | `GO-ERR-001` (`high` ignored error), `GO-RESOURCE-001` (`high` unclosed HTTP response body), `GO-RESOURCE-002` (`high` unclosed file), `GO-PANIC-001` (`high` production panic), `GO-RETRY-001` (`high` recursive retry/control flow), `GO-HTTP-001` (`high` `http.Client` without timeout), `GO-HTTP-002` (`high` HTTP request without context) |
| **API & Type Hygiene (4)** | `GO-DEPRECATED-001` (`medium` `ioutil`), `GO-CTX-001` (`medium` handler/service missing `context.Context`), `GO-FUNC-001` (`medium` parameter count over threshold), `GO-TYPED-001` (`medium` untyped map on sensitive paths) |

Rule definitions and negative controls live in [`preflight_rules.rs`](tools/headgatectl/src/preflight_rules.rs).

</details>

---

## Testing & Behavioral Parity

HeadGate enforces behavioral parity across its Rust state machine, golden JSON fixtures, shell guards, and Node.js runtime via `make test-all`:

| Suite | Scope | Verification Count | Target |
| --- | --- | --- | --- |
| **Rust Unit Suite** | Budget routing, 21 preflight rules, gate state machine, finding registry, reconciliation, runtime guard | **149 tests** | [`tools/headgatectl/src/`](tools/headgatectl/Cargo.toml) |
| **Rust CLI Integration** | End-to-end CLI subcommands, workflow script invariants, prompt contracts, fail-closed assertions | **54 tests** | [`cli.rs`](tools/headgatectl/tests/cli.rs) |
| **Executed Golden Parity** | Live risk classifier (`10` fixtures) + live behavioral decision scenarios (`10` fixtures) + negative corpus | **17 tests** + `parity` | [`golden_executed.rs`](tools/headgatectl/tests/golden_executed.rs), [`run-parity.sh`](.github/headgate/tests/parity/run-parity.sh) |
| **Zero-Dep Node.js Suite** | Multi-provider review (`xai`/`anthropic`/`openai-compatible`), `gh` PATH-shim guard, base64 ledger, test wiring, local CLI | **216 tests** | [`.github/headgate/scripts/`](.github/headgate/scripts/run-fast-review.test.js), [`scripts/`](scripts/headgate-local-review.test.js) |
| **Static & Runtime Gates** | `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, runtime dependency guard tests | Enforced in CI | [`Makefile`](Makefile), [`check-headgate-runtime-deps.sh`](scripts/check-headgate-runtime-deps.sh) |

---

## Add HeadGate to a Repository

Consuming repositories stay lightweight: copy four thin wrapper workflows and a `.headgate.yml` policy file while calling reusable workflows hosted in `HeyBackRibs/headgate`.

1. **Configure Repository Secrets:** Add scoped GitHub App credentials (`HEADGATE_APP_ID`, `HEADGATE_APP_PRIVATE_KEY`) plus one provider key (`HEADGATE_XAI_API_KEY`, `HEADGATE_ANTHROPIC_API_KEY`, or `HEADGATE_OPENAI_API_KEY`).
2. **Copy Thin Wrapper Workflows:**
   - [`templates/workflows/headgate.yml`](templates/workflows/headgate.yml) &rarr; `.github/workflows/headgate.yml`
   - [`templates/workflows/headgate-feedback.yml`](templates/workflows/headgate-feedback.yml) &rarr; `.github/workflows/headgate-feedback.yml`
   - [`templates/workflows/headgate-human-gate.yml`](templates/workflows/headgate-human-gate.yml) &rarr; `.github/workflows/headgate-human-gate.yml`
   - [`templates/workflows/headgate-gate-replay.yml`](templates/workflows/headgate-gate-replay.yml) &rarr; `.github/workflows/headgate-gate-replay.yml`
3. **Add [`.headgate.yml`](.headgate.yml):** Set `provider` (`xai` / `anthropic` / `openai-compatible`), optional `model`, `review_focus`, `additional_rules`, `features`, and `auto-approval` tiers.
4. **Require `headgate/gate` in Branch Protection:** Pair with `headgate-human-gate.yml` so human approvals unblock `R3` PRs cleanly.

<details>
<summary><strong>Example <code>.headgate.yml</code> Policy Configuration</strong></summary>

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

</details>

<details>
<summary><strong>Repository Layout</strong></summary>

```text
.github/
  actions/                    # Composite GitHub Actions (auth, runtime resolution, setup, telemetry)
  headgate/
    .claude/rules/            # Reviewer constitution, severity calibration, tone, language & security rules
    knowledge-base/           # Go, frontend, security, and optional fintech/payments domain packs
    prompts/                  # Route prompt fragments (common, standard, deep, security)
    scripts/                  # Zero-dep Node.js review engine, guard, ledger, wiring & recovery helpers
    tests/golden/             # Golden behavioral (10) & classifier (10) fixtures + parity runner
  workflows/                  # Reusable workflows (review, feedback, human-gate, gate-replay) & CI
assets/                       # Architecture SVG diagram
docs/                         # Architecture decisions, Grok provider guide, runtime & reusable workflow docs
scripts/                      # Local CLI diff-review demo + runtime dependency guard
templates/workflows/          # Thin wrapper templates for consuming repositories
tools/headgatectl/            # Rust CLI owning deterministic review & gate logic (3 direct deps)
.headgate.yml                 # Repository policy, provider selection, and approval tiers
```

</details>

---

## Documentation

- [Architecture & Engineering Design Decisions](docs/architecture-and-design-decisions.md) — Fail-closed invariants, base-branch policy isolation, `gh` PATH-shim guard, cross-round finding registry, and open roadmap
- [xAI Grok & Multi-Provider Guide](docs/grok-and-providers.md) — Configuration for Grok (`grok-4.3` / `grok-4.7`), `store: false`, Anthropic, and OpenAI-compatible endpoints (OpenRouter, vLLM, Ollama)
- [Headgatectl Runtime & Governance](docs/headgatectl-runtime.md) — CLI subcommand reference, parity contract, and governance paths
- [Reusable Workflows Guide](docs/reusable-workflows.md) — Multi-repo setup, `synchronize` gate replay, and versioning
- [Security Policy](SECURITY.md) — Threat model, diff privacy guarantees, and vulnerability disclosure
- [Contributing](CONTRIBUTING.md) — Local verification suite and guidelines for adding preflight rules or providers

## License

MIT License — see [LICENSE](LICENSE).
