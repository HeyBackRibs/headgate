# Payment State Machine Design

Payments are never atomic -- they are state machines with explicit transitions. A payment moves through phases, and each transition must be guarded, logged, and recoverable.

## Canonical Payment States

```
CREATED -> PENDING -> AUTHORIZED -> CAPTURED -> SETTLED
                  \-> FAILED
           \-> CANCELLED
                          \-> PARTIALLY_REFUNDED -> FULLY_REFUNDED
                          \-> DISPUTED -> DISPUTE_WON | DISPUTE_LOST
```

### What to Flag

- Payment status stored as a free-form string instead of an enum
- Missing state transition validation (allowing SETTLED -> CREATED)
- Status changes without recording who/what triggered them and when
- No "stuck payment" detection (payment in PENDING for >24h without resolution)

### State Transition Guards

```go
// GOOD -- explicit transition table, invalid transitions rejected
var validTransitions = map[PaymentStatus][]PaymentStatus{
    StatusCreated:    {StatusPending, StatusCancelled},
    StatusPending:    {StatusAuthorized, StatusFailed, StatusCancelled},
    StatusAuthorized: {StatusCaptured, StatusCancelled, StatusFailed},
    StatusCaptured:   {StatusSettled, StatusPartiallyRefunded, StatusFullyRefunded, StatusDisputed},
    // Terminal states -- no transitions out
    StatusFailed:     {},
    StatusSettled:    {},
}

func (p *Payment) TransitionTo(newStatus PaymentStatus) error {
    allowed := validTransitions[p.Status]
    for _, s := range allowed {
        if s == newStatus {
            p.Status = newStatus
            p.StatusChangedAt = time.Now()
            return nil
        }
    }
    return fmt.Errorf("invalid transition: %s -> %s for payment %s", p.Status, newStatus, p.ID)
}

// BAD -- no transition validation
func (p *Payment) SetStatus(status string) {
    p.Status = status  // anything goes
}
```

## Multi-PSP Abstraction (Adapter Pattern)

One adapter per PSP normalizing requests/responses behind a common interface. This prevents vendor lock-in and enables failover.

### What to Flag

```go
// BAD -- PSP-specific code in the domain/application layer
func (s *PaymentService) ProcessPayment(ctx context.Context, req PaymentRequest) error {
    pspReq := &psp.PaymentRequest{
        Amount:    psp.Amount{Value: req.Amount, Currency: req.Currency},
        Reference: req.Reference,
    }
    resp, err := s.pspClient.Payments(pspReq)
    // domain layer now depends on PSP SDK types
}

// GOOD -- PSP behind an adapter interface
type PSPAdapter interface {
    Authorize(ctx context.Context, req AuthorizeRequest) (AuthorizeResult, error)
    Capture(ctx context.Context, ref string, amount Money) (CaptureResult, error)
    Refund(ctx context.Context, ref string, amount Money) (RefundResult, error)
}

// Domain only talks to the interface
func (s *PaymentService) ProcessPayment(ctx context.Context, req PaymentRequest) error {
    result, err := s.psp.Authorize(ctx, AuthorizeRequest{
        Amount:    req.Amount,
        Reference: req.Reference,
    })
    // no PSP-specific types in the domain
}
```

### Rules

- Domain/application layer must not import PSP-specific packages
- Each PSP adapter normalizes errors, amounts, and status codes to internal types
- Adapter translates PSP-specific webhook events to internal domain events
- Failover: if primary PSP circuit breaker opens, route to secondary

## Out-of-Order Webhook Handling

PSPs don't guarantee webhook delivery order. CAPTURED can arrive before AUTHORIZED if the authorization webhook was delayed.

### What to Flag

```go
// BAD -- assumes strict ordering
func (h *Handler) HandleAuthorized(event WebhookEvent) {
    payment := h.repo.Get(event.PaymentRef)
    if payment.Status != StatusPending {
        return  // drops the event if not in expected state
    }
    payment.TransitionTo(StatusAuthorized)
}

// GOOD -- idempotent handling with state awareness
func (h *Handler) HandleAuthorized(event WebhookEvent) {
    payment := h.repo.Get(event.PaymentRef)
    switch payment.Status {
    case StatusPending:
        payment.TransitionTo(StatusAuthorized)
    case StatusAuthorized, StatusCaptured, StatusSettled:
        // Already past this state -- idempotent, skip
        return
    case StatusFailed, StatusCancelled:
        // Terminal state -- log anomaly but don't change
        log.Warn("authorized webhook for terminal payment", "ref", event.PaymentRef)
    }
}
```

## Stuck Payment Detection

Payments that stay in non-terminal states too long indicate a problem. Without detection, money gets lost.

### What to Flag

- No cronjob or monitoring for payments stuck in PENDING/AUTHORIZED for >24h
- No alerting threshold for stuck payment count

```go
// Pattern: periodic sweep for stuck payments
func (s *StuckPaymentDetector) Run(ctx context.Context) {
    stuckPayments, _ := s.repo.FindByStatusOlderThan(ctx,
        []PaymentStatus{StatusPending, StatusAuthorized},
        24*time.Hour,
    )
    for _, p := range stuckPayments {
        s.alertOps(ctx, p)
        // Optionally: attempt reconciliation with PSP
    }
}
```

## Review Checklist

- [ ] Payment status is an enum, not a free-form string
- [ ] State transitions validated against explicit transition table
- [ ] Every transition logged with timestamp and trigger
- [ ] PSP-specific code isolated in adapter layer (not in domain)
- [ ] Webhook handlers are idempotent and handle out-of-order delivery
- [ ] Stuck payment detection exists with alerting
- [ ] Terminal states are truly terminal (no transitions out)

## Sources

- [Stripe -- Payment API Design](https://stripe.com/blog/payment-api-design)
- [Brandur -- Idempotency Keys in Postgres](https://brandur.org/idempotency-keys)
- [Gergely Orosz -- Distributed Architecture in Payments](https://blog.pragmaticengineer.com/distributed-architecture-concepts-i-have-learned-while-building-payments-systems/)
