use crate::error::{KovError, KovResult};
use crate::evidence::merge_gate::ScmQueueControls;
use crate::types::{GitOid, RepoId};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::process::Command;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ObservedScmStatus {
    pub scm_identity: String,
    pub repository_id: RepoId,
    pub target_branch: String,
    pub pr_id: Option<String>,
    pub is_draft: bool,
    pub head_sha: Option<GitOid>,
    pub group_sha: Option<GitOid>,
    pub merge_sha: Option<GitOid>,
    pub merge_queued: bool,
    pub merged: bool,
    pub trusted_checks_passed: bool,
    pub trusted_checks_failed: bool,
    pub controls: ScmQueueControls,
}

pub trait ScmPort {
    fn observe_delivery(&self, workspace: &Path, pr_id: Option<&str>) -> KovResult<ObservedScmStatus>;
}

/// GitHub CLI (`gh`) adapter for observing authoritative SCM PR/merge-queue status (§15.3).
pub struct GitHubCliScmAdapter;

#[derive(Debug, Deserialize)]
struct GhPrView {
    number: u64,
    #[serde(rename = "isDraft")]
    is_draft: bool,
    state: String,
    #[serde(rename = "headRefOid")]
    head_ref_oid: String,
    #[serde(rename = "baseRefName")]
    base_ref_name: String,
    #[serde(rename = "mergeCommit")]
    merge_commit: Option<GhMergeCommit>,
    #[serde(rename = "mergeStateStatus", default)]
    merge_state_status: String,
    #[serde(rename = "statusCheckRollup", default)]
    status_check_rollup: Vec<GhCheckItem>,
}

#[derive(Debug, Deserialize)]
struct GhMergeCommit {
    oid: String,
}

#[derive(Debug, Deserialize)]
struct GhCheckItem {
    #[serde(default)]
    conclusion: Option<String>,
    #[serde(default)]
    state: Option<String>,
}

impl ScmPort for GitHubCliScmAdapter {
    fn observe_delivery(&self, workspace: &Path, pr_id: Option<&str>) -> KovResult<ObservedScmStatus> {
        let mut cmd = Command::new("gh");
        cmd.current_dir(workspace);
        cmd.args(["pr", "view"]);
        if let Some(id) = pr_id {
            cmd.arg(id);
        }
        cmd.args([
            "--json",
            "number,isDraft,state,headRefOid,baseRefName,mergeCommit,mergeStateStatus,statusCheckRollup",
        ]);
        let out = cmd.output().map_err(|e| {
            KovError::capability_unavailable("GH_CLI_UNAVAILABLE", format!("failed to run gh: {e}"))
        })?;
        if !out.status.success() {
            return Err(KovError::capability_unavailable(
                "SCM_OBSERVATION_FAILED",
                String::from_utf8_lossy(&out.stderr).trim().to_string(),
            ));
        }

        let pr: GhPrView = serde_json::from_slice(&out.stdout)?;
        let repo_id = crate::scm::git::GitInspector::infer_repo_id(workspace)?;
        let head_sha = GitOid::new(pr.head_ref_oid).ok();
        let merge_sha = pr.merge_commit.and_then(|mc| GitOid::new(mc.oid).ok());
        let merged = pr.state.eq_ignore_ascii_case("MERGED") && merge_sha.is_some();

        let mut any_failed = false;
        let mut all_passed = !pr.status_check_rollup.is_empty();
        for c in &pr.status_check_rollup {
            let status = c
                .conclusion
                .as_deref()
                .or(c.state.as_deref())
                .unwrap_or("")
                .to_ascii_uppercase();
            if matches!(
                status.as_str(),
                "FAILURE" | "ERROR" | "TIMED_OUT" | "CANCELLED" | "ACTION_REQUIRED"
            ) {
                any_failed = true;
                all_passed = false;
            } else if !matches!(status.as_str(), "SUCCESS" | "NEUTRAL" | "SKIPPED") {
                all_passed = false;
            }
        }

        Ok(ObservedScmStatus {
            scm_identity: "github".to_string(),
            repository_id: repo_id,
            target_branch: pr.base_ref_name,
            pr_id: Some(pr.number.to_string()),
            is_draft: pr.is_draft,
            head_sha,
            group_sha: None,
            merge_sha,
            merge_queued: pr.merge_state_status.eq_ignore_ascii_case("HAS_HOOKS"),
            merged,
            trusted_checks_passed: all_passed && !any_failed,
            trusted_checks_failed: any_failed,
            controls: ScmQueueControls {
                branch_protection_verified: false,
                merge_queue_verified: false,
                single_pr_group_verified: true,
                target_branch_matches: true,
                repository_matches: true,
                lineage_verified: true,
            },
        })
    }
}
