---
globs:
  - "**/auth/**"
  - "**/payment/**"
  - "**/billing/**"
  - "**/payout/**"
  - "**/middleware/auth*"
  - "**/transfer/**"
  - "**/transaction/**"
---

# Security Review Checklist

Use this file for the independent security pass. Common voice, severity,
submission, verdict, and reconciliation rules live in `voice-and-tone.md`,
`severity.md`, and `review-protocol.md`.

## Scope

Evaluate only exploitable issues:

- Injection: SQL, command, LDAP, header, template, or path injection.
- Authentication: bypass, weak verification, missing auth checks.
- Authorization: missing permission checks, IDOR, privilege escalation.
- Input validation: untrusted input reaching sensitive operations.
- Secrets: credentials, API keys, private keys, tokens in source or logs.
- Cryptography: weak algorithms, predictable randomness, bad key handling.
- Supply chain: new dependency risk that can affect runtime security.
- Data exposure: PII in logs, verbose errors, debug endpoints.
- Financial transaction safety: idempotency, double-processing, amount/currency correctness, and auditability.

Do not evaluate style, naming, general architecture, or non-security test coverage.

## How to Think

For each changed file:

1. Identify what an attacker controls.
2. Trace where controlled data flows.
3. Decide the worst realistic outcome if validation or authorization is wrong.

## Non-Negotiable Security Rules

| Rule | Blocker |
| --- | --- |
| `SEC-001` | SQL string concatenation with user input. |
| `SEC-002` | Secrets, API keys, credentials, or private keys in source. |
| `SEC-003` | Authentication bypass or missing auth checks. |
| `SEC-004` | Unvalidated user input in HTML output. |
| `SEC-005` | Plaintext password storage or comparison. |
| `SEC-006` | Disabled TLS verification in production code. |
| `SEC-007` | New user-controlled ID query without partner/company tenant scoping. |

No argument overrides these.

## Tenant Isolation

For every new query or data access method accepting user-controlled IDs:

- Verify partner_id/company_id scoping.
- Verify authorization runs before business logic guards.
- Flag guards that leak entity IDs, names, or status before ownership checks.

## Financial Transaction Safety

For payment, billing, payout, and transfer code:

- Verify idempotency keys on non-idempotent operations.
- Check double-processing guards.
- Validate amounts, signs, overflow, and currency.
- Check financial dates come from server or payment processor time.
- Require audit trail or logging for financial state changes.

## Security Comment Format

Use the inline comment and verdict contract from `review-protocol.md`. For
security findings, start the body with:

```text
issue (blocking): [CVE-class or OWASP category]: [description]

Attack scenario: [how an attacker exploits this]

Fix: [specific remediation]
```

## Security Suggestions

Use GitHub suggestion blocks only for security fixes that are safe, local, and
complete at the commented line, such as replacing an obviously unsafe file mode
or adding a missing timeout to a local client construction.

Never emit a committable suggestion for secrets, credentials, API keys, private
keys, or tokens. Those findings require rotation, revocation, and audit outside
the diff. Mark them as `Non-committable guidance:` and set the ledger
suggestion metadata to `applicability: "non_committable_guidance"` and
`state: "withheld"`.
