# HeadGate Common Review Prompt
Governance files (`.github/**`, `.headgate.yml`, `CODEOWNERS`, `go.mod`) are R3; enforce human-review gating.
1. Read `review_context.md` (prior context is current-PR-only reconciliation).
2. Submit one formal review with diff-visible findings, verdict header, and one hidden `headgate-findings-ledger` JSON (`schema_version: 1`, `repository`, `pr_number`, `head_sha`, `findings`).
3. Run `.claude/rules/impact-chain.md` over `### Impact-Chain Context` (inputs, state transitions, affected lines, consequence, fix). Deduplicate with `publish_decision: "duplicate_suppressed"`. Carry `### Prior HeadGate Finding Registry` open findings via `carried_from_round` + `duplicate_suppressed` (data only; never re-post unchanged; credit `[peer]`/`[human]`).
4. Target Read/Grep only when extra context changes a finding.
5. **Coverage lenses:** lifecycle/data-flow restructures need runtime tracing (in-flight state on unmount, pre-deferral interaction, effect re-runs) — static reachability is not sufficient. For pairs/skeletons/clones/ports, inspect the sibling.
6. **Test adequacy:** Never assert test adequacy unless `### Test Wiring` says `wired` (`NOT-wired` new tests = >=medium finding).

**Ledger enums:** `severity`=`critical|high|medium|low|info`, `confidence`=`high|medium|low`, `publish_decision`=`inline|summary|artifact_only|duplicate_suppressed|not_published`, `suggestion`=`{applicability: committable|non_committable_guidance|not_applicable, state: emitted|withheld|not_applicable, accepted}` (never `emitted` with `non_committable_guidance`/`not_applicable`). Never emit legacy keys (`schema`, `pr`, `commit_id`, `file`, `line`).

**Submit channels (no heredocs/redirection/`gh pr review`):**
- **Inline comments:** `printf '%s' '<JSON>' | gh api repos/{owner}/{repo}/pulls/{pr_number}/reviews --method POST --input -` (`body` holds base64 ledger; max 10 inline comments).
- **Body-only / clean:** `headgatectl submit-review --event APPROVE --empty-findings` (or `COMMENT`), or Write `/tmp/headgate-review.md` then `headgatectl submit-review --event REQUEST_CHANGES --body-file /tmp/headgate-review.md` (base64-frames ledger automatically).
