# Go Style Guide

Engineering principles for writing safe, maintainable Go code. Inspired by NASA's Power of Ten and TigerBeetle's Tiger Style.

## Philosophy

We write software that handles money. Bugs cost real dollars and customer trust.

| Principle | Meaning |
|-----------|---------|
| **Safe** | Errors caught at compile time or fail loudly. No silent failures. |
| **Simple** | Easy to read, debug, change. No magic. |
| **Explicit** | Dependencies, data flow, error paths visible. No hidden behavior. |

## Quick Reference

### Core Rules

| Rule | Do | Don't |
|------|-----|-------|
| Dependencies | Manual injection | DI frameworks (FX, wire) |
| Queries | Raw SQL | ORMs |
| Types | Concrete until abstraction needed | Interfaces everywhere |
| Errors | Always handle, wrap with context | Ignore, use `_`, silent nil |
| Panics | Only package-level const init | Runtime conditions |

### Domain Types

```go
// BAD: Primitive obsession
func CreatePayment(fromAccountID, toAccountID string, amount int64) error

// GOOD: Distinct types prevent misuse
type AccountID string
type Money struct { Cents int64; Currency Currency }
func CreatePayment(from AccountID, to AccountID, amount Money) error
```

### Validation Layers

| Layer | What | Reject With |
|-------|------|-------------|
| **Boundary** (handler) | Format, presence, parsing | 400 Bad Request |
| **Domain** (constructor) | Structural invariants | 400 Bad Request |
| **Service** | Business rules (needs DB) | 400/409/422 |

## Detailed Guides

For comprehensive coverage, read the cookbook:

| Topic | File |
|-------|------|
| Domain Modeling | [cookbook/domain-modeling.md](./cookbook/domain-modeling.md) |
| Error Handling | [cookbook/error-handling.md](./cookbook/error-handling.md) |
| Nil Safety | [cookbook/nil-safety.md](./cookbook/nil-safety.md) |
| Testing Strategy | [cookbook/testing.md](./cookbook/testing.md) |
| Function Design | [cookbook/function-design.md](./cookbook/function-design.md) |
| SQL & Database | [cookbook/sql-database.md](./cookbook/sql-database.md) |
| Observability | [cookbook/observability.md](./cookbook/observability.md) |

## Code Review Checklist

**Error handling:**
- [ ] All errors handled (no `_`, no ignored returns)
- [ ] Errors wrapped with context (`fmt.Errorf("op: %w", err)`)
- [ ] No panics outside package-level init

**Safety:**
- [ ] Nil pointers checked before dereference
- [ ] Domain types for IDs, money (not primitives)
- [ ] Validation at appropriate layers

**Code quality:**
- [ ] Context passed through I/O
- [ ] No hidden goroutines in library code
- [ ] Functions < 60-70 lines
- [ ] Raw SQL, no ORM magic
- [ ] Structured logs with consistent fields

**Testing:**
- [ ] Error paths tested
- [ ] Repos: real Postgres (testcontainers)
- [ ] Services: mocked repos
- [ ] E2E for complete flows
- [ ] Idempotency tests for payments
- [ ] Race condition tests for concurrent ops

## References

- [Effective Go](https://go.dev/doc/effective_go)
- [Go Code Review Comments](https://go.dev/wiki/CodeReviewComments)
- [NASA Power of Ten Rules](https://en.wikipedia.org/wiki/The_Power_of_10:_Rules_for_Developing_Safety-Critical_Code)
- [TigerBeetle Tiger Style](https://github.com/tigerbeetle/tigerbeetle/blob/main/docs/TIGER_STYLE.md)
