use crate::contract::schema::TaskContract;
use crate::error::{KovError, KovResult};
use crate::types::Digest;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Serializes any `Serialize` value using RFC 8785 JSON Canonicalization Scheme (JCS).
pub fn to_canonical_json_bytes<T: Serialize>(value: &T) -> KovResult<Vec<u8>> {
    serde_jcs::to_vec(value).map_err(|e| {
        KovError::contract_invalid("CANONICALIZATION_ERROR", format!("JCS failed: {e}"))
    })
}

pub fn to_canonical_json_string<T: Serialize>(value: &T) -> KovResult<String> {
    let bytes = to_canonical_json_bytes(value)?;
    String::from_utf8(bytes).map_err(|e| {
        KovError::contract_invalid("CANONICALIZATION_ERROR", format!("UTF-8 error: {e}"))
    })
}

pub fn canonical_digest<T: Serialize>(value: &T) -> KovResult<Digest> {
    let bytes = to_canonical_json_bytes(value)?;
    Ok(Digest::from_sha256_bytes(&bytes))
}

pub fn rubric_digest(contract: &TaskContract) -> KovResult<Digest> {
    canonical_digest(&contract.soft_gates.rubric)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SemanticChange {
    pub area: String,
    pub item_id: String,
    pub change_kind: String,
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ContractDiff {
    pub from_revision: u64,
    pub to_revision: u64,
    pub from_digest: Digest,
    pub to_digest: Digest,
    pub policy_or_risk_impact: bool,
    pub changes: Vec<SemanticChange>,
}

/// Computes a structured semantic diff between two revisions of a TaskContract (§4.4).
pub fn diff_contracts(from: &TaskContract, to: &TaskContract) -> KovResult<ContractDiff> {
    let from_digest = canonical_digest(from)?;
    let to_digest = canonical_digest(to)?;
    let mut changes = Vec::new();
    let mut policy_or_risk_impact = false;

    if from.intent != to.intent {
        changes.push(SemanticChange {
            area: "intent".to_string(),
            item_id: "intent".to_string(),
            change_kind: "modified".to_string(),
            detail: format!("'{}' -> '{}'", from.intent, to.intent),
        });
    }
    if from.metadata.risk != to.metadata.risk {
        policy_or_risk_impact = true;
        changes.push(SemanticChange {
            area: "metadata".to_string(),
            item_id: "risk".to_string(),
            change_kind: "modified".to_string(),
            detail: format!("{:?} -> {:?}", from.metadata.risk, to.metadata.risk),
        });
    }
    if from.repository != to.repository {
        policy_or_risk_impact = true;
        changes.push(SemanticChange {
            area: "repository".to_string(),
            item_id: to.repository.id.to_string(),
            change_kind: "modified".to_string(),
            detail: "repository binding or policy_digest changed".to_string(),
        });
    }

    // Requirements diff
    let from_reqs: BTreeMap<&str, _> = from
        .requirements
        .iter()
        .map(|r| (r.id.as_str(), r))
        .collect();
    let to_reqs: BTreeMap<&str, _> = to
        .requirements
        .iter()
        .map(|r| (r.id.as_str(), r))
        .collect();
    for (id, r) in &from_reqs {
        match to_reqs.get(id) {
            None => {
                policy_or_risk_impact = true;
                changes.push(SemanticChange {
                    area: "requirements".to_string(),
                    item_id: (*id).to_string(),
                    change_kind: "removed".to_string(),
                    detail: r.text.clone(),
                });
            }
            Some(nr) if *nr != *r => {
                if r.mandatory != nr.mandatory {
                    policy_or_risk_impact = true;
                }
                changes.push(SemanticChange {
                    area: "requirements".to_string(),
                    item_id: (*id).to_string(),
                    change_kind: "modified".to_string(),
                    detail: "requirement text, mandatory flag, or acceptance changed".to_string(),
                });
            }
            _ => {}
        }
    }
    for (id, r) in &to_reqs {
        if !from_reqs.contains_key(id) {
            changes.push(SemanticChange {
                area: "requirements".to_string(),
                item_id: (*id).to_string(),
                change_kind: "added".to_string(),
                detail: r.text.clone(),
            });
        }
    }

    // Scope diff
    if from.scope != to.scope {
        policy_or_risk_impact = true;
        changes.push(SemanticChange {
            area: "scope".to_string(),
            item_id: "scope".to_string(),
            change_kind: "modified".to_string(),
            detail: format!(
                "max_files {}->{}, max_lines {}->{}, allowed_paths {}->{}",
                from.scope.max_files_changed,
                to.scope.max_files_changed,
                from.scope.max_diff_lines,
                to.scope.max_diff_lines,
                from.scope.allowed_paths.len(),
                to.scope.allowed_paths.len()
            ),
        });
    }

    // Hard gates diff
    let from_gates: BTreeMap<&str, _> = from
        .hard_gates
        .iter()
        .map(|g| (g.id.as_str(), g))
        .collect();
    let to_gates: BTreeMap<&str, _> = to
        .hard_gates
        .iter()
        .map(|g| (g.id.as_str(), g))
        .collect();
    for (id, g) in &from_gates {
        match to_gates.get(id) {
            None => {
                policy_or_risk_impact = true;
                changes.push(SemanticChange {
                    area: "hard_gates".to_string(),
                    item_id: (*id).to_string(),
                    change_kind: "removed".to_string(),
                    detail: "gate removed".to_string(),
                });
            }
            Some(ng) if *ng != *g => {
                policy_or_risk_impact = true;
                changes.push(SemanticChange {
                    area: "hard_gates".to_string(),
                    item_id: (*id).to_string(),
                    change_kind: "modified".to_string(),
                    detail: "gate specification changed".to_string(),
                });
            }
            _ => {}
        }
    }
    for id in to_gates.keys() {
        if !from_gates.contains_key(id) {
            changes.push(SemanticChange {
                area: "hard_gates".to_string(),
                item_id: (*id).to_string(),
                change_kind: "added".to_string(),
                detail: "gate added".to_string(),
            });
        }
    }

    if from.soft_gates != to.soft_gates {
        policy_or_risk_impact = true;
        changes.push(SemanticChange {
            area: "soft_gates".to_string(),
            item_id: "rubric".to_string(),
            change_kind: "modified".to_string(),
            detail: "soft gate requirements or rubric changed".to_string(),
        });
    }
    if from.limits != to.limits {
        policy_or_risk_impact = true;
        changes.push(SemanticChange {
            area: "limits".to_string(),
            item_id: "limits".to_string(),
            change_kind: "modified".to_string(),
            detail: format!(
                "max_iterations {}->{}, max_wall_time_minutes {}->{}",
                from.limits.max_iterations,
                to.limits.max_iterations,
                from.limits.max_wall_time_minutes,
                to.limits.max_wall_time_minutes
            ),
        });
    }
    if from.on_pass != to.on_pass {
        policy_or_risk_impact = true;
        changes.push(SemanticChange {
            area: "on_pass".to_string(),
            item_id: "delivery".to_string(),
            change_kind: "modified".to_string(),
            detail: format!("{:?} -> {:?}", from.on_pass, to.on_pass),
        });
    }

    Ok(ContractDiff {
        from_revision: from.metadata.revision,
        to_revision: to.metadata.revision,
        from_digest,
        to_digest,
        policy_or_risk_impact,
        changes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn rfc8785_canonicalization_vectors() {
        // RFC 8785 Appendix B style key sorting & number normalization
        let v = json!({
            "numbers": [333333333.3333333, 1e30, 4.5, 2e-3, 0.0],
            "string": "€$\r\n\t\"\\",
            "literals": [null, true, false]
        });
        let s = to_canonical_json_string(&v).unwrap();
        assert!(s.starts_with(r#"{"literals":[null,true,false],"numbers":"#));
        assert!(!s.contains(", "));
    }
}
