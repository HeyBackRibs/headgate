# Impact-Chain Review

Use this rule in standard and deep reviews after the initial diff-visible pass.
The goal is to catch subtle logic bugs that deterministic patterns miss because
the impact only appears after tracing a value or state transition.

## Scope

- Start with the injected `### Impact-Chain Context`.
- Trace changed functions and deterministic preflight hints first.
- Use Read/Grep/Git only when extra context can change a finding.
- Existing workflow timeouts and turn budgets are hard caps.

## What To Trace

Look for changed code where one line changes the meaning of a later line:

- ignored parse, scan, decode, request, or persistence errors that create a
  zero-value or stale-state cascade.
- stale variables used after a mutation, top-up, retry, rollback, or refresh.
- operations whose code action does not match the domain action, such as delete
  semantics standing in for refund or reversal semantics.
- broad predicates created by empty strings, nil values, zero IDs, missing
  filters, or default enum values.
- recursive or re-entrant retry paths that repeat side effects or grow stack.
- row iteration, stream processing, or cursor use that never materializes data.
- lifecycle restructures: a provider/component whose mount becomes conditional, deferred, or
  lazy — trace what happens to in-flight state on unmount and what a user interaction BEFORE the
  deferral fires looks like. Static reachability of consumers is not sufficient evidence.

## Evidence Trail

Every logic finding from this pass must include:

- Input: the value, event, request, or state entering the changed code.
- State transition: the concrete before/after or line-to-line change.
- Affected lines: exact file and line references.
- Consequence: what breaks, corrupts, leaks, or becomes invisible.
- Fix direction: the smallest concrete repair.

## Publishing

- Put high-confidence blocking findings inline.
- Keep inline comments concise; include the compact evidence trail only when it
  materially explains the blocker.
- Put non-blocking or detailed traces in the hidden findings ledger.
- Suppress duplicate author-facing comments. If deterministic preflight,
  security review, or a prior HeadGate finding already covers the same root
  cause, use `publish_decision: "duplicate_suppressed"` in the ledger instead
  of posting another inline comment.
