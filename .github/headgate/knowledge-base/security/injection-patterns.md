# Injection Patterns

## SQL Injection (SEC-001)

### What to Flag
Any SQL query where user-controlled input is concatenated, interpolated, or formatted into the query string.

```go
// CRITICAL -- SQL injection
query := fmt.Sprintf("SELECT * FROM users WHERE id = '%s'", userID)
db.Query(query)

// CRITICAL -- SQL injection via string concatenation
db.Query("SELECT * FROM users WHERE name = '" + name + "'")

// SAFE -- parameterized query
db.Query("SELECT * FROM users WHERE id = $1", userID)

// SAFE -- query builder with parameters
sq.Select("*").From("users").Where(sq.Eq{"id": userID})
```

### Where User Input Comes From
- Request path parameters (`/users/:id`)
- Query string parameters (`?search=...`)
- Request body (JSON, form data)
- HTTP headers (especially custom headers)
- Cookie values
- File upload names

### Common False Sense of Safety
- "The input is validated" -- validation can be bypassed
- "It's an internal API" -- internal APIs get exposed, or other services get compromised
- "We only accept integers" -- until someone changes the type

## XSS (SEC-004)

### What to Flag

```jsx
// CRITICAL -- XSS
<div dangerouslySetInnerHTML={{__html: userContent}} />

// CRITICAL -- XSS via href
<a href={userProvidedURL}>Click</a>  // javascript: protocol

// SAFE -- React auto-escapes
<div>{userContent}</div>
```

### React-Specific
React auto-escapes JSX expressions, so `{variable}` in JSX is generally safe. But `dangerouslySetInnerHTML` bypasses this completely. Flag it unless the input is sanitized with a trusted library (DOMPurify, sanitize-html).

## Command Injection

### What to Flag
```go
// CRITICAL -- command injection
cmd := exec.Command("sh", "-c", "echo " + userInput)

// SAFE -- arguments as separate parameters
cmd := exec.Command("echo", userInput)
```

## Constitution Rule
SEC-001 through SEC-004 are non-negotiable. No argument overrides them. "The input is trusted" is not an argument.
