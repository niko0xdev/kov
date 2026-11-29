# Kov persistence and migrations

See the [architecture diagrams](architecture/README.md) for component boundaries, the local task lifecycle, and the verification flow.

## Workspace storage

Kov initialises one task database per workspace. The CLI stores mutable task state and references in SQLite, and keeps larger artefacts on disk. The [task store](../src/store/sqlite.rs) also projects the task state into a small cache for host hooks.

| Path | Contents |
| --- | --- |
| `.kov/state.db` | Task projection, event history, request deduplication, candidates, gate attempts, and evidence metadata |
| `.kov/contracts/<revision>/` | Raw YAML and canonical JSON snapshots by contract revision |
| `.kov/artifacts/sha256/<digest>` | Content-addressed phase artefacts, approvals, and receipts |
| `.kov/hook-cache.json` | Derived task and scope data for the fast hook path |
| `.kov/evidence.json` and `.kov/evidence.md` | Reports written by `kov finish` or `kov report` by default |

Kov rejects attempts to replace a saved contract revision with different canonical content. Artefact reads can verify bytes against their SHA-256 digest. Treat the hook cache and evidence reports as derived outputs.

## SQLite schema

The [migration implementation](../src/store/migrations.rs) owns schema version 1. It enables foreign keys, WAL mode, `synchronous = NORMAL`, and a five-second busy timeout. Migrations are forward-only and a database newer than the binary is rejected with `SCHEMA_DOWNGRADE_REFUSED`.

| Tables | Purpose |
| --- | --- |
| `schema_meta` | Current schema version |
| `tasks`, `events`, `requests`, `session_links` | Current projection, event history, idempotency records, and session attachment |
| `contract_versions`, `approvals`, `candidates`, `obligations` | Revisioned planning and candidate metadata |
| `gate_attempts`, `negative_controls`, `judge_runs`, `receipts`, `findings` | Verification history and evidence references |
| `delivery_observations` | Observed pull request, queue, and merge details |

## Gate attempt recovery

`kov gate` reserves an attempt before launching verification and holds no SQLite transaction open across subprocess execution. Finalisation checks the task revision and the active attempt. An outdated reservation is marked `STALE` and its result cannot advance the task.

When a later `kov gate` sees a task in `VERIFYING` with a remaining `RESERVED` attempt, recovery records `INTERRUPTED` and adds a failed completion event classified as an infrastructure error. Run gates serially per task and use `kov next` after an interruption to check the permitted recovery action.
