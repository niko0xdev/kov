---
name: kov
description: Entry dispatcher for Kov task contract engineering, autonomous verification, and recovery.
---

# Kov Entry Skill (`kov`)

Check the active task state via `kov next --task <TASK_ID> --json` (or `kov status --task <TASK_ID> --json`).
Route based on `next_action`:
- `INTAKE`, `ANALYZE`, `RESEARCH`, `PLAN`, `CRITIQUE`, `HUMAN_FEEDBACK`, `WAIT_APPROVAL`, `AMEND` -> follow `kov-plan`.
- `BUILD`, `RUN_GATE`, `FIX_AND_RETRY`, `RUN_JUDGE`, `RUN_FINISH`, `REQUEST_PR`, `REQUEST_CI`, `WAIT_CI`, `REQUEST_MERGE`, `WAIT_MERGE` -> follow `kov-run`.
- `DONE`, `ESCALATE_AND_STOP`, `SUSPENDED`, or inspection/handoff -> follow `kov-status`.
