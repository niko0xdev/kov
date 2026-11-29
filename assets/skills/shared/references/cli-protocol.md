# Kov CLI Protocol Reference (v1.0)

Global flags:
- `--task <ID>`: explicit task identifier
- `--json` / `--human`: output mode (JSON auto-selected for non-TTY stdout)
- `--protocol-version 1.0`
- `--workspace <PATH>`: explicit workspace path
- `--expected-revision <N>`: required for mutating automated calls
- `--idempotency-key <KEY>`: required for mutating automated calls

Exit codes:
- `0`: OK
- `1`: GATE_FAILED
- `2`: CIRCUIT_BREAKER
- `3`: CONTRACT_INVALID
- `4`: POLICY_DENIED
- `5`: INVALID_TRANSITION
- `6`: REVISION_CONFLICT
- `7`: CAPABILITY_UNAVAILABLE
- `10`: SYSTEM_ERROR

Closed `next_action` enum:
`INTAKE`, `ANALYZE`, `RESEARCH`, `PLAN`, `CRITIQUE`, `HUMAN_FEEDBACK`, `WAIT_APPROVAL`,
`BUILD`, `RUN_GATE`, `FIX_AND_RETRY`, `RUN_JUDGE`, `RUN_FINISH`, `REQUEST_PR`,
`REQUEST_CI`, `WAIT_CI`, `REQUEST_MERGE`, `WAIT_MERGE`, `AMEND`, `ESCALATE_AND_STOP`,
`SUSPENDED`, `DONE`.
