# Classifier golden set

Each fixture pins the risk tier the **live** embedded classifier (the bash inside
`PREPARE_SCRIPT`) produces for a changed-file set + diff size. They are EXECUTED, not just
validated: `tools/headgatectl/tests/cli.rs::classifier_golden_set_executes_live_classifier` runs
the real classifier text against each `input` and asserts `expected_risk_tier`. This closes the
PREP-05 gap (the org gate's risk classifier was previously untested).

`expected_risk_tier` is ground truth captured from the live classifier — not aspirational. If the
classifier changes, these fixtures must change with it (that is the point: they pin behavior).

Shape: `{ id, covers_branch, changed_files[], diff_lines, risk_override?, expected_risk_tier,
expected_security_count }`. Together they cover every classifier branch: docs→R0, code<200→R1,
200-2999→R2, non-security≥3000→R3, security<1500→R2 (floor), security≥1500→R3, payment-promotion→R2,
governance-force→R3, risk-override honored, and governance-force-beats-override.
