use crate::error::{KovError, KovResult};
use rusqlite::Connection;

pub const CURRENT_SCHEMA_VERSION: i64 = 1;

/// Configures SQLite durability settings and runs atomic forward-only migrations (§19.2).
pub fn migrate(conn: &Connection) -> KovResult<()> {
    conn.execute_batch(
        "
        PRAGMA foreign_keys = ON;
        PRAGMA journal_mode = WAL;
        PRAGMA synchronous = NORMAL;
        PRAGMA busy_timeout = 5000;
        ",
    )?;

    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS schema_meta (
            id INTEGER PRIMARY KEY CHECK (id = 1),
            schema_version INTEGER NOT NULL
        );",
    )?;

    let existing_version: Option<i64> = conn
        .query_row(
            "SELECT schema_version FROM schema_meta WHERE id = 1",
            [],
            |row| row.get(0),
        )
        .ok();

    if let Some(ver) = existing_version {
        if ver > CURRENT_SCHEMA_VERSION {
            return Err(KovError::system(
                "SCHEMA_DOWNGRADE_REFUSED",
                format!(
                    "database schema version {ver} is newer than supported {CURRENT_SCHEMA_VERSION}"
                ),
            ));
        }
        if ver == CURRENT_SCHEMA_VERSION {
            return Ok(());
        }
    }

    let tx = conn.unchecked_transaction()?;
    tx.execute_batch(
        "
        CREATE TABLE IF NOT EXISTS tasks (
            task_id TEXT PRIMARY KEY,
            repo_id TEXT NOT NULL,
            base_commit TEXT NOT NULL,
            target_branch TEXT NOT NULL,
            revision INTEGER NOT NULL CHECK (revision >= 0),
            state TEXT NOT NULL,
            active_contract_digest TEXT,
            execution_started_at TEXT,
            projection_json TEXT NOT NULL
        );

        CREATE TABLE IF NOT EXISTS events (
            task_id TEXT NOT NULL REFERENCES tasks(task_id) ON DELETE RESTRICT,
            seq INTEGER NOT NULL CHECK (seq >= 1),
            event_type TEXT NOT NULL,
            schema_version TEXT NOT NULL,
            payload_json TEXT NOT NULL,
            idempotency_key TEXT,
            created_at TEXT NOT NULL,
            PRIMARY KEY (task_id, seq),
            UNIQUE (task_id, idempotency_key)
        );

        CREATE TABLE IF NOT EXISTS requests (
            task_id TEXT NOT NULL REFERENCES tasks(task_id) ON DELETE RESTRICT,
            idempotency_key TEXT NOT NULL,
            payload_digest TEXT NOT NULL,
            status TEXT NOT NULL CHECK (status IN ('IN_FLIGHT', 'COMPLETED', 'FAILED')),
            result_json TEXT,
            attempt_id INTEGER,
            created_at TEXT NOT NULL,
            PRIMARY KEY (task_id, idempotency_key)
        );

        CREATE TABLE IF NOT EXISTS contract_versions (
            task_id TEXT NOT NULL REFERENCES tasks(task_id) ON DELETE RESTRICT,
            version INTEGER NOT NULL CHECK (version >= 1),
            canonical_digest TEXT NOT NULL,
            raw_digest TEXT NOT NULL,
            artifact_ref TEXT NOT NULL,
            phase_manifest_digest TEXT NOT NULL,
            readiness_status TEXT NOT NULL CHECK (readiness_status IN ('DRAFT', 'READY', 'INVALID')),
            PRIMARY KEY (task_id, version)
        );

        CREATE TABLE IF NOT EXISTS approvals (
            approval_id TEXT PRIMARY KEY,
            task_id TEXT NOT NULL REFERENCES tasks(task_id) ON DELETE RESTRICT,
            contract_digest TEXT NOT NULL,
            trust_class TEXT NOT NULL CHECK (trust_class IN ('LocalConfirmed', 'TrustedAuthenticated')),
            issuer_ref TEXT NOT NULL,
            approval_artifact_ref TEXT NOT NULL,
            cache_status TEXT NOT NULL CHECK (cache_status IN ('VALID', 'EXPIRED', 'REVOKED'))
        );

        CREATE TABLE IF NOT EXISTS candidates (
            task_id TEXT NOT NULL REFERENCES tasks(task_id) ON DELETE RESTRICT,
            commit_id TEXT NOT NULL,
            tree_id TEXT NOT NULL,
            base_commit TEXT NOT NULL,
            observed_at TEXT NOT NULL,
            PRIMARY KEY (task_id, commit_id)
        );

        CREATE TABLE IF NOT EXISTS obligations (
            task_id TEXT NOT NULL REFERENCES tasks(task_id) ON DELETE RESTRICT,
            contract_digest TEXT NOT NULL,
            obligation_id TEXT NOT NULL,
            kind TEXT NOT NULL CHECK (kind IN ('REQUIREMENT', 'ACCEPTANCE', 'INVARIANT', 'CONSTRAINT')),
            mandatory INTEGER NOT NULL CHECK (mandatory IN (0, 1)),
            check_mapping_json TEXT NOT NULL,
            PRIMARY KEY (task_id, contract_digest, obligation_id)
        );

        CREATE TABLE IF NOT EXISTS gate_attempts (
            task_id TEXT NOT NULL REFERENCES tasks(task_id) ON DELETE RESTRICT,
            attempt_no INTEGER NOT NULL CHECK (attempt_no >= 1),
            fencing_token TEXT NOT NULL,
            subject_digest TEXT NOT NULL,
            reserved_revision INTEGER NOT NULL CHECK (reserved_revision >= 0),
            state TEXT NOT NULL CHECK (state IN ('RESERVED', 'COMPLETED', 'INTERRUPTED', 'STALE')),
            started_at TEXT NOT NULL,
            ended_at TEXT,
            result TEXT,
            failure_signature TEXT,
            observation_ref TEXT,
            PRIMARY KEY (task_id, attempt_no)
        );

        CREATE TABLE IF NOT EXISTS negative_controls (
            binding_digest TEXT PRIMARY KEY,
            task_id TEXT NOT NULL REFERENCES tasks(task_id) ON DELETE RESTRICT,
            base_commit TEXT NOT NULL,
            gate_id TEXT NOT NULL,
            suite_env_runner_digest TEXT NOT NULL,
            result TEXT NOT NULL CHECK (result IN ('PASS', 'FAIL', 'INVALID')),
            receipt_ref TEXT NOT NULL
        );

        CREATE TABLE IF NOT EXISTS judge_runs (
            judge_record_digest TEXT PRIMARY KEY,
            task_id TEXT NOT NULL REFERENCES tasks(task_id) ON DELETE RESTRICT,
            subject_digest TEXT NOT NULL,
            rubric_digest TEXT NOT NULL,
            reviewer_ref TEXT NOT NULL,
            trust_class TEXT NOT NULL CHECK (trust_class IN ('LocalObserved', 'TrustedAttested')),
            result TEXT NOT NULL CHECK (result IN ('PASS', 'FAIL', 'INCONCLUSIVE'))
        );

        CREATE TABLE IF NOT EXISTS receipts (
            receipt_digest TEXT PRIMARY KEY,
            task_id TEXT NOT NULL REFERENCES tasks(task_id) ON DELETE RESTRICT,
            subject_digest TEXT NOT NULL,
            check_id TEXT NOT NULL,
            issuer_ref TEXT NOT NULL,
            trust_class TEXT NOT NULL CHECK (trust_class IN ('LocalObserved', 'TrustedAttested')),
            artifact_ref TEXT NOT NULL,
            result TEXT NOT NULL CHECK (result IN ('PASS', 'FAIL', 'INCONCLUSIVE', 'BLOCKED', 'NOT_RUN'))
        );

        CREATE TABLE IF NOT EXISTS findings (
            task_id TEXT NOT NULL REFERENCES tasks(task_id) ON DELETE RESTRICT,
            finding_id TEXT NOT NULL,
            attempt_no INTEGER NOT NULL,
            obligation_refs TEXT NOT NULL,
            fingerprint TEXT NOT NULL,
            severity TEXT NOT NULL,
            state TEXT NOT NULL CHECK (state IN ('OPEN', 'RESOLVED')),
            artifact_ref TEXT,
            PRIMARY KEY (task_id, finding_id)
        );

        CREATE TABLE IF NOT EXISTS delivery_observations (
            task_id TEXT NOT NULL REFERENCES tasks(task_id) ON DELETE RESTRICT,
            observation_id TEXT NOT NULL,
            scm_identity TEXT NOT NULL,
            pr_id TEXT,
            head_sha TEXT,
            group_sha TEXT,
            merge_sha TEXT,
            target_branch TEXT NOT NULL,
            status TEXT NOT NULL,
            receipt_ref TEXT,
            PRIMARY KEY (task_id, observation_id)
        );

        CREATE TABLE IF NOT EXISTS session_links (
            host TEXT NOT NULL,
            session_ref TEXT NOT NULL,
            task_id TEXT NOT NULL REFERENCES tasks(task_id) ON DELETE RESTRICT,
            workspace_id TEXT NOT NULL,
            attached_at TEXT NOT NULL,
            PRIMARY KEY (host, session_ref, task_id)
        );

        INSERT OR REPLACE INTO schema_meta (id, schema_version) VALUES (1, 1);
        ",
    )?;
    tx.commit()?;
    Ok(())
}
