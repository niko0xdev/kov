use crate::contract::canonical::to_canonical_json_bytes;
use crate::contract::schema::{RepositoryPolicy, TaskContract};
use crate::error::{KovError, KovResult};
use crate::types::{ActorId, DeliveryAction, Digest, GitOid, RepoId, TaskId};
use base64::{Engine as _, engine::general_purpose::STANDARD as BASE64};
use chrono::{DateTime, Utc};
use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

const APPROVAL_DOMAIN_PREFIX: &[u8] = b"kov-approval-v1\0";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalAction {
    Execute,
    CreateReadyPr,
    AutoMerge,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalTrustClass {
    LocalConfirmed,
    TrustedAuthenticated,
}

/// Authenticated or local human approval record (§6.2).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ApprovalRecord {
    pub schema_version: String,
    pub approval_id: String,
    pub task_id: TaskId,
    pub contract_revision: u64,
    pub contract_digest: Digest,
    pub policy_digest: Digest,
    pub repository_id: RepoId,
    pub target_branch: String,
    pub base_commit: GitOid,
    pub approver_id: ActorId,
    pub authority_id: String,
    pub authorized_actions: Vec<ApprovalAction>,
    pub issued_at: DateTime<Utc>,
    pub expires_at: DateTime<Utc>,
    pub signature_or_authority_ref: String,
}

#[derive(Debug, Serialize)]
struct ApprovalPayloadToSign<'a> {
    schema_version: &'a str,
    approval_id: &'a str,
    task_id: &'a TaskId,
    contract_revision: u64,
    contract_digest: &'a Digest,
    policy_digest: &'a Digest,
    repository_id: &'a RepoId,
    target_branch: &'a str,
    base_commit: &'a GitOid,
    approver_id: &'a ActorId,
    authority_id: &'a str,
    authorized_actions: &'a [ApprovalAction],
    issued_at: DateTime<Utc>,
    expires_at: DateTime<Utc>,
}

impl ApprovalRecord {
    pub fn canonical_signing_bytes(&self) -> KovResult<Vec<u8>> {
        let payload = ApprovalPayloadToSign {
            schema_version: &self.schema_version,
            approval_id: &self.approval_id,
            task_id: &self.task_id,
            contract_revision: self.contract_revision,
            contract_digest: &self.contract_digest,
            policy_digest: &self.policy_digest,
            repository_id: &self.repository_id,
            target_branch: &self.target_branch,
            base_commit: &self.base_commit,
            approver_id: &self.approver_id,
            authority_id: &self.authority_id,
            authorized_actions: &self.authorized_actions,
            issued_at: self.issued_at,
            expires_at: self.expires_at,
        };
        let mut msg = Vec::from(APPROVAL_DOMAIN_PREFIX);
        msg.extend_from_slice(&to_canonical_json_bytes(&payload)?);
        Ok(msg)
    }

    /// Signs this approval record with an Ed25519 private key (`ed25519:<base64>`).
    pub fn sign_ed25519(&mut self, signing_key: &SigningKey) -> KovResult<()> {
        let msg = self.canonical_signing_bytes()?;
        let sig = signing_key.sign(&msg);
        self.signature_or_authority_ref = format!("ed25519:{}", BASE64.encode(sig.to_bytes()));
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct VerifiedApproval {
    pub approval_id: String,
    pub trust_class: ApprovalTrustClass,
    pub contract_digest: Digest,
    pub policy_digest: Digest,
    pub approver_id: ActorId,
    pub authorized_actions: Vec<ApprovalAction>,
    pub expires_at: DateTime<Utc>,
}

pub struct ApprovalVerifier;

impl ApprovalVerifier {
    /// Verifies an approval record against the exact contract snapshot, policy, and current time.
    /// When `require_trusted` is true (e.g., trusted CI / auto_merge), local-only confirmations
    /// and unknown/unpinned signatures are strictly rejected.
    pub fn verify(
        contract: &TaskContract,
        contract_digest: &Digest,
        policy: &RepositoryPolicy,
        approval: &ApprovalRecord,
        now: DateTime<Utc>,
        require_trusted: bool,
    ) -> KovResult<VerifiedApproval> {
        if approval.schema_version != "1.0" {
            return Err(KovError::contract_invalid(
                "UNSUPPORTED_APPROVAL_SCHEMA",
                format!("unsupported approval schema '{}'", approval.schema_version),
            ));
        }
        if approval.task_id != contract.metadata.task_id {
            return Err(KovError::contract_invalid(
                "APPROVAL_TASK_MISMATCH",
                "approval task_id does not match contract",
            ));
        }
        if approval.contract_revision != contract.metadata.revision {
            return Err(KovError::contract_invalid(
                "APPROVAL_REVISION_MISMATCH",
                "approval contract_revision does not match contract",
            ));
        }
        if &approval.contract_digest != contract_digest {
            return Err(KovError::contract_invalid(
                "APPROVAL_DIGEST_MISMATCH",
                format!(
                    "approval contract_digest {} != {}",
                    approval.contract_digest, contract_digest
                ),
            ));
        }
        let policy_digest = policy.policy_digest()?;
        if approval.policy_digest != policy_digest {
            return Err(KovError::policy_denied(
                "APPROVAL_POLICY_MISMATCH",
                format!(
                    "approval policy_digest {} != active policy {}",
                    approval.policy_digest, policy_digest
                ),
            ));
        }
        if approval.repository_id != contract.repository.id
            || approval.target_branch != contract.repository.target_branch
            || approval.base_commit != contract.repository.base_commit
        {
            return Err(KovError::contract_invalid(
                "APPROVAL_REPO_BINDING_MISMATCH",
                "approval repository/branch/base_commit does not match contract",
            ));
        }
        if policy.revoked_approval_ids.contains(&approval.approval_id) {
            return Err(KovError::policy_denied(
                "APPROVAL_REVOKED",
                format!("approval '{}' has been revoked", approval.approval_id),
            ));
        }
        if policy.revoked_key_ids.contains(&approval.authority_id) {
            return Err(KovError::policy_denied(
                "AUTHORITY_KEY_REVOKED",
                format!("authority '{}' has been revoked", approval.authority_id),
            ));
        }
        if approval.expires_at <= now || approval.issued_at > approval.expires_at {
            return Err(KovError::contract_invalid(
                "APPROVAL_EXPIRED",
                "approval is expired or has invalid timestamps",
            ));
        }
        if !approval.authorized_actions.contains(&ApprovalAction::Execute) {
            return Err(KovError::policy_denied(
                "APPROVAL_MISSING_EXECUTE",
                "approval does not authorize execute",
            ));
        }
        if contract.on_pass.action == DeliveryAction::AutoMerge
            && !approval
                .authorized_actions
                .contains(&ApprovalAction::AutoMerge)
        {
            return Err(KovError::policy_denied(
                "AUTO_MERGE_NOT_AUTHORIZED",
                "approval does not authorize auto_merge",
            ));
        }
        if contract.on_pass.action == DeliveryAction::CreateReadyPr
            && !approval
                .authorized_actions
                .contains(&ApprovalAction::CreateReadyPr)
            && !approval
                .authorized_actions
                .contains(&ApprovalAction::AutoMerge)
        {
            return Err(KovError::policy_denied(
                "PR_DELIVERY_NOT_AUTHORIZED",
                "approval does not authorize create_ready_pr",
            ));
        }

        // Verify cryptographic signature if present, or local confirmation if allowed.
        let trust_class = if let Some(sig_b64) = approval
            .signature_or_authority_ref
            .strip_prefix("ed25519:")
        {
            let pub_b64 = policy
                .approver_public_keys
                .get(&approval.authority_id)
                .ok_or_else(|| {
                    KovError::policy_denied(
                        "UNKNOWN_APPROVAL_AUTHORITY",
                        format!("unknown authority_id '{}'", approval.authority_id),
                    )
                })?;
            verify_ed25519_sig(pub_b64, &approval.canonical_signing_bytes()?, sig_b64)?;
            ApprovalTrustClass::TrustedAuthenticated
        } else if approval.signature_or_authority_ref == "local-confirmation" {
            if require_trusted || contract.on_pass.action == DeliveryAction::AutoMerge {
                return Err(KovError::policy_denied(
                    "LOCAL_APPROVAL_INSUFFICIENT",
                    "local approval cannot satisfy trusted CI or auto_merge policy",
                ));
            }
            ApprovalTrustClass::LocalConfirmed
        } else {
            return Err(KovError::policy_denied(
                "UNTRUSTED_APPROVAL_SIGNATURE",
                "unrecognized approval signature or authority reference",
            ));
        };

        Ok(VerifiedApproval {
            approval_id: approval.approval_id.clone(),
            trust_class,
            contract_digest: approval.contract_digest.clone(),
            policy_digest: approval.policy_digest.clone(),
            approver_id: approval.approver_id.clone(),
            authorized_actions: approval.authorized_actions.clone(),
            expires_at: approval.expires_at,
        })
    }
}

pub fn verify_ed25519_sig(pub_b64: &str, message: &[u8], sig_b64: &str) -> KovResult<()> {
    let pub_bytes = BASE64.decode(pub_b64.trim()).map_err(|e| {
        KovError::policy_denied("INVALID_PUBLIC_KEY", format!("base64 error: {e}"))
    })?;
    let pub_arr: [u8; 32] = pub_bytes.try_into().map_err(|_| {
        KovError::policy_denied("INVALID_PUBLIC_KEY", "Ed25519 public key must be 32 bytes")
    })?;
    let vk = VerifyingKey::from_bytes(&pub_arr)
        .map_err(|e| KovError::policy_denied("INVALID_PUBLIC_KEY", e.to_string()))?;

    let sig_bytes = BASE64.decode(sig_b64.trim()).map_err(|e| {
        KovError::policy_denied("INVALID_SIGNATURE", format!("base64 error: {e}"))
    })?;
    let sig_arr: [u8; 64] = sig_bytes.try_into().map_err(|_| {
        KovError::policy_denied("INVALID_SIGNATURE", "Ed25519 signature must be 64 bytes")
    })?;
    let sig = Signature::from_bytes(&sig_arr);

    vk.verify(message, &sig).map_err(|_| {
        KovError::policy_denied(
            "SIGNATURE_VERIFICATION_FAILED",
            "Ed25519 signature verification failed",
        )
    })
}
