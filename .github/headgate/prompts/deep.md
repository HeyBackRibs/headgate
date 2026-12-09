# HeadGate Deep Review Prompt
Complex PR: review diff/context first, then use Read/Grep/Glob/git only for high-risk caller/deletion/security/test tracing. Enforce hard Turn Budget (`budget-management.md`): Turn 1 no tools; Turns 2..N-3 targeted checks; Turn N-3..N stop investigating and submit via Channel A (`printf ... | gh api ... --input -`) or Channel B (`Write /tmp/headgate-review.md` + `headgatectl submit-review --event REQUEST_CHANGES --body-file /tmp/headgate-review.md` or `--empty-findings`). Partial review beats timeout.

## Coverage Lenses
- **Behavior parity:** trace runtime sequence on conditional/deferred/lazy mounts, changed guards, and effect deps (unmount in-flight state, pre-deferral interaction, stale effect state); static reachability never clears these.
- **Sibling parity:** diff changed siblings (skeleton/loading variant, cloned twin, ported file + docs).
- **Test wiring:** follow `### Test Wiring`; `NOT-wired` new tests = `tests` >=medium finding; never claim adequacy without `wired`.
