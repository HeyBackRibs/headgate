# Contributing to HeadGate

Contributions to deterministic rules, provider adapters, workflow hardening, and test coverage are welcome.

## Local Development Prerequisites

- **Rust toolchain** (`cargo`, `rustfmt`, `clippy`)
- **Node.js 22+** (`node --test`)
- **`bash`** and **`jq`** (for parity and runtime-dependency guard tests)

Zero npm packages are required — all Node.js scripts use built-in standard-library APIs only.

## Verification Suite

Run the complete local verification suite before opening a PR:

```sh
make test-all
```

That runs:

1. `make headgatectl-check` — `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, and all Rust unit, CLI, and executed-golden tests.
2. `make headgatectl-parity` — executes `headgatectl parity` against `.github/headgate/tests/golden/fixtures/`.
3. `make test-js` — runs all `node --test` suites under `.github/headgate/scripts/` and `scripts/`.
4. `make test-guard` — runs `scripts/check-headgate-runtime-deps.test.sh` and `scripts/check-headgate-runtime-deps.sh`.

You can also run the offline local review demo:

```sh
make demo-review
```

## Architecture Boundaries

- **Deterministic logic belongs in Rust (`tools/headgatectl/`).** Keep risk classification, preflight checks, budget planning, finding registry compilation, thread reconciliation, and gate evaluation testable without live GitHub tokens.
- **No broad PAT fallbacks.** Workflows must mint scoped GitHub App tokens via `.github/actions/headgate-auth` or use `github.token` where read/status scopes suffice. Never introduce `secrets.ACCESS_TOKEN`.
- **Base-branch policy integrity.** Anything that shapes risk tiers, exclusions, review focus, or auto-approval thresholds must be read from the PR base branch, never from the PR head.
- **Preserve parity.** Any change to risk routing, budget planning, reconciliation, or gate logic must pass `headgatectl parity` and `golden_executed.rs`.
- **Keep Node scripts dependency-free.** Scripts in `.github/headgate/scripts/` and `scripts/` run directly on standard GitHub runners with zero `npm install` step.

## Adding a Preflight Rule or Provider

- **Preflight rules:** Add deterministic pattern/AST-light checks in `tools/headgatectl/src/preflight_rules.rs` with both positive findings and negative controls in the unit tests.
- **Model providers:** Add budget mappings in `tools/headgatectl/src/budget.rs` and the API adapter + unit tests in `.github/headgate/scripts/run-fast-review.js` and `.github/headgate/scripts/run-fast-review.test.js`.
- **Golden fixtures:** Add behavior cases under `.github/headgate/tests/golden/fixtures/` and register field ownership in `tools/headgatectl/src/ownership.rs`.
