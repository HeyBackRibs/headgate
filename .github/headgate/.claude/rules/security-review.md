---
globs: ["**/auth/**", "**/payment/**", "**/billing/**", "**/payout/**", "**/middleware/auth*", "**/transfer/**", "**/transaction/**"]
---
# Security Review Checklist
Evaluate exploitable issues only (injection, authn/authz, IDOR/BOLA, secrets, crypto, supply chain, PII exposure, financial safety); ignore style/formatting. Trace attacker-controlled inputs to sinks and worst-case impact.
- **Blockers:** `SEC-001` SQL/command/template injection; `SEC-002` secrets/keys in code; `SEC-003` auth bypass/missing checks; `SEC-004` XSS/unvalidated HTML; `SEC-005` plaintext passwords; `SEC-006` disabled TLS verify; `SEC-007` missing `tenant_id`/`org_id` scoping before business guards (no info leaks).
- **Financial Safety & Format:** verify idempotency keys, double-spend locks, amount/sign/currency/overflow checks, server/PSP timestamps, audit logs. Prefix inline findings with `issue (blocking): [CVE/OWASP]: ...` + `Attack scenario:` + `Fix:`. Only suggest safe local edits; mark rotated secrets `Non-committable guidance:` (`non_committable_guidance` + `withheld`).
