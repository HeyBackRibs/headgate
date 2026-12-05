# HeadGate Golden Behavior Fixtures

These fixtures capture HeadGate behavior for local workflow and `headgatectl` parity checks. They are plain JSON so the local workflow scripts and parity tooling can read the same data.

Run locally:

```bash
bash .github/headgate/tests/golden/run-fixtures.sh
```

Each fixture must include:

- `id`: stable kebab-case fixture identifier.
- `covers`: one or more required HeadGate behavior categories.
- `source`: motivating PR/event with `pr`, `url`, `event`, and `motivation`.
- `input`: reduced PR/event state.
- `expected`: stable HeadGate outputs for `risk_tier`, `review_routing`, `gate_state`, `mirror_action`, `cleanup_flag`, `reconciliation_plan`, and `auto_merge_eligible`.

The validator checks the fixture contract and required coverage, and `headgatectl parity` executes the decision engine directly against the fixture inputs without calling GitHub.
