# Nil Safety

Nil pointer dereferences are our second most common bug. Defend against them.

## Method Receivers: Default to Pointer

Use pointer receivers for struct methods by default. Only use value receivers when you explicitly want read-only semantics.

```go
// BAD: Value receiver - mutations don't persist (silent bug)
func (p Payment) MarkCompleted(paidAt time.Time) error {
    p.Status = PaymentStatusCompleted  // This change is lost!
    p.PaidAt = &paidAt
    return nil
}

// GOOD: Pointer receiver - mutations persist
func (p *Payment) MarkCompleted(paidAt time.Time) error {
    p.Status = PaymentStatusCompleted
    p.PaidAt = &paidAt
    return nil
}

// GOOD: Value receiver for read-only method (explicit choice)
func (p Payment) Total() Money {
    return p.Amount  // No mutation, value receiver is fine
}
```

If any method on a type needs a pointer receiver, use pointer receivers for all methods on that type for consistency.

## Pointer Parameters

Use pointers in function parameters only when you need them:

| Use pointer | Use value |
|-------------|-----------|
| Optional field (can be absent) | Required field |
| Large struct (>64 bytes) passed frequently | Small structs |
| Need to modify the original | Read-only access |
| Interface compliance required | Primitive types |

```go
// BAD: Pointer for no reason
func ProcessOrder(order *Order) error {
    // order could be nil - defensive check needed everywhere
}

// GOOD: Value type when nil doesn't make sense
func ProcessOrder(order Order) error {
    // order is always valid, no nil check needed
}

// GOOD: Pointer when the value might not exist
func FindOrder(ctx context.Context, id OrderID) (*Order, error) {
    // Returns (nil, ErrNotFound) when order doesn't exist
    // Returns (*Order, nil) when found
    // Never returns (nil, nil) - use the nilnil linter
}
```

## Check Pointers at Reception

When you receive a pointer, check it immediately if nil is not acceptable.

```go
func (s *Service) UpdateCustomer(ctx context.Context, customer *Customer) error {
    if customer == nil {
        return errors.New("customer is required")
    }
    // Safe to use customer from here
}
```

## Optional Fields Pattern

For optional data, use pointers. This is Go's convention.

```go
type InvoiceFilter struct {
    CustomerID *CustomerID  // nil means "don't filter by customer"
    MinAmount  *Money       // nil means "no minimum"
    Status     *InvoiceStatus
}

// Usage is straightforward
filter := InvoiceFilter{
    CustomerID: &customerID,  // Filter by this customer
    MinAmount:  nil,          // No minimum
}
```

Document the nil semantics in a comment if it's not obvious from context.
