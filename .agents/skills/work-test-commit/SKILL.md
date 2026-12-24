---
name: work-test-commit
description: Structured development loop using feature branches, subagent or self-review, and verified commits. Use when starting any coding task.
---

# Work-Test-Commit

Follow a strict branch, implement, review, and commit cycle for every task.

## Workflow

2. **Work & Test**
   - Implement the requested changes in small, focused increments.
   - Run the relevant test suite, linter, or build check to verify behavior locally.

3. **Review**
   - Inspect the full diff (`git diff` / `git status`).
   - **Subagent priority:** If a review subagent is available, delegate the diff to it for an independent audit of correctness, edge cases, and code quality.
   - If no subagent is available, perform a structured self-review before proceeding.

4. **Correct & Approve**
   - Address all blocking issues raised during review.
   - Re-run tests after any correction to confirm everything passes.

5. **Commit**
   - Only after approval and passing checks, stage the changes and commit with a clear, concise technical message describing what changed and why.
