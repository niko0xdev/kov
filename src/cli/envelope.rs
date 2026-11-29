use crate::gate::scope::ScopeCheckReport;
use crate::state::machine::TaskState;
use crate::state::next::{ActionDetails, NextAction};
use crate::types::CheckResult;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct GateOutcomeSummary {
    pub id: String,
    pub result: CheckResult,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i32>,
    pub duration_ms: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub negative_control: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error_hash: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub artifact_ref: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct FindingSummary {
    pub id: String,
    pub check_id: String,
    pub obligation_ids: Vec<String>,
    pub category: String,
    pub summary: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub artifact_ref: Option<String>,
}

/// Stable versioned JSON CLI envelope (§8.3).
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct CliEnvelope {
    pub protocol_version: String,
    pub command: String,
    pub request_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub task_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub revision: Option<u64>,
    pub status: String,
    pub reason_code: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub state: Option<TaskState>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub contract_digest: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub candidate_sha: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub iteration: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_iterations: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_action: Option<NextAction>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub action_details: Option<ActionDetails>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scope_check: Option<ScopeCheckReport>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub gates: Vec<GateOutcomeSummary>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub findings: Vec<FindingSummary>,
    pub local_ready: bool,
    pub merge_allowed: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub delivery_outcome: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub observed_scm_status: Option<serde_json::Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data: Option<serde_json::Value>,
}
