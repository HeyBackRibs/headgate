# Go Concurrency Patterns

## Rules

### HTTP Handlers Must Be Concurrent-Safe
Every HTTP handler can be called by multiple goroutines simultaneously. Don't store request-scoped state in struct fields.

### Protect Shared State
```go
// BAD -- race condition
type Cache struct {
    data map[string]string
}
func (c *Cache) Set(k, v string) { c.data[k] = v }

// GOOD
type Cache struct {
    mu   sync.RWMutex
    data map[string]string
}
func (c *Cache) Set(k, v string) {
    c.mu.Lock()
    defer c.mu.Unlock()
    c.data[k] = v
}
```

### Never Return Pointers to Mutex-Protected Data
```go
// BAD -- caller can modify outside the lock
func (c *Cache) Get(k string) *Entry {
    c.mu.RLock()
    defer c.mu.RUnlock()
    return c.data[k]  // pointer escapes the lock
}

// GOOD -- return a copy
func (c *Cache) Get(k string) (Entry, bool) {
    c.mu.RLock()
    defer c.mu.RUnlock()
    e, ok := c.data[k]
    return e, ok  // copy, safe to use outside lock
}
```

### Document Goroutine Lifetimes
```go
// GOOD -- lifetime is clear
func (s *Server) Start(ctx context.Context) {
    go func() {
        // Goroutine exits when ctx is cancelled
        for {
            select {
            case <-ctx.Done():
                return
            case msg := <-s.inbox:
                s.handle(msg)
            }
        }
    }()
}
```

### Always Defer tick.Stop()
```go
tick := time.NewTicker(interval)
defer tick.Stop()  // prevents goroutine leak
```

### Use -race in CI
```bash
go test -race ./...
```

## Review Checklist
- Any goroutine without cancellation or ownership -> flag as HIGH
- Any shared map/slice without sync -> flag as CRITICAL (data race)
- context.Background() in production path -> flag as MEDIUM (no timeout/cancel)
- Missing defer for ticker/timer -> flag as MEDIUM (goroutine leak)
