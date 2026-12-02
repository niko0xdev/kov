use crate::contract::approval::ApprovalTrustClass;
use crate::contract::schema::PhaseKind;
use crate::error::{KovError, KovResult};
use crate::state::budget::BudgetState;
use crate::state::event::TaskEvent;
use crate::types::{DeliveryAction, Digest, GitOid, RepoId, TaskId};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Complete task lifecycle states (§7.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum TaskState {
    Draft,
    Analyzing,
    Researching,
    Planning,
    Critiquing,
    HumanReview,
    DraftValid,
    Signed,
    Building,
    Verifying,
    GateFailed,
    GatePassed,
    Judged,
    LocalReady,
    LocalDone,
    CiRequired,
    PrReady,
    MergeQueued,
    Merged,
    CircuitBreaker,
    Blocked,
    Suspended,
    AmendmentRequired,
    Cancelled,
}

impl TaskState {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Draft => "DRAFT",
            Self::Analyzing => "ANALYZING",
            Self::Researching => "RESEARCHING",
            Self::Planning => "PLANNING",
            Self::Critiquing => "CRITIQUING",
            Self::HumanReview => "HUMAN_REVIEW",
            Self::DraftValid => "DRAFT_VALID",
            Self::Signed => "SIGNED",
            Self::Building => "BUILDING",
            Self::Verifying => "VERIFYING",
            Self::GateFailed => "GATE_FAILED",
            Self::GatePassed => "GATE_PASSED",
            Self::Judged => "JUDGED",
            Self::LocalReady => "LOCAL_READY",
            Self::LocalDone => "LOCAL_DONE",
            Self::CiRequired => "CI_REQUIRED",
            Self::PrReady => "PR_READY",
            Self::MergeQueued => "MERGE_QUEUED",
            Self::Merged => "MERGED",
            Self::CircuitBreaker => "CIRCUIT_BREAKER",
            Self::Blocked => "BLOCKED",
            Self::Suspended => "SUSPENDED",
            Self::AmendmentRequired => "AMENDMENT_REQUIRED",
            Self::Cancelled => "CANCELLED",
        }
    }

    pub fn is_terminal(&self) -> bool {
        matches!(self, Self::Merged | Self::Cancelled | Self::LocalDone)
    }

    pub fn is_pre_signing(&self) -> bool {
        matches!(
            self,
            Self::Draft
                | Self::Analyzing
                | Self::Researching
                | Self::Planning
                | Self::Critiquing
                | Self::HumanReview
                | Self::DraftValid
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct TaskProjection {
    pub task_id: TaskId,
    pub repo_id: RepoId,
    pub base_commit: GitOid,
    pub target_branch: String,
    pub revision: u64,
    pub state: TaskState,
    pub pre_pause_state: Option<TaskState>,
    pub active_phase_begun: Option<PhaseKind>,
    pub intake_done: bool,
    pub analysis_done: bool,
    pub research_done: bool,
    pub plan_done: bool,
    pub critique_done: bool,
    pub feedback_done: bool,
    pub unresolved_blocking_questions: Vec<String>,
    pub undismissed_blocking_critiques: Vec<String>,
    pub contract_revision: Option<u64>,
    pub active_contract_digest: Option<Digest>,
    pub active_policy_digest: Option<Digest>,
    pub approval_id: Option<String>,
    pub approval_trust_class: Option<ApprovalTrustClass>,
    pub delivery_action: DeliveryAction,
    pub judge_required: bool,
    pub candidate_commit: Option<GitOid>,
    pub candidate_tree: Option<GitOid>,
    pub current_subject_digest: Option<Digest>,
    pub last_gate_subject_digest: Option<Digest>,
    pub last_judge_subject_digest: Option<Digest>,
    pub last_judge_passed: Option<bool>,
    pub last_attempt_no: u64,
    pub active_reserved_attempt: Option<u64>,
    pub pr_id: Option<String>,
    pub last_blocker_reason: Option<String>,
    pub budget: BudgetState,
}

impl TaskProjection {
    pub fn new(
        task_id: TaskId,
        repo_id: RepoId,
        base_commit: GitOid,
        target_branch: String,
    ) -> Self {
        Self {
            task_id,
            repo_id,
            base_commit,
            target_branch,
            revision: 0,
            state: TaskState::Draft,
            pre_pause_state: None,
            active_phase_begun: None,
            intake_done: false,
            analysis_done: false,
            research_done: false,
            plan_done: false,
            critique_done: false,
            feedback_done: false,
            unresolved_blocking_questions: Vec::new(),
            undismissed_blocking_critiques: Vec::new(),
            contract_revision: None,
            active_contract_digest: None,
            active_policy_digest: None,
            approval_id: None,
            approval_trust_class: None,
            delivery_action: DeliveryAction::LocalOnly,
            judge_required: false,
            candidate_commit: None,
            candidate_tree: None,
            current_subject_digest: None,
            last_gate_subject_digest: None,
            last_judge_subject_digest: None,
            last_judge_passed: None,
            last_attempt_no: 0,
            active_reserved_attempt: None,
            pr_id: None,
            last_blocker_reason: None,
            budget: BudgetState::default(),
        }
    }

    pub fn is_evidence_current(&self) -> bool {
        match (&self.current_subject_digest, &self.last_gate_subject_digest) {
            (Some(cur), Some(gate)) => cur == gate,
            _ => false,
        }
    }

    pub fn is_judge_current(&self) -> bool {
        match (&self.current_subject_digest, &self.last_judge_subject_digest) {
            (Some(cur), Some(judge)) => cur == judge && self.last_judge_passed == Some(true),
            _ => false,
        }
    }
}

pub struct StateReducer;

impl StateReducer {
    /// Pure event reducer (§3.5 / §7): validates transitions and produces updated state without I/O.
    pub fn apply(proj: &TaskProjection, event: &TaskEvent) -> KovResult<TaskProjection> {
        let mut next = proj.clone();

        if matches!(proj.state, TaskState::Merged | TaskState::Cancelled) {
            return Err(KovError::invalid_transition(
                "TERMINAL_STATE_IMMUTABLE",
                format!("task is in terminal state {} and cannot transition", proj.state.as_str()),
            ));
        }

        match event {
            TaskEvent::Initialized {
                task_id,
                repo_id,
                base_commit,
                target_branch,
                created_at,
            } => {
                if proj.revision != 0 {
                    return Err(KovError::invalid_transition(
                        "ALREADY_INITIALIZED",
                        "task already initialized",
                    ));
                }
                next = TaskProjection::new(
                    task_id.clone(),
                    repo_id.clone(),
                    base_commit.clone(),
                    target_branch.clone(),
                );
                next.budget.observe_time(*created_at);
            }
            TaskEvent::PhaseBegun { phase, at } => {
                next.budget.observe_time(*at);
                match phase {
                    PhaseKind::Intake => {
                        ensure_state(proj.state, &[TaskState::Draft])?;
                    }
                    PhaseKind::Analyze => {
                        ensure_state(proj.state, &[TaskState::Analyzing, TaskState::HumanReview])?;
                        next.state = TaskState::Analyzing;
                    }
                    PhaseKind::Research => {
                        ensure_state(proj.state, &[TaskState::Researching, TaskState::HumanReview])?;
                        next.state = TaskState::Researching;
                    }
                    PhaseKind::Plan => {
                        ensure_state(proj.state, &[TaskState::Planning, TaskState::HumanReview])?;
                        next.state = TaskState::Planning;
                    }
                    PhaseKind::Critique => {
                        ensure_state(proj.state, &[TaskState::Critiquing, TaskState::HumanReview])?;
                        next.state = TaskState::Critiquing;
                    }
                    PhaseKind::Feedback => {
                        ensure_state(proj.state, &[TaskState::HumanReview, TaskState::DraftValid])?;
                    }
                    PhaseKind::Build => {
                        ensure_state(proj.state, &[TaskState::Signed, TaskState::Building])?;
                        if next.budget.execution_started_at.is_none() {
                            next.budget.execution_started_at = Some(*at);
                        }
                        next.state = TaskState::Building;
                    }
                    PhaseKind::Repair => {
                        ensure_state(proj.state, &[TaskState::GateFailed, TaskState::Building])?;
                        if next.budget.wall_time_exceeded(*at) {
                            return Err(KovError::circuit_breaker(
                                "WALL_TIME_EXCEEDED",
                                "wall time budget exceeded",
                            ));
                        }
                        if next.budget.iterations_exhausted() || next.budget.stagnation_reached() {
                            return Err(KovError::circuit_breaker(
                                "REPAIR_BUDGET_EXHAUSTED",
                                "iteration or stagnation limit reached",
                            ));
                        }
                        next.state = TaskState::Building;
                    }
                }
                next.active_phase_begun = Some(*phase);
            }
            TaskEvent::PhaseSubmitted {
                phase,
                unresolved_blocking_questions,
                undismissed_blocking_critiques,
                at,
                ..
            } => {
                next.budget.observe_time(*at);
                next.active_phase_begun = None;
                match phase {
                    PhaseKind::Intake => {
                        ensure_state(proj.state, &[TaskState::Draft])?;
                        next.intake_done = true;
                        next.state = TaskState::Analyzing;
                    }
                    PhaseKind::Analyze => {
                        ensure_state(proj.state, &[TaskState::Analyzing])?;
                        next.analysis_done = true;
                        next.unresolved_blocking_questions = unresolved_blocking_questions.clone();
                        next.state = if next.research_done && next.plan_done && next.critique_done {
                            TaskState::HumanReview
                        } else {
                            TaskState::Researching
                        };
                    }
                    PhaseKind::Research => {
                        ensure_state(proj.state, &[TaskState::Researching])?;
                        if !proj.analysis_done {
                            return Err(KovError::invalid_transition(
                                "PHASE_ORDER_VIOLATION",
                                "cannot submit research before analysis",
                            ));
                        }
                        next.research_done = true;
                        next.state = if next.plan_done && next.critique_done {
                            TaskState::HumanReview
                        } else {
                            TaskState::Planning
                        };
                    }
                    PhaseKind::Plan => {
                        ensure_state(proj.state, &[TaskState::Planning])?;
                        if !proj.research_done {
                            return Err(KovError::invalid_transition(
                                "PHASE_ORDER_VIOLATION",
                                "cannot submit plan before research",
                            ));
                        }
                        next.plan_done = true;
                        next.state = if next.critique_done {
                            TaskState::HumanReview
                        } else {
                            TaskState::Critiquing
                        };
                    }
                    PhaseKind::Critique => {
                        ensure_state(proj.state, &[TaskState::Critiquing])?;
                        if !proj.plan_done {
                            return Err(KovError::invalid_transition(
                                "PHASE_ORDER_VIOLATION",
                                "cannot submit critique before plan",
                            ));
                        }
                        next.critique_done = true;
                        next.undismissed_blocking_critiques =
                            undismissed_blocking_critiques.clone();
                        next.state = TaskState::HumanReview;
                    }
                    PhaseKind::Feedback => {
                        ensure_state(proj.state, &[TaskState::HumanReview, TaskState::DraftValid])?;
                        next.feedback_done = true;
                        next.unresolved_blocking_questions.clear();
                        next.undismissed_blocking_critiques.clear();
                        next.state = TaskState::HumanReview;
                    }
                    PhaseKind::Build | PhaseKind::Repair => {
                        return Err(KovError::invalid_transition(
                            "USE_CHECKPOINT_FOR_BUILD",
                            "use `kov checkpoint` to submit build/repair candidates",
                        ));
                    }
                }
            }
            TaskEvent::FeedbackAdded {
                invalidates_phase,
                unresolved,
                at,
                ..
            } => {
                next.budget.observe_time(*at);
                ensure_state(
                    proj.state,
                    &[
                        TaskState::HumanReview,
                        TaskState::DraftValid,
                        TaskState::Analyzing,
                        TaskState::Planning,
                    ],
                )?;
                next.feedback_done = !*unresolved;
                match invalidates_phase {
                    Some(PhaseKind::Analyze) => {
                        next.analysis_done = false;
                        next.research_done = false;
                        next.plan_done = false;
                        next.critique_done = false;
                        next.state = TaskState::Analyzing;
                    }
                    Some(PhaseKind::Plan) => {
                        next.plan_done = false;
                        next.critique_done = false;
                        next.state = TaskState::Planning;
                    }
                    _ => {
                        next.state = TaskState::HumanReview;
                    }
                }
                next.active_contract_digest = None;
            }
            TaskEvent::ContractDrafted {
                contract_revision,
                canonical_digest,
                policy_digest,
                delivery_action,
                judge_required,
                max_iterations,
                max_wall_time_minutes,
                stagnation_threshold,
                max_infrastructure_retries,
                at,
                ..
            } => {
                next.budget.observe_time(*at);
                ensure_state(
                    proj.state,
                    &[
                        TaskState::HumanReview,
                        TaskState::DraftValid,
                        TaskState::AmendmentRequired,
                    ],
                )?;
                next.contract_revision = Some(*contract_revision);
                next.active_contract_digest = Some(canonical_digest.clone());
                next.active_policy_digest = Some(policy_digest.clone());
                next.delivery_action = *delivery_action;
                next.judge_required = *judge_required;
                next.budget.max_iterations = *max_iterations;
                next.budget.max_wall_time_minutes = *max_wall_time_minutes;
                next.budget.stagnation_threshold = *stagnation_threshold;
                next.budget.max_infrastructure_retries = *max_infrastructure_retries;
                next.approval_id = None;
                next.approval_trust_class = None;
                next.last_gate_subject_digest = None;
                next.last_judge_subject_digest = None;
                next.last_judge_passed = None;
                if proj.state != TaskState::AmendmentRequired {
                    next.state = TaskState::HumanReview;
                }
            }
            TaskEvent::ContractChecked {
                contract_revision,
                canonical_digest,
                ready,
                at,
            } => {
                next.budget.observe_time(*at);
                ensure_state(
                    proj.state,
                    &[
                        TaskState::HumanReview,
                        TaskState::DraftValid,
                        TaskState::AmendmentRequired,
                    ],
                )?;
                next.contract_revision = Some(*contract_revision);
                next.active_contract_digest = Some(canonical_digest.clone());
                if *ready {
                    next.state = TaskState::DraftValid;
                } else if proj.state != TaskState::AmendmentRequired {
                    next.state = TaskState::HumanReview;
                }
            }
            TaskEvent::ApprovalVerified {
                approval_id,
                contract_revision,
                contract_digest,
                trust_class,
                at,
            } => {
                next.budget.observe_time(*at);
                ensure_state(
                    proj.state,
                    &[TaskState::DraftValid, TaskState::AmendmentRequired],
                )?;
                if next.active_contract_digest.as_ref() != Some(contract_digest)
                    || next.contract_revision != Some(*contract_revision)
                {
                    return Err(KovError::contract_invalid(
                        "APPROVAL_CONTRACT_MISMATCH",
                        "approval does not match current checked contract snapshot",
                    ));
                }
                next.approval_id = Some(approval_id.clone());
                next.approval_trust_class = Some(*trust_class);
                next.last_gate_subject_digest = None;
                next.last_judge_subject_digest = None;
                next.last_judge_passed = None;
                next.state = TaskState::Signed;
            }
            TaskEvent::CandidateCheckpointed {
                commit_id,
                tree_id,
                at,
            } => {
                next.budget.observe_time(*at);
                ensure_state(
                    proj.state,
                    &[
                        TaskState::Signed,
                        TaskState::Building,
                        TaskState::GateFailed,
                        TaskState::GatePassed,
                        TaskState::Judged,
                        TaskState::LocalReady,
                        TaskState::CiRequired,
                    ],
                )?;
                if next.budget.execution_started_at.is_none() {
                    next.budget.execution_started_at = Some(*at);
                }
                next.candidate_commit = Some(commit_id.clone());
                next.candidate_tree = Some(tree_id.clone());
                next.current_subject_digest = compute_subject_digest(
                    next.active_contract_digest.as_ref(),
                    next.active_policy_digest.as_ref(),
                    commit_id,
                    tree_id,
                );
                // Any candidate change invalidates old judge/gate bindings for finish.
                next.state = TaskState::Building;
            }
            TaskEvent::GateAttemptReserved {
                attempt_no,
                subject_digest,
                candidate_commit,
                at,
            } => {
                next.budget.observe_time(*at);
                ensure_state(
                    proj.state,
                    &[TaskState::Signed, TaskState::Building, TaskState::GateFailed],
                )?;
                if next.approval_id.is_none() {
                    return Err(KovError::contract_invalid(
                        "NOT_SIGNED",
                        "cannot run gate before human approval",
                    ));
                }
                if !next.budget.can_reserve_iteration(*at) {
                    return Err(KovError::circuit_breaker(
                        "BUDGET_OR_STAGNATION_EXHAUSTED",
                        "execution budget or stagnation limit reached",
                    ));
                }
                if next.budget.execution_started_at.is_none() {
                    next.budget.execution_started_at = Some(*at);
                }
                next.candidate_commit = Some(candidate_commit.clone());
                next.current_subject_digest = Some(subject_digest.clone());
                next.last_attempt_no = *attempt_no;
                next.active_reserved_attempt = Some(*attempt_no);
                next.budget.iterations_used += 1;
                next.state = TaskState::Verifying;
            }
            TaskEvent::GateAttemptCompleted {
                attempt_no,
                subject_digest,
                passed,
                blocked,
                infra_error,
                amendment_required,
                failed_obligations,
                failure_signature,
                at,
            } => {
                next.budget.observe_time(*at);
                ensure_state(proj.state, &[TaskState::Verifying])?;
                if next.active_reserved_attempt != Some(*attempt_no) {
                    return Err(KovError::revision_conflict(
                        "ATTEMPT_MISMATCH",
                        "gate completion does not match active reserved attempt",
                    ));
                }
                next.active_reserved_attempt = None;
                let subject_still_current =
                    next.current_subject_digest.as_ref() == Some(subject_digest);

                if *infra_error {
                    next.budget.infra_retries_used += 1;
                    if next.budget.infra_retries_used > next.budget.max_infrastructure_retries {
                        next.last_blocker_reason =
                            Some("infrastructure retry limit exceeded".to_string());
                        next.state = TaskState::Blocked;
                    } else {
                        next.state = TaskState::GateFailed;
                    }
                } else if *blocked {
                    next.last_blocker_reason = Some(failure_signature.clone());
                    next.state = TaskState::Blocked;
                } else if *amendment_required {
                    next.pre_pause_state = Some(TaskState::GateFailed);
                    next.last_blocker_reason = Some(failure_signature.clone());
                    next.state = TaskState::AmendmentRequired;
                } else if *passed && subject_still_current {
                    next.last_gate_subject_digest = Some(subject_digest.clone());
                    next.budget.stagnation_count = 0;
                    next.budget.last_failed_obligations.clear();
                    next.budget.last_failure_signature = None;
                    next.state = TaskState::GatePassed;
                } else {
                    // Check progress/stagnation/oscillation
                    let mut sorted_failed = failed_obligations.clone();
                    sorted_failed.sort();
                    sorted_failed.dedup();

                    let improved = !next.budget.last_failed_obligations.is_empty()
                        && next
                            .budget
                            .last_failed_obligations
                            .iter()
                            .any(|old| !sorted_failed.contains(old))
                        && sorted_failed
                            .iter()
                            .all(|new_f| next.budget.last_failed_obligations.contains(new_f));

                    let oscillated = next.budget.history_failure_sets.len() >= 2
                        && next
                            .budget
                            .history_failure_sets
                            .iter()
                            .any(|prev| prev == &sorted_failed)
                        && !improved;

                    if improved && !oscillated {
                        next.budget.stagnation_count = 0;
                    } else if !next.budget.history_failure_sets.is_empty()
                        || (next.budget.last_failure_signature.as_deref()
                            == Some(failure_signature.as_str())
                            && !failure_signature.is_empty())
                    {
                        next.budget.stagnation_count += 1;
                    }

                    next.budget.last_failed_obligations = sorted_failed.clone();
                    next.budget.last_failure_signature = Some(failure_signature.clone());
                    next.budget.history_failure_sets.push(sorted_failed);
                    if next.budget.history_failure_sets.len() > 16 {
                        next.budget.history_failure_sets.remove(0);
                    }

                    if next.budget.stagnation_reached()
                        || next.budget.iterations_exhausted()
                        || next.budget.wall_time_exceeded(*at)
                    {
                        next.last_blocker_reason =
                            Some("repair budget or stagnation threshold reached".to_string());
                        next.state = TaskState::CircuitBreaker;
                    } else {
                        next.state = TaskState::GateFailed;
                    }
                }
            }
            TaskEvent::JudgeRecorded {
                subject_digest,
                passed,
                at,
            } => {
                next.budget.observe_time(*at);
                ensure_state(
                    proj.state,
                    &[TaskState::GatePassed, TaskState::Judged],
                )?;
                if next.current_subject_digest.as_ref() != Some(subject_digest) {
                    return Err(KovError::gate_failed(
                        "STALE_JUDGE_SUBJECT",
                        "judge verdict binds a stale candidate or contract subject",
                    ));
                }
                next.last_judge_subject_digest = Some(subject_digest.clone());
                next.last_judge_passed = Some(*passed);
                if *passed {
                    next.state = TaskState::Judged;
                } else if next.budget.iterations_exhausted()
                    || next.budget.stagnation_reached()
                    || next.budget.wall_time_exceeded(*at)
                {
                    next.last_blocker_reason =
                        Some("judge rejected and repair budget exhausted".to_string());
                    next.state = TaskState::CircuitBreaker;
                } else {
                    next.state = TaskState::GateFailed;
                }
            }
            TaskEvent::FinishEvaluated {
                subject_digest,
                delivery_action,
                trusted_ci_required,
                at,
            } => {
                next.budget.observe_time(*at);
                ensure_state(
                    proj.state,
                    &[TaskState::GatePassed, TaskState::Judged, TaskState::LocalReady],
                )?;
                if next.last_gate_subject_digest.as_ref() != Some(subject_digest)
                    || next.current_subject_digest.as_ref() != Some(subject_digest)
                {
                    return Err(KovError::gate_failed(
                        "STALE_OR_MISSING_EVIDENCE",
                        "finish requires current passing gate evidence for candidate",
                    ));
                }
                if next.judge_required && !next.is_judge_current() {
                    return Err(KovError::gate_failed(
                        "JUDGE_REQUIRED",
                        "finish requires passing independent judge verdict for current candidate",
                    ));
                }
                match delivery_action {
                    DeliveryAction::LocalOnly => {
                        next.state = TaskState::LocalDone;
                    }
                    DeliveryAction::CreateReadyPr => {
                        next.state = if *trusted_ci_required {
                            TaskState::CiRequired
                        } else {
                            TaskState::LocalReady
                        };
                    }
                    DeliveryAction::AutoMerge => {
                        next.state = TaskState::CiRequired;
                    }
                }
            }
            TaskEvent::DeliveryObserved {
                pr_id,
                ready_pr,
                merge_queued,
                trusted_checks_passed,
                merged,
                failed,
                failure_signature,
                at,
            } => {
                next.budget.observe_time(*at);
                ensure_state(
                    proj.state,
                    &[
                        TaskState::LocalReady,
                        TaskState::CiRequired,
                        TaskState::PrReady,
                        TaskState::MergeQueued,
                    ],
                )?;
                if let Some(pid) = pr_id {
                    next.pr_id = Some(pid.clone());
                }
                if *failed {
                    next.last_blocker_reason = failure_signature.clone();
                    if next.budget.iterations_exhausted() || next.budget.wall_time_exceeded(*at) {
                        next.state = TaskState::CircuitBreaker;
                    } else {
                        next.state = TaskState::GateFailed;
                    }
                } else if *merged && next.delivery_action == DeliveryAction::AutoMerge {
                    next.state = TaskState::Merged;
                } else if *merge_queued {
                    next.state = TaskState::MergeQueued;
                } else if *ready_pr {
                    match next.delivery_action {
                        DeliveryAction::CreateReadyPr => {
                            if *trusted_checks_passed || proj.state == TaskState::LocalReady {
                                next.state = TaskState::PrReady;
                            } else {
                                next.state = TaskState::CiRequired;
                            }
                        }
                        DeliveryAction::AutoMerge => {
                            next.state = TaskState::CiRequired;
                        }
                        DeliveryAction::LocalOnly => {}
                    }
                }
            }
            TaskEvent::AmendmentProposed {
                proposed_revision,
                reason,
                canonical_digest,
                policy_digest,
                delivery_action,
                judge_required,
                max_iterations,
                max_wall_time_minutes,
                stagnation_threshold,
                max_infrastructure_retries,
                at,
            } => {
                next.budget.observe_time(*at);
                if proj.state != TaskState::AmendmentRequired {
                    next.pre_pause_state = Some(proj.state);
                }
                next.contract_revision = Some(*proposed_revision);
                if let Some(d) = canonical_digest {
                    next.active_contract_digest = Some(d.clone());
                }
                if let Some(p) = policy_digest {
                    next.active_policy_digest = Some(p.clone());
                }
                if let Some(da) = delivery_action {
                    next.delivery_action = *da;
                }
                if let Some(jr) = judge_required {
                    next.judge_required = *jr;
                }
                if let Some(v) = max_iterations {
                    next.budget.max_iterations = *v;
                }
                if let Some(v) = max_wall_time_minutes {
                    next.budget.max_wall_time_minutes = *v;
                }
                if let Some(v) = stagnation_threshold {
                    next.budget.stagnation_threshold = *v;
                }
                if let Some(v) = max_infrastructure_retries {
                    next.budget.max_infrastructure_retries = *v;
                }
                next.approval_id = None;
                next.approval_trust_class = None;
                next.last_gate_subject_digest = None;
                next.last_judge_subject_digest = None;
                next.last_judge_passed = None;
                next.last_blocker_reason = Some(reason.clone());
                next.state = TaskState::AmendmentRequired;
            }
            TaskEvent::Suspended { reason, at } => {
                next.budget.observe_time(*at);
                if !matches!(
                    proj.state,
                    TaskState::Suspended | TaskState::Merged | TaskState::Cancelled
                ) {
                    next.pre_pause_state = Some(proj.state);
                }
                next.last_blocker_reason = Some(reason.clone());
                next.state = TaskState::Suspended;
            }
            TaskEvent::Cancelled { reason, at } => {
                next.budget.observe_time(*at);
                next.last_blocker_reason = Some(reason.clone());
                next.state = TaskState::Cancelled;
            }
            TaskEvent::Blocked { reason, at } => {
                next.budget.observe_time(*at);
                next.pre_pause_state = Some(proj.state);
                next.last_blocker_reason = Some(reason.clone());
                next.state = TaskState::Blocked;
            }
            TaskEvent::CircuitBreakerTripped { reason, at } => {
                next.budget.observe_time(*at);
                next.pre_pause_state = Some(proj.state);
                next.last_blocker_reason = Some(reason.clone());
                next.state = TaskState::CircuitBreaker;
            }
            TaskEvent::Resumed {
                granted_extra_iterations,
                granted_extra_minutes,
                at,
                ..
            } => {
                next.budget.observe_time(*at);
                ensure_state(
                    proj.state,
                    &[
                        TaskState::Suspended,
                        TaskState::Blocked,
                        TaskState::CircuitBreaker,
                        TaskState::AmendmentRequired,
                    ],
                )?;
                next.budget.max_iterations += *granted_extra_iterations;
                next.budget.max_wall_time_minutes += *granted_extra_minutes;
                if *granted_extra_iterations > 0 {
                    next.budget.stagnation_count = 0;
                }
                next.budget.clock_anomaly_detected = false;
                next.last_blocker_reason = None;
                let restored = proj.pre_pause_state.unwrap_or(TaskState::Building);
                next.state = if matches!(
                    restored,
                    TaskState::Verifying | TaskState::CircuitBreaker | TaskState::Blocked
                ) {
                    TaskState::GateFailed
                } else {
                    restored
                };
            }
        }

        next.revision = proj.revision + 1;
        Ok(next)
    }
}

fn ensure_state(actual: TaskState, allowed: &[TaskState]) -> KovResult<()> {
    if allowed.contains(&actual) {
        Ok(())
    } else {
        Err(KovError::invalid_transition(
            "INVALID_STATE_TRANSITION",
            format!("action not permitted in state {}", actual.as_str()),
        ))
    }
}

pub fn compute_subject_digest(
    contract_digest: Option<&Digest>,
    policy_digest: Option<&Digest>,
    commit_id: &GitOid,
    tree_id: &GitOid,
) -> Option<Digest> {
    let cd = contract_digest?;
    let pd = policy_digest?;
    let combined = format!(
        "subject-v1|{}|{}|{}|{}",
        cd.as_str(),
        pd.as_str(),
        commit_id.as_str(),
        tree_id.as_str()
    );
    Some(Digest::from_sha256_bytes(combined.as_bytes()))
}
