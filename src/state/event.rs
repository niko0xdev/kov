use crate::contract::approval::ApprovalTrustClass;
use crate::contract::schema::PhaseKind;
use crate::types::{DeliveryAction, Digest, GitOid, RepoId, TaskId};
use chrono::{DateTime, Utc};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum TaskEvent {
    Initialized {
        task_id: TaskId,
        repo_id: RepoId,
        base_commit: GitOid,
        target_branch: String,
        created_at: DateTime<Utc>,
    },
    PhaseBegun {
        phase: PhaseKind,
        at: DateTime<Utc>,
    },
    PhaseSubmitted {
        phase: PhaseKind,
        artifact_digest: Digest,
        unresolved_blocking_questions: Vec<String>,
        undismissed_blocking_critiques: Vec<String>,
        at: DateTime<Utc>,
    },
    FeedbackAdded {
        decision_id: String,
        artifact_digest: Digest,
        invalidates_phase: Option<PhaseKind>,
        unresolved: bool,
        at: DateTime<Utc>,
    },
    ContractDrafted {
        contract_revision: u64,
        canonical_digest: Digest,
        raw_digest: Digest,
        policy_digest: Digest,
        delivery_action: DeliveryAction,
        judge_required: bool,
        max_iterations: u64,
        max_wall_time_minutes: u64,
        stagnation_threshold: u64,
        max_infrastructure_retries: u64,
        at: DateTime<Utc>,
    },
    ContractChecked {
        contract_revision: u64,
        canonical_digest: Digest,
        ready: bool,
        at: DateTime<Utc>,
    },
    ApprovalVerified {
        approval_id: String,
        contract_revision: u64,
        contract_digest: Digest,
        trust_class: ApprovalTrustClass,
        at: DateTime<Utc>,
    },
    CandidateCheckpointed {
        commit_id: GitOid,
        tree_id: GitOid,
        at: DateTime<Utc>,
    },
    GateAttemptReserved {
        attempt_no: u64,
        subject_digest: Digest,
        candidate_commit: GitOid,
        at: DateTime<Utc>,
    },
    GateAttemptCompleted {
        attempt_no: u64,
        subject_digest: Digest,
        passed: bool,
        blocked: bool,
        infra_error: bool,
        #[serde(default)]
        amendment_required: bool,
        failed_obligations: Vec<String>,
        failure_signature: String,
        at: DateTime<Utc>,
    },
    JudgeRecorded {
        subject_digest: Digest,
        passed: bool,
        at: DateTime<Utc>,
    },
    FinishEvaluated {
        subject_digest: Digest,
        delivery_action: DeliveryAction,
        trusted_ci_required: bool,
        at: DateTime<Utc>,
    },
    DeliveryObserved {
        pr_id: Option<String>,
        ready_pr: bool,
        merge_queued: bool,
        trusted_checks_passed: bool,
        merged: bool,
        failed: bool,
        failure_signature: Option<String>,
        at: DateTime<Utc>,
    },
    AmendmentProposed {
        proposed_revision: u64,
        reason: String,
        #[serde(default)]
        canonical_digest: Option<Digest>,
        #[serde(default)]
        policy_digest: Option<Digest>,
        #[serde(default)]
        delivery_action: Option<DeliveryAction>,
        #[serde(default)]
        judge_required: Option<bool>,
        #[serde(default)]
        max_iterations: Option<u64>,
        #[serde(default)]
        max_wall_time_minutes: Option<u64>,
        #[serde(default)]
        stagnation_threshold: Option<u64>,
        #[serde(default)]
        max_infrastructure_retries: Option<u64>,
        at: DateTime<Utc>,
    },
    Suspended {
        reason: String,
        at: DateTime<Utc>,
    },
    Cancelled {
        reason: String,
        at: DateTime<Utc>,
    },
    Resumed {
        reason: String,
        granted_extra_iterations: u64,
        granted_extra_minutes: u64,
        at: DateTime<Utc>,
    },
    Blocked {
        reason: String,
        at: DateTime<Utc>,
    },
    CircuitBreakerTripped {
        reason: String,
        at: DateTime<Utc>,
    },
}
