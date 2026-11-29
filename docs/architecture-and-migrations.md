# Kov Architecture, Persistence & Migrations

## 1. Crate & Module Boundaries

`kov` is structured as a single Cargo package (`lib` + `bin`) with `#![forbid(unsafe_code)]` enforced at the crate root:

- `src/types.rs`, `src/error.rs`: Validated domain primitives (`TaskId`, `Digest`, `GitOid`, `RepoRelativePath`, `ObligationId`, `CheckId`, `ActorId`, `RepoId`), structured error taxonomy, secret redaction, and §8.5 CLI exit codes (`0, 1, 2, 3, 4, 5, 6, 7, 10`).
- `src/contract/`: Strict YAML 1.2 & JSON parser (`saphyr-parser`), `TaskContract` / `RepositoryPolicy` / `PhaseArtifactEnvelope` typed schemas (`#[serde(deny_unknown_fields)]`, `schemars::JsonSchema`), RFC 8785 canonicalization (`serde_jcs`), semantic contract diff, readiness validation, and Ed25519 approval verification (`kov-approval-v1\0`).
- `src/state/`: Pure `StateReducer::apply` & `StateReducer::next` over `TaskEvent` and `BudgetState` (no I/O, no LLM/agent calls).
- `src/store/`: Content-addressed artifact store (`.kov/artifacts/sha256/<digest>`) and WAL-mode SQLite store (`.kov/state.db`) with optimistic concurrency (`expected_revision`), idempotency deduplication (`requests`), short-transaction gate attempt reservations with fencing tokens, and `.kov/hook-cache.json` projection.
- `src/gate/`: Deny-first `ScopeGuard`, ecosystem `DependencyGuard`, `process-wrap`-contained `GateRunner` (`ProcessGroup`/`JobObject` + `KillOnDrop`), structured `ResultAdapter` (`exit_status`, `go_test_json`, `cargo_test`, `json_report`), `RedRunVerifier` (`baseline_red` and `mutation`), and failure normalization/stagnation breaker.
- `src/judge/` & `src/evidence/`: Conjunctive `JudgeValidator`, `VerificationSubject`, Ed25519-verifiable `EvidenceReceipt` (`kov-receipt-v1\0`), local/trusted `ObligationLedger`, 13-term pure `MergeGate::evaluate`, and `evidence.json`/`evidence.md` generators.
- `src/scm/`: Hardened `GitInspector` (`git diff --raw -z` / `--numstat -z`, disposable checkouts, worktrees) and `ScmPort` (`GitHubCliScmAdapter`).
- `src/hook/` & `src/install/`: Fast-path `.kov/hook-cache.json` evaluator (`pre-edit`, `on-stop`) and `include_dir!`-embedded installer/uninstaller/`doctor` for Claude Code, Codex CLI, and Pi.

## 2. SQLite Schema & Forward-Only Migrations

`src/store/migrations.rs` enables `PRAGMA foreign_keys = ON`, `PRAGMA journal_mode = WAL`, `PRAGMA synchronous = NORMAL`, and `PRAGMA busy_timeout = 5000`. It manages 14 normalized tables (`tasks`, `events`, `requests`, `contract_versions`, `approvals`, `candidates`, `obligations`, `gate_attempts`, `negative_controls`, `judge_runs`, `receipts`, `findings`, `delivery_observations`, `session_links`) and refuses schema downgrades (`SCHEMA_DOWNGRADE_REFUSED`).

## 3. Crash Recovery & Retention

- `kov gate` reserves an attempt row in `gate_attempts` (`state = 'RESERVED'`) and releases the SQLite transaction before spawning verification subprocesses.
- If the CLI process is killed mid-execution, the next `kov gate` call invokes `recover_interrupted_attempts` to transition the stale reservation to `INTERRUPTED` and record `GateAttemptCompleted { infra_error: true }` without promoting any unverified PASS.
- Approved snapshots, approvals, and content-addressed receipts under `.kov/contracts/` and `.kov/artifacts/sha256/` are immutable and never overwritten for the same revision.
