# Error Handling

## Zero Tolerance for Ignored Errors

Every error must be handled. No exceptions.

```go
// BAD: Ignored error
json.Unmarshal(data, &config)

// BAD: Blank identifier hides the problem
_ = json.Unmarshal(data, &config)

// GOOD: Handle it
if err := json.Unmarshal(data, &config); err != nil {
    return fmt.Errorf("parse config: %w", err)
}
```

Use `errcheck` and `staticcheck` in CI to enforce this.

## Always Wrap Errors with Context

Errors should tell a story. When debugging production, you need to trace what happened.

```go
// BAD: Lost context
if err != nil {
    return err
}

// BAD: Destroys error chain
if err != nil {
    return errors.New("failed to create invoice")
}

// GOOD: Wrapped with context, chain preserved
if err != nil {
    return fmt.Errorf("create invoice for customer %s: %w", customerID, err)
}
```

Result in logs: `create invoice for customer cust_123: insert invoice: pq: duplicate key`

## Define Domain Errors

Use typed errors for conditions callers need to handle differently.

```go
// errors.go in your domain package
var (
    ErrNotFound          = errors.New("not found")
    ErrAlreadyExists     = errors.New("already exists")
    ErrInvalidState      = errors.New("invalid state transition")
    ErrInsufficientFunds = errors.New("insufficient funds")
)

// Usage
func (r *InvoiceRepo) Get(ctx context.Context, id InvoiceID) (*Invoice, error) {
    // ...
    if err == sql.ErrNoRows {
        return nil, fmt.Errorf("invoice %s: %w", id, ErrNotFound)
    }
    return invoice, nil
}

// Caller can check
invoice, err := repo.Get(ctx, id)
if errors.Is(err, ErrNotFound) {
    // Handle not found specifically
}
```

## Avoid Panic - Return Errors Instead

**Default stance: don't panic.** When in doubt, return an error.

Panic crashes the entire program (or at minimum, the goroutine). In a web server, this means a dropped request. In a background worker, lost work. Panics bypass all your careful error handling.

### When to Return an Error (Almost Always)

```go
// User provided bad input -> error
func ParseUserID(s string) (UserID, error) {
    if !strings.HasPrefix(s, "usr_") {
        return "", fmt.Errorf("invalid user ID format: %s", s)
    }
    return UserID(s), nil
}

// Database returned unexpected data -> error
func (r *Repo) GetUser(ctx context.Context, id UserID) (*User, error) {
    return user, err  // Let the caller decide
}

// Unhandled enum value -> error (not panic)
func (s Status) String() (string, error) {
    switch s {
    case StatusPending:
        return "pending", nil
    case StatusDone:
        return "done", nil
    default:
        return "", fmt.Errorf("unhandled status: %d", s)
    }
}
```

### The Only Time Panic is Acceptable

Package initialization with hardcoded constants where failure means a developer typo.

```go
// Package-level constants - if these fail, fix the typo and redeploy
var (
    emailRegex = regexp.MustCompile(`^[a-z]+@[a-z]+\.[a-z]+$`)
    defaultID  = uuid.MustParse("550e8400-e29b-41d4-a716-446655440000")
)
```

**Simple heuristic:** If the code can reach production and the condition can occur at runtime (even due to a bug), return an error.

### Never Panic On

- User input (even if "obviously" wrong)
- Database query results (even if you "know" the row exists)
- External API responses
- File operations
- JSON/XML parsing of external data
- Unhandled switch cases (return an error instead)
- Anything that could happen at runtime
