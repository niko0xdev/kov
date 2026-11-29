use crate::types::{
    ActorId, CheckId, DeliveryAction, Digest, GitOid, ObligationId, RepoId, RepoRelativePath,
    TaskId,
};
use chrono::{DateTime, Utc};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const CONTRACT_API_VERSION: &str = "kov.task/v1alpha1";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RiskTier {
    Low,
    Medium,
    High,
    Critical,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TaskContract {
    pub api_version: String,
    pub metadata: ContractMetadata,
    pub repository: RepositoryBinding,
    pub intent: String,
    pub requirements: Vec<Requirement>,
    #[serde(default)]
    pub invariants: Vec<ObligationSpec>,
    #[serde(default)]
    pub constraints: Vec<ObligationSpec>,
    pub scope: ScopeSpec,
    pub hard_gates: Vec<HardGateSpec>,
    #[serde(default)]
    pub soft_gates: SoftGateSpec,
    pub limits: Limits,
    pub on_pass: DeliverySpec,
    pub phase_manifest: PhaseManifest,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ContractMetadata {
    pub task_id: TaskId,
    pub revision: u64,
    pub title: String,
    pub risk: RiskTier,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RepositoryBinding {
    pub id: RepoId,
    pub base_commit: GitOid,
    pub target_branch: String,
    pub policy_digest: Digest,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Requirement {
    pub id: ObligationId,
    pub text: String,
    pub mandatory: bool,
    pub acceptance: Vec<AcceptanceCriterion>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AcceptanceCriterion {
    pub id: ObligationId,
    pub text: String,
    pub checks: Vec<CheckId>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ObligationSpec {
    pub id: ObligationId,
    pub text: String,
    pub mandatory: bool,
    pub checks: Vec<CheckId>,
}

fn default_true() -> bool {
    true
}

fn default_false() -> bool {
    false
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ScopeSpec {
    #[serde(default)]
    pub allowed_paths: Vec<String>,
    #[serde(default)]
    pub forbidden_paths: Vec<String>,
    pub max_files_changed: u64,
    pub max_diff_lines: u64,
    #[serde(default = "default_false")]
    pub allow_new_dependencies: bool,
    #[serde(default = "default_false")]
    pub allow_binary_changes: bool,
    #[serde(default = "default_false")]
    pub allow_symlinks: bool,
    #[serde(default = "default_false")]
    pub allow_submodules: bool,
    #[serde(default = "default_true")]
    pub allow_renames: bool,
    #[serde(default = "default_false")]
    pub read_only_task: bool,
    #[serde(default)]
    pub allowed_dependency_additions: Vec<String>,
    #[serde(default)]
    pub max_binary_bytes: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RunnerKind {
    Exec,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ResultAdapter {
    ExitStatus,
    GoTestJson,
    CargoTest,
    JsonReport,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum NegativeControlKind {
    BaselineRed,
    Mutation,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NegativeControl {
    pub kind: NegativeControlKind,
    pub expected_test: String,
    pub expected_failure: String,
    pub assertion_id: String,
    #[serde(default)]
    pub mutation_patch_digest: Option<Digest>,
    #[serde(default)]
    pub mutation_patch_path: Option<RepoRelativePath>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct HardGateSpec {
    pub id: CheckId,
    pub mandatory: bool,
    pub runner: RunnerKind,
    pub argv: Vec<String>,
    pub cwd: RepoRelativePath,
    pub timeout_sec: u64,
    pub expect_exit_code: i32,
    pub result_adapter: ResultAdapter,
    #[serde(default)]
    pub negative_control: Option<NegativeControl>,
    #[serde(default)]
    pub test_bundle_digest: Option<Digest>,
    #[serde(default)]
    pub test_bundle_path: Option<RepoRelativePath>,
    #[serde(default)]
    pub required_tests: Vec<String>,
    #[serde(default)]
    pub min_tests_executed: Option<u64>,
    #[serde(default)]
    pub allowed_env_keys: Vec<String>,
    #[serde(default)]
    pub max_output_bytes: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SoftGateSpec {
    #[serde(default)]
    pub required: bool,
    #[serde(default)]
    pub independent: bool,
    #[serde(default)]
    pub rubric: Vec<RubricItem>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RubricItem {
    pub id: CheckId,
    pub mandatory: bool,
    pub criteria: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Limits {
    pub max_iterations: u64,
    pub max_wall_time_minutes: u64,
    pub stagnation_threshold: u64,
    pub max_infrastructure_retries: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DeliverySpec {
    pub action: DeliveryAction,
    #[serde(default = "default_true")]
    pub require_evidence: bool,
    #[serde(default = "default_false")]
    pub require_trusted_ci: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PhaseManifest {
    pub analysis: Digest,
    pub research: Digest,
    pub plan: Digest,
    pub critique: Digest,
    pub feedback: Digest,
}

/// Protected organizational repository policy (§6.3).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RepositoryPolicy {
    pub schema_version: String,
    pub repository_id: RepoId,
    pub protected_paths: Vec<String>,
    pub max_iterations_cap: u64,
    pub max_wall_time_minutes_cap: u64,
    pub max_files_changed_cap: u64,
    pub max_diff_lines_cap: u64,
    pub permitted_delivery_actions: Vec<DeliveryAction>,
    #[serde(default)]
    pub required_protected_checks: Vec<CheckId>,
    #[serde(default)]
    pub require_independent_reviewer_for_trusted: bool,
    #[serde(default)]
    pub allow_strict_raw_yaml_lock: bool,
    #[serde(default)]
    pub require_branch_protection_verified: bool,
    #[serde(default)]
    pub require_merge_queue_for_auto_merge: bool,
    #[serde(default)]
    pub approver_public_keys: BTreeMap<String, String>,
    #[serde(default)]
    pub reviewer_public_keys: BTreeMap<String, String>,
    #[serde(default)]
    pub ci_issuer_public_keys: BTreeMap<String, String>,
    #[serde(default)]
    pub revoked_approval_ids: Vec<String>,
    #[serde(default)]
    pub revoked_key_ids: Vec<String>,
}

impl RepositoryPolicy {
    pub fn default_for_repo(repo_id: RepoId) -> Self {
        Self {
            schema_version: "1.0".to_string(),
            repository_id: repo_id,
            protected_paths: vec![
                ".kov/**".to_string(),
                ".github/**".to_string(),
                "policies/**".to_string(),
                "integrations/**".to_string(),
            ],
            max_iterations_cap: 20,
            max_wall_time_minutes_cap: 240,
            max_files_changed_cap: 100,
            max_diff_lines_cap: 5000,
            permitted_delivery_actions: vec![
                DeliveryAction::LocalOnly,
                DeliveryAction::CreateReadyPr,
            ],
            required_protected_checks: Vec::new(),
            require_independent_reviewer_for_trusted: false,
            allow_strict_raw_yaml_lock: false,
            require_branch_protection_verified: true,
            require_merge_queue_for_auto_merge: true,
            approver_public_keys: BTreeMap::new(),
            reviewer_public_keys: BTreeMap::new(),
            ci_issuer_public_keys: BTreeMap::new(),
            revoked_approval_ids: Vec::new(),
            revoked_key_ids: Vec::new(),
        }
    }

    pub fn policy_digest(&self) -> crate::error::KovResult<Digest> {
        let mut normalized = self.clone();
        normalized.revoked_approval_ids.clear();
        normalized.revoked_key_ids.clear();
        let canonical = serde_jcs::to_vec(&normalized).map_err(|e| {
            crate::error::KovError::contract_invalid("CANONICALIZATION_ERROR", e.to_string())
        })?;
        Ok(Digest::from_sha256_bytes(&canonical))
    }
}

/// Phase names used across `step begin/submit` and artifact envelopes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PhaseKind {
    Intake,
    Analyze,
    Research,
    Plan,
    Critique,
    Feedback,
    Build,
    Repair,
}

impl PhaseKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Intake => "intake",
            Self::Analyze => "analyze",
            Self::Research => "research",
            Self::Plan => "plan",
            Self::Critique => "critique",
            Self::Feedback => "feedback",
            Self::Build => "build",
            Self::Repair => "repair",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ArtifactRef {
    pub digest: Digest,
    pub media_type: String,
    pub byte_count: u64,
    pub role: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PhaseArtifactEnvelope<T> {
    pub schema_version: String,
    pub task_id: TaskId,
    pub contract_revision: u64,
    pub phase: PhaseKind,
    #[serde(default)]
    pub artifact_refs: Vec<ArtifactRef>,
    pub actor: ActorId,
    pub created_at: DateTime<Utc>,
    pub payload: T,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct IntakePayload {
    pub intent: String,
    pub repository_id: RepoId,
    pub base_commit: GitOid,
    pub target_branch: String,
    #[serde(default)]
    pub constraints: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CandidateRequirement {
    pub id: ObligationId,
    pub text: String,
    pub mandatory: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct OpenQuestion {
    pub id: String,
    pub question: String,
    pub blocking: bool,
    pub resolved: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AnalyzePayload {
    pub candidate_requirements: Vec<CandidateRequirement>,
    #[serde(default)]
    pub assumptions: Vec<String>,
    #[serde(default)]
    pub open_questions: Vec<OpenQuestion>,
    pub risk_classification: RiskTier,
    #[serde(default)]
    pub out_of_scope: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ResearchSource {
    pub kind: String,
    pub location: String,
    pub version_or_commit: String,
    pub summary: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ResearchPayload {
    pub sources: Vec<ResearchSource>,
    pub observations: Vec<String>,
    #[serde(default)]
    pub alternatives: Vec<String>,
    #[serde(default)]
    pub uncertainty: Vec<String>,
    pub impact_areas: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ObligationMapping {
    pub obligation_id: ObligationId,
    pub checks: Vec<CheckId>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PlanPayload {
    pub design_choices: Vec<String>,
    pub rationale: String,
    pub interfaces: Vec<String>,
    #[serde(default)]
    pub migration_concerns: Vec<String>,
    pub milestones: Vec<String>,
    pub obligation_matrix: Vec<ObligationMapping>,
    pub rollback_considerations: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CritiqueFinding {
    pub id: String,
    pub severity: RiskTier,
    pub affected_ids: Vec<String>,
    pub evidence: String,
    pub disposition: String,
    pub blocking: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CritiquePayload {
    pub findings: Vec<CritiqueFinding>,
    pub reviewer_provenance: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FeedbackPayload {
    pub decision_id: String,
    pub original_question: String,
    pub response: String,
    pub provenance: String,
    #[serde(default)]
    pub affected_ids: Vec<String>,
    pub unresolved: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ExecutionPayload {
    pub candidate_commit: GitOid,
    pub touched_areas: Vec<RepoRelativePath>,
    #[serde(default)]
    pub addressed_findings: Vec<String>,
    pub implementation_summary: String,
}
