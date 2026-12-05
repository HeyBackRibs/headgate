# Go Error Handling Patterns

## Rules

### Always Wrap with Context
```go
// GOOD
if err != nil {
    return fmt.Errorf("create invoice for customer %s: %w", customerID, err)
}

// BAD
if err != nil {
    return err  // no context -- where did this fail?
}

// BAD
if err != nil {
    return fmt.Errorf("failed: %w", err)  // "failed" adds nothing
}
```

### Never Swallow Errors
```go
// BAD -- silent failure
_ = conn.Close()

// GOOD -- at minimum log it
if err := conn.Close(); err != nil {
    log.Warn("closing connection", "error", err)
}
```

### Use Sentinel Errors for Expected Conditions
```go
// Domain-level sentinel errors
var (
    ErrInvoiceNotFound = errors.New("invoice not found")
    ErrAlreadyPaid     = errors.New("invoice already paid")
)

// Callers match with errors.Is
if errors.Is(err, ErrInvoiceNotFound) {
    return http.StatusNotFound
}
```

### Use Typed Errors When Callers Need Data
```go
type ValidationError struct {
    Field   string
    Message string
}

func (e *ValidationError) Error() string {
    return fmt.Sprintf("validation: %s: %s", e.Field, e.Message)
}

// Callers extract with errors.As
var ve *ValidationError
if errors.As(err, &ve) {
    respondWithFieldError(ve.Field, ve.Message)
}
```

### Error Strings: Lowercase, No Punctuation
```go
// GOOD
return errors.New("connection refused")

// BAD
return errors.New("Connection refused.")
```

## Common Violations from Our Codebase

1. Error not wrapped: `SchedulePayout error isn't wrapped here, unlike every other error in this file`
2. Generic messages: `errors.New("error")` tells the operator nothing
3. Missing error path: `Close()` not called when early return happens before defer
