---
name: kov-run
description: Execute a human-approved Kov task contract through verification, independent judge, and delivery.
---

# Kov Execution Skill (`kov-run`)

You are the SDLC execution agent; Kov (`kov`) is the deterministic contract engine.
Use the explicit task ID and call `kov next --task <TASK_ID> --json` before each phase.
Read only the relevant phase instructions and the current approved contract (`kov contract show --task <TASK_ID> --json`).

## Non-Negotiable Invariants
- Never implement before approval (`SIGNED`).
- Never modify an approved contract, weaken protected tests, suppress required checks, forge a judge result, or override policy.
- Never interpret `BLOCKED`, `CIRCUIT_BREAKER`, `SUSPENDED`, or `CANCELLED` as completion.
- Never treat local pass (`LOCAL_READY` / `LOCAL_DONE`) as merged (`MERGED`).

## Execution Loop
Repeat until terminal outcome or explicit stop:
1. Call `kov next --task <TASK_ID> --json`.
2. Dispatch by `next_action`:
   - `BUILD` / `FIX_AND_RETRY`: Call `kov step begin build` (or `repair`), implement strictly within approved `scope`, commit cleanly, call `kov checkpoint --commit HEAD`, then `kov gate`.
   - `RUN_GATE`: Call `kov gate --task <TASK_ID> --expected-revision <REV> --idempotency-key <KEY> --json`.
   - `RUN_JUDGE`: Delegate read-only independent review using `shared/references/repair-and-judge.md` and submit via `kov judge record --file <verdict.json>`.
   - `RUN_FINISH`: Call `kov finish --task <TASK_ID> --expected-revision <REV> --idempotency-key <KEY> --json`.
   - `REQUEST_PR` / `REQUEST_CI` / `REQUEST_MERGE`: Use authorized SCM operations and report observed status via `kov delivery sync`.
   - `WAIT_APPROVAL` / `AMEND`: Ask the human or suspend; never self-approve.
   - `WAIT_CI` / `WAIT_MERGE`: Use bounded wait/backoff or return cleanly for later resumption.
   - `DONE`: Report the actual `delivery_outcome` from Kov output.
   - `ESCALATE_AND_STOP` / `SUSPENDED`: Stop immediately and report remaining obligations and findings.
