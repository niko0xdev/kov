use crate::contract::approval::verify_ed25519_sig;
use crate::contract::canonical::to_canonical_json_bytes;
use crate::contract::schema::RepositoryPolicy;
use crate::error::{KovError, KovResult};
use crate::evidence::subject::VerificationSubject;
use crate::types::{CheckId, CheckResult, Digest, GitOid, ObligationId, RepoId, TaskId, TrustLevel};
use base64::{Engine as _, engine::general_purpose::STANDARD as BASE64};
use chrono::{DateTime, Utc};
use ed25519_dalek::{Signer, SigningKey};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

const RECEIPT_DOMAIN_PREFIX: &[u8] = b"kov-receipt-v1\0";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ReceiptArtifact {
    pub digest: Digest,
    pub media_type: String,
    pub role: String,
}

/// Candidate-bound evidence receipt (§14.3).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EvidenceReceipt {
    pub schema_version: String,
    pub receipt_id: String,
    pub task_id: TaskId,
    pub contract_revision: u64,
    pub contract_digest: Digest,
    pub policy_digest: Digest,
    pub repository_id: RepoId,
    pub base_commit: GitOid,
    pub candidate_commit: GitOid,
    pub candidate_tree: GitOid,
    pub check_id: CheckId,
    pub obligation_ids: Vec<ObligationId>,
    pub verifier_digest: Digest,
    pub suite_digest: Digest,
    pub environment_digest: Digest,
    pub result: CheckResult,
    #[serde(default)]
    pub negative_control_receipt: Option<Digest>,
    pub trust_level: TrustLevel,
    pub issuer_id: String,
    pub ci_run_ref: String,
    pub issued_at: DateTime<Utc>,
    #[serde(default)]
    pub artifacts: Vec<ReceiptArtifact>,
    pub signature_or_authority_ref: String,
}

#[derive(Debug, Serialize)]
struct ReceiptPayloadToSign<'a> {
    schema_version: &'a str,
    receipt_id: &'a str,
    task_id: &'a TaskId,
    contract_revision: u64,
    contract_digest: &'a Digest,
    policy_digest: &'a Digest,
    repository_id: &'a RepoId,
    base_commit: &'a GitOid,
    candidate_commit: &'a GitOid,
    candidate_tree: &'a GitOid,
    check_id: &'a CheckId,
    obligation_ids: &'a [ObligationId],
    verifier_digest: &'a Digest,
    suite_digest: &'a Digest,
    environment_digest: &'a Digest,
    result: CheckResult,
    negative_control_receipt: &'a Option<Digest>,
    trust_level: TrustLevel,
    issuer_id: &'a str,
    ci_run_ref: &'a str,
    issued_at: DateTime<Utc>,
    artifacts: &'a [ReceiptArtifact],
}

impl EvidenceReceipt {
    pub fn canonical_signing_bytes(&self) -> KovResult<Vec<u8>> {
        let payload = ReceiptPayloadToSign {
            schema_version: &self.schema_version,
            receipt_id: &self.receipt_id,
            task_id: &self.task_id,
            contract_revision: self.contract_revision,
            contract_digest: &self.contract_digest,
            policy_digest: &self.policy_digest,
            repository_id: &self.repository_id,
            base_commit: &self.base_commit,
            candidate_commit: &self.candidate_commit,
            candidate_tree: &self.candidate_tree,
            check_id: &self.check_id,
            obligation_ids: &self.obligation_ids,
            verifier_digest: &self.verifier_digest,
            suite_digest: &self.suite_digest,
            environment_digest: &self.environment_digest,
            result: self.result,
            negative_control_receipt: &self.negative_control_receipt,
            trust_level: self.trust_level,
            issuer_id: &self.issuer_id,
            ci_run_ref: &self.ci_run_ref,
            issued_at: self.issued_at,
            artifacts: &self.artifacts,
        };
        let mut msg = Vec::from(RECEIPT_DOMAIN_PREFIX);
        msg.extend_from_slice(&to_canonical_json_bytes(&payload)?);
        Ok(msg)
    }

    pub fn sign_ed25519(&mut self, signing_key: &SigningKey) -> KovResult<()> {
        self.trust_level = TrustLevel::TrustedAttested;
        let msg = self.canonical_signing_bytes()?;
        let sig = signing_key.sign(&msg);
        self.signature_or_authority_ref = format!("ed25519:{}", BASE64.encode(sig.to_bytes()));
        Ok(())
    }

    pub fn digest(&self) -> KovResult<Digest> {
        let bytes = to_canonical_json_bytes(self)?;
        Ok(Digest::from_sha256_bytes(&bytes))
    }

    /// Verifies receipt binding to exact subject and, if trusted, cryptographic CI signature (T30).
    pub fn verify_binding(
        &self,
        subject: &VerificationSubject,
        policy: &RepositoryPolicy,
        require_trusted: bool,
    ) -> KovResult<()> {
        if self.schema_version != "1.0" {
            return Err(KovError::contract_invalid(
                "UNSUPPORTED_RECEIPT_SCHEMA",
                format!("unsupported receipt schema '{}'", self.schema_version),
            ));
        }
        if self.task_id != subject.task_id
            || self.contract_revision != subject.contract_revision
            || self.contract_digest != subject.contract_digest
            || self.policy_digest != subject.policy_digest
            || self.repository_id != subject.repository_id
            || self.base_commit != subject.base_commit
            || self.candidate_commit != subject.candidate_commit
            || self.candidate_tree != subject.candidate_tree
        {
            return Err(KovError::policy_denied(
                "RECEIPT_SUBJECT_MISMATCH",
                format!(
                    "receipt '{}' does not bind current verification subject",
                    self.receipt_id
                ),
            ));
        }
        if require_trusted {
            if self.trust_level != TrustLevel::TrustedAttested {
                return Err(KovError::policy_denied(
                    "LOCAL_RECEIPT_INSUFFICIENT",
                    format!(
                        "receipt '{}' is LocalObserved and cannot authorize trusted CI",
                        self.receipt_id
                    ),
                ));
            }
            let sig_b64 = self
                .signature_or_authority_ref
                .strip_prefix("ed25519:")
                .ok_or_else(|| {
                    KovError::policy_denied(
                        "MISSING_TRUSTED_RECEIPT_SIGNATURE",
                        format!("receipt '{}' lacks ed25519 signature", self.receipt_id),
                    )
                })?;
            let pub_b64 = policy
                .ci_issuer_public_keys
                .get(&self.issuer_id)
                .ok_or_else(|| {
                    KovError::policy_denied(
                        "UNTRUSTED_RECEIPT_ISSUER",
                        format!("unknown CI receipt issuer '{}'", self.issuer_id),
                    )
                })?;
            if policy.revoked_key_ids.contains(&self.issuer_id) {
                return Err(KovError::policy_denied(
                    "RECEIPT_ISSUER_REVOKED",
                    format!("CI issuer '{}' has been revoked", self.issuer_id),
                ));
            }
            verify_ed25519_sig(pub_b64, &self.canonical_signing_bytes()?, sig_b64)?;
        }
        Ok(())
    }
}
