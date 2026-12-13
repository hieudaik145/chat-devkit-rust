# Review final quality and regressions

Review the complete diff and relevant tests/documentation. Verify fixes do not introduce regressions, unrelated cleanup, hidden configuration assumptions or unnecessary dependencies. Report the final remaining risks and validation evidence.

Work only on this review pass within the already authorized feature scope. Use the current code and actual tool results as evidence. Make minimal verified fixes only when authorized; otherwise report findings. Preserve unrelated changes. Run focused validation, review the final diff and report PASS / FAIL / NOT RUN. Do not commit, push, deploy or expand scope without permission.

End the response with exactly one final line: CONTINUE_HELPER_STATUS: CONTINUE_REQUIRED (more authorized work remains), CONTINUE_HELPER_STATUS: READY_FOR_RUNTIME_TEST (this pass is complete), or CONTINUE_HELPER_STATUS: BLOCKED_NEEDS_USER (user input or permission is required). Do not include a status example after the final line.
