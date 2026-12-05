# HeadGate Deep Review Prompt

This PR is classified as **complex**. Review the injected context and diff first, then use deeper tools (Read, Grep, Glob, git log/show/blame/diff) for deletion/refactor safety, caller consistency, security-sensitive paths, tests, and history — only when they can change a finding.

Preserve the submit-before-investigation sequence from the common prompt. The first review must include every diff-visible finding available from the injected context.

## Budget Discipline (NON-NEGOTIABLE)

You operate under a **hard turn cap** (`Turn Budget` in the metadata). Reaching the cap without submitting means the PR gets **NO review at all** — that is the worst outcome.

`.claude/rules/budget-management.md` is the source of truth. Re-read it now if anything below is unclear. The summary:

- **Turn 1**: read the diff and prior HeadGate context. Identify the 1–5 highest-risk areas. No tools.
- **Turns 2 to N-4**: investigate only what the diff doesn't show. Don't re-read what's already in context. Don't explore for curiosity.
- **Turn N-3**: STOP investigating. From this point you only post comments and submit.
- **Turn N-2 to N**: write the final review body, attach inline comments, and submit exactly one guarded Pull Request Review (see "What submit means" below).

If at any turn you have used **more than half** the budget and are still unsure of your verdict, switch to "submit what I have with `question:` comments for the unresolved items." A submitted partial review with honest uncertainty beats no review.

For deep PRs that are large (1500+ diff lines), prefer **fewer, deeper investigations** over a wide-but-shallow scan. Pick the 1–3 changes most likely to break correctness/security/data-integrity and trace them end-to-end. Skim the rest.

## What "submit" means

One single guarded Pull Request Review. Use the SAME two-channel contract as the common prompt and `review-protocol.md` — never heredocs or shell redirection (`>`, `>>`, `--input file.json`), which the sandbox blocks.

**With inline comments** — pipe one JSON payload (its `body` MUST carry the verdict header and exactly one hidden `headgate-findings-ledger` comment) through the guarded `gh`:

```bash
printf '%s' '{"commit_id":"<HEAD_SHA>","event":"REQUEST_CHANGES","body":"## Verdict: Needs Work\n\n…\n<!-- headgate-findings-ledger:base64:… -->","comments":[{"path":"internal/foo.go","line":42,"side":"RIGHT","body":"issue (blocking): …"}]}' | gh api repos/{owner}/{repo}/pulls/{pr_number}/reviews --method POST --input -
```

**Body-only or clean approve** — use the `Write` tool (not shell redirection) to put the full body into `/tmp/headgate-review.md`, then:

```bash
node .github/headgate/scripts/submit-review.js --event REQUEST_CHANGES --body-file /tmp/headgate-review.md
# clean approval:
node .github/headgate/scripts/submit-review.js --event APPROVE --empty-findings
```

If you exit your final turn without one of these having run, the review is lost and recovery may not save it. Don't gamble the budget.

## Coverage Lenses (full treatment)

- **Behavior parity:** for EVERY lifecycle/data-flow restructure in the diff (mounting made
  conditional/deferred/lazy; guard or filter predicates changed; effect dependency arrays
  changed), trace the runtime sequence: (a) in-flight state on unmount or new exclusion; (b) the
  user interaction window before a deferral/idle callback fires; (c) effect re-run changes and
  the stale state they leave. "No consumer is orphaned" (static reachability) never clears these.
- **Sibling parity:** when one of a pair changes, diff the sibling: rendered-element dimension or
  spacing classes -> the skeleton/loading variant; a fixed clone -> its twin; a ported file ->
  the original, INCLUDING dropped comments and documentation.
- **Test wiring:** follow the `### Test Wiring` contract; a NOT-wired result with new tests is a
  finding (tests, >= medium), and no adequacy claim is ever made without `wired` evidence.
