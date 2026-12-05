# Security Policy

HeadGate is built around **fail-closed automation**: when evidence is missing, malformed, ambiguous, or tampered with, the merge gate (`headgate/gate`) fails visibly rather than approving a pull request.

## Threat Model & Invariants

1. **Base-Branch Policy Integrity**
   - `.headgate.yml` policy, feature toggles, auto-approval tiers, and optional repo risk classifiers (`.github/risk-config.yml`, `.github/scripts/classify-risk.mjs`) are fetched exclusively from the PR **base branch** via the GitHub API.
   - A pull request cannot lower its own risk tier, disable security checks, or raise its own review budget by modifying policy files in the PR diff.

2. **Governance Denylist (`R3` Forced)**
   - Changes touching `.github/**`, `.headgate.yml`, `CODEOWNERS`, `docs/CODEOWNERS`, or `go.mod` are force-classified `R3` and require explicit human approval before `headgate/gate` can pass.

3. **Fail-Closed Submission & Gate Evaluation**
   - A `gh` PATH-shim (`guard-review-submission.js`) intercepts review submissions so model output cannot silently drop the `headgate-findings-ledger`, contradict its own prose verdict (`APPROVE` vs `REQUEST_CHANGES`), or auto-approve `R3` PRs.
   - `headgatectl evaluate-gate` refuses to downgrade an already-established current-head human approval (no-downgrade guard) while failing closed on any unreadable ledger or malformed reconciliation block.
   - When a model provider API is unreachable after bounded retries, `run-fast-review.js` submits a fail-closed degraded `REQUEST_CHANGES` placeholder instead of passing silently.

4. **Least-Privilege Credentials & Zero PAT Fallbacks**
   - Workflows use scoped GitHub App installation tokens via `.github/actions/headgate-auth`.
   - Broad personal access token fallbacks (`secrets.ACCESS_TOKEN`) are forbidden and enforced by `scripts/check-headgate-runtime-deps.sh` and `headgatectl check-runtime-deps`.
   - Prompt-injection untrusted paths (such as developer feedback reply drafting in `feedback.yml`) isolate the model with read-only permissions; only a separate deterministic step posts the sanitized draft.

5. **Model Provider Diff Privacy**
   - When calling the **xAI Grok Responses API** (`/v1/responses`), HeadGate sets `store: false` by default so PR diffs and proprietary code are not stored server-side after request completion (override only via `HEADGATE_XAI_STORE=true`).

## Reporting a Vulnerability

Please do **not** open a public GitHub issue for security vulnerabilities, credential exposure, or gate-bypass reports.

Instead, report vulnerabilities privately through GitHub Security Advisories on [`HeyBackRibs/headgate`](https://github.com/HeyBackRibs/headgate/security/advisories/new) with:

- Affected workflow, script, or `headgatectl` module
- Minimal reproduction or proof-of-concept
- Potential impact on `headgate/gate`, token scope, or submission guards
