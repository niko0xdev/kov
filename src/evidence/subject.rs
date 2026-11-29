use crate::state::machine::compute_subject_digest;
use crate::types::{Digest, GitOid, RepoId, TaskId};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct VerificationSubject {
    pub task_id: TaskId,
    pub contract_revision: u64,
    pub contract_digest: Digest,
    pub policy_digest: Digest,
    pub repository_id: RepoId,
    pub base_commit: GitOid,
    pub candidate_commit: GitOid,
    pub candidate_tree: GitOid,
    pub subject_digest: Digest,
}

impl VerificationSubject {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        task_id: TaskId,
        contract_revision: u64,
        contract_digest: Digest,
        policy_digest: Digest,
        repository_id: RepoId,
        base_commit: GitOid,
        candidate_commit: GitOid,
        candidate_tree: GitOid,
    ) -> Self {
        let subject_digest = compute_subject_digest(
            Some(&contract_digest),
            Some(&policy_digest),
            &candidate_commit,
            &candidate_tree,
        )
        .expect("contract and policy digests present");
        Self {
            task_id,
            contract_revision,
            contract_digest,
            policy_digest,
            repository_id,
            base_commit,
            candidate_commit,
            candidate_tree,
            subject_digest,
        }
    }
}
