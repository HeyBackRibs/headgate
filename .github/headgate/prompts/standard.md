# HeadGate Standard Review Prompt

This is a standard review. Review the injected context and diff first, then use Read/Grep/Glob only when extra context could change a finding.

Focus on material correctness, security, concurrency, missing tests, and high-confidence maintainability risks. Omit low-signal style inventory.

## Coverage Lenses

When the context carries a `#### Behavior-Parity Lens` or `#### Sibling-Parity Lens` section,
answer its questions explicitly in your review reasoning. Test adequacy follows the
`### Test Wiring` contract (common.md rule 7).
