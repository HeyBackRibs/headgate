---
globs:
  - "**/*.go"
---

# Go Review Checklist

Use this file for Go-specific review checks. Common voice, severity, verdict,
submission, reconciliation, and budget rules live in the common rule pack:
`constitution.md`, `severity.md`, `review-protocol.md`,
`voice-and-tone.md`, and `budget-management.md`.

## Impact Radius

Before reading extra files:

1. Read the injected diff and identify changed functions and signatures.
2. Find callers with targeted grep.
3. Check tests that reference changed symbols.
4. Read only changed files, callers, and tests that can change a finding.

## Complexity Assessment

- Simple: under 200 changed lines and no sensitive paths. Focus on 1-2 material findings.
- Complex: over 200 changed lines, schema changes, new dependencies, or auth/payment/billing/migration paths. Run the full checklist.

## Business Logic and Financial Domain

| Check | Rule | Why it matters |
| --- | --- | --- |
| Silent coercion of amounts, quantities, dates, or rates | `BIZ-001` | Valid financial values become corrupted defaults. |
| Client-side timestamps for financial record dates | `BIZ-002` | Browser clock and timezone drift break receipts and statements. |
| New query without partner/company scoping | `SEC-007` | Tenant isolation bypass. |
| Auth check after business guard | `SEC-003`/`SEC-007` | Entity status or identity can leak before ownership is verified. |
| Post-payment discarded error without logging | `BIZ-003` | Fire-and-forget is allowed only when failures stay observable. |
| `float32`/`float64` used for a monetary amount | `FIN-001` | Floating point loses cents; money must be integer minor units (or a decimal type). |
| Monetary amount stored or moved without a currency code | `FIN-002` | Amounts are ambiguous and mis-scaled across currencies (JPY/BHD differ from USD). |
| In-place UPDATE of a ledger row where the ledger should be append-only | `FIN-003` | Destroys the audit trail. (A materialized balance backed by immutable journal entries is fine — confirm the ledger is append-only before blocking.) |
| Money-balance mutation with no safe concurrency control | `FIN-004` | Concurrent writers double-spend. Acceptable controls: `SELECT … FOR UPDATE`, serializable isolation, single-writer, or an optimistic version check — flag only when none is present. |

These money invariants (`FIN-001`..`FIN-004`) apply to **every** Go PR, not only payment-path PRs — a float-money calc in `reporting/`, `pricing/`, `invoice/`, or `ledger/` is just as wrong as one under `payment/`. **Carve-out (avoid false positives):** do NOT flag `float64`/`float32` used for ratios, percentages, tax/interest rates, scores, or scientific/statistical values — only when the value is persisted or applied AS a monetary amount (with rounding or currency consequence). On payment-path PRs, `financial-data.md` carries the deeper detail; the rows above are self-contained for non-payment PRs where that KB is not loaded.

## Architecture

| Check | Rule | Why it matters |
| --- | --- | --- |
| Domain imports infrastructure | `ARC-001` | Breaks DDD dependency direction. |
| Business logic in handlers or consumers | `ARC-002` | Logic becomes hard to reuse and test. |
| Domain types depend on ORM/protobuf/HTTP types | `ARC-003` | Domain couples to transport or persistence formats. |
| Cross-aggregate transaction without saga/process manager | `DAT-003` | Consistency depends on infrastructure behavior that may not hold. |
| Interface defined at producer instead of consumer | `PAT-003` | Callers lose control of the contract they need. |

## Error Handling

| Check | Rule |
| --- | --- |
| Error return discarded without handling or logging | `COR-001` |
| Error lacks operation context | `PAT-001` |
| Generic error text cannot diagnose the failing operation | `PAT-001` |
| Raw-string domain errors prevent caller matching | `PAT-002` |

## Resource Management and Concurrency

| Check | Rule |
| --- | --- |
| Missing `Close()` on success or error paths | `COR-003` |
| Goroutine without lifecycle or cancellation | `COR-004` |
| Missing context propagation | `PAT-004` |
| Shared mutable state without synchronization | `COR-002` |
| Pointer escapes mutex-protected state | `COR-002` |

## Postgres and Type Safety

| Check | Rule |
| --- | --- |
| SQL string concatenation with user input | `SEC-001` |
| Nullable sort without explicit null handling where order matters | correctness |
| `Rows.Err()` checked inside the loop instead of after iteration | correctness |
| String literals for statuses or enums | `PAT-002` |
| Primitive types where domain-specific types would prevent mixups | maintainability |

## Testing

| Check | Rule |
| --- | --- |
| New functionality has no tests | `TST-001` |
| Failure paths are untested | `TST-002` |
| Repetitive cases are not table-driven | `TST-003` |

## Skip

- gofmt/goimports/golangci-lint findings.
- Architecture lectures on simple bug fixes.
- Generic "add more tests" comments without a concrete uncovered behavior.
