# Financial Data Patterns

## Money Representation

### Never Use Floating Point for Money

```go
// CRITICAL -- floating point arithmetic loses money
var price float64 = 19.99
var quantity float64 = 3
total := price * quantity  // 59.96999999999999, not 59.97

// CRITICAL -- float32 can be off by $1.15 on a $25M value
var balance float32 = 25000000.00
balance -= 0.01  // silently loses precision

// GOOD -- integers in smallest currency unit (cents)
type Money struct {
    Amount   int64  // 1999 = $19.99
    Currency string // ISO 4217: "USD", "EUR", "JPY"
}

// GOOD -- safe arithmetic
total := price.Amount * int64(quantity)  // 5997 cents = $59.97
```

### What to Flag

- Any `float32` or `float64` used for monetary amounts
- Money stored without currency code
- Division before multiplication (loses precision): `amount / 3 * 2` vs `amount * 2 / 3`
- Hardcoded decimal places (JPY has 0, USD has 2, BHD has 3)

### Currency-Aware Operations

```go
// GOOD -- decimal places per currency
func DecimalPlaces(currency string) int {
    switch currency {
    case "JPY", "KRW": return 0
    case "BHD", "KWD": return 3
    default: return 2  // USD, EUR, GBP, etc.
    }
}

// BAD -- assumes all currencies have 2 decimal places
func FormatMoney(cents int64) string {
    return fmt.Sprintf("$%.2f", float64(cents)/100)  // wrong for JPY, BHD
}
```

## Ledger Design

### Separate Business Objects from Accounting Objects

Business objects (invoices, orders) are mutable and user-facing. Accounting objects (journal entries, ledger records) are immutable and the source of truth. Never mix them.

```go
// GOOD -- immutable ledger entry
type JournalEntry struct {
    ID        uuid.UUID
    CreatedAt time.Time  // never updated
    DebitAccount  string
    CreditAccount string
    Amount    int64
    Currency  string
    Reference string  // links to business object
}
// Corrections are NEW entries, not updates to existing ones

// BAD -- mutable balance record
type Account struct {
    ID      uuid.UUID
    Balance int64  // updated in place -- no audit trail
}
```

### What to Flag

- UPDATE statements on ledger/journal tables (should be INSERT-only)
- DELETE statements on any financial record
- Balance stored as a mutable field without a corresponding immutable journal
- Missing created_at timestamp on financial records
- Financial records without a correlation/reference ID linking to the originating transaction

## Locking for Balance Mutations

### Pessimistic Locking for Money Movement

```go
// GOOD -- SELECT FOR UPDATE prevents concurrent balance mutations
tx, _ := db.BeginTx(ctx, &sql.TxOptions{Isolation: sql.LevelSerializable})
var balance int64
err := tx.QueryRowContext(ctx,
    "SELECT balance FROM accounts WHERE id = $1 FOR UPDATE", accountID,
).Scan(&balance)
if err != nil { tx.Rollback(); return err }

if balance < amount {
    tx.Rollback()
    return ErrInsufficientFunds
}
_, err = tx.ExecContext(ctx,
    "UPDATE accounts SET balance = balance - $1 WHERE id = $2", amount, accountID)
// ... commit

// BAD -- read-then-write without locking (race condition = overdraft)
balance := getBalance(accountID)
if balance >= amount {
    setBalance(accountID, balance - amount)  // another goroutine may have changed it
}
```

### What to Flag

- Balance reads without `FOR UPDATE` in a transaction when followed by a write
- Non-SERIALIZABLE isolation level for payment transactions
- Optimistic locking used across service boundaries (only safe within a single service's DB)
- Missing unique constraint on transaction reference IDs (allows duplicate records)

### Compensating Transactions for External Calls

When an external API call (PSP, bank) succeeds but a subsequent step fails, you can't rollback the external call. Use compensating transactions.

```go
// GOOD -- compensating transaction pattern
charge, err := pspClient.Capture(ctx, paymentRef)
if err != nil { return err }

err = db.RecordPayment(ctx, charge)
if err != nil {
    // DB write failed, but the PSP already captured. Reverse it.
    if refundErr := pspClient.Refund(ctx, charge.PSPReference); refundErr != nil {
        // Both failed -- alert ops, manual intervention needed
        alertOps(ctx, "stuck payment", charge.PSPReference, err, refundErr)
    }
    return err
}
```

### What to Flag

- External API calls (PSP, bank) without compensating transaction handling on downstream failure
- Missing alerting/logging when compensating transactions themselves fail ("stuck" state)

## Review Checklist

- [ ] No floating point for money anywhere in the codebase
- [ ] All monetary amounts paired with ISO 4217 currency code
- [ ] Ledger entries are append-only (no UPDATE/DELETE)
- [ ] Balance mutations use pessimistic locking (SELECT FOR UPDATE)
- [ ] SERIALIZABLE isolation for payment transactions
- [ ] Compensating transactions for external API call rollback
- [ ] Unique constraints on transaction reference IDs

## Sources

- [Square -- Books: An Immutable Double-Entry Accounting Database](https://developer.squareup.com/blog/books-an-immutable-double-entry-accounting-database-service/)
- [Modern Treasury -- Enforcing Immutability in Your Double-Entry Ledger](https://www.moderntreasury.com/journal/enforcing-immutability-in-your-double-entry-ledger)
- [Modern Treasury -- Pessimistic vs Optimistic Locking](https://www.moderntreasury.com/learn/pessimistic-locking-vs-optimistic-locking)
- [CockroachDB -- Payments System Architecture](https://www.cockroachlabs.com/blog/cockroachdb-payments-system-architecture/)
