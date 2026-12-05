# Domain Modeling

This is where most bugs come from. Strong domain modeling prevents invalid states from existing.

## Use Distinct Types for Domain Concepts

Primitive obsession causes bugs. Wrap primitives in domain types.

```go
// BAD: Easy to mix up arguments
func CreatePayment(fromAccountID, toAccountID string, amount int64) error

// Called incorrectly - compiles fine, fails silently
CreatePayment(toAccount, fromAccount, amountInDollars) // Args swapped, wrong unit

// GOOD: Distinct types prevent some misuse
type AccountID string
type UserID string
type Money struct {
    Cents    int64
    Currency Currency
}

func CreatePayment(from AccountID, to UserID, amount Money) error

// These won't compile:
CreatePayment(userID, accountID, amount)  // Wrong order: types don't match
CreatePayment(from, to, 1000)             // Raw int64 instead of Money
```

**Limitation:** Swapping two args of the same type still compiles. Use clear parameter names and code review.

## Validation Layers

Validation happens at different layers, each with a different purpose.

| Layer | What it checks | Can reject with |
|-------|----------------|-----------------|
| **Boundary** (handler) | Format, presence, type conversion | 400 Bad Request |
| **Domain** (constructor) | Structural invariants within the type | 400 Bad Request |
| **Service** | Business rules requiring DB/context | 400/409/422 |

### Layer 1: Boundary Validation

HTTP handlers, gRPC handlers, message consumers. Check that the request is well-formed before doing any work.

```go
func (h *Handler) CreateInvoice(ctx context.Context, req *pb.CreateInvoiceRequest) (*pb.Invoice, error) {
    // Format validation - can we even parse this?
    customerID, err := domain.ParseCustomerID(req.CustomerId)
    if err != nil {
        return nil, status.Errorf(codes.InvalidArgument, "invalid customer_id: %v", err)
    }

    items, err := parseLineItems(req.Items)
    if err != nil {
        return nil, status.Errorf(codes.InvalidArgument, "invalid items: %v", err)
    }

    dueDate, err := time.Parse(time.DateOnly, req.DueDate)
    if err != nil {
        return nil, status.Errorf(codes.InvalidArgument, "invalid due_date: %v", err)
    }

    // Pass parsed domain types to service
    invoice, err := h.service.CreateInvoice(ctx, customerID, items, dueDate)
    if err != nil {
        return nil, toGRPCError(err)
    }
    return toProto(invoice), nil
}
```

### Layer 2: Domain Validation

Constructors check invariants that are always true for the type, without needing external context. Pass `time.Time` as a parameter rather than calling `time.Now()` inside for testability.

```go
func NewInvoice(customerID CustomerID, items []LineItem, dueDate time.Time, now time.Time) (*Invoice, error) {
    // Structural invariants - these don't need a database
    if len(items) == 0 {
        return nil, errors.New("invoice must have at least one line item")
    }
    if dueDate.Before(now) {
        return nil, errors.New("due date must be in the future")
    }

    total := calculateTotal(items)
    if total.Cents <= 0 {
        return nil, errors.New("invoice total must be positive")
    }

    return &Invoice{
        ID:         NewInvoiceID(),
        CustomerID: customerID,
        LineItems:  items,
        Total:      total,
        DueDate:    dueDate,
        Status:     InvoiceStatusDraft,
    }, nil
}
```

### Layer 3: Service Validation

Business rules that require database lookups or external context.

```go
func (s *InvoiceService) CreateInvoice(
    ctx context.Context,
    customerID CustomerID,
    items []LineItem,
    dueDate time.Time,
) (*Invoice, error) {
    // Business rule: customer must exist and be active
    customer, err := s.customerRepo.Get(ctx, customerID)
    if errors.Is(err, ErrNotFound) {
        return nil, fmt.Errorf("customer %s: %w", customerID, ErrNotFound)
    }
    if err != nil {
        return nil, fmt.Errorf("get customer: %w", err)
    }
    if customer.Status != CustomerStatusActive {
        return nil, fmt.Errorf("customer %s is not active", customerID)
    }

    // Business rule: total must not exceed credit limit
    total := calculateTotal(items)
    if total.Cents > customer.CreditLimitCents {
        return nil, fmt.Errorf("amount %d exceeds credit limit %d", total.Cents, customer.CreditLimitCents)
    }

    // Domain validation happens inside NewInvoice
    invoice, err := domain.NewInvoice(customerID, items, dueDate, time.Now())
    if err != nil {
        return nil, err
    }

    if err := s.invoiceRepo.Create(ctx, invoice); err != nil {
        return nil, fmt.Errorf("save invoice: %w", err)
    }
    return invoice, nil
}
```

## Make Invalid States Harder to Represent

Design types and methods to guide correct usage.

```go
// Typed enum prevents typos
type PaymentStatus string

const (
    PaymentStatusPending   PaymentStatus = "pending"
    PaymentStatusCompleted PaymentStatus = "completed"
    PaymentStatusFailed    PaymentStatus = "failed"
)

type Payment struct {
    ID           PaymentID
    Amount       Money
    Status       PaymentStatus
    PaidAt       *time.Time  // Set only when completed
    FailedAt     *time.Time  // Set only when failed
    FailedReason string
}

// State transitions enforce consistency
func (p *Payment) MarkCompleted(paidAt time.Time) error {
    if p.Status != PaymentStatusPending {
        return fmt.Errorf("cannot complete payment in status %s", p.Status)
    }
    p.Status = PaymentStatusCompleted
    p.PaidAt = &paidAt
    return nil
}

func (p *Payment) MarkFailed(failedAt time.Time, reason string) error {
    if p.Status != PaymentStatusPending {
        return fmt.Errorf("cannot fail payment in status %s", p.Status)
    }
    p.Status = PaymentStatusFailed
    p.FailedAt = &failedAt
    p.FailedReason = reason
    return nil
}
```

## When to Use Constructors

Use constructors for types with:
- **Derived fields** (e.g., `Total` computed from line items)
- **Validation rules** (e.g., "must have at least one item")
- **Field interdependencies** (e.g., "if status is X, field Y must be set")

Skip constructors for simple value objects with no invariants:

```go
// No constructor needed - just a data bag
type LineItem struct {
    Description string
    Quantity    int
    UnitPrice   Money
}

item := LineItem{
    Description: "Widget",
    Quantity:    2,
    UnitPrice:   Money{Cents: 1000, Currency: USD},
}
```
