# Testing Strategy

We use [testify](https://github.com/stretchr/testify) for assertions (`require` for fatal, `assert` for non-fatal).

## Testing Layers

| Layer | Test type | Dependencies | Speed |
|-------|-----------|--------------|-------|
| Repository | Integration | Real Postgres (testcontainers) | Slow |
| Service | Unit | Mocked repositories | Fast |
| Full flows | E2E | Real database + mocked externals | Slowest |

- **Repository tests** verify SQL is correct against real Postgres
- **Service tests** verify business logic with mocked repos (fast, isolated)
- **E2E tests** verify complete behaviors (idempotency, race conditions)

## Service Tests: Mock the Repository

Service tests focus on business logic. The repository is already tested separately.

```go
func TestInvoiceService_Create(t *testing.T) {
    mockRepo := &MockInvoiceRepo{
        CreateFunc: func(ctx context.Context, inv *Invoice) error {
            return nil
        },
    }
    mockCustomerRepo := &MockCustomerRepo{
        GetFunc: func(ctx context.Context, id CustomerID) (*Customer, error) {
            return &Customer{ID: id, Status: CustomerStatusActive, CreditLimitCents: 100000}, nil
        },
    }
    service := NewInvoiceService(mockRepo, mockCustomerRepo)

    invoice, err := service.Create(ctx, CreateInvoiceParams{
        CustomerID: "cust_123",
        Items:      []LineItem{{UnitPrice: Money{Cents: 1000}}},
    })

    require.NoError(t, err)
    assert.Equal(t, InvoiceStatusDraft, invoice.Status)
}

func TestInvoiceService_Create_CustomerNotFound(t *testing.T) {
    mockCustomerRepo := &MockCustomerRepo{
        GetFunc: func(ctx context.Context, id CustomerID) (*Customer, error) {
            return nil, ErrNotFound
        },
    }
    service := NewInvoiceService(&MockInvoiceRepo{}, mockCustomerRepo)

    _, err := service.Create(ctx, CreateInvoiceParams{CustomerID: "nonexistent"})

    require.Error(t, err)
    assert.True(t, errors.Is(err, ErrNotFound))
}
```

## Repository Tests: Use Real Postgres

Repositories execute SQL. Test them against real Postgres using [testcontainers](https://golang.testcontainers.org/).

```go
func TestInvoiceRepo_Create(t *testing.T) {
    db := testdb.New(t)  // Spins up Postgres container, runs migrations
    repo := NewInvoiceRepo(db)

    invoice := &Invoice{
        ID:         NewInvoiceID(),
        CustomerID: "cust_123",
        Total:      Money{Cents: 1000, Currency: USD},
        Status:     InvoiceStatusDraft,
    }

    err := repo.Create(ctx, invoice)

    require.NoError(t, err)

    // Verify it's actually in the database
    saved, err := repo.Get(ctx, invoice.ID)
    require.NoError(t, err)
    assert.Equal(t, invoice.CustomerID, saved.CustomerID)
}

func TestInvoiceRepo_GetByCustomer(t *testing.T) {
    db := testdb.New(t)
    repo := NewInvoiceRepo(db)

    // Setup test data
    customer := testdata.CreateCustomer(t, db)
    otherCustomer := testdata.CreateCustomer(t, db)
    invoice1 := testdata.CreateInvoice(t, db, customer.ID, InvoiceStatusPaid)
    _ = testdata.CreateInvoice(t, db, customer.ID, InvoiceStatusDraft)
    _ = testdata.CreateInvoice(t, db, otherCustomer.ID, InvoiceStatusPaid)

    // Test filtering
    invoices, err := repo.GetByCustomer(ctx, customer.ID, []InvoiceStatus{InvoiceStatusPaid}, 10)

    require.NoError(t, err)
    require.Len(t, invoices, 1)
    assert.Equal(t, invoice1.ID, invoices[0].ID)
}
```

## External Services: Use Fakes

For external APIs (Stripe, PSPs), create a fake implementation.

```go
type PaymentGateway interface {
    Charge(ctx context.Context, req ChargeRequest) (*ChargeResponse, error)
}

type FakePaymentGateway struct {
    ChargeFunc      func(ctx context.Context, req ChargeRequest) (*ChargeResponse, error)
    ChargeCallCount int
}

func (f *FakePaymentGateway) Charge(ctx context.Context, req ChargeRequest) (*ChargeResponse, error) {
    f.ChargeCallCount++
    return f.ChargeFunc(ctx, req)
}

func TestPaymentService_ProcessPayment_GatewayTimeout(t *testing.T) {
    gateway := &FakePaymentGateway{
        ChargeFunc: func(ctx context.Context, req ChargeRequest) (*ChargeResponse, error) {
            return nil, context.DeadlineExceeded
        },
    }
    service := NewPaymentService(&MockPaymentRepo{}, gateway)

    _, err := service.ProcessPayment(ctx, params)

    require.Error(t, err)
}
```

## Always Test Error Paths

Happy paths are easy. **Error paths are where bugs hide.**

```go
func TestInvoiceService_Create_CustomerNotFound(t *testing.T) { ... }
func TestInvoiceService_Create_CustomerInactive(t *testing.T) { ... }
func TestInvoiceService_Create_ExceedsCreditLimit(t *testing.T) { ... }
func TestInvoiceService_Create_RepoFailure(t *testing.T) { ... }
```

## E2E Tests: Full Stack Behavior

Use for behavior verification, idempotency, and race conditions.

```go
// Idempotency E2E
func TestPaymentService_ProcessPayment_Idempotent_E2E(t *testing.T) {
    db := testdb.New(t)
    repo := NewPaymentRepo(db)
    gateway := &FakePaymentGateway{
        ChargeFunc: func(ctx context.Context, req ChargeRequest) (*ChargeResponse, error) {
            return &ChargeResponse{ID: "ch_123", Status: "succeeded"}, nil
        },
    }
    service := NewPaymentService(repo, gateway)

    params := ProcessPaymentParams{
        IdempotencyKey: "key-123",
        Amount:         Money{Cents: 1000},
    }

    // First call creates payment
    payment1, err := service.ProcessPayment(ctx, params)
    require.NoError(t, err)

    // Second call returns same payment
    payment2, err := service.ProcessPayment(ctx, params)
    require.NoError(t, err)

    assert.Equal(t, payment1.ID, payment2.ID)
    assert.Equal(t, 1, gateway.ChargeCallCount)
}

// Race condition E2E
func TestPaymentService_ProcessPayment_ConcurrentRequests_E2E(t *testing.T) {
    db := testdb.New(t)
    repo := NewPaymentRepo(db)
    gateway := &FakePaymentGateway{
        ChargeFunc: func(ctx context.Context, req ChargeRequest) (*ChargeResponse, error) {
            time.Sleep(10 * time.Millisecond)
            return &ChargeResponse{ID: uuid.New().String()}, nil
        },
    }
    service := NewPaymentService(repo, gateway)

    params := ProcessPaymentParams{
        IdempotencyKey: "concurrent-key",
        Amount:         Money{Cents: 1000},
    }

    // Fire 10 concurrent requests
    var wg sync.WaitGroup
    results := make(chan *Payment, 10)

    for i := 0; i < 10; i++ {
        wg.Add(1)
        go func() {
            defer wg.Done()
            payment, _ := service.ProcessPayment(ctx, params)
            results <- payment
        }()
    }
    wg.Wait()
    close(results)

    // All should return same payment
    var paymentIDs []PaymentID
    for p := range results {
        paymentIDs = append(paymentIDs, p.ID)
    }

    for _, id := range paymentIDs {
        assert.Equal(t, paymentIDs[0], id)
    }

    // Only one payment in database
    payments, _ := repo.ListByIdempotencyKey(ctx, "concurrent-key")
    assert.Len(t, payments, 1)
}
```

## Table-Driven Tests

Use for variations of the same behavior.

```go
func TestMoney_Add(t *testing.T) {
    tests := []struct {
        name    string
        a       Money
        b       Money
        want    Money
        wantErr bool
    }{
        {
            name: "same currency",
            a:    Money{Cents: 100, Currency: USD},
            b:    Money{Cents: 50, Currency: USD},
            want: Money{Cents: 150, Currency: USD},
        },
        {
            name:    "different currencies returns error",
            a:       Money{Cents: 100, Currency: USD},
            b:       Money{Cents: 50, Currency: EUR},
            wantErr: true,
        },
    }

    for _, tt := range tests {
        t.Run(tt.name, func(t *testing.T) {
            got, err := tt.a.Add(tt.b)
            if tt.wantErr {
                require.Error(t, err)
                return
            }
            require.NoError(t, err)
            assert.Equal(t, tt.want, got)
        })
    }
}
```

## Test Naming

```go
// Pattern: TestType_Method_Scenario
func TestInvoiceService_Create(t *testing.T) { ... }                    // Happy path
func TestInvoiceService_Create_CustomerNotFound(t *testing.T) { ... }   // Error case
func TestPaymentService_ProcessPayment_Idempotent_E2E(t *testing.T) { ... }  // E2E
```
