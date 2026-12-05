# Reliability Patterns for Payment Systems

## Transactional Outbox

Solves the dual-write problem: you need to update a database AND publish an event, but either can fail independently. The outbox pattern makes both atomic.

### What to Flag

```go
// CRITICAL -- dual write without outbox (event lost if publish fails)
func (s *Service) ProcessPayment(ctx context.Context, req PaymentRequest) error {
    err := s.repo.SavePayment(ctx, payment)
    if err != nil { return err }

    err = s.publisher.Publish("payment.completed", event)  // if this fails, DB has payment but no event
    if err != nil { return err }  // rolling back DB doesn't help -- event already not sent
    return nil
}

// GOOD -- outbox in same transaction
func (s *Service) ProcessPayment(ctx context.Context, req PaymentRequest) error {
    return s.repo.WithTx(ctx, func(tx *sql.Tx) error {
        if err := s.repo.SavePaymentTx(tx, payment); err != nil {
            return err
        }
        // Outbox entry in same transaction -- atomically committed
        return s.repo.InsertOutboxEventTx(tx, "payment.completed", event)
    })
    // A separate relay process reads outbox and publishes to RabbitMQ/Kafka
}
```

### What to Flag

- Database write + message publish not in the same transaction
- Direct publish to message broker in the same function that writes to DB
- Outbox relay without at-least-once delivery guarantee

## Circuit Breakers on External Calls

Every call to an external service (PSPs, external financial APIs, bank gateways) must have a circuit breaker. Without it, one slow PSP takes down the entire payment path.

### What to Flag

```go
// BAD -- no circuit breaker, no timeout, no retry limit
func (c *PSPClient) Capture(ctx context.Context, ref string) error {
    resp, err := c.httpClient.Post(pspURL, payload)
    // if the PSP is down, this blocks forever and all goroutines pile up
}

// GOOD -- circuit breaker + timeout + bounded retries
func (c *PSPClient) Capture(ctx context.Context, ref string) error {
    return c.breaker.Execute(func() error {
        ctx, cancel := context.WithTimeout(ctx, 10*time.Second)
        defer cancel()
        return c.doCapture(ctx, ref)
    })
}
```

### Rules

- Circuit breaker on every external HTTP/gRPC call in the payment path
- Timeout on every external call (10s is a reasonable default for PSPs)
- Retry with exponential backoff AND jitter (without jitter = thundering herd)
- Never retry non-idempotent operations without an idempotency key
- After 5 consecutive failures, consider automatic failover to backup PSP (recovers 10-15% of failed transactions)

## Webhook Processing

Payment providers typically deliver webhooks at-least-once, and webhooks can arrive out of order.

### What to Flag

```go
// BAD -- synchronous webhook processing (timeout = webhook retried = duplicate)
func (h *Handler) HandleWebhook(w http.ResponseWriter, r *http.Request) {
    event := parseEvent(r)
    h.processEvent(event)  // if this takes >10s, the PSP retries
    w.WriteHeader(http.StatusOK)
}

// GOOD -- queue-first, acknowledge fast, process async
func (h *Handler) HandleWebhook(w http.ResponseWriter, r *http.Request) {
    event := parseEvent(r)
    h.queue.Enqueue(event)  // fast
    w.WriteHeader(http.StatusOK)  // acknowledge within 10s
}

// BAD -- no deduplication
func (h *Handler) processEvent(event WebhookEvent) {
    // processes same event twice if webhook delivered twice
}

// GOOD -- deduplicate by event ID
func (h *Handler) processEvent(event WebhookEvent) {
    if h.repo.EventAlreadyProcessed(ctx, event.ID) {
        return  // idempotent -- skip duplicate
    }
    // process...
    h.repo.MarkEventProcessed(ctx, event.ID)
}
```

### Rules

- Acknowledge within 10 seconds (standard PSP webhook requirement)
- Process asynchronously (queue-first pattern)
- Deduplicate by event unique ID
- Handle out-of-order delivery (state machine must tolerate CAPTURED arriving before AUTHORISED)
- Log all webhook attempts with timestamp, source IP, and event ID

## Reconciliation

Reconciliation is the last line of defense. If idempotency, locking, and sagas all fail to catch an inconsistency, reconciliation detects it.

### What to Flag

- Payment services without any reconciliation mechanism
- No correlation ID propagated across service boundaries (makes reconciliation impossible)
- Balance/ledger discrepancies detected but not alerted on

### Pattern

```go
// T+1 reconciliation: compare internal records against PSP records daily
type ReconciliationResult struct {
    Matched    int
    Mismatched []Discrepancy
    MissingInternal []string  // in PSP but not in our DB
    MissingExternal []string  // in our DB but not in PSP
}
```

## Canonical Log Lines (Stripe Pattern)

One structured log line per request per service containing all key telemetry. This is the minimum viable observability for a payment system.

### What to Flag

- Payment endpoints without structured logging of: request ID, idempotency key, amount, currency, partner ID, outcome
- Error paths that don't log enough context to diagnose the failure
- Missing correlation/trace IDs across service boundaries

```go
// GOOD -- canonical log line
logger.Info("payment_processed",
    "request_id", requestID,
    "idempotency_key", idempotencyKey,
    "partner_id", partnerID,
    "amount", amount,
    "currency", currency,
    "psp", "primary_psp",
    "psp_reference", pspRef,
    "status", "captured",
    "duration_ms", elapsed.Milliseconds(),
)
```

## Review Checklist

- [ ] No dual writes (DB + message broker) without outbox pattern
- [ ] Circuit breaker on every external service call
- [ ] Timeout on every external HTTP/gRPC call
- [ ] Retry strategy with backoff + jitter (not bare retry loops)
- [ ] Webhooks: acknowledge fast, process async, deduplicate
- [ ] State machines handle out-of-order webhook delivery
- [ ] Correlation IDs propagated across all service boundaries
- [ ] Canonical log lines on payment endpoints
- [ ] Reconciliation process exists for payment data

## Sources

- [microservices.io -- Transactional Outbox](https://microservices.io/patterns/data/transactional-outbox.html)
- [Stripe -- Canonical Log Lines](https://stripe.com/blog/canonical-log-lines)
- [Stripe -- Building a Culture of System Reliability](https://stripe.com/sessions/2024/building-a-culture-of-system-reliability)
- [Mercari -- Payment Consistency via Reconciliation](https://engineering.mercari.com/en/blog/entry/20211222-1df9e3a553/)
