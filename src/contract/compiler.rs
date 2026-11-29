use crate::contract::canonical::{canonical_digest, to_canonical_json_bytes};
use crate::contract::schema::{RepositoryPolicy, TaskContract};
use crate::contract::validation::{PhaseReadinessContext, ReadinessReport, validate_contract};
use crate::contract::yaml::parse_yaml_strict;
use crate::error::{KovError, KovResult};
use crate::types::Digest;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ContractSnapshot {
    pub contract: TaskContract,
    pub canonical_json: String,
    pub canonical_digest: Digest,
    pub raw_digest: Digest,
    pub policy_digest: Digest,
}

/// Compiles and validates YAML task contracts into immutable canonical snapshots (§5–§6).
pub struct ContractCompiler;

impl ContractCompiler {
    pub fn parse_yaml(raw_yaml: &str) -> KovResult<TaskContract> {
        parse_yaml_strict::<TaskContract>(raw_yaml)
    }

    pub fn validate(
        draft: &TaskContract,
        policy: &RepositoryPolicy,
        phase_ctx: Option<&PhaseReadinessContext>,
    ) -> ReadinessReport {
        validate_contract(draft, policy, phase_ctx)
    }

    pub fn compile(
        raw_yaml: &str,
        policy: &RepositoryPolicy,
        phase_ctx: Option<&PhaseReadinessContext>,
    ) -> KovResult<ContractSnapshot> {
        let contract = Self::parse_yaml(raw_yaml)?;
        let report = Self::validate(&contract, policy, phase_ctx);
        if !report.ready {
            let summary = report
                .blocking_issues
                .iter()
                .map(|i| format!("{}: {}", i.code, i.message))
                .collect::<Vec<_>>()
                .join("; ");
            return Err(KovError::contract_invalid("READINESS_FAILED", summary));
        }

        let canonical_bytes = to_canonical_json_bytes(&contract)?;
        let canonical_json = String::from_utf8(canonical_bytes.clone()).map_err(|e| {
            KovError::contract_invalid("CANONICALIZATION_ERROR", e.to_string())
        })?;
        let canonical_digest = Digest::from_sha256_bytes(&canonical_bytes);
        let raw_digest = Digest::from_sha256_bytes(raw_yaml.as_bytes());
        let policy_digest = policy.policy_digest()?;

        Ok(ContractSnapshot {
            contract,
            canonical_json,
            canonical_digest,
            raw_digest,
            policy_digest,
        })
    }

    pub fn compile_struct(
        contract: TaskContract,
        raw_bytes: &[u8],
        policy: &RepositoryPolicy,
    ) -> KovResult<ContractSnapshot> {
        let report = Self::validate(&contract, policy, None);
        if !report.ready {
            let summary = report
                .blocking_issues
                .iter()
                .map(|i| format!("{}: {}", i.code, i.message))
                .collect::<Vec<_>>()
                .join("; ");
            return Err(KovError::contract_invalid("READINESS_FAILED", summary));
        }
        let canonical_bytes = to_canonical_json_bytes(&contract)?;
        let canonical_json = String::from_utf8(canonical_bytes.clone()).map_err(|e| {
            KovError::contract_invalid("CANONICALIZATION_ERROR", e.to_string())
        })?;
        let canonical_digest = canonical_digest(&contract)?;
        let raw_digest = Digest::from_sha256_bytes(raw_bytes);
        let policy_digest = policy.policy_digest()?;

        Ok(ContractSnapshot {
            contract,
            canonical_json,
            canonical_digest,
            raw_digest,
            policy_digest,
        })
    }
}
