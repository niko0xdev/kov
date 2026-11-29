# Repair Loop & Independent Judge Reference

## Repair Loop (`FIX_AND_RETRY`)
1. Inspect `kov findings list --task <ID> --json` and referenced artifact logs.
2. Diagnose actual root cause. Never edit protected tests, `.kov/**`, or `.github/**`.
3. Call `kov step begin repair --task <ID> --expected-revision <REV> --idempotency-key <KEY> --json`.
4. Implement scoped fix, commit cleanly, call `kov checkpoint --commit HEAD`, then `kov gate`.
5. If `CIRCUIT_BREAKER` is triggered, stop and report remaining obligations and history.

## Independent Judge (`RUN_JUDGE`)
Delegate read-only semantic review to an independent reviewer/model. Provide:
- Canonical contract (`kov contract show`)
- Exact candidate diff and touched files
- Gate receipts

Reviewer must output JSON matching `judge-verdict.v1.schema.json` with exact `contract_digest`,
`policy_digest`, `candidate_commit`, `candidate_tree`, `rubric_digest`, and every rubric item.
Submit via `kov judge record --task <ID> --file <verdict.json>`.
