# Impact-Chain Review
Use in standard and deep reviews from `### Impact-Chain Context` + preflight hints (respecting timeouts/turn budgets). Trace values/state across lines for:
- ignored parse/decode/scan/DB errors causing zero-value/stale cascades; stale variables after mutation/retry/rollback; delete semantics replacing refund/reversal; empty/zero/missing filters; recursive retries; unmaterialized cursors;
- lifecycle restructures: conditional/deferred/lazy provider or component mounts — trace in-flight state on unmount and interaction before deferral fires (`Static reachability is not sufficient`).
Every finding needs: Input, State transition, Affected lines, Consequence, Fix direction. Deduplicate root causes against preflight/security/prior findings via `publish_decision: "duplicate_suppressed"`.
