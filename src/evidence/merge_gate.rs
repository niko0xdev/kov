use crate::contract::approval::{ApprovalAction, ApprovalTrustClass, VerifiedApproval};
use crate::contract::schema::{RepositoryPolicy, TaskContract};
use crate::evidence::ledger::ObligationLedger;
use crate::evidence::receipt::EvidenceReceipt;
use crate::evidence::subject::VerificationSubject;
use crate::gate::scope::ScopeCheckReport;
use crate::judge::ValidatedJudgeObservation;
use crate::state::budget::BudgetState;
use crate::types::{CheckResult, DeliveryAction, TrustLevel};
use chrono::{DateTime, Utc};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ScmQueueControls {
    pub branch_protection_verified: bool,
    pub merge_queue_verified: bool,
    pub single_pr_group_verified: bool,
    pub target_branch_matches: bool,
    pub repository_matches: bool,
    pub lineage_verified: bool,
}

#[derive(Debug, Clone)]
pub struct ValidatedMergeContext<'a> {
    pub trusted_context: bool,
    pub contract: &'a TaskContract,
    pub policy: &'a RepositoryPolicy,
    pub subject: &'a VerificationSubject,
    pub approval: Option<&'a VerifiedApproval>,
    pub task_scope: Option<&'a ScopeCheckReport>,
    pub integrated_scope: Option<&'a ScopeCheckReport>,
    pub ledger: &'a ObligationLedger,
    pub receipts: &'a [EvidenceReceipt],
    pub negative_controls_valid: bool,
    pub judge_observation: Option<&'a ValidatedJudgeObservation>,
    pub budget: &'a BudgetState,
    pub scm_controls: &'a ScmQueueControls,
    pub now: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct MergeDecision {
    pub merge_allowed: bool,
    pub failed_predicates: Vec<String>,
}

pub struct MergeGate;

impl MergeGate {
    /// Pure conjunctive merge-eligibility predicate (§15.2 / T27–T31, T39–T40).
    /// Unknown or missing evidence always denies merge.
    pub fn evaluate(ctx: &ValidatedMergeContext<'_>) -> MergeDecision {
        let mut denied = Vec::new();

        // 1. trusted_context
        if !ctx.trusted_context {
            denied.push("NOT_TRUSTED_CI_CONTEXT".to_string());
        }

        // 2 & 3. authenticated_approval_valid_and_not_revoked AND auto_merge_action_authorized
        match ctx.approval {
            None => {
                denied.push("MISSING_APPROVAL".to_string());
            }
            Some(app) => {
                if app.trust_class != ApprovalTrustClass::TrustedAuthenticated {
                    denied.push("APPROVAL_NOT_TRUSTED_AUTHENTICATED".to_string());
                }
                if app.expires_at <= ctx.now {
                    denied.push("APPROVAL_EXPIRED".to_string());
                }
                if ctx.policy.revoked_approval_ids.contains(&app.approval_id) {
                    denied.push("APPROVAL_REVOKED".to_string());
                }
                if app.contract_digest != ctx.subject.contract_digest {
                    denied.push("APPROVAL_CONTRACT_DIGEST_MISMATCH".to_string());
                }
                if app.policy_digest != ctx.subject.policy_digest {
                    denied.push("APPROVAL_POLICY_DIGEST_MISMATCH".to_string());
                }
                if ctx.contract.on_pass.action != DeliveryAction::AutoMerge {
                    denied.push("CONTRACT_ACTION_NOT_AUTO_MERGE".to_string());
                }
                if !app.authorized_actions.contains(&ApprovalAction::AutoMerge) {
                    denied.push("AUTO_MERGE_NOT_AUTHORIZED_BY_APPROVAL".to_string());
                }
            }
        }

        // 4. repository_and_target_match
        if !ctx.scm_controls.repository_matches || !ctx.scm_controls.target_branch_matches {
            denied.push("REPOSITORY_OR_TARGET_MISMATCH".to_string());
        }

        // 5. protected_policy_current_and_satisfied
        if let Ok(pd) = ctx.policy.policy_digest() {
            if pd != ctx.subject.policy_digest {
                denied.push("POLICY_DRIFT_DETECTED".to_string());
            }
        } else {
            denied.push("POLICY_DIGEST_ERROR".to_string());
        }
        if !ctx
            .policy
            .permitted_delivery_actions
            .contains(&DeliveryAction::AutoMerge)
        {
            denied.push("AUTO_MERGE_FORBIDDEN_BY_POLICY".to_string());
        }

        // 6. candidate_and_lineage_verified
        if !ctx.scm_controls.lineage_verified {
            denied.push("CANDIDATE_LINEAGE_UNVERIFIED".to_string());
        }

        // 7. task_and_integrated_scope_pass
        match ctx.task_scope {
            Some(s) if s.passed && !s.inconclusive => {}
            _ => denied.push("TASK_SCOPE_FAILED_OR_MISSING".to_string()),
        }
        match ctx.integrated_scope {
            Some(s) if s.passed && !s.inconclusive => {}
            _ => denied.push("INTEGRATED_SCOPE_FAILED_OR_MISSING".to_string()),
        }

        // 8. all_mandatory_trusted_obligations_pass
        if !ctx.ledger.trusted_all_mandatory_pass {
            denied.push("MANDATORY_TRUSTED_OBLIGATIONS_INCOMPLETE".to_string());
        }

        // 9. all_required_negative_controls_valid
        if !ctx.negative_controls_valid {
            denied.push("NEGATIVE_CONTROLS_INVALID".to_string());
        }

        // 10. required_independent_review_authenticated_and_pass
        if ctx.contract.soft_gates.required || ctx.policy.require_independent_reviewer_for_trusted {
            match ctx.judge_observation {
                Some(j)
                    if j.trust_class == TrustLevel::TrustedAttested && j.overall_passed => {}
                Some(j) if j.trust_class != TrustLevel::TrustedAttested => {
                    denied.push("JUDGE_NOT_TRUSTED_ATTESTED".to_string());
                }
                Some(_) => {
                    denied.push("JUDGE_VERDICT_FAILED".to_string());
                }
                None => {
                    denied.push("MISSING_TRUSTED_JUDGE".to_string());
                }
            }
        }

        // 11. evidence_current_and_issuer_trusted
        for gate in ctx.contract.hard_gates.iter().filter(|g| g.mandatory) {
            let matching = ctx.receipts.iter().find(|r| {
                r.check_id == gate.id
                    && r.result == CheckResult::Pass
                    && r.verify_binding(ctx.subject, ctx.policy, true).is_ok()
            });
            if matching.is_none() {
                denied.push(format!("MISSING_TRUSTED_RECEIPT:{}", gate.id));
            }
        }

        // 12. delivery_budget_policy_satisfied
        if ctx.budget.clock_anomaly_detected || ctx.budget.wall_time_exceeded(ctx.now) {
            denied.push("DELIVERY_BUDGET_EXCEEDED".to_string());
        }

        // 13. protected_branch_and_queue_controls_verified
        if (ctx.policy.require_branch_protection_verified
            && !ctx.scm_controls.branch_protection_verified)
            || (ctx.policy.require_merge_queue_for_auto_merge
                && (!ctx.scm_controls.merge_queue_verified
                    || !ctx.scm_controls.single_pr_group_verified))
        {
            denied.push("SCM_QUEUE_OR_BRANCH_PROTECTION_UNAVAILABLE".to_string());
        }

        MergeDecision {
            merge_allowed: denied.is_empty(),
            failed_predicates: denied,
        }
    }
}
