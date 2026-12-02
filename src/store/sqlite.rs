use crate::contract::approval::{ApprovalRecord, ApprovalTrustClass};
use crate::contract::compiler::ContractSnapshot;
use crate::contract::schema::{PhaseKind, RepositoryPolicy, TaskContract};
use crate::error::{KovError, KovResult};
use crate::state::event::TaskEvent;
use crate::state::machine::{StateReducer, TaskProjection, TaskState};
use crate::store::artifacts::{ArtifactStore, atomic_write_bytes};
use crate::store::migrations::migrate;
use crate::types::{CheckResult, DeliveryAction, Digest, GitOid, RepoId, TaskId, TrustLevel};
use chrono::{DateTime, Utc};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HookCache {
    pub schema_version: String,
    pub task_id: TaskId,
    pub revision: u64,
    pub state: TaskState,
    pub delivery_action: DeliveryAction,
    pub judge_required: bool,
    pub iterations_used: u64,
    pub max_iterations: u64,
    pub allowed_paths: Vec<String>,
    pub forbidden_paths: Vec<String>,
    pub policy_protected_paths: Vec<String>,
    pub read_only_task: bool,
    pub is_evidence_current: bool,
    pub is_judge_current: bool,
    pub last_blocker_reason: Option<String>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone)]
pub struct ReservedAttempt {
    pub attempt_no: u64,
    pub fencing_token: String,
    pub reserved_revision: u64,
    pub subject_digest: Digest,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StoredFinding {
    pub finding_id: String,
    pub attempt_no: u64,
    pub obligation_refs: Vec<String>,
    pub fingerprint: String,
    pub severity: String,
    pub state: String,
    pub artifact_ref: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StoredReceipt {
    pub receipt_digest: String,
    pub subject_digest: String,
    pub check_id: String,
    pub issuer_ref: String,
    pub trust_class: TrustLevel,
    pub artifact_ref: String,
    pub result: CheckResult,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StoredJudgeRun {
    pub judge_record_digest: String,
    pub subject_digest: String,
    pub rubric_digest: String,
    pub reviewer_ref: String,
    pub trust_class: TrustLevel,
    pub result: String,
}

pub struct TaskStore {
    kov_dir: PathBuf,
    conn: Connection,
    artifacts: ArtifactStore,
}

impl TaskStore {
    pub fn open(workspace: &Path) -> KovResult<Self> {
        let kov_dir = workspace.join(".kov");
        let db_path = kov_dir.join("state.db");
        if !db_path.exists() {
            return Err(KovError::contract_invalid(
                "KOV_NOT_INITIALIZED",
                format!("no .kov/state.db found under {}", workspace.display()),
            ));
        }
        let conn = Connection::open(&db_path)?;
        migrate(&conn)?;
        let artifacts = ArtifactStore::new(&kov_dir);
        Ok(Self {
            kov_dir,
            conn,
            artifacts,
        })
    }

    pub fn init_new(
        workspace: &Path,
        task_id: &TaskId,
        repo_id: &RepoId,
        base_commit: &GitOid,
        target_branch: &str,
        now: DateTime<Utc>,
    ) -> KovResult<Self> {
        let kov_dir = workspace.join(".kov");
        let db_path = kov_dir.join("state.db");
        if db_path.exists() {
            return Err(KovError::revision_conflict(
                "TASK_ALREADY_EXISTS",
                format!("workspace already has an initialized .kov/state.db at {}", db_path.display()),
            ));
        }
        fs::create_dir_all(&kov_dir)?;
        ensure_git_info_exclude(workspace);

        let artifacts = ArtifactStore::new(&kov_dir);
        artifacts.ensure_dir()?;

        let conn = Connection::open(&db_path)?;
        migrate(&conn)?;

        let store = Self {
            kov_dir: kov_dir.clone(),
            conn,
            artifacts,
        };

        let mut proj = TaskProjection::new(
            task_id.clone(),
            repo_id.clone(),
            base_commit.clone(),
            target_branch.to_string(),
        );
        let event = TaskEvent::Initialized {
            task_id: task_id.clone(),
            repo_id: repo_id.clone(),
            base_commit: base_commit.clone(),
            target_branch: target_branch.to_string(),
            created_at: now,
        };
        proj = StateReducer::apply(&proj, &event)?;
        let proj_json = serde_json::to_string(&proj)?;
        let ev_json = serde_json::to_string(&event)?;

        let tx = store.conn.unchecked_transaction()?;
        tx.execute(
            "INSERT INTO tasks (task_id, repo_id, base_commit, target_branch, revision, state, active_contract_digest, execution_started_at, projection_json)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, NULL, NULL, ?7)",
            params![
                task_id.as_str(),
                repo_id.as_str(),
                base_commit.as_str(),
                target_branch,
                proj.revision as i64,
                proj.state.as_str(),
                proj_json
            ],
        )?;
        tx.execute(
            "INSERT INTO events (task_id, seq, event_type, schema_version, payload_json, idempotency_key, created_at)
             VALUES (?1, 1, 'initialized', '1.0', ?2, 'init', ?3)",
            params![task_id.as_str(), ev_json, now.to_rfc3339()],
        )?;
        tx.commit()?;

        let default_policy = RepositoryPolicy::default_for_repo(repo_id.clone());
        store.write_hook_cache(&proj, None, &default_policy, now)?;
        Ok(store)
    }

    pub fn kov_dir(&self) -> &Path {
        &self.kov_dir
    }

    pub fn artifacts(&self) -> &ArtifactStore {
        &self.artifacts
    }

    pub fn conn(&self) -> &Connection {
        &self.conn
    }

    pub fn load_task(&self, task_id: &TaskId) -> KovResult<TaskProjection> {
        let proj_json: String = self
            .conn
            .query_row(
                "SELECT projection_json FROM tasks WHERE task_id = ?1",
                params![task_id.as_str()],
                |row| row.get(0),
            )
            .optional()?
            .ok_or_else(|| {
                KovError::contract_invalid(
                    "TASK_NOT_FOUND",
                    format!("task '{task_id}' not found in workspace"),
                )
            })?;
        Ok(serde_json::from_str(&proj_json)?)
    }

    /// Resolves the single task in this workspace when `--task` is omitted, or checks explicit ID.
    pub fn resolve_task_id(&self, explicit: Option<&str>) -> KovResult<TaskId> {
        if let Some(id) = explicit {
            let tid = TaskId::new(id)?;
            let _ = self.load_task(&tid)?;
            return Ok(tid);
        }
        let mut stmt = self.conn.prepare("SELECT task_id FROM tasks")?;
        let rows: Vec<String> = stmt
            .query_map([], |row| row.get(0))?
            .collect::<Result<Vec<_>, _>>()?;
        match rows.len() {
            0 => Err(KovError::contract_invalid(
                "NO_TASK_INITIALIZED",
                "no task exists in this workspace",
            )),
            1 => TaskId::new(&rows[0]),
            _ => Err(KovError::contract_invalid(
                "AMBIGUOUS_TASK",
                "multiple tasks exist in workspace; pass --task <ID> explicitly",
            )),
        }
    }

    /// Checks idempotency table for an existing replay or payload conflict (§8.3 / T23).
    pub fn check_idempotency(
        &self,
        task_id: &TaskId,
        key: &str,
        payload_digest: &Digest,
    ) -> KovResult<Option<String>> {
        let row: Option<(String, String, Option<String>)> = self
            .conn
            .query_row(
                "SELECT payload_digest, status, result_json FROM requests WHERE task_id = ?1 AND idempotency_key = ?2",
                params![task_id.as_str(), key],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?;
        let Some((stored_digest, status, result_json)) = row else {
            return Ok(None);
        };
        if stored_digest != payload_digest.as_str() {
            return Err(KovError::revision_conflict(
                "IDEMPOTENCY_PAYLOAD_CONFLICT",
                format!("idempotency key '{key}' already used with a different payload"),
            ));
        }
        if status == "IN_FLIGHT" {
            return Err(KovError::revision_conflict(
                "REQUEST_IN_FLIGHT",
                format!("request '{key}' is still in flight or interrupted"),
            ));
        }
        Ok(result_json)
    }

    pub fn record_idempotent_result(
        &self,
        task_id: &TaskId,
        key: &str,
        payload_digest: &Digest,
        result_json: &str,
        now: DateTime<Utc>,
    ) -> KovResult<()> {
        self.conn.execute(
            "INSERT OR REPLACE INTO requests (task_id, idempotency_key, payload_digest, status, result_json, attempt_id, created_at)
             VALUES (?1, ?2, ?3, 'COMPLETED', ?4, NULL, ?5)",
            params![
                task_id.as_str(),
                key,
                payload_digest.as_str(),
                result_json,
                now.to_rfc3339()
            ],
        )?;
        Ok(())
    }

    /// Atomically checks expected revision, applies a pure `TaskEvent`, persists event + projection,
    /// and updates `.kov/hook-cache.json`.
    #[allow(clippy::too_many_arguments)]
    pub fn apply_event(
        &mut self,
        task_id: &TaskId,
        expected_revision: Option<u64>,
        idempotency_key: Option<&str>,
        event: TaskEvent,
        contract: Option<&TaskContract>,
        policy: &RepositoryPolicy,
        now: DateTime<Utc>,
    ) -> KovResult<TaskProjection> {
        let tx = self.conn.unchecked_transaction()?;
        let proj_json: String = tx
            .query_row(
                "SELECT projection_json FROM tasks WHERE task_id = ?1",
                params![task_id.as_str()],
                |row| row.get(0),
            )
            .optional()?
            .ok_or_else(|| {
                KovError::contract_invalid("TASK_NOT_FOUND", format!("task '{task_id}' not found"))
            })?;
        let current: TaskProjection = serde_json::from_str(&proj_json)?;

        if let Some(exp) = expected_revision
            && current.revision != exp
        {
            return Err(KovError::revision_conflict(
                "REVISION_CONFLICT",
                format!(
                    "expected revision {exp}, but current revision is {}",
                    current.revision
                ),
            ));
        }

        let updated = StateReducer::apply(&current, &event)?;
        let updated_json = serde_json::to_string(&updated)?;
        let ev_json = serde_json::to_string(&event)?;
        let seq = updated.revision as i64;
        let ev_type = serde_json::to_value(&event)?
            .get("type")
            .and_then(|v| v.as_str())
            .unwrap_or("event")
            .to_string();

        tx.execute(
            "UPDATE tasks
             SET revision = ?2, state = ?3, active_contract_digest = ?4, execution_started_at = ?5, projection_json = ?6
             WHERE task_id = ?1 AND revision = ?7",
            params![
                task_id.as_str(),
                updated.revision as i64,
                updated.state.as_str(),
                updated.active_contract_digest.as_ref().map(|d| d.as_str()),
                updated.budget.execution_started_at.map(|d| d.to_rfc3339()),
                updated_json,
                current.revision as i64
            ],
        )?;
        tx.execute(
            "INSERT INTO events (task_id, seq, event_type, schema_version, payload_json, idempotency_key, created_at)
             VALUES (?1, ?2, ?3, '1.0', ?4, ?5, ?6)",
            params![
                task_id.as_str(),
                seq,
                ev_type,
                ev_json,
                idempotency_key,
                now.to_rfc3339()
            ],
        )?;
        tx.commit()?;

        self.write_hook_cache(&updated, contract, policy, now)?;
        Ok(updated)
    }

    /// Recovers any stale `RESERVED` gate attempt left behind by a crashed process (§19.3 / T24).
    pub fn recover_interrupted_attempts(
        &mut self,
        task_id: &TaskId,
        policy: &RepositoryPolicy,
        now: DateTime<Utc>,
    ) -> KovResult<bool> {
        let interrupted: Option<i64> = self
            .conn
            .query_row(
                "SELECT attempt_no FROM gate_attempts WHERE task_id = ?1 AND state = 'RESERVED' ORDER BY attempt_no DESC LIMIT 1",
                params![task_id.as_str()],
                |r| r.get(0),
            )
            .optional()?;
        let Some(attempt_no) = interrupted else {
            return Ok(false);
        };
        let proj = self.load_task(task_id)?;
        if proj.state == TaskState::Verifying
            && let Some(subj) = proj.current_subject_digest.clone()
        {
            self.conn.execute(
                "UPDATE gate_attempts SET state = 'INTERRUPTED', ended_at = ?3, result = 'INTERRUPTED', failure_signature = 'INTERRUPTED_GATE_ATTEMPT' WHERE task_id = ?1 AND attempt_no = ?2",
                params![task_id.as_str(), attempt_no, now.to_rfc3339()],
            )?;
            let ev = TaskEvent::GateAttemptCompleted {
                attempt_no: attempt_no as u64,
                subject_digest: subj,
                passed: false,
                blocked: false,
                infra_error: true,
                amendment_required: false,
                failed_obligations: Vec::new(),
                failure_signature: "INTERRUPTED_GATE_ATTEMPT".to_string(),
                at: now,
            };
            let _ = self.apply_event(task_id, Some(proj.revision), None, ev, None, policy, now)?;
            return Ok(true);
        }
        Ok(false)
    }

    /// Reserves a gate attempt in a short transaction and releases SQLite lock before subprocess execution.
    #[allow(clippy::too_many_arguments)]
    pub fn reserve_gate_attempt(
        &mut self,
        task_id: &TaskId,
        expected_revision: Option<u64>,
        subject_digest: &Digest,
        candidate_commit: &GitOid,
        contract: &TaskContract,
        policy: &RepositoryPolicy,
        now: DateTime<Utc>,
    ) -> KovResult<(TaskProjection, ReservedAttempt)> {
        let current = self.load_task(task_id)?;
        let attempt_no = current.last_attempt_no + 1;
        let fencing_token = Uuid::new_v4().to_string();
        let ev = TaskEvent::GateAttemptReserved {
            attempt_no,
            subject_digest: subject_digest.clone(),
            candidate_commit: candidate_commit.clone(),
            at: now,
        };
        let updated = self.apply_event(
            task_id,
            expected_revision,
            None,
            ev,
            Some(contract),
            policy,
            now,
        )?;
        self.conn.execute(
            "INSERT INTO gate_attempts (task_id, attempt_no, fencing_token, subject_digest, reserved_revision, state, started_at)
             VALUES (?1, ?2, ?3, ?4, ?5, 'RESERVED', ?6)",
            params![
                task_id.as_str(),
                attempt_no as i64,
                fencing_token,
                subject_digest.as_str(),
                updated.revision as i64,
                now.to_rfc3339()
            ],
        )?;
        Ok((
            updated.clone(),
            ReservedAttempt {
                attempt_no,
                fencing_token,
                reserved_revision: updated.revision,
                subject_digest: subject_digest.clone(),
            },
        ))
    }

    #[allow(clippy::too_many_arguments)]
    pub fn finalize_gate_attempt(
        &mut self,
        task_id: &TaskId,
        reserved: &ReservedAttempt,
        passed: bool,
        blocked: bool,
        infra_error: bool,
        amendment_required: bool,
        failed_obligations: Vec<String>,
        failure_signature: String,
        observation_ref: Option<&Digest>,
        contract: &TaskContract,
        policy: &RepositoryPolicy,
        now: DateTime<Utc>,
    ) -> KovResult<TaskProjection> {
        let current = self.load_task(task_id)?;
        if current.revision != reserved.reserved_revision
            || current.active_reserved_attempt != Some(reserved.attempt_no)
        {
            self.conn.execute(
                "UPDATE gate_attempts SET state = 'STALE', ended_at = ?3, observation_ref = ?4 WHERE task_id = ?1 AND attempt_no = ?2",
                params![
                    task_id.as_str(),
                    reserved.attempt_no as i64,
                    now.to_rfc3339(),
                    observation_ref.map(|d| d.as_str())
                ],
            )?;
            return Err(KovError::revision_conflict(
                "STALE_GATE_RESERVATION",
                "task state changed while gate was executing; result not promoted",
            ));
        }

        let result_label = if passed {
            "PASS"
        } else if blocked {
            "BLOCKED"
        } else if infra_error {
            "INFRA_ERROR"
        } else if amendment_required {
            "AMENDMENT_REQUIRED"
        } else {
            "FAIL"
        };

        self.conn.execute(
            "UPDATE gate_attempts SET state = 'COMPLETED', ended_at = ?3, result = ?4, failure_signature = ?5, observation_ref = ?6
             WHERE task_id = ?1 AND attempt_no = ?2 AND fencing_token = ?7",
            params![
                task_id.as_str(),
                reserved.attempt_no as i64,
                now.to_rfc3339(),
                result_label,
                failure_signature,
                observation_ref.map(|d| d.as_str()),
                reserved.fencing_token
            ],
        )?;

        let ev = TaskEvent::GateAttemptCompleted {
            attempt_no: reserved.attempt_no,
            subject_digest: reserved.subject_digest.clone(),
            passed,
            blocked,
            infra_error,
            amendment_required,
            failed_obligations,
            failure_signature,
            at: now,
        };
        self.apply_event(
            task_id,
            Some(current.revision),
            None,
            ev,
            Some(contract),
            policy,
            now,
        )
    }

    pub fn save_contract_version(
        &self,
        snapshot: &ContractSnapshot,
        raw_yaml: &str,
        ready: bool,
    ) -> KovResult<()> {
        let rev = snapshot.contract.metadata.revision;
        let rev_dir = self.kov_dir.join("contracts").join(rev.to_string());
        let yaml_path = rev_dir.join("contract.yaml");
        let json_path = rev_dir.join("canonical.json");

        // Never overwrite an existing version with different bytes (§6.1).
        if json_path.exists() {
            let existing = fs::read_to_string(&json_path)?;
            if existing != snapshot.canonical_json {
                return Err(KovError::revision_conflict(
                    "CONTRACT_REVISION_IMMUTABLE",
                    format!(
                        "contract revision {rev} already exists with different content; bump revision"
                    ),
                ));
            }
        } else {
            atomic_write_bytes(&yaml_path, raw_yaml.as_bytes())?;
            atomic_write_bytes(&json_path, snapshot.canonical_json.as_bytes())?;
        }
        atomic_write_bytes(&self.kov_dir.join("contract.yaml"), raw_yaml.as_bytes())?;

        let artifact_ref = self.artifacts.put_bytes(snapshot.canonical_json.as_bytes())?;
        let manifest_digest =
            Digest::from_sha256_bytes(&serde_json::to_vec(&snapshot.contract.phase_manifest)?);

        self.conn.execute(
            "INSERT OR REPLACE INTO contract_versions (task_id, version, canonical_digest, raw_digest, artifact_ref, phase_manifest_digest, readiness_status)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                snapshot.contract.metadata.task_id.as_str(),
                rev as i64,
                snapshot.canonical_digest.as_str(),
                snapshot.raw_digest.as_str(),
                artifact_ref.as_str(),
                manifest_digest.as_str(),
                if ready { "READY" } else { "DRAFT" }
            ],
        )?;

        // Sync obligations table
        for req in &snapshot.contract.requirements {
            for ac in &req.acceptance {
                self.conn.execute(
                    "INSERT OR REPLACE INTO obligations (task_id, contract_digest, obligation_id, kind, mandatory, check_mapping_json)
                     VALUES (?1, ?2, ?3, 'ACCEPTANCE', ?4, ?5)",
                    params![
                        snapshot.contract.metadata.task_id.as_str(),
                        snapshot.canonical_digest.as_str(),
                        ac.id.as_str(),
                        if req.mandatory { 1 } else { 0 },
                        serde_json::to_string(&ac.checks)?
                    ],
                )?;
            }
        }
        for inv in &snapshot.contract.invariants {
            self.conn.execute(
                "INSERT OR REPLACE INTO obligations (task_id, contract_digest, obligation_id, kind, mandatory, check_mapping_json)
                 VALUES (?1, ?2, ?3, 'INVARIANT', ?4, ?5)",
                params![
                    snapshot.contract.metadata.task_id.as_str(),
                    snapshot.canonical_digest.as_str(),
                    inv.id.as_str(),
                    if inv.mandatory { 1 } else { 0 },
                    serde_json::to_string(&inv.checks)?
                ],
            )?;
        }
        for con in &snapshot.contract.constraints {
            self.conn.execute(
                "INSERT OR REPLACE INTO obligations (task_id, contract_digest, obligation_id, kind, mandatory, check_mapping_json)
                 VALUES (?1, ?2, ?3, 'CONSTRAINT', ?4, ?5)",
                params![
                    snapshot.contract.metadata.task_id.as_str(),
                    snapshot.canonical_digest.as_str(),
                    con.id.as_str(),
                    if con.mandatory { 1 } else { 0 },
                    serde_json::to_string(&con.checks)?
                ],
            )?;
        }

        Ok(())
    }

    pub fn load_contract_version(
        &self,
        task_id: &TaskId,
        revision: Option<u64>,
    ) -> KovResult<(TaskContract, Digest)> {
        let row: Option<(String, String)> = if let Some(ver) = revision {
            self.conn
                .query_row(
                    "SELECT artifact_ref, canonical_digest FROM contract_versions WHERE task_id = ?1 AND version = ?2",
                    params![task_id.as_str(), ver as i64],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?
        } else {
            self.conn
                .query_row(
                    "SELECT artifact_ref, canonical_digest FROM contract_versions WHERE task_id = ?1 ORDER BY version DESC LIMIT 1",
                    params![task_id.as_str()],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?
        };
        let Some((art_ref, digest_str)) = row else {
            return Err(KovError::contract_invalid(
                "CONTRACT_NOT_FOUND",
                "no contract version stored for task",
            ));
        };
        let art_digest = Digest::new(art_ref)?;
        let json = self.artifacts.read_verified_utf8(&art_digest)?;
        let contract: TaskContract = serde_json::from_str(&json)?;
        let expected_digest = Digest::new(digest_str)?;
        let actual_digest = crate::contract::canonical::canonical_digest(&contract)?;
        if actual_digest != expected_digest {
            return Err(KovError::contract_invalid(
                "CONTRACT_INTEGRITY_FAILED",
                "stored contract canonical digest mismatch",
            ));
        }
        Ok((contract, actual_digest))
    }

    pub fn save_phase_artifact(
        &self,
        revision: u64,
        phase: PhaseKind,
        raw_bytes: &[u8],
    ) -> KovResult<Digest> {
        let digest = self.artifacts.put_bytes(raw_bytes)?;
        let phase_dir = self.kov_dir.join("phases").join(revision.to_string());
        let file_name = match phase {
            PhaseKind::Intake => "intake.json",
            PhaseKind::Analyze => "analysis.json",
            PhaseKind::Research => "research.json",
            PhaseKind::Plan => "plan.json",
            PhaseKind::Critique => "critique.json",
            PhaseKind::Feedback => "feedback.jsonl",
            PhaseKind::Build => "build.json",
            PhaseKind::Repair => "repair.json",
        };
        let dest = phase_dir.join(file_name);
        if phase == PhaseKind::Feedback {
            fs::create_dir_all(&phase_dir)?;
            let mut line = String::from_utf8_lossy(raw_bytes)
                .replace('\n', " ")
                .trim()
                .to_string();
            line.push('\n');
            use std::io::Write;
            let mut f = fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(&dest)?;
            f.write_all(line.as_bytes())?;
        } else {
            atomic_write_bytes(&dest, raw_bytes)?;
        }
        Ok(digest)
    }

    pub fn save_approval(
        &self,
        approval: &ApprovalRecord,
        trust_class: ApprovalTrustClass,
    ) -> KovResult<()> {
        let json = serde_json::to_vec_pretty(approval)?;
        let art_ref = self.artifacts.put_bytes(&json)?;
        atomic_write_bytes(&self.kov_dir.join("approval.json"), &json)?;
        let tc = match trust_class {
            ApprovalTrustClass::LocalConfirmed => "LocalConfirmed",
            ApprovalTrustClass::TrustedAuthenticated => "TrustedAuthenticated",
        };
        self.conn.execute(
            "INSERT OR REPLACE INTO approvals (approval_id, task_id, contract_digest, trust_class, issuer_ref, approval_artifact_ref, cache_status)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'VALID')",
            params![
                approval.approval_id,
                approval.task_id.as_str(),
                approval.contract_digest.as_str(),
                tc,
                approval.authority_id,
                art_ref.as_str()
            ],
        )?;
        Ok(())
    }

    pub fn load_latest_approval(&self, task_id: &TaskId) -> KovResult<Option<ApprovalRecord>> {
        let art_ref: Option<String> = self
            .conn
            .query_row(
                "SELECT approval_artifact_ref FROM approvals WHERE task_id = ?1 ORDER BY rowid DESC LIMIT 1",
                params![task_id.as_str()],
                |r| r.get(0),
            )
            .optional()?;
        let Some(ref_str) = art_ref else {
            return Ok(None);
        };
        let digest = Digest::new(ref_str)?;
        let raw = self.artifacts.read_verified_utf8(&digest)?;
        Ok(Some(serde_json::from_str(&raw)?))
    }

    pub fn record_candidate(
        &self,
        task_id: &TaskId,
        commit_id: &GitOid,
        tree_id: &GitOid,
        base_commit: &GitOid,
        now: DateTime<Utc>,
    ) -> KovResult<()> {
        self.conn.execute(
            "INSERT OR IGNORE INTO candidates (task_id, commit_id, tree_id, base_commit, observed_at)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                task_id.as_str(),
                commit_id.as_str(),
                tree_id.as_str(),
                base_commit.as_str(),
                now.to_rfc3339()
            ],
        )?;
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub fn save_receipt(
        &self,
        task_id: &TaskId,
        receipt_digest: &Digest,
        subject_digest: &Digest,
        check_id: &str,
        issuer_ref: &str,
        trust_class: TrustLevel,
        artifact_ref: &Digest,
        result: CheckResult,
    ) -> KovResult<()> {
        let tc = match trust_class {
            TrustLevel::LocalObserved => "LocalObserved",
            TrustLevel::TrustedAttested => "TrustedAttested",
        };
        let res = match result {
            CheckResult::Pass => "PASS",
            CheckResult::Fail => "FAIL",
            CheckResult::Inconclusive => "INCONCLUSIVE",
            CheckResult::Blocked => "BLOCKED",
            CheckResult::NotRun => "NOT_RUN",
        };
        self.conn.execute(
            "INSERT OR REPLACE INTO receipts (receipt_digest, task_id, subject_digest, check_id, issuer_ref, trust_class, artifact_ref, result)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                receipt_digest.as_str(),
                task_id.as_str(),
                subject_digest.as_str(),
                check_id,
                issuer_ref,
                tc,
                artifact_ref.as_str(),
                res
            ],
        )?;
        Ok(())
    }

    pub fn list_receipts(&self, task_id: &TaskId) -> KovResult<Vec<StoredReceipt>> {
        let mut stmt = self.conn.prepare(
            "SELECT receipt_digest, subject_digest, check_id, issuer_ref, trust_class, artifact_ref, result
             FROM receipts WHERE task_id = ?1 ORDER BY rowid ASC",
        )?;
        let rows = stmt.query_map(params![task_id.as_str()], |r| {
            let tc_str: String = r.get(4)?;
            let res_str: String = r.get(6)?;
            Ok(StoredReceipt {
                receipt_digest: r.get(0)?,
                subject_digest: r.get(1)?,
                check_id: r.get(2)?,
                issuer_ref: r.get(3)?,
                trust_class: if tc_str == "TrustedAttested" {
                    TrustLevel::TrustedAttested
                } else {
                    TrustLevel::LocalObserved
                },
                artifact_ref: r.get(5)?,
                result: match res_str.as_str() {
                    "PASS" => CheckResult::Pass,
                    "FAIL" => CheckResult::Fail,
                    "INCONCLUSIVE" => CheckResult::Inconclusive,
                    "BLOCKED" => CheckResult::Blocked,
                    _ => CheckResult::NotRun,
                },
            })
        })?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    pub fn save_finding(&self, task_id: &TaskId, finding: &StoredFinding) -> KovResult<()> {
        self.conn.execute(
            "INSERT OR REPLACE INTO findings (task_id, finding_id, attempt_no, obligation_refs, fingerprint, severity, state, artifact_ref)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                task_id.as_str(),
                finding.finding_id,
                finding.attempt_no as i64,
                serde_json::to_string(&finding.obligation_refs)?,
                finding.fingerprint,
                finding.severity,
                finding.state,
                finding.artifact_ref
            ],
        )?;
        Ok(())
    }

    pub fn resolve_all_open_findings(&self, task_id: &TaskId) -> KovResult<()> {
        self.conn.execute(
            "UPDATE findings SET state = 'RESOLVED' WHERE task_id = ?1 AND state = 'OPEN'",
            params![task_id.as_str()],
        )?;
        Ok(())
    }

    pub fn list_findings(&self, task_id: &TaskId) -> KovResult<Vec<StoredFinding>> {
        let mut stmt = self.conn.prepare(
            "SELECT finding_id, attempt_no, obligation_refs, fingerprint, severity, state, artifact_ref
             FROM findings WHERE task_id = ?1 ORDER BY attempt_no DESC, finding_id ASC",
        )?;
        let rows = stmt.query_map(params![task_id.as_str()], |r| {
            let refs_json: String = r.get(2)?;
            let obligation_refs: Vec<String> = serde_json::from_str(&refs_json).unwrap_or_default();
            Ok(StoredFinding {
                finding_id: r.get(0)?,
                attempt_no: r.get::<_, i64>(1)? as u64,
                obligation_refs,
                fingerprint: r.get(3)?,
                severity: r.get(4)?,
                state: r.get(5)?,
                artifact_ref: r.get(6)?,
            })
        })?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn save_judge_run(
        &self,
        task_id: &TaskId,
        judge_digest: &Digest,
        subject_digest: &Digest,
        rubric_digest: &Digest,
        reviewer_ref: &str,
        trust_class: TrustLevel,
        result: &str,
    ) -> KovResult<()> {
        let tc = match trust_class {
            TrustLevel::LocalObserved => "LocalObserved",
            TrustLevel::TrustedAttested => "TrustedAttested",
        };
        self.conn.execute(
            "INSERT OR REPLACE INTO judge_runs (judge_record_digest, task_id, subject_digest, rubric_digest, reviewer_ref, trust_class, result)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                judge_digest.as_str(),
                task_id.as_str(),
                subject_digest.as_str(),
                rubric_digest.as_str(),
                reviewer_ref,
                tc,
                result
            ],
        )?;
        Ok(())
    }

    pub fn list_judge_runs(&self, task_id: &TaskId) -> KovResult<Vec<StoredJudgeRun>> {
        let mut stmt = self.conn.prepare(
            "SELECT judge_record_digest, subject_digest, rubric_digest, reviewer_ref, trust_class, result
             FROM judge_runs WHERE task_id = ?1 ORDER BY rowid DESC",
        )?;
        let rows = stmt.query_map(params![task_id.as_str()], |r| {
            let tc_str: String = r.get(4)?;
            Ok(StoredJudgeRun {
                judge_record_digest: r.get(0)?,
                subject_digest: r.get(1)?,
                rubric_digest: r.get(2)?,
                reviewer_ref: r.get(3)?,
                trust_class: if tc_str == "TrustedAttested" {
                    TrustLevel::TrustedAttested
                } else {
                    TrustLevel::LocalObserved
                },
                result: r.get(5)?,
            })
        })?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn save_negative_control(
        &self,
        binding_digest: &Digest,
        task_id: &TaskId,
        base_commit: &GitOid,
        gate_id: &str,
        suite_env_runner_digest: &Digest,
        result: &str,
        receipt_ref: &Digest,
    ) -> KovResult<()> {
        self.conn.execute(
            "INSERT OR REPLACE INTO negative_controls (binding_digest, task_id, base_commit, gate_id, suite_env_runner_digest, result, receipt_ref)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                binding_digest.as_str(),
                task_id.as_str(),
                base_commit.as_str(),
                gate_id,
                suite_env_runner_digest.as_str(),
                result,
                receipt_ref.as_str()
            ],
        )?;
        Ok(())
    }

    pub fn find_cached_negative_control(
        &self,
        binding_digest: &Digest,
    ) -> KovResult<Option<Digest>> {
        let row: Option<String> = self
            .conn
            .query_row(
                "SELECT receipt_ref FROM negative_controls WHERE binding_digest = ?1 AND result = 'PASS'",
                params![binding_digest.as_str()],
                |r| r.get(0),
            )
            .optional()?;
        row.map(Digest::new).transpose()
    }

    #[allow(clippy::too_many_arguments)]
    pub fn save_delivery_observation(
        &self,
        task_id: &TaskId,
        observation_id: &str,
        scm_identity: &str,
        pr_id: Option<&str>,
        head_sha: Option<&str>,
        group_sha: Option<&str>,
        merge_sha: Option<&str>,
        target_branch: &str,
        status: &str,
        receipt_ref: Option<&Digest>,
    ) -> KovResult<()> {
        self.conn.execute(
            "INSERT OR REPLACE INTO delivery_observations (task_id, observation_id, scm_identity, pr_id, head_sha, group_sha, merge_sha, target_branch, status, receipt_ref)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![
                task_id.as_str(),
                observation_id,
                scm_identity,
                pr_id,
                head_sha,
                group_sha,
                merge_sha,
                target_branch,
                status,
                receipt_ref.map(|d| d.as_str())
            ],
        )?;
        Ok(())
    }

    pub fn link_session(
        &self,
        host: &str,
        session_ref: &str,
        task_id: &TaskId,
        workspace_id: &str,
        now: DateTime<Utc>,
    ) -> KovResult<()> {
        self.conn.execute(
            "INSERT OR REPLACE INTO session_links (host, session_ref, task_id, workspace_id, attached_at)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![host, session_ref, task_id.as_str(), workspace_id, now.to_rfc3339()],
        )?;
        Ok(())
    }

    pub fn write_hook_cache(
        &self,
        proj: &TaskProjection,
        contract: Option<&TaskContract>,
        policy: &RepositoryPolicy,
        now: DateTime<Utc>,
    ) -> KovResult<()> {
        let (allowed, forbidden, read_only) = if let Some(c) = contract {
            (
                c.scope.allowed_paths.clone(),
                c.scope.forbidden_paths.clone(),
                c.scope.read_only_task,
            )
        } else if let Ok((c, _)) = self.load_contract_version(&proj.task_id, proj.contract_revision)
        {
            (
                c.scope.allowed_paths,
                c.scope.forbidden_paths,
                c.scope.read_only_task,
            )
        } else {
            (Vec::new(), Vec::new(), false)
        };

        let cache = HookCache {
            schema_version: "1.0".to_string(),
            task_id: proj.task_id.clone(),
            revision: proj.revision,
            state: proj.state,
            delivery_action: proj.delivery_action,
            judge_required: proj.judge_required,
            iterations_used: proj.budget.iterations_used,
            max_iterations: proj.budget.max_iterations,
            allowed_paths: allowed,
            forbidden_paths: forbidden,
            policy_protected_paths: policy.protected_paths.clone(),
            read_only_task: read_only,
            is_evidence_current: proj.is_evidence_current(),
            is_judge_current: proj.is_judge_current(),
            last_blocker_reason: proj.last_blocker_reason.clone(),
            updated_at: now,
        };
        let bytes = serde_json::to_vec(&cache)?;
        atomic_write_bytes(&self.kov_dir.join("hook-cache.json"), &bytes)?;
        Ok(())
    }
}

/// Excludes `.kov/` locally via `.git/info/exclude` without touching tracked `.gitignore` (§19.1).
pub fn ensure_git_info_exclude(workspace: &Path) {
    let git_dir = workspace.join(".git");
    if git_dir.is_dir() {
        let exclude = git_dir.join("info").join("exclude");
        let existing = fs::read_to_string(&exclude).unwrap_or_default();
        if !existing.lines().any(|l| l.trim() == ".kov/" || l.trim() == ".kov") {
            let _ = fs::create_dir_all(exclude.parent().unwrap_or(&git_dir));
            let mut updated = existing;
            if !updated.is_empty() && !updated.ends_with('\n') {
                updated.push('\n');
            }
            updated.push_str(".kov/\n");
            let _ = fs::write(&exclude, updated);
        }
    }
}
