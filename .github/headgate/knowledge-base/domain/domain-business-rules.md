# Domain Business Rules (Example Fintech Pack)

> Note: This is an optional fintech/payments example knowledge pack. Teams using HeadGate in other domains can customize or replace `.github/headgate/knowledge-base/domain/` via repository policy.

Rules distilled from production issues where automated reviewers missed domain-specific bugs that human reviewers caught. These are NOT code quality rules; they are business correctness rules that require domain knowledge.

## Financial Values: Never Silently Transform

### Zero is a Valid Value

In financial line items, zero quantity, zero amount, and zero rate are all valid values sent by external accounting and ERP integrations. Never coerce zero to another value (e.g., defaulting zero quantity to 1).

**Why:** Integration data corruption. When an accounting integration sends a line item with quantity 0 (e.g., a discount line, a memo line, a fee adjustment), coercing it to 1 silently changes the financial record. The user sees wrong totals. The accountant can't reconcile.

**What to flag:**
- `if quantity == 0 { quantity = 1 }` or equivalent
- `quantity = max(quantity, 1)`
- Any default that replaces a valid zero with a non-zero value in a financial field

**What's acceptable:**
- Defaulting an *empty/nil* value (not provided at all) to a sensible default, with a warning log
- Validation that rejects zero with an explicit error (caller knows the value was rejected)

### Empty vs Zero vs Nil Are Semantically Different

- **nil/empty**: Value was not provided. Default may be appropriate.
- **zero**: Value was explicitly provided as 0. Do not coerce.
- **negative**: May be valid (credits, refunds) or invalid (quantities). Depends on the field.

When reviewing code that handles any of these three cases, check that each case is handled distinctly.

## Enum/Filter Semantics

### UNSPECIFIED = "No Filter" (Return All)

In proto enums, the zero value (e.g., `EntityType_UNSPECIFIED`, `Status_UNSPECIFIED`) often means "no filter applied" -- the query should return all records regardless of that field. This is intentional, not a bug.

**Do NOT flag:**
- `if status == UNSPECIFIED { /* skip this filter */ }` -- this is correct behavior
- Queries that return all records when an enum filter is at its zero value

**DO flag:**
- Queries that *require* a specific enum value but silently accept UNSPECIFIED (returns everything when the caller forgot to set the filter -- different from intentionally passing UNSPECIFIED)

## Payment Transaction Boundaries

### Post-Payment-Success is Fire-and-Forget

When a payment has been confirmed by the payment service provider (PSP) or bank, downstream operations (order status transition, notification sending, ledger posting) are intentionally fire-and-forget. This is correct.

**Why:** The payment already left the customer's bank account. Rolling it back because an order transition failed would create a worse situation (refund + retry cycle). The order will be reconciled by the next cron run or manual reconciliation.

**Do NOT flag:**
- Discarded errors from `markOrderPaid()` after payment confirmation
- Discarded errors from `sendPaymentNotification()` after payment confirmation
- Discarded errors from `postToLedger()` after payment confirmation

**DO flag (still):**
- Discarded errors from payment *initiation* (before PSP confirms)
- Missing logging on discarded errors (should at least `log.Warn`)
- Missing metrics/alerting on fire-and-forget failures (ops needs visibility)

## Accounting Account Mapping: Never Silently Fallback

### Don't Default to "First Account Found"

When syncing items, invoices, or line items to an accounting system, never silently fall back to the first income/expense account found when the expected ledger account mapping is missing. This pattern corrupts tenant financial reports.

**Why:** Tenants configure specific ledger account mappings for a reason (tax categories, reporting segments, compliance). Falling back to an arbitrary account silently miscategorizes revenue or expenses. Accounting reviewers discover the problem weeks later during reconciliation.

**What to flag:**
- `accounts[0]` or "first account" fallback when a ledger account mapping lookup returns empty
- Code that picks a "default" account without the tenant having explicitly configured one
- Silent fallback from a specific account type (e.g., a dedicated expense category) to a generic one (e.g., generic expense)

**What's acceptable:**
- Failing explicitly with a clear error when no mapping exists (caller can handle)
- Using a tenant-configured default account (one explicitly set, not one picked implicitly)
- Logging a warning and skipping the sync for that item (retry on next run after mapping is fixed)

## Tenant Isolation

### Every Query Must Scope by Tenant

Every database query that accepts user-controlled IDs (account ID, order ID, customer ID, etc.) MUST filter by `tenant_id` or `org_id` to enforce tenant isolation. Missing this check = IDOR vulnerability = CRITICAL.

**What to flag:**
- New `FindByID`, `GetConnection`, `ListBy*` methods without a `tenant_id` WHERE clause
- Queries that accept an entity ID from a request without verifying it belongs to the caller's tenant
- Guard checks (e.g., `IsArchived()`) that fire before authorization checks (leak entity info to unauthorized callers)

**Pattern:** Authorization check FIRST, then business logic guards. Never the other way around.

## Timestamps

### Financial Dates Come from the Server

Receipt dates, transaction dates, payment dates -- these must come from the server or from the PSP response, never from the client's browser clock.

**Why:** A user paying at 11:30 PM EST could see today's date in the UI but tomorrow's date on the receipt if the receipt uses UTC. Timezone mismatch between display and record is a compliance issue.

**What to flag:**
- `new Date().toISOString()` used for transaction/receipt dates in frontend
- `time.Now()` in a handler used as the canonical payment timestamp (should come from PSP response or DB server time)
- Different timezone handling between a UI display and a generated document (PDF, receipt, statement)
