# Payment Security Patterns

Extends injection-patterns.md with payment-specific security rules. These are non-negotiable for any code touching the payment path.

## BOLA on Payment Endpoints (SEC-007)

Broken Object Level Authorization is present in ~40% of API attacks. Russia's central bank lost ~2 billion rubles to a BOLA attack on their Fast Payments System.

### What to Flag

```go
// CRITICAL -- no authorization check on object access
func (h *Handler) GetInvoice(w http.ResponseWriter, r *http.Request) {
    invoiceID := chi.URLParam(r, "invoiceID")
    invoice, err := h.repo.GetByID(ctx, invoiceID)
    // returns invoice without checking if the authenticated user owns it
}

// GOOD -- authorization check before returning data
func (h *Handler) GetInvoice(w http.ResponseWriter, r *http.Request) {
    invoiceID := chi.URLParam(r, "invoiceID")
    partnerID := auth.PartnerIDFromContext(r.Context())
    invoice, err := h.repo.GetByIDAndPartner(ctx, invoiceID, partnerID)
    // scoped to authenticated partner
}
```

Every endpoint that accepts an object ID (invoice, payment, customer, payout) must verify the authenticated user has permission to access that specific object. "It's an internal API" is not an exemption.

## Webhook Signature Verification (SEC-008)

Payment providers deliver webhooks at-least-once. Without signature verification, attackers can forge callbacks to trigger fulfillment without payment.

### What to Flag

```go
// CRITICAL -- no signature verification on webhook
func (h *Handler) HandleWebhook(w http.ResponseWriter, r *http.Request) {
    var event WebhookEvent
    json.NewDecoder(r.Body).Decode(&event)
    h.processEvent(event)  // trusts unverified payload
}

// GOOD -- HMAC-SHA256 verification with timestamp check
func (h *Handler) HandleWebhook(w http.ResponseWriter, r *http.Request) {
    signature := r.Header.Get("X-Webhook-Signature")
    body, _ := io.ReadAll(r.Body)

    if !verifyHMAC(body, signature, h.webhookSecret) {
        w.WriteHeader(http.StatusUnauthorized)
        return
    }

    var event WebhookEvent
    json.Unmarshal(body, &event)

    // Reject stale webhooks (replay attack prevention)
    if time.Since(event.Timestamp) > 5*time.Minute {
        w.WriteHeader(http.StatusBadRequest)
        return
    }

    h.processEvent(event)
}

// CRITICAL -- timing attack via naive comparison
if signature == computedSignature {  // vulnerable to timing attack

// GOOD -- constant-time comparison
if !hmac.Equal([]byte(signature), []byte(computedSignature)) {
```

### Rules

- HMAC-SHA256 minimum. SHA-1 is broken.
- Timestamp validation: reject payloads older than 5 minutes.
- Constant-time comparison (`crypto/hmac.Equal` in Go) to prevent timing attacks.
- Acknowledge quickly (< 10s), process asynchronously.
- Deduplicate by event ID (webhooks arrive at-least-once).
- Design state machines that handle out-of-order delivery.

## Server-Side Verification Before Fulfillment (SEC-009)

Never trust client-side redirects or callbacks to confirm payment. Always verify server-to-server with the PSP.

### What to Flag

```go
// CRITICAL -- trusting client-side redirect to confirm payment
func (h *Handler) PaymentCallback(w http.ResponseWriter, r *http.Request) {
    status := r.URL.Query().Get("status")
    if status == "success" {
        h.fulfillOrder(r.Context(), r.URL.Query().Get("orderID"))
    }
}

// GOOD -- server-to-server verification
func (h *Handler) PaymentCallback(w http.ResponseWriter, r *http.Request) {
    orderID := r.URL.Query().Get("orderID")
    // Verify with PSP directly, ignore client-provided status
    payment, err := h.pspClient.GetPaymentDetails(ctx, orderID)
    if err != nil { return }
    if payment.Status == "AUTHORISED" {
        h.fulfillOrder(ctx, orderID)
    }
}
```

## Server-Side Price Recalculation (SEC-010)

Client-side price manipulation is trivial. Always recalculate totals from authoritative server-side data.

### What to Flag

```go
// CRITICAL -- trusting client-provided amount
func (h *Handler) CreatePayment(w http.ResponseWriter, r *http.Request) {
    var req struct {
        InvoiceID string `json:"invoice_id"`
        Amount    int64  `json:"amount"`  // client says $0.01 for a $10,000 invoice
    }
    json.NewDecoder(r.Body).Decode(&req)
    h.chargeAmount(req.Amount)  // charges whatever client sent
}

// GOOD -- recalculate from server-side data
func (h *Handler) CreatePayment(w http.ResponseWriter, r *http.Request) {
    var req struct {
        InvoiceID string `json:"invoice_id"`
    }
    json.NewDecoder(r.Body).Decode(&req)
    invoice, _ := h.invoiceRepo.GetByID(ctx, req.InvoiceID)
    h.chargeAmount(invoice.AmountDue)  // server-side amount
}
```

## PCI DSS v4.0 Requirements (Since March 2025)

Key changes reviewers should be aware of:

- **MFA for all CDE access** (not just admins) -- Requirement 8.4.2
- **Script integrity monitoring** on payment pages -- Requirement 6.4.3
- **Automated API vulnerability testing** for public-facing APIs -- Requirement 6.2.4
- **Continuous monitoring** replaces annual checkbox audits

### What to Flag

- Payment page scripts without Subresource Integrity (SRI) hashes
- Public payment APIs without automated security scanning in CI/CD
- CDE access without MFA enforcement

## Rate Limiting on Payment Endpoints (SEC-011)

Card testing attacks use automated BIN attacks against merchant APIs. Without rate limiting, attackers validate thousands of stolen cards per minute.

### What to Flag

- Payment creation endpoints without rate limiting
- Missing IP velocity checks (burst of requests from single IP)
- No monitoring for rapid sequential payment attempts with different card numbers

## Constitution Rules

SEC-007 through SEC-011 are non-negotiable for payment paths. "The input is from an authenticated user" does not exempt BOLA checks. "It's a trusted webhook provider" does not exempt signature verification.

## Sources

- [OWASP API1:2023 -- Broken Object Level Authorization](https://owasp.org/API-Security/editions/2023/en/0xa1-broken-object-level-authorization/)
- [OWASP -- Third Party Payment Gateway Integration](https://cheatsheetseries.owasp.org/cheatsheets/Third_Party_Payment_Gateway_Integration.html)
- [webhooks.fyi -- HMAC Security](https://webhooks.fyi/security/hmac)
- [PCI DSS v4.0](https://www.pcisecuritystandards.org/)
