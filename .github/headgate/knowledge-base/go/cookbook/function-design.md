# Function Design

## Keep Functions Readable

Functions should fit on one screen. Aim for under 60-70 lines as a guideline, not a hard rule. A clear 80-line function is better than two awkward 40-line functions split artificially.

Long functions *might* indicate:
- Multiple responsibilities (consider splitting)
- Too much nesting (extract helpers)
- Missing abstractions (but don't over-abstract just to hit a line count)

## Limit Parameters

More than 4 parameters is a smell. Use an options struct.

```go
// BAD: Too many parameters, easy to mix up
func CreatePayment(
    fromAccount string,
    toAccount string,
    amount int64,
    currency string,
    reference string,
    idempotencyKey string,
    metadata map[string]string,
) error

// GOOD: Options struct with clear field names
type CreatePaymentParams struct {
    From           AccountID
    To             AccountID
    Amount         Money
    Reference      string
    IdempotencyKey string
    Metadata       map[string]string
}

func CreatePayment(ctx context.Context, params CreatePaymentParams) error
```

## Return Early, Stay Flat

Minimize nesting. Handle errors and edge cases first.

```go
// BAD: Arrow code
func Process(order *Order) error {
    if order != nil {
        if order.Status == StatusPending {
            if len(order.Items) > 0 {
                // actual logic buried here
            } else {
                return errors.New("no items")
            }
        } else {
            return errors.New("not pending")
        }
    } else {
        return errors.New("nil order")
    }
}

// GOOD: Guard clauses, flat structure
func Process(order *Order) error {
    if order == nil {
        return errors.New("nil order")
    }
    if order.Status != StatusPending {
        return errors.New("not pending")
    }
    if len(order.Items) == 0 {
        return errors.New("no items")
    }

    // actual logic at top level
}
```

## Control Flow

### No Bare Loops

From Power of Ten: all loops must have a bound.

```go
// BAD: Unbounded retry
for {
    err := doSomething()
    if err == nil {
        break
    }
    time.Sleep(time.Second)
}

// GOOD: Bounded retry with explicit limit
const maxRetries = 3
for attempt := 0; attempt < maxRetries; attempt++ {
    err := doSomething()
    if err == nil {
        return nil
    }
    time.Sleep(time.Second * time.Duration(attempt+1))
}
return fmt.Errorf("failed after %d attempts: %w", maxRetries, err)
```

### Switch Exhaustiveness

Handle all cases. Use `default` to catch unexpected values.

```go
func (s InvoiceStatus) String() (string, error) {
    switch s {
    case InvoiceStatusDraft:
        return "draft", nil
    case InvoiceStatusSent:
        return "sent", nil
    case InvoiceStatusPaid:
        return "paid", nil
    case InvoiceStatusVoid:
        return "void", nil
    default:
        return "", fmt.Errorf("unhandled invoice status: %s", s)
    }
}
```

Use the `exhaustive` linter to catch missing cases at build time.

## Concurrency

### Don't Start Goroutines in Libraries

Functions should not spawn goroutines unless the caller explicitly expects it.

```go
// BAD: Hidden concurrency
func (s *Service) ProcessOrders(orders []Order) {
    for _, order := range orders {
        go s.process(order)  // Caller has no control
    }
}

// GOOD: Let caller control concurrency
func (s *Service) ProcessOrder(ctx context.Context, order Order) error {
    // Single order, synchronous
}

// Caller decides on concurrency
var g errgroup.Group
for _, order := range orders {
    g.Go(func() error {
        return service.ProcessOrder(ctx, order)
    })
}
return g.Wait()
```

### Always Pass Context

Context carries cancellation, deadlines, and observability data.

```go
// BAD: No context
func (r *Repo) GetUser(id string) (*User, error)

// GOOD: Context first
func (r *Repo) GetUser(ctx context.Context, id string) (*User, error)
```
