# Idempotency Patterns for Payment Systems

Network failures between client and server create ambiguity: did the payment go through? Without idempotency, retrying produces double charges. This is the #1 source of payment inconsistency in distributed systems.

## Rules

### Every Mutating Payment Endpoint Must Accept an Idempotency Key

```go
// GOOD -- idempotency key from header, stored in Postgres
func (h *Handler) CreatePayment(w http.ResponseWriter, r *http.Request) {
    idempotencyKey := r.Header.Get("Idempotency-Key")
    if idempotencyKey == "" {
        respondError(w, http.StatusBadRequest, "Idempotency-Key header required")
        return
    }
    // Check if key already processed...
}

// BAD -- no idempotency key, retries create duplicates
func (h *Handler) CreatePayment(w http.ResponseWriter, r *http.Request) {
    // just processes the payment directly
}
```

### What to Flag

- Any POST/PUT/PATCH endpoint in a payment path without idempotency key handling
- Idempotency keys stored in memory (lost on restart) instead of Postgres
- Missing uniqueness constraint on the idempotency key column
- Idempotency check that doesn't validate request params match (same key, different amount = error)

### Atomic Phases with Recovery Points (Brandur/Stripe Pattern)

Break multi-step payment flows into phases. Each external API call gets its own phase. All local DB operations between external calls form intermediate phases.

```go
// GOOD -- recovery points let retries resume from last checkpoint
type IdempotencyKey struct {
    Key           string    // user-provided, UUID recommended
    LockedAt      *time.Time
    RequestParams []byte    // validates request consistency
    RecoveryPoint string    // "started" -> "charge_created" -> "payout_scheduled" -> "finished"
    ResponseCode  int       // cached final result
    ResponseBody  []byte
}

// Resume from last recovery point on retry
switch key.RecoveryPoint {
case "started":
    // create the charge
case "charge_created":
    // schedule the payout
case "payout_scheduled":
    // finalize
}

// BAD -- no recovery points, entire flow re-executes on retry
func processPayment(ctx context.Context, req PaymentRequest) error {
    charge, err := stripe.CreateCharge(req.Amount)  // might double-charge
    if err != nil { return err }
    return db.RecordPayment(charge.ID)
}
```

### What to Flag

- Multi-step payment flows without recovery points
- External API calls (PSP, bank) not wrapped in atomic phases
- Missing database transaction around recovery point updates

### Error Classification Is Mandatory

```go
// GOOD -- classify errors to determine retry behavior
func classifyError(err error) ErrorClass {
    var apiErr *psp.APIError
    if errors.As(err, &apiErr) {
        switch apiErr.StatusCode {
        case 402: return NonRecoverable  // invalid card -- don't retry
        case 503: return Recoverable     // service unavailable -- retry
        }
    }
    if errors.Is(err, context.DeadlineExceeded) {
        return Recoverable  // timeout -- retry with backoff
    }
    return NonRecoverable  // unknown -- don't retry by default
}

// BAD -- retrying everything, including permanent failures
for i := 0; i < 3; i++ {
    err := processPayment(ctx, req)
    if err == nil { break }
    time.Sleep(time.Second)  // retries invalid card errors too
}
```

### What to Flag

- Retry loops without error classification
- Retrying 4xx errors (permanent failures)
- Missing exponential backoff with jitter (causes thundering herd)
- Retry without checking idempotency first

### Idempotency Key Expiration

Keys must expire. 24 hours is the industry standard (Stripe). Without expiration, the idempotency table grows unbounded.

### What to Flag

- No TTL/expiration on idempotency key records
- Expiration longer than 72 hours without documented justification

## Review Checklist

- [ ] All mutating payment endpoints accept `Idempotency-Key` header
- [ ] Keys stored in Postgres with UNIQUE constraint
- [ ] Request params validated against stored key (same key, different params = 409)
- [ ] Multi-step flows have recovery points
- [ ] Errors classified as recoverable vs non-recoverable
- [ ] Retry strategy uses exponential backoff with jitter
- [ ] Keys have expiration (24-72h)
- [ ] Concurrent requests with same key handled (database-level locking)

## Sources

- [Stripe -- Designing Robust APIs with Idempotency](https://stripe.com/blog/idempotency)
- [Brandur -- Implementing Idempotency Keys in Postgres](https://brandur.org/idempotency-keys)
- [Airbnb -- Avoiding Double Payments](https://medium.com/airbnb-engineering/avoiding-double-payments-in-a-distributed-payments-system-2981f6b070bb)
