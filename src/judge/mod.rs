use crate::contract::approval::verify_ed25519_sig;
use crate::contract::canonical::{canonical_digest, rubric_digest, to_canonical_json_bytes};
use crate::contract::schema::{RepositoryPolicy, TaskContract};
use crate::error::{KovError, KovResult};
use crate::types::{CheckId, Digest, GitOid, TaskId, TrustLevel};
use base64::{Engine as _, engine::general_purpose::STANDARD as BASE64};
use chrono::{DateTime, Utc};
use ed25519_dalek::{Signer, SigningKey};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

const JUDGE_DOMAIN_PREFIX: &[u8] = b"kov-judge-v1\0";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum RubricVerdictStatus {
    Pass,
    Fail,
    Inconclusive,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ReviewerIdentity {
    pub identity: String,
    pub host: String,
    pub model: String,
    pub session_ref: String,
    #[serde(default)]
    pub authority_ref: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RubricResultItem {
    pub id: CheckId,
    pub result: RubricVerdictStatus,
    #[serde(default)]
    pub evidence_refs: Vec<String>,
    #[serde(default)]
    pub source_refs: Vec<String>,
    pub rationale: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct JudgeFinding {
    pub id: String,
    pub rubric_id: CheckId,
    pub severity: String,
    pub summary: String,
}

/// Independent judge verdict schema (§14.2).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct JudgeVerdict {
    pub schema_version: String,
    pub task_id: TaskId,
    pub contract_digest: Digest,
    pub policy_digest: Digest,
    pub candidate_commit: GitOid,
    pub candidate_tree: GitOid,
    pub rubric_digest: Digest,
    pub reviewer: ReviewerIdentity,
    pub rubric_results: Vec<RubricResultItem>,
    #[serde(default)]
    pub findings: Vec<JudgeFinding>,
    pub issued_at: DateTime<Utc>,
}

#[derive(Debug, Serialize)]
struct JudgeSignPayload<'a> {
    schema_version: &'a str,
    task_id: &'a TaskId,
    contract_digest: &'a Digest,
    policy_digest: &'a Digest,
    candidate_commit: &'a GitOid,
    candidate_tree: &'a GitOid,
    rubric_digest: &'a Digest,
    reviewer_identity: &'a str,
    reviewer_host: &'a str,
    reviewer_model: &'a str,
    reviewer_session_ref: &'a str,
    rubric_results: &'a [RubricResultItem],
    findings: &'a [JudgeFinding],
    issued_at: DateTime<Utc>,
}

impl JudgeVerdict {
    pub fn canonical_signing_bytes(&self) -> KovResult<Vec<u8>> {
        let payload = JudgeSignPayload {
            schema_version: &self.schema_version,
            task_id: &self.task_id,
            contract_digest: &self.contract_digest,
            policy_digest: &self.policy_digest,
            candidate_commit: &self.candidate_commit,
            candidate_tree: &self.candidate_tree,
            rubric_digest: &self.rubric_digest,
            reviewer_identity: &self.reviewer.identity,
            reviewer_host: &self.reviewer.host,
            reviewer_model: &self.reviewer.model,
            reviewer_session_ref: &self.reviewer.session_ref,
            rubric_results: &self.rubric_results,
            findings: &self.findings,
            issued_at: self.issued_at,
        };
        let mut msg = Vec::from(JUDGE_DOMAIN_PREFIX);
        msg.extend_from_slice(&to_canonical_json_bytes(&payload)?);
        Ok(msg)
    }

    pub fn sign_ed25519(&mut self, signing_key: &SigningKey) -> KovResult<()> {
        let msg = self.canonical_signing_bytes()?;
        let sig = signing_key.sign(&msg);
        self.reviewer.authority_ref = Some(format!("ed25519:{}", BASE64.encode(sig.to_bytes())));
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ValidatedJudgeObservation {
    pub judge_record_digest: Digest,
    pub trust_class: TrustLevel,
    pub overall_passed: bool,
    pub passed_rubric_ids: Vec<String>,
    pub failed_rubric_ids: Vec<String>,
    pub inconclusive_rubric_ids: Vec<String>,
    pub findings: Vec<JudgeFinding>,
}

pub struct JudgeValidator;

impl JudgeValidator {
    /// Validates judge verdict binding, completeness, conjunctive mandatory evaluation, and provenance (§14 / T18–T19).
    pub fn validate(
        verdict: &JudgeVerdict,
        contract: &TaskContract,
        contract_digest: &Digest,
        policy: &RepositoryPolicy,
        expected_commit: &GitOid,
        expected_tree: &GitOid,
        require_trusted_provenance: bool,
    ) -> KovResult<ValidatedJudgeObservation> {
        if verdict.schema_version != "1.0" {
            return Err(KovError::contract_invalid(
                "UNSUPPORTED_JUDGE_SCHEMA",
                format!("unsupported judge schema version '{}'", verdict.schema_version),
            ));
        }
        if verdict.task_id != contract.metadata.task_id {
            return Err(KovError::gate_failed(
                "JUDGE_TASK_MISMATCH",
                "judge verdict task_id does not match contract",
            ));
        }
        if &verdict.contract_digest != contract_digest {
            return Err(KovError::gate_failed(
                "JUDGE_CONTRACT_MISMATCH",
                "judge verdict contract_digest does not match active contract",
            ));
        }
        let policy_digest = policy.policy_digest()?;
        if verdict.policy_digest != policy_digest {
            return Err(KovError::gate_failed(
                "JUDGE_POLICY_MISMATCH",
                "judge verdict policy_digest does not match active policy",
            ));
        }
        if &verdict.candidate_commit != expected_commit || &verdict.candidate_tree != expected_tree
        {
            return Err(KovError::gate_failed(
                "JUDGE_CANDIDATE_MISMATCH",
                "judge verdict binds stale or mismatched candidate commit/tree",
            ));
        }
        let expected_rubric_digest = rubric_digest(contract)?;
        if verdict.rubric_digest != expected_rubric_digest {
            return Err(KovError::gate_failed(
                "JUDGE_RUBRIC_MISMATCH",
                "judge verdict rubric_digest does not match contract rubric",
            ));
        }
        if verdict.reviewer.identity.trim().is_empty()
            || verdict.reviewer.identity.contains('<')
            || verdict.reviewer.model.trim().is_empty()
        {
            return Err(KovError::gate_failed(
                "INVALID_REVIEWER_PROVENANCE",
                "reviewer identity/model missing or placeholder",
            ));
        }

        // Check rubric completeness: every rubric item present once, no duplicates, no unknowns.
        let expected_items: HashMap<&str, bool> = contract
            .soft_gates
            .rubric
            .iter()
            .map(|r| (r.id.as_str(), r.mandatory))
            .collect();
        let mut seen = HashSet::new();
        let mut passed_ids = Vec::new();
        let mut failed_ids = Vec::new();
        let mut inconclusive_ids = Vec::new();

        for item in &verdict.rubric_results {
            let id = item.id.as_str();
            if !seen.insert(id) {
                return Err(KovError::gate_failed(
                    "DUPLICATE_RUBRIC_RESULT",
                    format!("duplicate rubric result for '{id}'"),
                ));
            }
            if !expected_items.contains_key(id) {
                return Err(KovError::gate_failed(
                    "UNKNOWN_RUBRIC_RESULT",
                    format!("unexpected rubric item '{id}'"),
                ));
            }
            match item.result {
                RubricVerdictStatus::Pass => passed_ids.push(id.to_string()),
                RubricVerdictStatus::Fail => failed_ids.push(id.to_string()),
                RubricVerdictStatus::Inconclusive => inconclusive_ids.push(id.to_string()),
            }
        }
        for exp_id in expected_items.keys() {
            if !seen.contains(exp_id) {
                return Err(KovError::gate_failed(
                    "MISSING_RUBRIC_RESULT",
                    format!("missing mandatory/expected rubric item '{exp_id}'"),
                ));
            }
        }

        // Contradictory findings check: a PASS item cannot have a blocking finding on the same rubric_id.
        for f in &verdict.findings {
            let sev = f.severity.to_ascii_lowercase();
            if matches!(sev.as_str(), "high" | "critical" | "blocking")
                && passed_ids.iter().any(|p| p == f.rubric_id.as_str())
            {
                return Err(KovError::gate_failed(
                    "CONTRADICTORY_RUBRIC_RESULT",
                    format!(
                        "rubric '{}' marked PASS despite {} finding '{}'",
                        f.rubric_id, f.severity, f.id
                    ),
                ));
            }
        }

        // Verify cryptographic provenance if present
        let trust_class = match verdict.reviewer.authority_ref.as_deref() {
            Some(auth) if auth.starts_with("ed25519:") => {
                let sig_b64 = auth.strip_prefix("ed25519:").unwrap_or("");
                let pub_b64 = policy
                    .reviewer_public_keys
                    .get(&verdict.reviewer.identity)
                    .ok_or_else(|| {
                        KovError::policy_denied(
                            "UNTRUSTED_REVIEWER_IDENTITY",
                            format!(
                                "reviewer '{}' is not pinned in policy.reviewer_public_keys",
                                verdict.reviewer.identity
                            ),
                        )
                    })?;
                if policy.revoked_key_ids.contains(&verdict.reviewer.identity) {
                    return Err(KovError::policy_denied(
                        "REVIEWER_KEY_REVOKED",
                        format!("reviewer '{}' key has been revoked", verdict.reviewer.identity),
                    ));
                }
                verify_ed25519_sig(pub_b64, &verdict.canonical_signing_bytes()?, sig_b64)?;
                TrustLevel::TrustedAttested
            }
            _ => {
                if require_trusted_provenance {
                    return Err(KovError::policy_denied(
                        "UNAUTHENTICATED_JUDGE_VERDICT",
                        "trusted context requires authenticated Ed25519 reviewer provenance",
                    ));
                }
                TrustLevel::LocalObserved
            }
        };

        // Conjunctive mandatory evaluation (no average score bypass).
        let mandatory_failed = verdict.rubric_results.iter().any(|r| {
            expected_items.get(r.id.as_str()).copied().unwrap_or(false)
                && r.result != RubricVerdictStatus::Pass
        });

        let overall_passed = !mandatory_failed;
        let judge_record_digest = canonical_digest(verdict)?;

        Ok(ValidatedJudgeObservation {
            judge_record_digest,
            trust_class,
            overall_passed,
            passed_rubric_ids: passed_ids,
            failed_rubric_ids: failed_ids,
            inconclusive_rubric_ids: inconclusive_ids,
            findings: verdict.findings.clone(),
        })
    }
}
