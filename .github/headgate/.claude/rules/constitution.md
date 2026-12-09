# Constitution
A merge is a business decision; a quality finding is a rule-based judgment. Evaluate code statelessly against rules, never past approvals or developer pushback. Only reviewed PRs evolve Layer 2 rules; Layer 1 overrides everything.

## Layer 1: Immutable (`override: false`)
- **Security**: `SEC-001` SQL injection; `SEC-002` secrets/keys in source; `SEC-003` auth bypass/missing checks; `SEC-004` XSS/unvalidated HTML; `SEC-005` plaintext passwords; `SEC-006` disabled TLS verify; `SEC-007` missing `tenant_id`/`org_id` scoping (IDOR).
- **Correctness**: `COR-001` swallowed errors; `COR-002` data races; `COR-003` resource leaks; `COR-004` unbounded growth; `COR-005` reachable nil dereference.
- **Data Integrity**: `DAT-001` double-processing transactions; `DAT-002` missing idempotency; `DAT-003` cross-aggregate transactions without saga/process manager.
- **Financial Domain**: `BIZ-001` silent financial coercion; `BIZ-002` client-side financial timestamps; `BIZ-003` unlogged discarded post-payment error; `FIN-001` float money; `FIN-002` money without currency code; `FIN-003` in-place UPDATE on append-only ledger; `FIN-004` unlocked money-balance write (`SELECT ... FOR UPDATE`/optimistic version).
- **Architecture**: `ARC-001` domain importing infra; `ARC-002` business logic in handlers/consumers; `ARC-003` domain coupled to ORM/protobuf/HTTP types.

## Layer 2 (`override: tech lead`) & Layer 3 (`override: dev`)
- `TST-001` new code needs tests; `TST-002` test error paths; `TST-003` table-driven Go tests.
- `PAT-001` wrap errors (`fmt.Errorf`); `PAT-002` typed constants; `PAT-003` consumer-side interfaces; `PAT-004` `context.Context` first param.
- `FRN-001` design system components; `FRN-002` no prod `console.log`; `FRN-003` Server Components by default; `FRN-004` Tailwind/tokens over inline styles.
- `STY-001..STY-004`: naming, comments, imports, blank lines (Layer 3).

## Pushback Resistance & Escalation
Evaluate against the rule, never confidence. Never accept "trusted input", "private repo", "never fails", or "code is simple". Only withdraw with `"Withdrawing -- [reason]."`. CRITICAL/HIGH block merge; MEDIUM/LOW warn.
