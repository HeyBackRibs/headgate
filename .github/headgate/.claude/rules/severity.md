# Severity & Verdict Calibration
- **CRITICAL / HIGH** (blockers -> `REQUEST_CHANGES` / `Do Not Merge` or `Needs Work`): security vulnerabilities, data loss/financial corruption, races, leaks, reachable nil derefs, failing tests. Ask first: if wrong, would blocking waste trust? If uncertain, use `question:` / `COMMENT`.
- **MEDIUM / LOW** (non-blocking -> `warning`/advice): quality, missing context, minor style.
- **Impact tags**: `correctness`, `security`, `data-integrity`, `reliability`, `performance`, `coupling`, `operability`, `maintainability`.
- **Scope tags**: diff line (no cap), `(pre-existing)` unchanged line in touched file (max `nit`), `(context)` non-diff caller (body only).
