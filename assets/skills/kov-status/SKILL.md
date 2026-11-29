---
name: kov-status
description: Inspect Kov task state, obligations, findings, and delivery reports after interruption or handoff.
---

# Kov Status & Recovery Skill (`kov-status`)

Use this skill to reattach to an existing task after context compaction, session restart, or cross-host handoff (`claude` / `codex` / `pi`).
Do not rely on old conversation summaries over authoritative Kov state.

## Commands
1. `kov task attach --task <TASK_ID> --json`
2. `kov status --task <TASK_ID> --json`
3. `kov next --task <TASK_ID> --json`
4. `kov findings list --task <TASK_ID> --json`
5. `kov contract show --task <TASK_ID> --json`
6. `kov report --task <TASK_ID> --json`

## Rules
- Distinguish `local_ready` from `merge_allowed` and `delivery_outcome`.
- Report exact remaining mandatory obligations, findings, budget usage (`iteration` / `max_iterations`), and next valid action.
- If `state` is `CIRCUIT_BREAKER`, `BLOCKED`, `AMENDMENT_REQUIRED`, or `SUSPENDED`, clearly explain why execution stopped and what authorized human action is needed.
