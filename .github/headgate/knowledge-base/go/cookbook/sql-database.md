# SQL and Database

## Raw SQL Over ORM Magic

We use raw SQL for queries. ORMs hide what's happening; SQL makes it explicit.

```go
// Clear, reviewable, optimizable
const getInvoicesByCustomer = `
    SELECT id, customer_id, amount_cents, currency, status, created_at
    FROM invoices
    WHERE customer_id = $1
      AND status = ANY($2)
    ORDER BY created_at DESC
    LIMIT $3
`

func (r *InvoiceRepo) GetByCustomer(
    ctx context.Context,
    customerID CustomerID,
    statuses []InvoiceStatus,
    limit int,
) ([]Invoice, error) {
    rows, err := r.db.QueryContext(ctx, getInvoicesByCustomer, customerID, pq.Array(statuses), limit)
    // ...
}
```

## Transactions Are Explicit

Make transaction boundaries visible.

```go
func (s *Service) CreateInvoiceWithItems(ctx context.Context, invoice Invoice, items []LineItem) error {
    tx, err := s.db.BeginTx(ctx, nil)
    if err != nil {
        return fmt.Errorf("begin transaction: %w", err)
    }
    defer tx.Rollback()  // No-op if committed

    if err := s.invoiceRepo.CreateTx(ctx, tx, invoice); err != nil {
        return fmt.Errorf("create invoice: %w", err)
    }

    for _, item := range items {
        if err := s.lineItemRepo.CreateTx(ctx, tx, item); err != nil {
            return fmt.Errorf("create line item: %w", err)
        }
    }

    if err := tx.Commit(); err != nil {
        return fmt.Errorf("commit: %w", err)
    }
    return nil
}
```

## Naming Conventions

Be precise, not clever. Optimize for grep-ability and reading.

```go
// BAD: Abbreviated, unclear
func (s *Svc) ProcInv(ctx context.Context, inv *Inv) error
func GetUPCR(id string) *UPCR  // What is UPCR?

// GOOD: Clear, searchable
func (s *InvoiceService) ProcessInvoice(ctx context.Context, invoice *Invoice) error
func GetUnprocessedChargeRequest(id string) *UnprocessedChargeRequest
```

## Consistent Terminology

Pick one term and use it everywhere:

| Concept | Use | Don't use |
|---------|-----|-----------|
| Customer identifier | `CustomerID` | `ClientID`, `UserID`, `CustID` |
| Money amount | `AmountCents` | `Amount`, `Value`, `Sum` |
| PSP reference | `PSPTransactionID` | `ExtRef`, `ProviderID`, `GatewayRef` |

## Package Names

- Short, lowercase, no underscores
- Noun, not verb (`invoice` not `invoicing`)
- Don't repeat in type names (`invoice.Invoice` not `invoice.InvoiceService`)
