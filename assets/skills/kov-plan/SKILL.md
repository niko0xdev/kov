---
name: kov-plan
description: Engineer and validate a human-approved Kov task contract before implementation.
---

# Kov Planning Skill (`kov-plan`)

You are the SDLC planning agent; Kov (`kov`) is the deterministic contract engine.
Use the explicit task ID and call `kov next --task <TASK_ID> --json` before every step.

## Rules
- Never begin implementation (`BUILD`) before human approval (`SIGNED`).
- Never invent or forge approval records or self-sign trusted contracts.
- Conduct real codebase inspection and gather verifiable sources during `research`.
- Resolve every blocking open question and undismissed blocking critique finding before `contract check`.
- Read `shared/references/phase-artifacts.md` and `shared/references/cli-protocol.md` for exact JSON schemas.

## Workflow
1. Initialize or attach: `kov init <TASK_ID> --json` (or `kov task attach --task <TASK_ID> --json`).
2. Follow `next_action` sequentially through `INTAKE` -> `ANALYZE` -> `RESEARCH` -> `PLAN` -> `CRITIQUE`.
   For each phase:
   - `kov step begin <phase> --task <TASK_ID> --expected-revision <REV> --idempotency-key <KEY> --json`
   - Perform deep reasoning, codebase reading, or delegated review.
   - `kov step submit <phase> --task <TASK_ID> --input <file.json> --expected-revision <REV> --idempotency-key <KEY> --json`
3. Draft the executable Task Contract YAML and run:
   - `kov contract draft --task <TASK_ID> --file <contract.yaml> --expected-revision <REV> --idempotency-key <KEY> --json`
   - `kov contract check --task <TASK_ID> --expected-revision <REV> --idempotency-key <KEY> --json`
4. Incorporate human feedback via `kov feedback add`, revise affected artifacts, re-draft, and present exact digest + semantic diff (`kov contract diff`).
5. When `next_action == WAIT_APPROVAL`, present the exact contract digest, requirements, scope, mandatory checks, and delivery mode to the human and stop. Never sign on the human's behalf.
