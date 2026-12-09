# `headgatectl` Rust Control Plane

[`tools/headgatectl`](../tools/headgatectl) compiles to a standalone binary (`tools/headgatectl/target/release/headgatectl`) with three crates (`clap`, `serde`, `serde_json`), and [`.github/actions/headgate-runtime/action.yml`](../.github/actions/headgate-runtime/action.yml) fetches SHA256-verified static Linux release binaries (`x86_64` / `aarch64`) with automatic `cargo build --release` fallback.

| Area | Modules / Targets | Purpose |
| :--- | :--- | :--- |
| Policy & Context | `prepare.rs`, `budget.rs`, `classify.rs`, `commands.rs` | Base `.headgate.yml` loading, `R0–R3` classification, budget/context assembly |
| Preflight & Parity | `preflight.rs`, `preflight_rules.rs`, `parity.rs` | 21-rule parallel Go scanner and golden fixture parity verifier |
| Gate, Guard & Ledger | `evaluate_gate.rs`, `workflow.rs`, `review_ops.rs`, `ledger.rs`, `finding_registry.rs`, `reconcile.rs` | Fail-closed gate evaluation, `gh` command guard, base64 ledgers, reconciliation |
| Local Review & Audit | `review_ops.rs` (`review`, `gh-guard`, `submit-review`), `runtime_deps.rs` | Local diff/preflight runner and `RUNTIME_FILES` workflow dependency guard |

## CLI Subcommands & `Makefile` Targets
- **Subcommands:** `prepare`, `budget-plan`, `gate apply`, `preflight`, `build-context`, `evaluate-gate`, `cleanup-stale-reviews`, `reconcile`, `check-runtime-deps`, `parity`, `gh-guard`, `submit-review`, `submit-preflight`, `ensure-review`, `ledger`, `recover-review`, `record-security-pass`, `prepare-git-refs`, `test-wiring`, `review`.
- **`Makefile`:** `headgatectl-build`, `headgatectl-fmt`, `headgatectl-lint`, `headgatectl-test`, `headgatectl-parity`, `headgatectl-check`, `test-js`, `test-guard`, `test`, `test-all`, `bench`, `demo-preflight`, `demo-review`.
- **Feedback Re-Review & Protection:** [`.github/workflows/headgate-feedback.yml`](../.github/workflows/headgate-feedback.yml) delegates to reusable feedback workflows enforcing max rounds, debounce windows, `reconcile`, and `evaluate-gate` branch protection checks.
