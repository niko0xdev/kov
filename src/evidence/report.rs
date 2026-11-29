use crate::contract::schema::TaskContract;
use crate::error::redact_secrets;
use crate::evidence::ledger::ObligationLedger;
use crate::gate::scope::ScopeCheckReport;
use crate::state::machine::TaskProjection;
use crate::store::sqlite::{StoredFinding, StoredJudgeRun, StoredReceipt};
use crate::types::DeliveryAction;
use chrono::{DateTime, Utc};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct EvidenceBundle {
    pub schema_version: String,
    pub generated_at: DateTime<Utc>,
    pub task_id: String,
    pub state: String,
    pub contract_revision: Option<u64>,
    pub contract_digest: Option<String>,
    pub policy_digest: Option<String>,
    pub base_commit: String,
    pub candidate_commit: Option<String>,
    pub candidate_tree: Option<String>,
    pub delivery_action: DeliveryAction,
    pub approval_id: Option<String>,
    pub approval_trust_class: Option<String>,
    pub local_ready: bool,
    pub merge_allowed: bool,
    pub delivery_outcome: Option<String>,
    pub scope_report: Option<ScopeCheckReport>,
    pub ledger: ObligationLedger,
    pub receipts: Vec<serde_json::Value>,
    pub judge_runs: Vec<serde_json::Value>,
    pub findings: Vec<serde_json::Value>,
    pub unresolved_blocker: Option<String>,
}

#[allow(clippy::too_many_arguments)]
pub fn build_evidence_bundle(
    proj: &TaskProjection,
    contract: Option<&TaskContract>,
    ledger: ObligationLedger,
    scope_report: Option<ScopeCheckReport>,
    receipts: &[StoredReceipt],
    judge_runs: &[StoredJudgeRun],
    findings: &[StoredFinding],
    local_ready: bool,
    merge_allowed: bool,
    delivery_outcome: Option<String>,
    now: DateTime<Utc>,
) -> EvidenceBundle {
    let receipts_json = receipts
        .iter()
        .filter_map(|r| serde_json::to_value(r).ok())
        .collect();
    let judge_json = judge_runs
        .iter()
        .filter_map(|j| serde_json::to_value(j).ok())
        .collect();
    let findings_json = findings
        .iter()
        .filter_map(|f| serde_json::to_value(f).ok())
        .collect();

    EvidenceBundle {
        schema_version: "1.0".to_string(),
        generated_at: now,
        task_id: proj.task_id.to_string(),
        state: proj.state.as_str().to_string(),
        contract_revision: proj.contract_revision.or_else(|| contract.map(|c| c.metadata.revision)),
        contract_digest: proj.active_contract_digest.as_ref().map(|d| d.to_string()),
        policy_digest: proj.active_policy_digest.as_ref().map(|d| d.to_string()),
        base_commit: proj.base_commit.to_string(),
        candidate_commit: proj.candidate_commit.as_ref().map(|c| c.to_string()),
        candidate_tree: proj.candidate_tree.as_ref().map(|t| t.to_string()),
        delivery_action: proj.delivery_action,
        approval_id: proj.approval_id.clone(),
        approval_trust_class: proj.approval_trust_class.map(|t| format!("{t:?}")),
        local_ready,
        merge_allowed,
        delivery_outcome,
        scope_report,
        ledger,
        receipts: receipts_json,
        judge_runs: judge_json,
        findings: findings_json,
        unresolved_blocker: proj.last_blocker_reason.as_deref().map(redact_secrets),
    }
}

pub fn render_evidence_markdown(bundle: &EvidenceBundle) -> String {
    let mut md = String::new();
    md.push_str(&format!("# Kov Evidence Report — {}\n\n", bundle.task_id));
    md.push_str(&format!("- **State:** `{}`\n", bundle.state));
    md.push_str(&format!(
        "- **Contract Revision:** `{}`\n",
        bundle
            .contract_revision
            .map(|r| r.to_string())
            .unwrap_or_else(|| "none".to_string())
    ));
    md.push_str(&format!(
        "- **Contract Digest:** `{}`\n",
        bundle.contract_digest.as_deref().unwrap_or("none")
    ));
    md.push_str(&format!("- **Base Commit:** `{}`\n", bundle.base_commit));
    md.push_str(&format!(
        "- **Candidate Commit:** `{}`\n",
        bundle.candidate_commit.as_deref().unwrap_or("none")
    ));
    md.push_str(&format!(
        "- **Approval:** `{}` ({})\n",
        bundle.approval_id.as_deref().unwrap_or("none"),
        bundle.approval_trust_class.as_deref().unwrap_or("none")
    ));
    md.push_str(&format!("- **Local Ready:** `{}`\n", bundle.local_ready));
    md.push_str(&format!("- **Merge Allowed:** `{}`\n", bundle.merge_allowed));
    md.push_str(&format!(
        "- **Delivery Outcome:** `{}`\n\n",
        bundle.delivery_outcome.as_deref().unwrap_or("pending")
    ));

    if let Some(ref blocker) = bundle.unresolved_blocker {
        md.push_str(&format!("## Blocker\n\n{}\n\n", redact_secrets(blocker)));
    }

    md.push_str("## Obligation Ledger\n\n");
    md.push_str("| Obligation | Mandatory | Checks | Local | Trusted |\n");
    md.push_str("|---|---|---|---|---|\n");
    for row in &bundle.ledger.rows {
        md.push_str(&format!(
            "| `{}` | {} | {} | `{:?}` | `{:?}` |\n",
            row.obligation_id,
            row.mandatory,
            row.checks.join(", "),
            row.local_status,
            row.trusted_status
        ));
    }
    md.push('\n');

    if !bundle.findings.is_empty() {
        md.push_str("## Findings & Rejected Attempts\n\n");
        for f in &bundle.findings {
            let fid = f.get("finding_id").and_then(|v| v.as_str()).unwrap_or("?");
            let attempt = f.get("attempt_no").and_then(|v| v.as_u64()).unwrap_or(0);
            let sev = f.get("severity").and_then(|v| v.as_str()).unwrap_or("?");
            let state = f.get("state").and_then(|v| v.as_str()).unwrap_or("?");
            md.push_str(&format!(
                "- `{fid}` (attempt {attempt}, severity={sev}, state={state})\n"
            ));
        }
        md.push('\n');
    }

    redact_secrets(&md)
}
