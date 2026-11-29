use crate::contract::schema::TaskContract;
use crate::store::sqlite::{StoredJudgeRun, StoredReceipt};
use crate::types::{CheckResult, Digest, ObligationStatus, TrustLevel};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ObligationLedgerRow {
    pub obligation_id: String,
    pub mandatory: bool,
    pub checks: Vec<String>,
    pub local_status: ObligationStatus,
    pub trusted_status: ObligationStatus,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ObligationLedger {
    pub rows: Vec<ObligationLedgerRow>,
    pub local_all_mandatory_pass: bool,
    pub trusted_all_mandatory_pass: bool,
    pub pending_mandatory_ids: Vec<String>,
}

impl ObligationLedger {
    /// Projects local and trusted obligation statuses strictly from candidate-bound receipts and judge runs (§12.2 / T17).
    pub fn evaluate(
        contract: &TaskContract,
        current_subject_digest: Option<&Digest>,
        receipts: &[StoredReceipt],
        judge_runs: &[StoredJudgeRun],
    ) -> Self {
        let mut latest_local_check: HashMap<&str, (CheckResult, bool)> = HashMap::new();
        let mut latest_trusted_check: HashMap<&str, (CheckResult, bool)> = HashMap::new();

        for r in receipts {
            let is_current = current_subject_digest
                .map(|s| s.as_str() == r.subject_digest)
                .unwrap_or(false);

            latest_local_check.insert(r.check_id.as_str(), (r.result, is_current));
            if r.trust_class == TrustLevel::TrustedAttested {
                latest_trusted_check.insert(r.check_id.as_str(), (r.result, is_current));
            }
        }

        // Map soft rubric checks from latest judge runs if present
        let mut local_judge_status: Option<(bool, bool)> = None;
        let mut trusted_judge_status: Option<(bool, bool)> = None;
        for j in judge_runs {
            let is_current = current_subject_digest
                .map(|s| s.as_str() == j.subject_digest)
                .unwrap_or(false);
            let passed = j.result == "PASS";
            if local_judge_status.is_none() {
                local_judge_status = Some((passed, is_current));
            }
            if j.trust_class == TrustLevel::TrustedAttested && trusted_judge_status.is_none() {
                trusted_judge_status = Some((passed, is_current));
            }
        }

        let soft_ids: Vec<&str> = contract
            .soft_gates
            .rubric
            .iter()
            .map(|r| r.id.as_str())
            .collect();

        // Collect all obligations
        let mut all_obs: Vec<(String, bool, Vec<String>)> = Vec::new();
        for req in &contract.requirements {
            for ac in &req.acceptance {
                all_obs.push((
                    ac.id.to_string(),
                    req.mandatory,
                    ac.checks.iter().map(ToString::to_string).collect(),
                ));
            }
        }
        for inv in &contract.invariants {
            all_obs.push((
                inv.id.to_string(),
                inv.mandatory,
                inv.checks.iter().map(ToString::to_string).collect(),
            ));
        }
        for con in &contract.constraints {
            all_obs.push((
                con.id.to_string(),
                con.mandatory,
                con.checks.iter().map(ToString::to_string).collect(),
            ));
        }

        let mut rows = Vec::new();
        let mut local_all_mandatory_pass = true;
        let mut trusted_all_mandatory_pass = true;
        let mut pending_mandatory_ids = Vec::new();

        for (ob_id, mandatory, checks) in all_obs {
            let local_status = eval_checks_conjunction(
                &checks,
                &soft_ids,
                &latest_local_check,
                local_judge_status,
            );
            let trusted_status = eval_checks_conjunction(
                &checks,
                &soft_ids,
                &latest_trusted_check,
                trusted_judge_status,
            );

            if mandatory {
                if local_status != ObligationStatus::Pass {
                    local_all_mandatory_pass = false;
                    pending_mandatory_ids.push(ob_id.clone());
                }
                if trusted_status != ObligationStatus::Pass {
                    trusted_all_mandatory_pass = false;
                }
            }

            rows.push(ObligationLedgerRow {
                obligation_id: ob_id,
                mandatory,
                checks,
                local_status,
                trusted_status,
            });
        }

        Self {
            rows,
            local_all_mandatory_pass,
            trusted_all_mandatory_pass,
            pending_mandatory_ids,
        }
    }

    pub fn counts_summary(&self) -> BTreeMap<String, usize> {
        let mut m = BTreeMap::new();
        let total = self.rows.len();
        let local_pass = self
            .rows
            .iter()
            .filter(|r| r.local_status == ObligationStatus::Pass)
            .count();
        let trusted_pass = self
            .rows
            .iter()
            .filter(|r| r.trusted_status == ObligationStatus::Pass)
            .count();
        m.insert("total".to_string(), total);
        m.insert("local_pass".to_string(), local_pass);
        m.insert("trusted_pass".to_string(), trusted_pass);
        m
    }
}

fn eval_checks_conjunction(
    checks: &[String],
    soft_ids: &[&str],
    receipts: &HashMap<&str, (CheckResult, bool)>,
    judge_status: Option<(bool, bool)>,
) -> ObligationStatus {
    if checks.is_empty() {
        return ObligationStatus::Pending;
    }
    let mut any_stale = false;
    let mut any_pending = false;
    let mut any_blocked = false;
    let mut any_inconclusive = false;

    for chk in checks {
        if soft_ids.contains(&chk.as_str()) {
            match judge_status {
                None => any_pending = true,
                Some((_, false)) => any_stale = true,
                Some((false, true)) => return ObligationStatus::Fail,
                Some((true, true)) => {}
            }
            continue;
        }
        match receipts.get(chk.as_str()) {
            None => any_pending = true,
            Some((_, false)) => any_stale = true,
            Some((CheckResult::Fail, true)) => return ObligationStatus::Fail,
            Some((CheckResult::Blocked, true)) => any_blocked = true,
            Some((CheckResult::Inconclusive, true)) => any_inconclusive = true,
            Some((CheckResult::NotRun, true)) => any_pending = true,
            Some((CheckResult::Pass, true)) => {}
        }
    }

    if any_blocked {
        ObligationStatus::Blocked
    } else if any_inconclusive {
        ObligationStatus::Inconclusive
    } else if any_stale {
        ObligationStatus::Stale
    } else if any_pending {
        ObligationStatus::Pending
    } else {
        ObligationStatus::Pass
    }
}
