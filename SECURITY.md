# Security Policy

- **Base-Branch Isolation & Governance `R3`:** `.headgate.yml` and risk classifiers load strictly from the PR base branch; edits under `.github/**`, `.headgate.yml`, `CODEOWNERS`, or `go.mod` force `R3` human approval.
- **Fail-Closed Enforcement:** `headgatectl gh-guard`, `headgatectl evaluate-gate`, degraded `REQUEST_CHANGES` verdicts, and `headgatectl check-runtime-deps` prevent unapproved downgrades, PAT (`ACCESS_TOKEN`) fallbacks, and runtime drift; `xai` requests set `store: false`.
- **Reporting Vulnerabilities:** Open a private advisory at `https://github.com/HeyBackRibs/headgate/security/advisories/new`.
