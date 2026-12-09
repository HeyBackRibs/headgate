# Security Patterns
- **Injection (`SEC-001`, `SEC-004`)**: Never concatenate or format untrusted input (params, headers, queries, webhooks) into SQL queries, commands, LDAP, templates, or HTML (`dangerouslySetInnerHTML`); use parameterized queries, identifier allowlists, and auto-escaping/DOMPurify.
- **Credentials & TLS (`SEC-002`, `SEC-005`, `SEC-006`)**: Never commit keys/secrets, store plaintext passwords, or skip TLS verification (`InsecureSkipVerify`); suggest rotation (`non_committable_guidance`, `withheld`) rather than inline secret edits.
- **Auth & BOLA / Tenant Isolation (`SEC-003`, `SEC-007`)**: Every endpoint/query taking user IDs must check authn/authz first and scope by `tenant_id`/`org_id` before any business guard that could leak existence/status.
- **Webhooks & Fulfillment**: Verify HMAC signatures with constant-time compare over raw request bytes before parsing; confirm paid status and amount server-side with the gateway before fulfilling orders or entitlements.
