mod common;

use chrono::Utc;
use common::{
    commit_file, make_signed_approval, make_signed_judge, run_git, run_kov, test_signing_key,
    write_phase_artifacts,
};
use kov::contract::approval::ApprovalAction;
use kov::contract::schema::{
    CONTRACT_API_VERSION, ContractMetadata, DeliverySpec, HardGateSpec, Limits, NegativeControl,
    NegativeControlKind, ObligationSpec, PhaseManifest, RepositoryBinding, RepositoryPolicy,
    Requirement, AcceptanceCriterion, ResultAdapter, RiskTier, RubricItem, RunnerKind, ScopeSpec,
    SoftGateSpec, TaskContract,
};
use kov::evidence::merge_gate::ScmQueueControls;
use kov::gate::red_run::RedRunVerifier;
use kov::scm::delivery::ObservedScmStatus;
use kov::scm::git::GitInspector;
use kov::types::{CheckId, DeliveryAction, ObligationId, RepoId, RepoRelativePath, TaskId};
use serde_json::Value;
use std::fs;
use tempfile::TempDir;

#[test]
fn e2e_go_webhook_full_vertical_slice_and_protected_ci_merge() {
    let dir = TempDir::new().unwrap();
    let ws = dir.path();
    run_git(ws, &["init", "-b", "main"]);
    run_git(ws, &["config", "user.email", "dev@example.com"]);
    run_git(ws, &["config", "user.name", "Dev"]);

    // Seed Go payment webhook repository + protected test overlay bundle
    fs::write(ws.join("go.mod"), include_str!("fixtures/go-webhook/go.mod")).unwrap();
    fs::create_dir_all(ws.join("internal/billing")).unwrap();
    fs::create_dir_all(ws.join("internal/auth")).unwrap();
    fs::write(
        ws.join("internal/billing/webhook.go"),
        include_str!("fixtures/go-webhook/internal/billing/webhook.go"),
    )
    .unwrap();
    fs::write(
        ws.join("internal/auth/auth.go"),
        include_str!("fixtures/go-webhook/internal/auth/auth.go"),
    )
    .unwrap();
    fs::write(
        ws.join("internal/auth/auth_test.go"),
        include_str!("fixtures/go-webhook/internal/auth/auth_test.go"),
    )
    .unwrap();

    // Protected test overlay lives in external temp dir (outside builder write scope)
    let ext = TempDir::new().unwrap();
    let bundle_dir = ext.path().join("protected-bundle");
    fs::create_dir_all(bundle_dir.join("internal/billing")).unwrap();
    fs::write(
        bundle_dir.join("internal/billing/webhook_test.go"),
        include_str!("fixtures/go-webhook-bundle/internal/billing/webhook_test.go"),
    )
    .unwrap();

    // Also mirror bundle inside a _-prefixed protected fixture dir under workspace (Go vet skips _* dirs)
    fs::create_dir_all(ws.join("_tests_protected/internal/billing")).unwrap();
    fs::write(
        ws.join("_tests_protected/internal/billing/webhook_test.go"),
        include_str!("fixtures/go-webhook-bundle/internal/billing/webhook_test.go"),
    )
    .unwrap();
    let bundle_digest = RedRunVerifier::compute_bundle_digest(&ws.join("_tests_protected")).unwrap();

    run_git(ws, &["add", "."]);
    run_git(ws, &["commit", "-m", "baseline payments webhook"]);
    let base_commit = GitInspector::resolve_oid(ws, "HEAD").unwrap();

    let repo_id = RepoId::new("example/payments").unwrap();
    let (ask, apk) = test_signing_key(41);
    let (rsk, rpk) = test_signing_key(42);
    let (csk, cpk) = test_signing_key(43);

    let mut policy = RepositoryPolicy::default_for_repo(repo_id.clone());
    policy.protected_paths.push("_tests_protected/**".to_string());
    policy.permitted_delivery_actions = vec![
        DeliveryAction::LocalOnly,
        DeliveryAction::CreateReadyPr,
        DeliveryAction::AutoMerge,
    ];
    policy.require_independent_reviewer_for_trusted = true;
    policy.approver_public_keys.insert("auth-service".into(), apk);
    policy.reviewer_public_keys.insert("reviewer-bot".into(), rpk);
    policy.ci_issuer_public_keys.insert("ci-verifier".into(), cpk);

    let policy_path = ext.path().join("strict-policy.yaml");
    fs::write(&policy_path, serde_json::to_string_pretty(&policy).unwrap()).unwrap();
    let ci_key_path = ext.path().join("ci-signing.hex");
    fs::write(&ci_key_path, hex::encode(csk.to_bytes())).unwrap();

    // 1. Initialize task
    let init_out = run_kov(ws, &["init", "TASK-402", "--policy", policy_path.to_str().unwrap(), "--json"]);
    assert_eq!(init_out.status.code(), Some(0));

    // 2. Complete Think -> Research -> Plan -> Critique -> Feedback
    let arts = write_phase_artifacts(ext.path(), "TASK-402", &repo_id, &base_commit);
    for phase in ["intake", "analyze", "research", "plan", "critique"] {
        if phase != "intake" {
            let b = run_kov(ws, &["step", "begin", phase, "--task", "TASK-402", "--json"]);
            assert_eq!(b.status.code(), Some(0), "begin {phase} failed");
        }
        let s = run_kov(
            ws,
            &[
                "step",
                "submit",
                phase,
                "--task",
                "TASK-402",
                "--input",
                arts[phase].to_str().unwrap(),
                "--json",
            ],
        );
        assert_eq!(s.status.code(), Some(0), "submit {phase} failed");
    }
    let fb = run_kov(
        ws,
        &[
            "feedback",
            "add",
            "--task",
            "TASK-402",
            "--input",
            arts["feedback"].to_str().unwrap(),
            "--json",
        ],
    );
    assert_eq!(fb.status.code(), Some(0));

    // 3. Author & check executable Go contract
    let policy_digest = policy.policy_digest().unwrap();
    let contract = TaskContract {
        api_version: CONTRACT_API_VERSION.to_string(),
        metadata: ContractMetadata {
            task_id: TaskId::new("TASK-402").unwrap(),
            revision: 1,
            title: "Add idempotency key to payment webhook handler".to_string(),
            risk: RiskTier::High,
        },
        repository: RepositoryBinding {
            id: repo_id.clone(),
            base_commit: base_commit.clone(),
            target_branch: "main".to_string(),
            policy_digest,
        },
        intent: "Prevent duplicate transactions from webhook retry and concurrency.".to_string(),
        requirements: vec![
            Requirement {
                id: ObligationId::new("FR-001").unwrap(),
                text: "Repeated delivery creates one transaction".to_string(),
                mandatory: true,
                acceptance: vec![AcceptanceCriterion {
                    id: ObligationId::new("AC-001").unwrap(),
                    text: "Concurrent identical requests produce one row".to_string(),
                    checks: vec![
                        CheckId::new("idempotency_invariant").unwrap(),
                        CheckId::new("no_duplicate_tx").unwrap(),
                    ],
                }],
            },
            Requirement {
                id: ObligationId::new("NFR-001").unwrap(),
                text: "Propagate cancellation".to_string(),
                mandatory: true,
                acceptance: vec![AcceptanceCriterion {
                    id: ObligationId::new("AC-002").unwrap(),
                    text: "Cancelled requests abort cleanly".to_string(),
                    checks: vec![
                        CheckId::new("timeout_test").unwrap(),
                        CheckId::new("timeout_propagation").unwrap(),
                    ],
                }],
            },
        ],
        invariants: vec![ObligationSpec {
            id: ObligationId::new("INV-001").unwrap(),
            text: "Auth unchanged".to_string(),
            mandatory: true,
            checks: vec![CheckId::new("auth_regression").unwrap()],
        }],
        constraints: vec![],
        scope: ScopeSpec {
            allowed_paths: vec!["internal/billing/**".to_string()],
            forbidden_paths: vec!["internal/auth/**".to_string()],
            max_files_changed: 10,
            max_diff_lines: 400,
            allow_new_dependencies: false,
            allow_binary_changes: false,
            allow_symlinks: false,
            allow_submodules: false,
            allow_renames: true,
            read_only_task: false,
            allowed_dependency_additions: vec![],
            max_binary_bytes: None,
        },
        hard_gates: vec![
            HardGateSpec {
                id: CheckId::new("compile_and_lint").unwrap(),
                mandatory: true,
                runner: RunnerKind::Exec,
                argv: vec!["go".into(), "vet".into(), "./...".into()],
                cwd: RepoRelativePath::new(".").unwrap(),
                timeout_sec: 60,
                expect_exit_code: 0,
                result_adapter: ResultAdapter::ExitStatus,
                negative_control: None,
                test_bundle_digest: None,
                test_bundle_path: None,
                required_tests: vec![],
                min_tests_executed: None,
                allowed_env_keys: vec![],
                max_output_bytes: None,
            },
            HardGateSpec {
                id: CheckId::new("idempotency_invariant").unwrap(),
                mandatory: true,
                runner: RunnerKind::Exec,
                argv: vec![
                    "go".into(),
                    "test".into(),
                    "-json".into(),
                    "-race".into(),
                    "-run".into(),
                    "^TestWebhookIdempotency$".into(),
                    "./internal/billing/...".into(),
                ],
                cwd: RepoRelativePath::new(".").unwrap(),
                timeout_sec: 60,
                expect_exit_code: 0,
                result_adapter: ResultAdapter::GoTestJson,
                negative_control: Some(NegativeControl {
                    kind: NegativeControlKind::BaselineRed,
                    expected_test: "TestWebhookIdempotency".into(),
                    expected_failure: "ASSERTION_FAILED".into(),
                    assertion_id: "duplicate_transaction_count".into(),
                    mutation_patch_digest: None,
                    mutation_patch_path: None,
                }),
                test_bundle_digest: Some(bundle_digest.clone()),
                test_bundle_path: Some(RepoRelativePath::new("_tests_protected").unwrap()),
                required_tests: vec!["TestWebhookIdempotency".into()],
                min_tests_executed: Some(1),
                allowed_env_keys: vec![],
                max_output_bytes: None,
            },
            HardGateSpec {
                id: CheckId::new("timeout_test").unwrap(),
                mandatory: true,
                runner: RunnerKind::Exec,
                argv: vec![
                    "go".into(),
                    "test".into(),
                    "-json".into(),
                    "-run".into(),
                    "^TestWebhookCancellation$".into(),
                    "./internal/billing/...".into(),
                ],
                cwd: RepoRelativePath::new(".").unwrap(),
                timeout_sec: 60,
                expect_exit_code: 0,
                result_adapter: ResultAdapter::GoTestJson,
                negative_control: None,
                test_bundle_digest: Some(bundle_digest),
                test_bundle_path: Some(RepoRelativePath::new("_tests_protected").unwrap()),
                required_tests: vec!["TestWebhookCancellation".into()],
                min_tests_executed: Some(1),
                allowed_env_keys: vec![],
                max_output_bytes: None,
            },
            HardGateSpec {
                id: CheckId::new("auth_regression").unwrap(),
                mandatory: true,
                runner: RunnerKind::Exec,
                argv: vec!["go".into(), "test".into(), "-json".into(), "./internal/auth/...".into()],
                cwd: RepoRelativePath::new(".").unwrap(),
                timeout_sec: 60,
                expect_exit_code: 0,
                result_adapter: ResultAdapter::GoTestJson,
                negative_control: None,
                test_bundle_digest: None,
                test_bundle_path: None,
                required_tests: vec!["TestAuthRegression".into()],
                min_tests_executed: Some(1),
                allowed_env_keys: vec![],
                max_output_bytes: None,
            },
        ],
        soft_gates: SoftGateSpec {
            required: true,
            independent: true,
            rubric: vec![
                RubricItem {
                    id: CheckId::new("no_duplicate_tx").unwrap(),
                    mandatory: true,
                    criteria: "Concurrency-safe uniqueness".to_string(),
                },
                RubricItem {
                    id: CheckId::new("timeout_propagation").unwrap(),
                    mandatory: true,
                    criteria: "Context cancellation respected".to_string(),
                },
            ],
        },
        limits: Limits {
            max_iterations: 6,
            max_wall_time_minutes: 90,
            stagnation_threshold: 3,
            max_infrastructure_retries: 2,
        },
        on_pass: DeliverySpec {
            action: DeliveryAction::AutoMerge,
            require_evidence: true,
            require_trusted_ci: true,
        },
        phase_manifest: PhaseManifest {
            analysis: common::dummy_digest('a'),
            research: common::dummy_digest('b'),
            plan: common::dummy_digest('c'),
            critique: common::dummy_digest('d'),
            feedback: common::dummy_digest('e'),
        },
    };
    let contract_path = ext.path().join("contract.yaml");
    fs::write(&contract_path, serde_json::to_string_pretty(&contract).unwrap()).unwrap();

    assert_eq!(
        run_kov(
            ws,
            &[
                "contract",
                "draft",
                "--task",
                "TASK-402",
                "--file",
                contract_path.to_str().unwrap(),
                "--policy",
                policy_path.to_str().unwrap(),
                "--json"
            ]
        )
        .status
        .code(),
        Some(0)
    );
    assert_eq!(
        run_kov(
            ws,
            &[
                "contract",
                "check",
                "--task",
                "TASK-402",
                "--policy",
                policy_path.to_str().unwrap(),
                "--json"
            ]
        )
        .status
        .code(),
        Some(0)
    );

    // 4. Sign via authenticated approval authority
    let now = Utc::now();
    let app = make_signed_approval(
        &contract,
        &policy,
        &ask,
        vec![ApprovalAction::Execute, ApprovalAction::AutoMerge],
        now,
    );
    let app_path = ext.path().join("approval.json");
    fs::write(&app_path, serde_json::to_vec_pretty(&app).unwrap()).unwrap();
    let app_res = run_kov(
        ws,
        &[
            "approval",
            "import",
            "--task",
            "TASK-402",
            "--file",
            app_path.to_str().unwrap(),
            "--policy",
            policy_path.to_str().unwrap(),
            "--json",
        ],
    );
    assert_eq!(app_res.status.code(), Some(0));

    // 5. Run gate on unpatched baseline -> negative control RED passes, candidate fails -> FIX_AND_RETRY
    assert_eq!(
        run_kov(
            ws,
            &["step", "begin", "build", "--task", "TASK-402", "--policy", policy_path.to_str().unwrap(), "--json"]
        )
        .status
        .code(),
        Some(0)
    );
    let g1 = run_kov(
        ws,
        &[
            "gate",
            "--task",
            "TASK-402",
            "--policy",
            policy_path.to_str().unwrap(),
            "--json",
        ],
    );
    assert_eq!(g1.status.code(), Some(1));
    let v1: Value = serde_json::from_slice(&g1.stdout).unwrap();
    assert_eq!(v1["next_action"], "FIX_AND_RETRY");
    assert_eq!(v1["gates"][1]["negative_control"], "PASS");

    // 6. Repair Go webhook implementation & checkpoint
    let fixed_go = r#"package billing

import (
	"context"
	"errors"
	"sync"
)

type Store struct {
	mu  sync.Mutex
	txs map[string]int
}

func NewStore() *Store {
	return &Store{txs: make(map[string]int)}
}

func (s *Store) Count(key string) int {
	s.mu.Lock()
	defer s.mu.Unlock()
	return s.txs[key]
}

func (s *Store) HandleWebhook(ctx context.Context, idempotencyKey string) error {
	if ctx == nil {
		return errors.New("nil context")
	}
	if err := ctx.Err(); err != nil {
		return err
	}
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.txs[idempotencyKey] == 0 {
		s.txs[idempotencyKey] = 1
	}
	return nil
}
"#;
    assert_eq!(
        run_kov(
            ws,
            &["step", "begin", "repair", "--task", "TASK-402", "--policy", policy_path.to_str().unwrap(), "--json"]
        )
        .status
        .code(),
        Some(0)
    );
    let cand_commit = commit_file(ws, "internal/billing/webhook.go", fixed_go, "implement idempotency and cancellation");
    let cand_tree = GitInspector::tree_oid(ws, &cand_commit).unwrap();

    assert_eq!(
        run_kov(
            ws,
            &["checkpoint", "--task", "TASK-402", "--commit", "HEAD", "--policy", policy_path.to_str().unwrap(), "--json"]
        )
        .status
        .code(),
        Some(0)
    );

    // 7. Re-run gate in CI mode with CI issuer signing key -> ALL PASS + TrustedAttested receipts!
    let g2 = run_kov(
        ws,
        &[
            "gate",
            "--task",
            "TASK-402",
            "--ci",
            "--receipt-key-file",
            ci_key_path.to_str().unwrap(),
            "--issuer-id",
            "ci-verifier",
            "--ci-run-ref",
            "gh-run-999",
            "--policy",
            policy_path.to_str().unwrap(),
            "--json",
        ],
    );
    assert_eq!(
        g2.status.code(),
        Some(0),
        "g2 stdout: {} | stderr: {}",
        String::from_utf8_lossy(&g2.stdout),
        String::from_utf8_lossy(&g2.stderr)
    );
    let v2: Value = serde_json::from_slice(&g2.stdout).unwrap();
    assert_eq!(v2["status"], "PASS");
    assert_eq!(v2["next_action"], "RUN_JUDGE");

    // 8. Submit signed independent judge verdict
    let verdict = make_signed_judge(&contract, &policy, &cand_commit, &cand_tree, &rsk, true, Utc::now());
    let judge_path = ext.path().join("judge.json");
    fs::write(&judge_path, serde_json::to_vec_pretty(&verdict).unwrap()).unwrap();
    let j_out = run_kov(
        ws,
        &[
            "judge",
            "record",
            "--task",
            "TASK-402",
            "--file",
            judge_path.to_str().unwrap(),
            "--ci",
            "--policy",
            policy_path.to_str().unwrap(),
            "--json",
        ],
    );
    assert_eq!(j_out.status.code(), Some(0));
    let vj: Value = serde_json::from_slice(&j_out.stdout).unwrap();
    assert_eq!(vj["next_action"], "RUN_FINISH");

    // 9. Finish & verify evidence artifacts
    let fin = run_kov(
        ws,
        &["finish", "--task", "TASK-402", "--policy", policy_path.to_str().unwrap(), "--json"],
    );
    assert_eq!(fin.status.code(), Some(0));
    assert!(ws.join(".kov/evidence.json").exists());
    assert!(ws.join(".kov/evidence.md").exists());

    // 10. Protected CI MergeGate verification & SCM delivery sync -> MERGED
    let scm_obs = ObservedScmStatus {
        scm_identity: "github".into(),
        repository_id: repo_id.clone(),
        target_branch: "main".into(),
        pr_id: Some("123".into()),
        is_draft: false,
        head_sha: Some(cand_commit.clone()),
        group_sha: Some(cand_commit.clone()),
        merge_sha: Some(cand_commit.clone()),
        merge_queued: false,
        merged: true,
        trusted_checks_passed: true,
        trusted_checks_failed: false,
        controls: ScmQueueControls {
            branch_protection_verified: true,
            merge_queue_verified: true,
            single_pr_group_verified: true,
            target_branch_matches: true,
            repository_matches: true,
            lineage_verified: true,
        },
    };
    let obs_path = ext.path().join("scm.json");
    fs::write(&obs_path, serde_json::to_vec_pretty(&scm_obs).unwrap()).unwrap();

    let merge_out = run_kov(
        ws,
        &[
            "merge",
            "request",
            "--task",
            "TASK-402",
            "--ci",
            "--observation-file",
            obs_path.to_str().unwrap(),
            "--policy",
            policy_path.to_str().unwrap(),
            "--json",
        ],
    );
    assert_eq!(merge_out.status.code(), Some(0), "merge denied: {}", String::from_utf8_lossy(&merge_out.stdout));
    let vm: Value = serde_json::from_slice(&merge_out.stdout).unwrap();
    assert_eq!(vm["merge_allowed"], true);

    let sync_out = run_kov(
        ws,
        &[
            "delivery",
            "sync",
            "--task",
            "TASK-402",
            "--observation-file",
            obs_path.to_str().unwrap(),
            "--policy",
            policy_path.to_str().unwrap(),
            "--json",
        ],
    );
    assert_eq!(sync_out.status.code(), Some(0));
    let vs: Value = serde_json::from_slice(&sync_out.stdout).unwrap();
    assert_eq!(vs["delivery_outcome"], "MERGED");
    assert_eq!(vs["next_action"], "DONE");
}
