---
name: review
description: Audit recent Git commits for bugs, regressions, and maintainability. Defaults to the latest 3 commits unless a custom depth is specified.
---

# Review

Perform a structured code review of recent repository history.

## Scope

- **Default depth:** Latest **3 commits** (`git log -n 3 --stat` and `git diff HEAD~3..HEAD`).
- **Custom depth:** If the user specifies a number (e.g., `"latest 7 commits"` or `"last 5"`), adjust the range to `HEAD~N..HEAD`.
- Verify the commit range exists; if the repository has fewer commits than requested, review from the initial commit.

## Review Criteria

1. **Correctness & Regressions:** Logic errors, unhandled edge cases, broken assumptions, or unintended side effects.
2. **Reuse & Consistency:** Duplicated logic, irregular patterns, or deviations from established codebase conventions.
3. **Reliability & Tests:** Missing validation, weak error handling, or untested critical paths.
4. **Maintainability:** Dead code, unclear naming, or unnecessary complexity.

## Output Format

- **Summary:** Brief overview of the reviewed commit range.
- **Findings:** Group by severity (**Critical**, **Warning**, **Suggestion**), referencing exact file paths and symbols, with a concise fix for each item.
- **Verdict:** State clearly whether the recent work is clean or requires follow-up fixes.
