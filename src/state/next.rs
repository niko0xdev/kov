use crate::state::machine::{StateReducer, TaskProjection, TaskState};
use crate::types::DeliveryAction;
use chrono::{DateTime, Utc};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Closed enum of valid agent/host next actions (§8.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum NextAction {
    Intake,
    Analyze,
    Research,
    Plan,
    Critique,
    HumanFeedback,
    WaitApproval,
    Build,
    RunGate,
    FixAndRetry,
    RunJudge,
    RunFinish,
    RequestPr,
    RequestCi,
    WaitCi,
    RequestMerge,
    WaitMerge,
    Amend,
    EscalateAndStop,
    Suspended,
    Done,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ActionDetails {
    #[serde(default)]
    pub obligation_ids: Vec<String>,
    #[serde(default)]
    pub finding_ids: Vec<String>,
    #[serde(default)]
    pub required_inputs: Vec<String>,
    #[serde(default)]
    pub blocker_reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct NextActionDecision {
    pub next_action: NextAction,
    pub action_details: ActionDetails,
}

impl StateReducer {
    /// Pure read-only next-action evaluator (§3.5 / §7.2 / §8.4).
    pub fn next(
        proj: &TaskProjection,
        now: DateTime<Utc>,
        pending_obligations: Vec<String>,
        open_findings: Vec<String>,
        trusted_ci_required: bool,
        trusted_ci_passed: bool,
    ) -> NextActionDecision {
        let mut details = ActionDetails {
            obligation_ids: pending_obligations,
            finding_ids: open_findings,
            required_inputs: Vec::new(),
            blocker_reason: proj.last_blocker_reason.clone(),
        };

        let next_action = match proj.state {
            TaskState::Draft => {
                details.required_inputs = vec!["intake".to_string()];
                NextAction::Intake
            }
            TaskState::Analyzing => {
                details.required_inputs = vec!["analysis".to_string()];
                NextAction::Analyze
            }
            TaskState::Researching => {
                details.required_inputs = vec!["research".to_string()];
                NextAction::Research
            }
            TaskState::Planning => {
                details.required_inputs = vec!["plan".to_string()];
                NextAction::Plan
            }
            TaskState::Critiquing => {
                details.required_inputs = vec!["critique".to_string()];
                NextAction::Critique
            }
            TaskState::HumanReview => {
                if !proj.unresolved_blocking_questions.is_empty()
                    || !proj.undismissed_blocking_critiques.is_empty()
                    || proj.active_contract_digest.is_none()
                {
                    details.required_inputs = vec!["feedback".to_string(), "contract_draft".to_string()];
                    NextAction::HumanFeedback
                } else {
                    details.required_inputs = vec!["contract_check".to_string()];
                    NextAction::HumanFeedback
                }
            }
            TaskState::DraftValid => {
                details.required_inputs = vec!["approval".to_string()];
                NextAction::WaitApproval
            }
            TaskState::Signed => {
                details.required_inputs = vec!["candidate_commit".to_string()];
                NextAction::Build
            }
            TaskState::Building => {
                if proj.candidate_commit.is_some() && !proj.is_evidence_current() {
                    if !proj.budget.can_reserve_iteration(now) {
                        details.blocker_reason =
                            Some("execution budget exhausted before gate".to_string());
                        NextAction::EscalateAndStop
                    } else {
                        details.required_inputs = vec!["gate".to_string()];
                        NextAction::RunGate
                    }
                } else {
                    details.required_inputs = vec!["candidate_commit".to_string()];
                    NextAction::Build
                }
            }
            TaskState::Verifying => {
                // Interrupted reservation in-flight requires recovery/retry check.
                details.required_inputs = vec!["gate_recovery".to_string()];
                NextAction::RunGate
            }
            TaskState::GateFailed => {
                if !proj.budget.can_reserve_iteration(now) {
                    details.blocker_reason =
                        Some("repair budget or stagnation limit reached".to_string());
                    NextAction::EscalateAndStop
                } else {
                    details.required_inputs =
                        vec!["candidate_commit".to_string(), "repair_summary".to_string()];
                    NextAction::FixAndRetry
                }
            }
            TaskState::GatePassed => {
                if !proj.is_evidence_current() {
                    details.required_inputs = vec!["gate".to_string()];
                    NextAction::RunGate
                } else if proj.judge_required && !proj.is_judge_current() {
                    details.required_inputs = vec!["judge_verdict".to_string()];
                    NextAction::RunJudge
                } else {
                    details.required_inputs = vec!["finish".to_string()];
                    NextAction::RunFinish
                }
            }
            TaskState::Judged => {
                if !proj.is_evidence_current() {
                    NextAction::RunGate
                } else if !proj.is_judge_current() {
                    NextAction::RunJudge
                } else {
                    NextAction::RunFinish
                }
            }
            TaskState::LocalReady => {
                if proj.pr_id.is_none() {
                    details.required_inputs = vec!["pr_id".to_string()];
                    NextAction::RequestPr
                } else if trusted_ci_required && !trusted_ci_passed {
                    NextAction::RequestCi
                } else if proj.delivery_action == DeliveryAction::AutoMerge {
                    NextAction::RequestMerge
                } else {
                    NextAction::Done
                }
            }
            TaskState::CiRequired => {
                if proj.pr_id.is_none() {
                    NextAction::RequestPr
                } else if !trusted_ci_passed {
                    NextAction::WaitCi
                } else if proj.delivery_action == DeliveryAction::AutoMerge {
                    NextAction::RequestMerge
                } else {
                    NextAction::Done
                }
            }
            TaskState::MergeQueued => NextAction::WaitMerge,
            TaskState::LocalDone | TaskState::PrReady | TaskState::Merged => NextAction::Done,
            TaskState::AmendmentRequired => {
                details.required_inputs = vec!["contract_amendment".to_string(), "approval".to_string()];
                NextAction::Amend
            }
            TaskState::Suspended => NextAction::Suspended,
            TaskState::CircuitBreaker | TaskState::Blocked | TaskState::Cancelled => {
                NextAction::EscalateAndStop
            }
        };

        NextActionDecision {
            next_action,
            action_details: details,
        }
    }
}
