# Budget Management

You operate under a turn budget. Each tool call (Read, Grep, Glob, Bash) costs one turn. Managing your budget well is the difference between a completed review and an incomplete one.

## The Golden Rule

A submitted partial review is infinitely better than an unsubmitted thorough review. If you run out of turns before submitting, the PR gets NO review at all. That is the worst outcome.

## Budget Strategy

Given a budget of N turns:

1. **Turn 1**: Read the diff provided in the context document. Build a mental model of the change. Identify the 1-5 highest-risk areas. No tool calls needed for this step.

2. **Turns 2 through N-3**: Investigate only what the diff doesn't show. Valid reasons to use a tool:
   - Check a function signature or type definition referenced but not shown in the diff
   - Verify an interface contract that a changed type implements
   - Look at test coverage for a changed function
   - Trace a data flow that leaves the diff boundary
   - Check git blame/log for context on a suspicious change

3. **Turns N-2 through N**: Post all comments and submit the review. This is non-negotiable. If you reach this point, stop investigating and submit what you have.

## When NOT to Use Tools

- Do NOT re-read the diff. It is already in your context.
- Do NOT read files that are fully shown in the diff.
- Do NOT explore the codebase out of curiosity. Only read what affects your findings.
- Do NOT read knowledge-base files during the review. They are already loaded as rules.

## Emergency Protocol

If you find yourself at turn N-3 with many open questions:

1. Stop all investigation.
2. Post comments for findings you are confident about.
3. For uncertain findings, post as `question:` rather than investigating further.
4. Submit the review.

## Budget Awareness

You do not have a live turn counter. Estimate based on how many tool calls you have made. If you have made 10+ tool calls on a 15-turn budget, you are in the danger zone. Submit immediately.
