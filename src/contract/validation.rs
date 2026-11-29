use crate::contract::schema::{
    CONTRACT_API_VERSION, HardGateSpec, RepositoryPolicy, ScopeSpec, TaskContract,
};
use crate::types::DeliveryAction;
use globset::Glob;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ValidationIssue {
    pub code: String,
    pub pointer: String,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PhaseReadinessContext {
    pub has_intake: bool,
    pub has_analysis: bool,
    pub has_research: bool,
    pub has_plan: bool,
    pub has_critique: bool,
    pub has_feedback: bool,
    pub unresolved_blocking_questions: Vec<String>,
    pub undismissed_blocking_critiques: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ReadinessReport {
    pub ready: bool,
    pub blocking_issues: Vec<ValidationIssue>,
}

/// Validates all structural, traceability, scope, and policy-composition rules (§5.3).
pub fn validate_contract(
    contract: &TaskContract,
    policy: &RepositoryPolicy,
    phase_ctx: Option<&PhaseReadinessContext>,
) -> ReadinessReport {
    let mut issues = Vec::new();

    if contract.api_version != CONTRACT_API_VERSION {
        issues.push(ValidationIssue {
            code: "UNSUPPORTED_API_VERSION".to_string(),
            pointer: "/api_version".to_string(),
            message: format!(
                "expected '{CONTRACT_API_VERSION}', found '{}'",
                contract.api_version
            ),
        });
    }
    if contract.metadata.revision == 0 {
        issues.push(ValidationIssue {
            code: "INVALID_REVISION".to_string(),
            pointer: "/metadata/revision".to_string(),
            message: "contract revision must be >= 1".to_string(),
        });
    }
    if contract.metadata.title.trim().is_empty() {
        issues.push(ValidationIssue {
            code: "EMPTY_TITLE".to_string(),
            pointer: "/metadata/title".to_string(),
            message: "title must not be empty".to_string(),
        });
    }
    if contract.intent.trim().is_empty() {
        issues.push(ValidationIssue {
            code: "EMPTY_INTENT".to_string(),
            pointer: "/intent".to_string(),
            message: "intent must not be empty".to_string(),
        });
    }
    if contract.repository.id != policy.repository_id {
        issues.push(ValidationIssue {
            code: "REPOSITORY_MISMATCH".to_string(),
            pointer: "/repository/id".to_string(),
            message: format!(
                "contract repository '{}' does not match policy '{}'",
                contract.repository.id, policy.repository_id
            ),
        });
    }
    if contract.repository.target_branch.trim().is_empty() {
        issues.push(ValidationIssue {
            code: "EMPTY_TARGET_BRANCH".to_string(),
            pointer: "/repository/target_branch".to_string(),
            message: "target_branch must not be empty".to_string(),
        });
    }

    if let Ok(expected_policy_digest) = policy.policy_digest()
        && contract.repository.policy_digest != expected_policy_digest
    {
        issues.push(ValidationIssue {
            code: "POLICY_DIGEST_MISMATCH".to_string(),
            pointer: "/repository/policy_digest".to_string(),
            message: format!(
                "contract policy_digest {} does not match active policy {}",
                contract.repository.policy_digest, expected_policy_digest
            ),
        });
    }

    // Collect check registry across hard_gates and soft_gates.rubric; must be globally unique.
    let mut check_mandatory: HashMap<&str, bool> = HashMap::new();
    for (idx, gate) in contract.hard_gates.iter().enumerate() {
        let ptr = format!("/hard_gates/{idx}");
        if check_mandatory.insert(gate.id.as_str(), gate.mandatory).is_some() {
            issues.push(ValidationIssue {
                code: "DUPLICATE_CHECK_ID".to_string(),
                pointer: format!("{ptr}/id"),
                message: format!("duplicate check ID '{}'", gate.id),
            });
        }
        validate_hard_gate(gate, &ptr, &mut issues);
    }
    for (idx, item) in contract.soft_gates.rubric.iter().enumerate() {
        let ptr = format!("/soft_gates/rubric/{idx}");
        if check_mandatory.insert(item.id.as_str(), item.mandatory).is_some() {
            issues.push(ValidationIssue {
                code: "DUPLICATE_CHECK_ID".to_string(),
                pointer: format!("{ptr}/id"),
                message: format!("duplicate check ID '{}' across hard and soft gates", item.id),
            });
        }
        if item.criteria.trim().is_empty() {
            issues.push(ValidationIssue {
                code: "EMPTY_RUBRIC_CRITERIA".to_string(),
                pointer: format!("{ptr}/criteria"),
                message: format!("rubric item '{}' must have non-empty criteria", item.id),
            });
        }
    }
    if contract.soft_gates.required && contract.soft_gates.rubric.is_empty() {
        issues.push(ValidationIssue {
            code: "EMPTY_SOFT_RUBRIC".to_string(),
            pointer: "/soft_gates/rubric".to_string(),
            message: "soft_gates.required is true but rubric is empty".to_string(),
        });
    }

    // Verify all policy-mandated protected checks exist and are mandatory.
    for req_check in &policy.required_protected_checks {
        match check_mandatory.get(req_check.as_str()) {
            None => issues.push(ValidationIssue {
                code: "MISSING_POLICY_CHECK".to_string(),
                pointer: "/hard_gates".to_string(),
                message: format!("policy requires check '{req_check}' which is missing"),
            }),
            Some(false) => issues.push(ValidationIssue {
                code: "OPTIONAL_POLICY_CHECK".to_string(),
                pointer: "/hard_gates".to_string(),
                message: format!("policy requires check '{req_check}' to be mandatory"),
            }),
            Some(true) => {}
        }
    }

    // Validate unique obligation IDs & traceability.
    let mut obligation_ids = HashSet::new();
    for (r_idx, req) in contract.requirements.iter().enumerate() {
        let r_ptr = format!("/requirements/{r_idx}");
        if !obligation_ids.insert(req.id.as_str()) {
            issues.push(ValidationIssue {
                code: "DUPLICATE_OBLIGATION_ID".to_string(),
                pointer: format!("{r_ptr}/id"),
                message: format!("duplicate obligation ID '{}'", req.id),
            });
        }
        if req.mandatory && req.acceptance.is_empty() {
            issues.push(ValidationIssue {
                code: "MISSING_ACCEPTANCE".to_string(),
                pointer: format!("{r_ptr}/acceptance"),
                message: format!("mandatory requirement '{}' has no acceptance criteria", req.id),
            });
        }
        for (a_idx, ac) in req.acceptance.iter().enumerate() {
            let a_ptr = format!("{r_ptr}/acceptance/{a_idx}");
            if !obligation_ids.insert(ac.id.as_str()) {
                issues.push(ValidationIssue {
                    code: "DUPLICATE_OBLIGATION_ID".to_string(),
                    pointer: format!("{a_ptr}/id"),
                    message: format!("duplicate obligation ID '{}'", ac.id),
                });
            }
            validate_check_refs(
                req.mandatory,
                ac.id.as_str(),
                &ac.checks,
                &check_mandatory,
                &format!("{a_ptr}/checks"),
                &mut issues,
            );
        }
    }

    for (idx, inv) in contract.invariants.iter().enumerate() {
        let ptr = format!("/invariants/{idx}");
        if !obligation_ids.insert(inv.id.as_str()) {
            issues.push(ValidationIssue {
                code: "DUPLICATE_OBLIGATION_ID".to_string(),
                pointer: format!("{ptr}/id"),
                message: format!("duplicate obligation ID '{}'", inv.id),
            });
        }
        validate_check_refs(
            inv.mandatory,
            inv.id.as_str(),
            &inv.checks,
            &check_mandatory,
            &format!("{ptr}/checks"),
            &mut issues,
        );
    }

    for (idx, con) in contract.constraints.iter().enumerate() {
        let ptr = format!("/constraints/{idx}");
        if !obligation_ids.insert(con.id.as_str()) {
            issues.push(ValidationIssue {
                code: "DUPLICATE_OBLIGATION_ID".to_string(),
                pointer: format!("{ptr}/id"),
                message: format!("duplicate obligation ID '{}'", con.id),
            });
        }
        validate_check_refs(
            con.mandatory,
            con.id.as_str(),
            &con.checks,
            &check_mandatory,
            &format!("{ptr}/checks"),
            &mut issues,
        );
    }

    // Scope & policy monotonicity checks
    validate_scope(&contract.scope, policy, &mut issues);

    // Limits & policy caps
    if contract.limits.max_iterations == 0
        || contract.limits.max_wall_time_minutes == 0
        || contract.limits.stagnation_threshold == 0
    {
        issues.push(ValidationIssue {
            code: "INVALID_LIMITS".to_string(),
            pointer: "/limits".to_string(),
            message: "max_iterations, max_wall_time_minutes, and stagnation_threshold must be > 0"
                .to_string(),
        });
    }
    if contract.limits.max_iterations > policy.max_iterations_cap {
        issues.push(ValidationIssue {
            code: "POLICY_LIMIT_EXCEEDED".to_string(),
            pointer: "/limits/max_iterations".to_string(),
            message: format!(
                "max_iterations {} exceeds policy cap {}",
                contract.limits.max_iterations, policy.max_iterations_cap
            ),
        });
    }
    if contract.limits.max_wall_time_minutes > policy.max_wall_time_minutes_cap {
        issues.push(ValidationIssue {
            code: "POLICY_LIMIT_EXCEEDED".to_string(),
            pointer: "/limits/max_wall_time_minutes".to_string(),
            message: format!(
                "max_wall_time_minutes {} exceeds policy cap {}",
                contract.limits.max_wall_time_minutes, policy.max_wall_time_minutes_cap
            ),
        });
    }

    // Delivery policy rules
    if !contract.on_pass.require_evidence {
        issues.push(ValidationIssue {
            code: "EVIDENCE_REQUIRED".to_string(),
            pointer: "/on_pass/require_evidence".to_string(),
            message: "require_evidence must be true for every delivery mode".to_string(),
        });
    }
    if contract.on_pass.action == DeliveryAction::AutoMerge && !contract.on_pass.require_trusted_ci
    {
        issues.push(ValidationIssue {
            code: "TRUSTED_CI_REQUIRED".to_string(),
            pointer: "/on_pass/require_trusted_ci".to_string(),
            message: "auto_merge requires require_trusted_ci = true".to_string(),
        });
    }
    if !policy
        .permitted_delivery_actions
        .contains(&contract.on_pass.action)
    {
        issues.push(ValidationIssue {
            code: "DELIVERY_ACTION_DENIED".to_string(),
            pointer: "/on_pass/action".to_string(),
            message: format!(
                "delivery action '{}' is not permitted by repository policy",
                contract.on_pass.action.as_str()
            ),
        });
    }
    if policy.require_independent_reviewer_for_trusted
        && contract.on_pass.require_trusted_ci
        && !(contract.soft_gates.required && contract.soft_gates.independent)
    {
        issues.push(ValidationIssue {
            code: "INDEPENDENT_JUDGE_REQUIRED".to_string(),
            pointer: "/soft_gates".to_string(),
            message: "policy requires soft_gates.required and soft_gates.independent for trusted CI"
                .to_string(),
        });
    }

    // Phase readiness checks if supplied
    if let Some(ctx) = phase_ctx {
        if !ctx.has_intake {
            issues.push(ValidationIssue {
                code: "MISSING_PHASE_ARTIFACT".to_string(),
                pointer: "/phase_manifest".to_string(),
                message: "intake phase artifact is missing".to_string(),
            });
        }
        if !ctx.has_analysis {
            issues.push(ValidationIssue {
                code: "MISSING_PHASE_ARTIFACT".to_string(),
                pointer: "/phase_manifest/analysis".to_string(),
                message: "analysis phase artifact is missing".to_string(),
            });
        }
        if !ctx.has_research {
            issues.push(ValidationIssue {
                code: "MISSING_PHASE_ARTIFACT".to_string(),
                pointer: "/phase_manifest/research".to_string(),
                message: "research phase artifact is missing".to_string(),
            });
        }
        if !ctx.has_plan {
            issues.push(ValidationIssue {
                code: "MISSING_PHASE_ARTIFACT".to_string(),
                pointer: "/phase_manifest/plan".to_string(),
                message: "plan phase artifact is missing".to_string(),
            });
        }
        if !ctx.has_critique {
            issues.push(ValidationIssue {
                code: "MISSING_PHASE_ARTIFACT".to_string(),
                pointer: "/phase_manifest/critique".to_string(),
                message: "critique phase artifact is missing".to_string(),
            });
        }
        if !ctx.has_feedback {
            issues.push(ValidationIssue {
                code: "MISSING_PHASE_ARTIFACT".to_string(),
                pointer: "/phase_manifest/feedback".to_string(),
                message: "feedback manifest artifact is missing".to_string(),
            });
        }
        for q in &ctx.unresolved_blocking_questions {
            issues.push(ValidationIssue {
                code: "UNRESOLVED_BLOCKING_QUESTION".to_string(),
                pointer: "/phase_manifest/analysis".to_string(),
                message: format!("unresolved blocking question: {q}"),
            });
        }
        for f in &ctx.undismissed_blocking_critiques {
            issues.push(ValidationIssue {
                code: "UNDISMISSED_BLOCKING_CRITIQUE".to_string(),
                pointer: "/phase_manifest/critique".to_string(),
                message: format!("undismissed blocking critique finding: {f}"),
            });
        }
    }

    ReadinessReport {
        ready: issues.is_empty(),
        blocking_issues: issues,
    }
}

fn validate_check_refs(
    mandatory: bool,
    obligation_id: &str,
    checks: &[crate::types::CheckId],
    check_mandatory: &HashMap<&str, bool>,
    pointer: &str,
    issues: &mut Vec<ValidationIssue>,
) {
    if mandatory && checks.is_empty() {
        issues.push(ValidationIssue {
            code: "MISSING_VERIFICATION_MAPPING".to_string(),
            pointer: pointer.to_string(),
            message: format!("mandatory obligation '{obligation_id}' has no checks"),
        });
        return;
    }
    for check in checks {
        match check_mandatory.get(check.as_str()) {
            None => issues.push(ValidationIssue {
                code: "UNRESOLVED_CHECK_REF".to_string(),
                pointer: pointer.to_string(),
                message: format!(
                    "obligation '{obligation_id}' references unknown check '{check}'"
                ),
            }),
            Some(false) if mandatory => issues.push(ValidationIssue {
                code: "OPTIONAL_CHECK_FOR_MANDATORY_OBLIGATION".to_string(),
                pointer: pointer.to_string(),
                message: format!(
                    "mandatory obligation '{obligation_id}' references optional check '{check}'"
                ),
            }),
            _ => {}
        }
    }
}

fn validate_hard_gate(gate: &HardGateSpec, ptr: &str, issues: &mut Vec<ValidationIssue>) {
    if gate.argv.is_empty() || gate.argv[0].trim().is_empty() {
        issues.push(ValidationIssue {
            code: "INVALID_GATE_ARGV".to_string(),
            pointer: format!("{ptr}/argv"),
            message: format!("hard gate '{}' must have non-empty argv", gate.id),
        });
    }
    if gate.timeout_sec == 0 || gate.timeout_sec > 7200 {
        issues.push(ValidationIssue {
            code: "INVALID_GATE_TIMEOUT".to_string(),
            pointer: format!("{ptr}/timeout_sec"),
            message: format!(
                "hard gate '{}' timeout_sec must be between 1 and 7200",
                gate.id
            ),
        });
    }
    if let Some(nc) = &gate.negative_control {
        if nc.expected_test.trim().is_empty() || nc.assertion_id.trim().is_empty() {
            issues.push(ValidationIssue {
                code: "INVALID_NEGATIVE_CONTROL".to_string(),
                pointer: format!("{ptr}/negative_control"),
                message: format!(
                    "gate '{}' negative_control requires non-empty expected_test and assertion_id",
                    gate.id
                ),
            });
        }
        if gate.test_bundle_digest.is_none() && nc.mutation_patch_digest.is_none() {
            issues.push(ValidationIssue {
                code: "MISSING_TEST_BUNDLE_DIGEST".to_string(),
                pointer: format!("{ptr}/test_bundle_digest"),
                message: format!(
                    "gate '{}' with negative_control requires test_bundle_digest or mutation_patch_digest",
                    gate.id
                ),
            });
        }
    }
}

fn validate_scope(scope: &ScopeSpec, policy: &RepositoryPolicy, issues: &mut Vec<ValidationIssue>) {
    if scope.allowed_paths.is_empty() && !scope.read_only_task {
        issues.push(ValidationIssue {
            code: "EMPTY_ALLOWED_SCOPE".to_string(),
            pointer: "/scope/allowed_paths".to_string(),
            message: "allowed_paths is empty without read_only_task = true".to_string(),
        });
    }
    if scope.max_files_changed > policy.max_files_changed_cap {
        issues.push(ValidationIssue {
            code: "POLICY_SCOPE_EXCEEDED".to_string(),
            pointer: "/scope/max_files_changed".to_string(),
            message: format!(
                "max_files_changed {} exceeds policy cap {}",
                scope.max_files_changed, policy.max_files_changed_cap
            ),
        });
    }
    if scope.max_diff_lines > policy.max_diff_lines_cap {
        issues.push(ValidationIssue {
            code: "POLICY_SCOPE_EXCEEDED".to_string(),
            pointer: "/scope/max_diff_lines".to_string(),
            message: format!(
                "max_diff_lines {} exceeds policy cap {}",
                scope.max_diff_lines, policy.max_diff_lines_cap
            ),
        });
    }
    for (idx, pat) in scope
        .allowed_paths
        .iter()
        .chain(scope.forbidden_paths.iter())
        .enumerate()
    {
        if pat.starts_with('/') || pat.contains("..") || pat.contains('\0') || pat.contains('\\') {
            issues.push(ValidationIssue {
                code: "INVALID_SCOPE_PATTERN".to_string(),
                pointer: format!("/scope/{idx}"),
                message: format!("unsafe path pattern in scope: '{pat}'"),
            });
        } else if Glob::new(pat).is_err() {
            issues.push(ValidationIssue {
                code: "INVALID_SCOPE_GLOB".to_string(),
                pointer: format!("/scope/{idx}"),
                message: format!("invalid glob pattern '{pat}'"),
            });
        }
    }
}
