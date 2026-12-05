# Observability

Code without observability is code we can't debug in production.

## Structured Logging

Use structured logging with consistent field names.

```go
// BAD: Unstructured, inconsistent
log.Printf("processing invoice %s for customer %s", invoiceID, customerID)

// GOOD: Structured, consistent fields
logger.Info("processing invoice",
    "invoice_id", invoiceID,
    "customer_id", customerID,
    "amount_cents", amount.Cents,
)
```

## Standard Field Names

| Field | Purpose |
|-------|---------|
| `invoice_id`, `customer_id`, `payment_id` | Domain entity IDs |
| `error` | Error messages |
| `duration_ms` | Operation timing |
| `trace_id`, `span_id` | Distributed tracing |

## Log at Boundaries

Log when data enters or exits the system:
- HTTP/gRPC request received (with request ID)
- External API called (with response time)
- Message published/consumed
- Database query executed (in development only, or sampled)

**Don't log** inside tight loops or for every internal function call.

## Propagate Trace Context

When calling external services, propagate trace context.

```go
func (c *PaymentClient) Charge(ctx context.Context, req ChargeRequest) error {
    // Context carries trace_id, span_id automatically if instrumented
    resp, err := c.httpClient.Do(req.WithContext(ctx))
    // ...
}
```

## Tooling

Enable these in CI:

```yaml
# .golangci.yml
linters:
  enable:
    - errcheck      # Unchecked errors
    - govet         # Suspicious constructs
    - ineffassign   # Unused assignments
    - staticcheck   # Static analysis (includes gosimple)
    - unused        # Unused code
    - nilnil        # Returns nil, nil
    - nilerr        # Returns nil when err is not nil
    - exhaustive    # Enum switch exhaustiveness
```

Run before commit:
- `go fmt`
- `go vet`
- `golangci-lint run`

## References

- [Effective Go](https://go.dev/doc/effective_go)
- [Go Code Review Comments](https://go.dev/wiki/CodeReviewComments)
- [NASA Power of Ten Rules](https://en.wikipedia.org/wiki/The_Power_of_10:_Rules_for_Developing_Safety-Critical_Code)
- [TigerBeetle Tiger Style](https://github.com/tigerbeetle/tigerbeetle/blob/main/docs/TIGER_STYLE.md)
