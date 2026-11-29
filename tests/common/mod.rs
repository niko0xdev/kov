#![allow(dead_code)]

use base64::{Engine as _, engine::general_purpose::STANDARD as BASE64};
use chrono::{DateTime, Duration, Utc};
use ed25519_dalek::SigningKey;
use kov::contract::approval::{ApprovalAction, ApprovalRecord};
use kov::contract::canonical::rubric_digest;
use kov::contract::compiler::ContractCompiler;
use kov::contract::schema::{
    CONTRACT_API_VERSION, HardGateSpec, Limits, PhaseManifest, RepositoryBinding, RepositoryPolicy,
    Requirement, AcceptanceCriterion, ObligationSpec, ResultAdapter, RiskTier, RubricItem,
    RunnerKind, ScopeSpec, SoftGateSpec, TaskContract, DeliverySpec, ContractMetadata,
};
use kov::judge::{JudgeVerdict, ReviewerIdentity, RubricResultItem, RubricVerdictStatus};
use kov::scm::git::GitInspector;
use kov::types::{
    ActorId, CheckId, DeliveryAction, Digest, GitOid, ObligationId, RepoId, RepoRelativePath,
    TaskId,
};
use serde_json::json;
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::process::{Command, Output};
use tempfile::TempDir;

pub fn kov_bin() -> &'static str {
    env!("CARGO_BIN_EXE_kov")
}

pub fn run_kov(workspace: &Path, args: &[&str]) -> Output {
    Command::new(kov_bin())
        .current_dir(workspace)
        .args(args)
        .output()
        .expect("execute kov binary")
}

pub fn init_git_repo() -> (TempDir, GitOid) {
    let dir = TempDir::new().expect("tempdir");
    let ws = dir.path();
    run_git(ws, &["init", "-b", "main"]);
    run_git(ws, &["config", "user.email", "test@example.com"]);
    run_git(ws, &["config", "user.name", "Test User"]);
    fs::write(ws.join("README.md"), "# Fixture Repo\n").unwrap();
    fs::create_dir_all(ws.join("src")).unwrap();
    fs::write(ws.join("src/app.txt"), "v1\n").unwrap();
    run_git(ws, &["add", "."]);
    run_git(ws, &["commit", "-m", "initial commit"]);
    let oid = GitInspector::resolve_oid(ws, "HEAD").unwrap();
    (dir, oid)
}

pub fn run_git(ws: &Path, args: &[&str]) {
    let out = Command::new("git")
        .current_dir(ws)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_TERMINAL_PROMPT", "0")
        .args(args)
        .output()
        .expect("run git");
    assert!(
        out.status.success(),
        "git {:?} failed: {}",
        args,
        String::from_utf8_lossy(&out.stderr)
    );
}

pub fn commit_file(ws: &Path, rel: &str, content: &str, msg: &str) -> GitOid {
    let path = ws.join(rel);
    if let Some(p) = path.parent() {
        fs::create_dir_all(p).unwrap();
    }
    fs::write(&path, content).unwrap();
    run_git(ws, &["add", rel]);
    run_git(ws, &["commit", "-m", msg]);
    GitInspector::resolve_oid(ws, "HEAD").unwrap()
}

pub fn test_signing_key(seed: u8) -> (SigningKey, String) {
    let sk = SigningKey::from_bytes(&[seed; 32]);
    let pk_b64 = BASE64.encode(sk.verifying_key().to_bytes());
    (sk, pk_b64)
}

pub fn dummy_digest(ch: char) -> Digest {
    Digest::new(format!("sha256:{}", ch.to_string().repeat(64))).unwrap()
}

pub fn sample_policy(repo_id: &RepoId, approver_pk: &str, reviewer_pk: &str, ci_pk: &str) -> RepositoryPolicy {
    let mut pol = RepositoryPolicy::default_for_repo(repo_id.clone());
    pol.permitted_delivery_actions = vec![
        DeliveryAction::LocalOnly,
        DeliveryAction::CreateReadyPr,
        DeliveryAction::AutoMerge,
    ];
    pol.require_independent_reviewer_for_trusted = true;
    pol.approver_public_keys
        .insert("auth-service".to_string(), approver_pk.to_string());
    pol.reviewer_public_keys
        .insert("reviewer-bot".to_string(), reviewer_pk.to_string());
    pol.ci_issuer_public_keys
        .insert("ci-verifier".to_string(), ci_pk.to_string());
    pol
}

pub fn sample_contract(
    task_id: &str,
    repo_id: &RepoId,
    base_commit: &GitOid,
    policy: &RepositoryPolicy,
    revision: u64,
    action: DeliveryAction,
) -> TaskContract {
    let policy_digest = policy.policy_digest().unwrap();
    TaskContract {
        api_version: CONTRACT_API_VERSION.to_string(),
        metadata: ContractMetadata {
            task_id: TaskId::new(task_id).unwrap(),
            revision,
            title: "Sample task contract".to_string(),
            risk: RiskTier::Medium,
        },
        repository: RepositoryBinding {
            id: repo_id.clone(),
            base_commit: base_commit.clone(),
            target_branch: "main".to_string(),
            policy_digest,
        },
        intent: "Implement sample behavior safely".to_string(),
        requirements: vec![Requirement {
            id: ObligationId::new("FR-001").unwrap(),
            text: "Core behavior works".to_string(),
            mandatory: true,
            acceptance: vec![AcceptanceCriterion {
                id: ObligationId::new("AC-001").unwrap(),
                text: "Deterministic check passes".to_string(),
                checks: vec![
                    CheckId::new("hard_check").unwrap(),
                    CheckId::new("soft_check").unwrap(),
                ],
            }],
        }],
        invariants: vec![ObligationSpec {
            id: ObligationId::new("INV-001").unwrap(),
            text: "No regression".to_string(),
            mandatory: true,
            checks: vec![CheckId::new("hard_check").unwrap()],
        }],
        constraints: vec![],
        scope: ScopeSpec {
            allowed_paths: vec!["src/**".to_string()],
            forbidden_paths: vec![".kov/**".to_string(), ".github/**".to_string()],
            max_files_changed: 10,
            max_diff_lines: 500,
            allow_new_dependencies: false,
            allow_binary_changes: false,
            allow_symlinks: false,
            allow_submodules: false,
            allow_renames: true,
            read_only_task: false,
            allowed_dependency_additions: vec![],
            max_binary_bytes: None,
        },
        hard_gates: vec![HardGateSpec {
            id: CheckId::new("hard_check").unwrap(),
            mandatory: true,
            runner: RunnerKind::Exec,
            argv: vec!["true".to_string()],
            cwd: RepoRelativePath::new(".").unwrap(),
            timeout_sec: 30,
            expect_exit_code: 0,
            result_adapter: ResultAdapter::ExitStatus,
            negative_control: None,
            test_bundle_digest: None,
            test_bundle_path: None,
            required_tests: vec![],
            min_tests_executed: None,
            allowed_env_keys: vec![],
            max_output_bytes: None,
        }],
        soft_gates: SoftGateSpec {
            required: true,
            independent: true,
            rubric: vec![RubricItem {
                id: CheckId::new("soft_check").unwrap(),
                mandatory: true,
                criteria: "Meets clean design criteria".to_string(),
            }],
        },
        limits: Limits {
            max_iterations: 5,
            max_wall_time_minutes: 60,
            stagnation_threshold: 3,
            max_infrastructure_retries: 2,
        },
        on_pass: DeliverySpec {
            action,
            require_evidence: true,
            require_trusted_ci: action != DeliveryAction::LocalOnly,
        },
        phase_manifest: PhaseManifest {
            analysis: dummy_digest('a'),
            research: dummy_digest('b'),
            plan: dummy_digest('c'),
            critique: dummy_digest('d'),
            feedback: dummy_digest('e'),
        },
    }
}

pub fn write_phase_artifacts(dir: &Path, task_id: &str, repo_id: &RepoId, base_commit: &GitOid) -> BTreeMap<&'static str, std::path::PathBuf> {
    let mut map = BTreeMap::new();
    let files = [
        (
            "intake",
            json!({
                "schema_version": "1.0",
                "task_id": task_id,
                "contract_revision": 1,
                "phase": "intake",
                "artifact_refs": [],
                "actor": "agent",
                "created_at": "2026-11-29T12:00:00Z",
                "payload": {
                    "intent": "Add feature",
                    "repository_id": repo_id.as_str(),
                    "base_commit": base_commit.as_str(),
                    "target_branch": "main",
                    "constraints": []
                }
            }),
        ),
        (
            "analyze",
            json!({
                "schema_version": "1.0",
                "task_id": task_id,
                "contract_revision": 1,
                "phase": "analyze",
                "artifact_refs": [],
                "actor": "agent",
                "created_at": "2026-11-29T12:01:00Z",
                "payload": {
                    "candidate_requirements": [{"id": "FR-001", "text": "Feature works", "mandatory": true}],
                    "assumptions": [],
                    "open_questions": [{"id": "Q-1", "question": "Which scope?", "blocking": false, "resolved": true}],
                    "risk_classification": "medium",
                    "out_of_scope": []
                }
            }),
        ),
        (
            "research",
            json!({
                "schema_version": "1.0",
                "task_id": task_id,
                "contract_revision": 1,
                "phase": "research",
                "artifact_refs": [],
                "actor": "agent",
                "created_at": "2026-11-29T12:02:00Z",
                "payload": {
                    "sources": [{"kind": "file", "location": "src/app.txt", "version_or_commit": base_commit.as_str(), "summary": "baseline"}],
                    "observations": ["observed file"],
                    "alternatives": ["option A"],
                    "uncertainty": [],
                    "impact_areas": ["src/"]
                }
            }),
        ),
        (
            "plan",
            json!({
                "schema_version": "1.0",
                "task_id": task_id,
                "contract_revision": 1,
                "phase": "plan",
                "artifact_refs": [],
                "actor": "agent",
                "created_at": "2026-11-29T12:03:00Z",
                "payload": {
                    "design_choices": ["minimal edit"],
                    "rationale": "clean",
                    "interfaces": ["src/app.txt"],
                    "migration_concerns": [],
                    "milestones": ["M1"],
                    "obligation_matrix": [{"obligation_id": "AC-001", "checks": ["hard_check", "soft_check"]}],
                    "rollback_considerations": ["revert commit"]
                }
            }),
        ),
        (
            "critique",
            json!({
                "schema_version": "1.0",
                "task_id": task_id,
                "contract_revision": 1,
                "phase": "critique",
                "artifact_refs": [],
                "actor": "reviewer",
                "created_at": "2026-11-29T12:04:00Z",
                "payload": {
                    "findings": [],
                    "reviewer_provenance": "independent-reviewer"
                }
            }),
        ),
        (
            "feedback",
            json!({
                "schema_version": "1.0",
                "task_id": task_id,
                "contract_revision": 1,
                "phase": "feedback",
                "artifact_refs": [],
                "actor": "human",
                "created_at": "2026-11-29T12:05:00Z",
                "payload": {
                    "decision_id": "DEC-1",
                    "original_question": "Confirm scope",
                    "response": "Approved scope",
                    "provenance": "human",
                    "affected_ids": ["FR-001"],
                    "unresolved": false
                }
            }),
        ),
    ];
    for (name, val) in files {
        let p = dir.join(format!("{name}.json"));
        fs::write(&p, serde_json::to_vec_pretty(&val).unwrap()).unwrap();
        map.insert(name, p);
    }
    map
}

pub fn make_signed_approval(
    contract: &TaskContract,
    policy: &RepositoryPolicy,
    sk: &SigningKey,
    actions: Vec<ApprovalAction>,
    now: DateTime<Utc>,
) -> ApprovalRecord {
    let snap = ContractCompiler::compile_struct(
        contract.clone(),
        serde_json::to_string(contract).unwrap().as_bytes(),
        policy,
    )
    .unwrap();
    let mut rec = ApprovalRecord {
        schema_version: "1.0".to_string(),
        approval_id: format!("APR-{}-{}", contract.metadata.task_id, contract.metadata.revision),
        task_id: contract.metadata.task_id.clone(),
        contract_revision: contract.metadata.revision,
        contract_digest: snap.canonical_digest,
        policy_digest: snap.policy_digest,
        repository_id: contract.repository.id.clone(),
        target_branch: contract.repository.target_branch.clone(),
        base_commit: contract.repository.base_commit.clone(),
        approver_id: ActorId::new("maintainer@example.com").unwrap(),
        authority_id: "auth-service".to_string(),
        authorized_actions: actions,
        issued_at: now - Duration::seconds(5),
        expires_at: now + Duration::hours(12),
        signature_or_authority_ref: String::new(),
    };
    rec.sign_ed25519(sk).unwrap();
    rec
}

pub fn make_signed_judge(
    contract: &TaskContract,
    policy: &RepositoryPolicy,
    commit: &GitOid,
    tree: &GitOid,
    sk: &SigningKey,
    pass_all: bool,
    now: DateTime<Utc>,
) -> JudgeVerdict {
    let snap = ContractCompiler::compile_struct(
        contract.clone(),
        serde_json::to_string(contract).unwrap().as_bytes(),
        policy,
    )
    .unwrap();
    let rd = rubric_digest(contract).unwrap();
    let rubric_results = contract
        .soft_gates
        .rubric
        .iter()
        .map(|r| RubricResultItem {
            id: r.id.clone(),
            result: if pass_all {
                RubricVerdictStatus::Pass
            } else {
                RubricVerdictStatus::Fail
            },
            evidence_refs: vec![],
            source_refs: vec!["src/app.txt:1".to_string()],
            rationale: "Verified".to_string(),
        })
        .collect();
    let mut v = JudgeVerdict {
        schema_version: "1.0".to_string(),
        task_id: contract.metadata.task_id.clone(),
        contract_digest: snap.canonical_digest,
        policy_digest: snap.policy_digest,
        candidate_commit: commit.clone(),
        candidate_tree: tree.clone(),
        rubric_digest: rd,
        reviewer: ReviewerIdentity {
            identity: "reviewer-bot".to_string(),
            host: "ci".to_string(),
            model: "independent-auditor".to_string(),
            session_ref: "rev-001".to_string(),
            authority_ref: None,
        },
        rubric_results,
        findings: vec![],
        issued_at: now,
    };
    v.sign_ed25519(sk).unwrap();
    v
}
