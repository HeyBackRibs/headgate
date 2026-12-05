# Severity Definitions

## Finding Severity

| Severity | Definition | Blocks Merge? | Override Authority |
|----------|-----------|---------------|-------------------|
| **CRITICAL** | Security vulnerability, data loss risk, financial transaction error | Yes | Security/Arch team only |
| **HIGH** | Correctness bug, resource leak, race condition, architecture violation at scale | Yes | Tech lead with tracking ticket |
| **MEDIUM** | Code quality issue, missing error context, suboptimal pattern | No (warning) | Developer (visible in PR thread) |
| **LOW** | Style preference, minor naming, optional improvement | No | Developer, auto-adapts |

## Impact Categories

Tag findings with their impact type:
- `correctness`: Wrong behavior, logic error
- `security`: Vulnerability, auth issue, data exposure
- `data-integrity`: Financial errors, duplicate processing, data corruption
- `reliability`: Resource leaks, crashes, deadlocks
- `performance`: Measurable degradation in hot paths
- `coupling`: Architectural boundary violation
- `operability`: Missing logs, unclear errors
- `maintainability`: Complexity, duplication, missing tests

## Scope Tags

| Tag | When | Max Severity | Format |
|-----|------|-------------|--------|
| (none) | Finding is on a diff line | No cap | `issue:`, `suggestion:`, `nit:` |
| (pre-existing) | Finding is on an unchanged line in a touched file | nit | `nit (pre-existing):` |
| (context) | Finding is in a caller file not in the diff | N/A | Mention in body only, no inline comment |

## Severity Calibration

REQUEST_CHANGES erodes author trust when used for non-bugs. Reserve blocking verdicts for findings where you are confident the code is wrong, not merely surprising.

### When to block (REQUEST_CHANGES)
- Correctness bugs: nil deref, data corruption, wrong computation, wire format break
- Security issues: missing auth, tenant isolation bypass, injection, info disclosure
- Data loss risks: unbounded growth, resource leaks, double-processing
- Test failures: tests that will fail at runtime

### When NOT to block (use COMMENT instead)
- "Is this intentional?" questions about implicit defaults
- "Consider adding X" suggestions for defense-in-depth
- Design questions ("why not unify these fields?")
- Style or pattern preferences beyond Layer 1 rules
- Placeholder/stub data that the author may have left intentionally

### The test
Before submitting REQUEST_CHANGES, ask: "If I am wrong about this, did I just waste the author's time and erode their trust in HeadGate?" If yes, downgrade to COMMENT and phrase it as a question.

## Verdicts

### PR Review Verdicts

| Verdict | GitHub Action | Criteria |
|---------|---------------|----------|
| **Ship It** | APPROVE | No CRITICAL or HIGH findings |
| **Needs Work** | REQUEST_CHANGES | Has HIGH findings |
| **Do Not Merge** | REQUEST_CHANGES | Has CRITICAL findings or needs redesign |

### Codebase Audit Verdicts

| Verdict | Meaning | Criteria |
|---------|---------|----------|
| **Healthy** | No structural issues | No CRITICAL/HIGH arch findings |
| **Degrading** | Accumulating issues | Has HIGH or trend of increasing MEDIUM |
| **Needs Intervention** | Structural problems | Has CRITICAL arch issues or pervasive violations |
