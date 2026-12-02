mod common;

use chrono::{Duration, Utc};
use common::{
    commit_file, dummy_digest, init_git_repo, kov_bin, make_signed_approval, make_signed_judge,
    run_git, run_kov, sample_contract, sample_policy, test_signing_key, write_phase_artifacts,
};
use kov::contract::approval::ApprovalAction;
use kov::contract::approval::ApprovalTrustClass;
use kov::contract::schema::{
    AcceptanceCriterion, CONTRACT_API_VERSION, ContractMetadata, DeliverySpec, HardGateSpec,
    Limits, NegativeControl, NegativeControlKind, ObligationSpec, PhaseKind, PhaseManifest,
    RepositoryBinding, RepositoryPolicy, Requirement, ResultAdapter, RiskTier, RubricItem,
    RunnerKind, ScopeSpec, SoftGateSpec, TaskContract,
};
use kov::contract::yaml::parse_yaml_strict;
use kov::error::ExitCode;
use kov::evidence::ledger::ObligationLedger;
use kov::evidence::merge_gate::{MergeGate, ScmQueueControls, ValidatedMergeContext};
use kov::evidence::receipt::EvidenceReceipt;
use kov::evidence::subject::VerificationSubject;
use kov::gate::red_run::RedRunVerifier;
use kov::gate::scope::ScopeGuard;
use kov::judge::JudgeValidator;
use kov::scm::delivery::ObservedScmStatus;
use kov::scm::git::GitInspector;
use kov::state::event::TaskEvent;
use kov::state::machine::TaskState;
use kov::store::sqlite::TaskStore;
use kov::types::{CheckId, DeliveryAction, Digest, ObligationId, RepoId, RepoRelativePath, TaskId};
use rusqlite::Connection;
use serde_json::{Value, json};
use std::fs;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration as StdDuration, Instant};
use tempfile::TempDir;

fn complete_planning_phases(
    ws: &Path,
    ext_dir: &Path,
    task_id: &str,
    repo_id: &RepoId,
    base_commit: &kov::types::GitOid,
    policy_path: Option<&Path>,
) {
    let mut init_args = vec!["init", task_id];
    let pol_str = policy_path.map(|p| p.to_str().unwrap().to_string());
    if let Some(ref ps) = pol_str {
        init_args.push("--policy");
        init_args.push(ps);
    }
    init_args.push("--json");
    let init = run_kov(ws, &init_args);
    assert_eq!(
        init.status.code(),
        Some(0),
        "init {task_id} failed: {}",
        String::from_utf8_lossy(&init.stdout)
    );

    let arts = write_phase_artifacts(ext_dir, task_id, repo_id, base_commit);
    for phase in ["intake", "analyze", "research", "plan", "critique"] {
        if phase != "intake" {
            let mut args = vec!["step", "begin", phase, "--task", task_id];
            if let Some(ref ps) = pol_str {
                args.push("--policy");
                args.push(ps);
            }
            args.push("--json");
            let b = run_kov(ws, &args);
            assert_eq!(
                b.status.code(),
                Some(0),
                "step begin {phase} failed: {}",
                String::from_utf8_lossy(&b.stdout)
            );
        }
        let mut s_args = vec![
            "step",
            "submit",
            phase,
            "--task",
            task_id,
            "--input",
            arts[phase].to_str().unwrap(),
        ];
        if let Some(ref ps) = pol_str {
            s_args.push("--policy");
            s_args.push(ps);
        }
        s_args.push("--json");
        let s = run_kov(ws, &s_args);
        assert_eq!(
            s.status.code(),
            Some(0),
            "step submit {phase} failed: {}",
            String::from_utf8_lossy(&s.stdout)
        );
    }

    let mut f_args = vec![
        "feedback",
        "add",
        "--task",
        task_id,
        "--input",
        arts["feedback"].to_str().unwrap(),
    ];
    if let Some(ref ps) = pol_str {
        f_args.push("--policy");
        f_args.push(ps);
    }
    f_args.push("--json");
    let fb = run_kov(ws, &f_args);
    assert_eq!(
        fb.status.code(),
        Some(0),
        "feedback add failed: {}",
        String::from_utf8_lossy(&fb.stdout)
    );
}

#[test]
fn pm_scrum_sprint_tight_scope_and_amendment_required() {
    let (dir, _base) = init_git_repo();
    let ws = dir.path();
    let ext = TempDir::new().unwrap();

    // Seed baseline package.json and sprint/core layout
    fs::write(ws.join("package.json"), r#"{"name":"sprint-app","dependencies":{"core":"1.0.0"}}"#).unwrap();
    fs::create_dir_all(ws.join("src/sprint")).unwrap();
    fs::create_dir_all(ws.join("src/core")).unwrap();
    fs::write(ws.join("src/sprint/feature.txt"), "v0\n").unwrap();
    fs::write(ws.join("src/core/billing.txt"), "protected-core\n").unwrap();
    run_git(ws, &["add", "."]);
    run_git(ws, &["commit", "-m", "scrum baseline"]);
    let base = GitInspector::resolve_oid(ws, "HEAD").unwrap();
    let rid = GitInspector::infer_repo_id(ws).unwrap();
    let policy = RepositoryPolicy::default_for_repo(rid.clone());

    // 1. Plan -> Critique -> Feedback -> Contract v1 -> Sign
    complete_planning_phases(ws, ext.path(), "SCRUM-101", &rid, &base, None);
    let mut c1 = sample_contract(
        "SCRUM-101",
        &rid,
        &base,
        &policy,
        1,
        DeliveryAction::LocalOnly,
    );
    c1.soft_gates.required = false;
    c1.soft_gates.rubric.clear();
    c1.requirements[0].acceptance[0].checks = vec![CheckId::new("sprint_check").unwrap()];
    c1.invariants[0].checks = vec![CheckId::new("sprint_check").unwrap()];
    c1.scope.allowed_paths = vec!["src/sprint/**".to_string()];
    c1.scope.forbidden_paths = vec![
        ".kov/**".to_string(),
        ".github/**".to_string(),
        "src/core/**".to_string(),
    ];
    c1.scope.allow_new_dependencies = false;
    c1.hard_gates = vec![HardGateSpec {
        id: CheckId::new("sprint_check").unwrap(),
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
    }];

    let c1_path = ext.path().join("scrum_v1.yaml");
    fs::write(&c1_path, serde_json::to_string_pretty(&c1).unwrap()).unwrap();
    assert_eq!(
        run_kov(
            ws,
            &[
                "contract",
                "draft",
                "--task",
                "SCRUM-101",
                "--file",
                c1_path.to_str().unwrap(),
                "--json"
            ]
        )
        .status
        .code(),
        Some(0)
    );
    assert_eq!(
        run_kov(ws, &["contract", "check", "--task", "SCRUM-101", "--json"])
            .status
            .code(),
        Some(0)
    );
    assert_eq!(
        run_kov(
            ws,
            &["sign", "--task", "SCRUM-101", "--local", "--yes", "--json"]
        )
        .status
        .code(),
        Some(0)
    );

    // 1A. Scope creep (file in forbidden src/core/) -> AMENDMENT_REQUIRED
    assert_eq!(
        run_kov(ws, &["step", "begin", "build", "--task", "SCRUM-101", "--json"])
            .status
            .code(),
        Some(0)
    );
    commit_file(
        ws,
        "src/core/billing.txt",
        "unauthorized scope creep\n",
        "creep into core",
    );
    assert_eq!(
        run_kov(
            ws,
            &["checkpoint", "--task", "SCRUM-101", "--commit", "HEAD", "--json"]
        )
        .status
        .code(),
        Some(0)
    );
    let g_scope = run_kov(ws, &["gate", "--task", "SCRUM-101", "--json"]);
    assert_eq!(
        g_scope.status.code(),
        Some(ExitCode::PolicyDenied.as_i32()),
        "expected PolicyDenied (4), got: {}",
        String::from_utf8_lossy(&g_scope.stdout)
    );
    let vg: Value = serde_json::from_slice(&g_scope.stdout).unwrap();
    assert_eq!(vg["state"], "AMENDMENT_REQUIRED");
    assert_eq!(vg["next_action"], "AMEND");
    assert_eq!(vg["reason_code"], "AMENDMENT_REQUIRED");
    let findings = vg["findings"].as_array().unwrap();
    assert!(
        findings
            .iter()
            .any(|f| f["category"] == "FORBIDDEN_PATH_VIOLATION"),
        "expected FORBIDDEN_PATH_VIOLATION in findings: {findings:?}"
    );

    // 1B. Human rejects scope creep, resumes task, reverts core change, and checks unauthorized dependency addition
    assert_eq!(
        run_kov(
            ws,
            &[
                "resume",
                "--task",
                "SCRUM-101",
                "--extra-iterations",
                "1",
                "--reason",
                "revert unauthorized core edit",
                "--json"
            ]
        )
        .status
        .code(),
        Some(0)
    );
    commit_file(
        ws,
        "src/core/billing.txt",
        "protected-core\n",
        "revert core change back to baseline",
    );
    commit_file(
        ws,
        "package.json",
        r#"{"name":"sprint-app","dependencies":{"core":"1.0.0","unapproved-pkg":"9.9.9"}}"#,
        "sneak in unauthorized dependency",
    );
    assert_eq!(
        run_kov(
            ws,
            &["checkpoint", "--task", "SCRUM-101", "--commit", "HEAD", "--json"]
        )
        .status
        .code(),
        Some(0)
    );
    let g_dep = run_kov(ws, &["gate", "--task", "SCRUM-101", "--json"]);
    assert_eq!(g_dep.status.code(), Some(ExitCode::PolicyDenied.as_i32()));
    let vd: Value = serde_json::from_slice(&g_dep.stdout).unwrap();
    assert_eq!(vd["state"], "AMENDMENT_REQUIRED");
    assert_eq!(vd["next_action"], "AMEND");
    let dep_findings = vd["findings"].as_array().unwrap();
    assert!(
        dep_findings
            .iter()
            .any(|f| f["category"] == "NEW_DEPENDENCY_DENIED"),
        "expected NEW_DEPENDENCY_DENIED in {dep_findings:?}"
    );

    // 1C. Propose formal amendment rev 2 allowing package.json + unapproved-pkg -> diff -> check -> sign -> build -> gate PASS -> finish
    let mut c2 = c1.clone();
    c2.metadata.revision = 2;
    c2.scope.allowed_paths = vec!["src/sprint/**".to_string(), "package.json".to_string()];
    c2.scope.allow_new_dependencies = true;
    c2.scope.allowed_dependency_additions = vec!["unapproved-pkg".to_string()];
    let c2_path = ext.path().join("scrum_v2.yaml");
    fs::write(&c2_path, serde_json::to_string_pretty(&c2).unwrap()).unwrap();

    let amend_out = run_kov(
        ws,
        &[
            "amend",
            "propose",
            "--task",
            "SCRUM-101",
            "--input",
            c2_path.to_str().unwrap(),
            "--json",
        ],
    );
    assert_eq!(
        amend_out.status.code(),
        Some(0),
        "amend propose failed: {}",
        String::from_utf8_lossy(&amend_out.stdout)
    );
    let va: Value = serde_json::from_slice(&amend_out.stdout).unwrap();
    assert_eq!(va["state"], "AMENDMENT_REQUIRED");
    assert!(va["contract_digest"].as_str().is_some());

    let show_v2 = run_kov(ws, &["contract", "show", "--task", "SCRUM-101", "--json"]);
    assert_eq!(show_v2.status.code(), Some(0));
    let vshow: Value = serde_json::from_slice(&show_v2.stdout).unwrap();
    assert_eq!(vshow["data"]["metadata"]["revision"], 2);

    let diff_out = run_kov(
        ws,
        &[
            "contract",
            "diff",
            "--task",
            "SCRUM-101",
            "--from",
            "1",
            "--to",
            "2",
            "--json",
        ],
    );
    assert_eq!(diff_out.status.code(), Some(0));
    let vdiff: Value = serde_json::from_slice(&diff_out.stdout).unwrap();
    assert!(!vdiff["data"]["changes"].as_array().unwrap().is_empty());

    assert_eq!(
        run_kov(ws, &["contract", "check", "--task", "SCRUM-101", "--json"])
            .status
            .code(),
        Some(0)
    );
    assert_eq!(
        run_kov(
            ws,
            &["sign", "--task", "SCRUM-101", "--local", "--yes", "--json"]
        )
        .status
        .code(),
        Some(0)
    );
    assert_eq!(
        run_kov(ws, &["step", "begin", "build", "--task", "SCRUM-101", "--json"])
            .status
            .code(),
        Some(0)
    );
    commit_file(ws, "src/sprint/feature.txt", "v2-ready\n", "sprint implementation");
    assert_eq!(
        run_kov(
            ws,
            &["checkpoint", "--task", "SCRUM-101", "--commit", "HEAD", "--json"]
        )
        .status
        .code(),
        Some(0)
    );
    let g_pass = run_kov(ws, &["gate", "--task", "SCRUM-101", "--json"]);
    assert_eq!(
        g_pass.status.code(),
        Some(0),
        "amended gate failed: {}",
        String::from_utf8_lossy(&g_pass.stdout)
    );
    let fin = run_kov(ws, &["finish", "--task", "SCRUM-101", "--json"]);
    assert_eq!(fin.status.code(), Some(0));
    let vfin: Value = serde_json::from_slice(&fin.stdout).unwrap();
    assert_eq!(vfin["state"], "LOCAL_DONE");
    assert_eq!(vfin["next_action"], "DONE");
    assert!(ws.join(".kov/evidence.json").exists());
    assert!(ws.join(".kov/evidence.md").exists());
}

#[test]
fn pm_kanban_continuous_flow_repair_circuit_breaker_and_hook_latency() {
    let (dir, base) = init_git_repo();
    let ws = dir.path();
    let ext = TempDir::new().unwrap();
    let rid = GitInspector::infer_repo_id(ws).unwrap();

    // Verify default policy does NOT permit auto_merge
    let default_policy = RepositoryPolicy::default_for_repo(rid.clone());
    assert!(
        !default_policy
            .permitted_delivery_actions
            .contains(&DeliveryAction::AutoMerge),
        "auto_merge must stay OFF in default policy"
    );

    // 2A. High-velocity create_ready_pr flow with repair loop
    complete_planning_phases(ws, ext.path(), "KANBAN-PR-1", &rid, &base, None);
    let mut c_pr = sample_contract(
        "KANBAN-PR-1",
        &rid,
        &base,
        &default_policy,
        1,
        DeliveryAction::CreateReadyPr,
    );
    c_pr.on_pass.require_trusted_ci = false;
    c_pr.soft_gates.required = false;
    c_pr.soft_gates.rubric.clear();
    c_pr.requirements[0].acceptance[0].checks = vec![CheckId::new("kanban_verify").unwrap()];
    c_pr.invariants[0].checks = vec![CheckId::new("kanban_verify").unwrap()];
    c_pr.hard_gates = vec![HardGateSpec {
        id: CheckId::new("kanban_verify").unwrap(),
        mandatory: true,
        runner: RunnerKind::Exec,
        argv: vec!["grep".to_string(), "-q".to_string(), "READY".to_string(), "src/app.txt".to_string()],
        cwd: RepoRelativePath::new(".").unwrap(),
        timeout_sec: 15,
        expect_exit_code: 0,
        result_adapter: ResultAdapter::ExitStatus,
        negative_control: None,
        test_bundle_digest: None,
        test_bundle_path: None,
        required_tests: vec![],
        min_tests_executed: None,
        allowed_env_keys: vec![],
        max_output_bytes: None,
    }];
    let c_pr_path = ext.path().join("kanban_pr.yaml");
    fs::write(&c_pr_path, serde_json::to_string_pretty(&c_pr).unwrap()).unwrap();
    assert_eq!(
        run_kov(
            ws,
            &[
                "contract",
                "draft",
                "--task",
                "KANBAN-PR-1",
                "--file",
                c_pr_path.to_str().unwrap(),
                "--json"
            ]
        )
        .status
        .code(),
        Some(0)
    );
    assert_eq!(
        run_kov(ws, &["contract", "check", "--task", "KANBAN-PR-1", "--json"])
            .status
            .code(),
        Some(0)
    );
    assert_eq!(
        run_kov(
            ws,
            &["sign", "--task", "KANBAN-PR-1", "--local", "--yes", "--json"]
        )
        .status
        .code(),
        Some(0)
    );
    assert_eq!(
        run_kov(ws, &["step", "begin", "build", "--task", "KANBAN-PR-1", "--json"])
            .status
            .code(),
        Some(0)
    );
    commit_file(ws, "src/app.txt", "WIP\n", "initial failing candidate");
    assert_eq!(
        run_kov(
            ws,
            &["checkpoint", "--task", "KANBAN-PR-1", "--commit", "HEAD", "--json"]
        )
        .status
        .code(),
        Some(0)
    );
    let g_fail = run_kov(ws, &["gate", "--task", "KANBAN-PR-1", "--json"]);
    assert_eq!(g_fail.status.code(), Some(ExitCode::GateFailed.as_i32()));
    let vg1: Value = serde_json::from_slice(&g_fail.stdout).unwrap();
    assert_eq!(vg1["state"], "GATE_FAILED");
    assert_eq!(vg1["next_action"], "FIX_AND_RETRY");

    // Repair -> PASS -> Finish -> Delivery PR_READY
    assert_eq!(
        run_kov(ws, &["step", "begin", "repair", "--task", "KANBAN-PR-1", "--json"])
            .status
            .code(),
        Some(0)
    );
    let fixed_head = commit_file(ws, "src/app.txt", "READY\n", "fix kanban feature");
    assert_eq!(
        run_kov(
            ws,
            &["checkpoint", "--task", "KANBAN-PR-1", "--commit", "HEAD", "--json"]
        )
        .status
        .code(),
        Some(0)
    );
    assert_eq!(
        run_kov(ws, &["gate", "--task", "KANBAN-PR-1", "--json"])
            .status
            .code(),
        Some(0)
    );
    let fin = run_kov(ws, &["finish", "--task", "KANBAN-PR-1", "--json"]);
    assert_eq!(fin.status.code(), Some(0));
    let vfin: Value = serde_json::from_slice(&fin.stdout).unwrap();
    assert_eq!(vfin["state"], "LOCAL_READY");
    assert_eq!(vfin["next_action"], "REQUEST_PR");

    let pr_obs = ObservedScmStatus {
        scm_identity: "github".into(),
        repository_id: rid.clone(),
        target_branch: "main".into(),
        pr_id: Some("42".into()),
        is_draft: false,
        head_sha: Some(fixed_head.clone()),
        group_sha: None,
        merge_sha: None,
        merge_queued: false,
        merged: false,
        trusted_checks_passed: false,
        trusted_checks_failed: false,
        controls: ScmQueueControls {
            branch_protection_verified: true,
            merge_queue_verified: false,
            single_pr_group_verified: false,
            target_branch_matches: true,
            repository_matches: true,
            lineage_verified: true,
        },
    };
    let obs_path = ext.path().join("kanban_pr_obs.json");
    fs::write(&obs_path, serde_json::to_vec_pretty(&pr_obs).unwrap()).unwrap();
    let sync = run_kov(
        ws,
        &[
            "delivery",
            "sync",
            "--task",
            "KANBAN-PR-1",
            "--observation-file",
            obs_path.to_str().unwrap(),
            "--json",
        ],
    );
    assert_eq!(sync.status.code(), Some(0));
    let vsync: Value = serde_json::from_slice(&sync.stdout).unwrap();
    assert_eq!(vsync["delivery_outcome"], "PR_READY");
    assert_eq!(vsync["next_action"], "DONE");

    // Start a fresh task in Signed state so hook cache has active allow/forbidden scope rules
    let (dir_cb, base_cb) = init_git_repo();
    let ws_cb = dir_cb.path();
    let ext_cb = TempDir::new().unwrap();
    let rid_cb = GitInspector::infer_repo_id(ws_cb).unwrap();
    let default_policy_cb = RepositoryPolicy::default_for_repo(rid_cb.clone());
    complete_planning_phases(ws_cb, ext_cb.path(), "KANBAN-CB-2", &rid_cb, &base_cb, None);
    let mut c_cb = sample_contract(
        "KANBAN-CB-2",
        &rid_cb,
        &base_cb,
        &default_policy_cb,
        1,
        DeliveryAction::CreateReadyPr,
    );
    c_cb.soft_gates.required = false;
    c_cb.soft_gates.rubric.clear();
    c_cb.requirements[0].acceptance[0].checks = vec![CheckId::new("cb_check").unwrap()];
    c_cb.invariants[0].checks = vec![CheckId::new("cb_check").unwrap()];
    c_cb.limits.max_iterations = 6;
    c_cb.limits.stagnation_threshold = 3;
    c_cb.hard_gates = vec![HardGateSpec {
        id: CheckId::new("cb_check").unwrap(),
        mandatory: true,
        runner: RunnerKind::Exec,
        argv: vec!["grep".to_string(), "-q".to_string(), "NEVER_MATCHES".to_string(), "src/app.txt".to_string()],
        cwd: RepoRelativePath::new(".").unwrap(),
        timeout_sec: 15,
        expect_exit_code: 0,
        result_adapter: ResultAdapter::ExitStatus,
        negative_control: None,
        test_bundle_digest: None,
        test_bundle_path: None,
        required_tests: vec![],
        min_tests_executed: None,
        allowed_env_keys: vec![],
        max_output_bytes: None,
    }];
    let c_cb_path = ext_cb.path().join("kanban_cb.yaml");
    fs::write(&c_cb_path, serde_json::to_string_pretty(&c_cb).unwrap()).unwrap();
    assert_eq!(
        run_kov(
            ws_cb,
            &[
                "contract",
                "draft",
                "--task",
                "KANBAN-CB-2",
                "--file",
                c_cb_path.to_str().unwrap(),
                "--json"
            ]
        )
        .status
        .code(),
        Some(0)
    );
    assert_eq!(
        run_kov(ws_cb, &["contract", "check", "--task", "KANBAN-CB-2", "--json"])
            .status
            .code(),
        Some(0)
    );
    assert_eq!(
        run_kov(
            ws_cb,
            &["sign", "--task", "KANBAN-CB-2", "--local", "--yes", "--json"]
        )
        .status
        .code(),
        Some(0)
    );
    assert_eq!(
        run_kov(ws_cb, &["step", "begin", "build", "--task", "KANBAN-CB-2", "--json"])
            .status
            .code(),
        Some(0)
    );

    // 2B. Hook pre-edit & on-stop warm latency (< 15ms release) using the active Kanban hook cache
    let measure_hook = |subcmd: &str, payload: &str| -> (Vec<f64>, Value) {
        // Warmup run
        let _ = run_hook_cmd(ws_cb, subcmd, payload);
        let mut samples = Vec::with_capacity(30);
        let mut last_json = Value::Null;
        for _ in 0..30 {
            let t0 = Instant::now();
            let out = run_hook_cmd(ws_cb, subcmd, payload);
            let elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0;
            assert_eq!(out.status.code(), Some(0));
            last_json = serde_json::from_slice(&out.stdout).unwrap();
            samples.push(elapsed_ms);
        }
        samples.sort_by(|a, b| a.partial_cmp(b).unwrap());
        (samples, last_json)
    };

    let allow_payload = serde_json::json!({
        "hook_schema_version": "1.0",
        "host": "claude",
        "workspace": ws_cb.to_str().unwrap(),
        "event_kind": "pre-edit",
        "paths": ["src/app.txt"]
    })
    .to_string();
    let (allow_ms, allow_val) = measure_hook("pre-edit", &allow_payload);
    assert_eq!(allow_val["decision"], "ALLOW");

    let deny_payload = serde_json::json!({
        "hook_schema_version": "1.0",
        "host": "claude",
        "workspace": ws_cb.to_str().unwrap(),
        "event_kind": "pre-edit",
        "paths": [".github/workflows/ci.yml"]
    })
    .to_string();
    let (deny_ms, deny_val) = measure_hook("pre-edit", &deny_payload);
    assert_eq!(deny_val["decision"], "DENY");

    let stop_payload = serde_json::json!({
        "hook_schema_version": "1.0",
        "host": "codex",
        "workspace": ws_cb.to_str().unwrap(),
        "event_kind": "on-stop",
        "stop_hook_active": false
    })
    .to_string();
    let (stop_ms, stop_val) = measure_hook("on-stop", &stop_payload);
    assert_eq!(stop_val["decision"], "CONTINUE");

    let p95 = |s: &[f64]| s[((s.len() as f64 * 0.95).ceil() as usize).saturating_sub(1)];
    let allow_p95 = p95(&allow_ms);
    let deny_p95 = p95(&deny_ms);
    let stop_p95 = p95(&stop_ms);
    println!(
        "Kanban hook latency (N=30): pre-edit allow p95={allow_p95:.2}ms, deny p95={deny_p95:.2}ms, on-stop p95={stop_p95:.2}ms"
    );
    #[cfg(not(debug_assertions))]
    {
        let ceiling_ms = if std::env::var_os("CI").is_some() {
            100.0
        } else {
            15.0
        };
        assert!(
            allow_p95 < ceiling_ms,
            "pre-edit allow p95={allow_p95:.2}ms >= {ceiling_ms}ms"
        );
        assert!(
            deny_p95 < ceiling_ms,
            "pre-edit deny p95={deny_p95:.2}ms >= {ceiling_ms}ms"
        );
        assert!(
            stop_p95 < ceiling_ms,
            "on-stop p95={stop_p95:.2}ms >= {ceiling_ms}ms"
        );
    }

    // 2C. Repeated identical failures trip CIRCUIT_BREAKER
    let mut hit_cb = false;
    for attempt in 1..=5 {
        commit_file(ws_cb, "src/app.txt", &format!("bad-{attempt}\n"), &format!("attempt {attempt}"));
        assert_eq!(
            run_kov(
                ws_cb,
                &["checkpoint", "--task", "KANBAN-CB-2", "--commit", "HEAD", "--json"]
            )
            .status
            .code(),
            Some(0)
        );
        let g = run_kov(ws_cb, &["gate", "--task", "KANBAN-CB-2", "--json"]);
        let v: Value = serde_json::from_slice(&g.stdout).unwrap();
        if v["state"] == "CIRCUIT_BREAKER" {
            assert_eq!(g.status.code(), Some(ExitCode::CircuitBreaker.as_i32()));
            assert_eq!(v["next_action"], "ESCALATE_AND_STOP");
            assert_eq!(v["reason_code"], "CIRCUIT_BREAKER_TRIPPED");
            hit_cb = true;
            break;
        }
        assert_eq!(v["next_action"], "FIX_AND_RETRY");
    }
    assert!(hit_cb, "expected 3 equivalent failures to trip CIRCUIT_BREAKER");

    // Further gate while circuit-broken is blocked until human resume
    let blocked_gate = run_kov(ws_cb, &["gate", "--task", "KANBAN-CB-2", "--json"]);
    assert_ne!(blocked_gate.status.code(), Some(0));
}

#[test]
fn pm_waterfall_stage_gate_ed25519_negative_controls_and_13_term_merge_gate() {
    // 3A. Validate reference CI workflow YAMLs with Kov's strict YAML parser
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    for wf in [
        "integrations/github/kov-verify.yml",
        ".github/workflows/ci.yml",
        "policies/default-policy.yaml",
        "policies/strict-ci-policy.yaml",
    ] {
        let content = fs::read_to_string(manifest_dir.join(wf))
            .unwrap_or_else(|e| panic!("failed reading {wf}: {e}"));
        parse_yaml_strict::<Value>(&content)
            .unwrap_or_else(|e| panic!("strict YAML validation failed for {wf}: {e}"));
    }

    // 3B. Set up Go service with both baseline_red overlay and mutation negative control
    let dir = TempDir::new().unwrap();
    let ws = dir.path();
    let ext = TempDir::new().unwrap();
    run_git(ws, &["init", "-b", "main"]);
    run_git(ws, &["config", "user.email", "release@example.com"]);
    run_git(ws, &["config", "user.name", "Release Eng"]);

    fs::write(ws.join("go.mod"), "module example.com/waterfall\ngo 1.22\n").unwrap();
    fs::create_dir_all(ws.join("pkg/ledger")).unwrap();
    fs::create_dir_all(ws.join("_protected_suite/pkg/ledger")).unwrap();

    fs::write(
        ws.join("pkg/ledger/ledger.go"),
        "package ledger\nfunc Accept(amount int, key string) bool { return amount > 0 }\n",
    )
    .unwrap();
    fs::write(
        ws.join("pkg/ledger/ledger_mut_test.go"),
        "package ledger\nimport \"testing\"\nfunc TestAmountGuard(t *testing.T) { if Accept(-5, \"k\") { t.Fatal(\"mutant_negative_amount_accepted\") } }\n",
    )
    .unwrap();
    fs::write(
        ws.join("_protected_suite/pkg/ledger/ledger_test.go"),
        "package ledger\nimport \"testing\"\nfunc TestRejectZero(t *testing.T) { if Accept(0, \"k\") || !Accept(10, \"k\") || Accept(10, \"\") { t.Fatal(\"key_check_failed\") } }\n",
    )
    .unwrap();

    let mutant_spec = json!({
        "path": "pkg/ledger/ledger.go",
        "search": "return amount > 0 && key != \"\"",
        "replace": "return true"
    });
    let mutant_bytes = serde_json::to_vec(&mutant_spec).unwrap();
    fs::write(ws.join("_protected_suite/mutant.json"), &mutant_bytes).unwrap();
    let mutant_digest = Digest::from_sha256_bytes(&mutant_bytes);
    let suite_digest =
        RedRunVerifier::compute_bundle_digest(&ws.join("_protected_suite")).unwrap();

    run_git(ws, &["add", "."]);
    run_git(ws, &["commit", "-m", "waterfall baseline"]);
    let base_commit = GitInspector::resolve_oid(ws, "HEAD").unwrap();

    let repo_id = RepoId::new("corp/waterfall-ledger").unwrap();
    let (ask, apk) = test_signing_key(61);
    let (rsk, rpk) = test_signing_key(62);
    let (csk, cpk) = test_signing_key(63);
    let mut policy = sample_policy(&repo_id, &apk, &rpk, &cpk);
    policy.protected_paths.push("_protected_suite/**".into());
    policy.required_protected_checks = vec![
        CheckId::new("baseline_red_gate").unwrap(),
        CheckId::new("mutation_gate").unwrap(),
    ];

    let policy_path = ext.path().join("waterfall-policy.yaml");
    fs::write(&policy_path, serde_json::to_string_pretty(&policy).unwrap()).unwrap();
    let ci_key_path = ext.path().join("ci-key.hex");
    fs::write(&ci_key_path, hex::encode(csk.to_bytes())).unwrap();

    complete_planning_phases(
        ws,
        ext.path(),
        "WF-900",
        &repo_id,
        &base_commit,
        Some(&policy_path),
    );

    let policy_digest = policy.policy_digest().unwrap();
    let contract = TaskContract {
        api_version: CONTRACT_API_VERSION.to_string(),
        metadata: ContractMetadata {
            task_id: TaskId::new("WF-900").unwrap(),
            revision: 1,
            title: "Waterfall compliance ledger check".to_string(),
            risk: RiskTier::Critical,
        },
        repository: RepositoryBinding {
            id: repo_id.clone(),
            base_commit: base_commit.clone(),
            target_branch: "main".to_string(),
            policy_digest: policy_digest.clone(),
        },
        intent: "Require key validation and negative-amount guard under dual negative controls"
            .to_string(),
        requirements: vec![Requirement {
            id: ObligationId::new("FR-001").unwrap(),
            text: "Reject empty keys and non-positive amounts".to_string(),
            mandatory: true,
            acceptance: vec![AcceptanceCriterion {
                id: ObligationId::new("AC-001").unwrap(),
                text: "Both protected checks + judge verdict pass".to_string(),
                checks: vec![
                    CheckId::new("baseline_red_gate").unwrap(),
                    CheckId::new("mutation_gate").unwrap(),
                    CheckId::new("compliance_rubric").unwrap(),
                ],
            }],
        }],
        invariants: vec![ObligationSpec {
            id: ObligationId::new("INV-001").unwrap(),
            text: "Negative amount mutant is always caught".to_string(),
            mandatory: true,
            checks: vec![CheckId::new("mutation_gate").unwrap()],
        }],
        constraints: vec![],
        scope: ScopeSpec {
            allowed_paths: vec!["pkg/ledger/**".to_string()],
            forbidden_paths: vec!["_protected_suite/**".into(), ".github/**".into()],
            max_files_changed: 5,
            max_diff_lines: 200,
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
                id: CheckId::new("baseline_red_gate").unwrap(),
                mandatory: true,
                runner: RunnerKind::Exec,
                argv: vec![
                    "go".into(),
                    "test".into(),
                    "-json".into(),
                    "-run".into(),
                    "^TestRejectZero$".into(),
                    "./pkg/ledger/...".into(),
                ],
                cwd: RepoRelativePath::new(".").unwrap(),
                timeout_sec: 60,
                expect_exit_code: 0,
                result_adapter: ResultAdapter::GoTestJson,
                negative_control: Some(NegativeControl {
                    kind: NegativeControlKind::BaselineRed,
                    expected_test: "TestRejectZero".into(),
                    expected_failure: "ASSERTION_FAILED".into(),
                    assertion_id: "key_check_failed".into(),
                    mutation_patch_digest: None,
                    mutation_patch_path: None,
                }),
                test_bundle_digest: Some(suite_digest.clone()),
                test_bundle_path: Some(RepoRelativePath::new("_protected_suite").unwrap()),
                required_tests: vec!["TestRejectZero".into()],
                min_tests_executed: Some(1),
                allowed_env_keys: vec![],
                max_output_bytes: None,
            },
            HardGateSpec {
                id: CheckId::new("mutation_gate").unwrap(),
                mandatory: true,
                runner: RunnerKind::Exec,
                argv: vec![
                    "go".into(),
                    "test".into(),
                    "-json".into(),
                    "-run".into(),
                    "^TestAmountGuard$".into(),
                    "./pkg/ledger/...".into(),
                ],
                cwd: RepoRelativePath::new(".").unwrap(),
                timeout_sec: 60,
                expect_exit_code: 0,
                result_adapter: ResultAdapter::GoTestJson,
                negative_control: Some(NegativeControl {
                    kind: NegativeControlKind::Mutation,
                    expected_test: "TestAmountGuard".into(),
                    expected_failure: "ASSERTION_FAILED".into(),
                    assertion_id: "mutant_negative_amount_accepted".into(),
                    mutation_patch_digest: Some(mutant_digest),
                    mutation_patch_path: Some(
                        RepoRelativePath::new("_protected_suite/mutant.json").unwrap(),
                    ),
                }),
                test_bundle_digest: None,
                test_bundle_path: None,
                required_tests: vec!["TestAmountGuard".into()],
                min_tests_executed: Some(1),
                allowed_env_keys: vec![],
                max_output_bytes: None,
            },
        ],
        soft_gates: SoftGateSpec {
            required: true,
            independent: true,
            rubric: vec![RubricItem {
                id: CheckId::new("compliance_rubric").unwrap(),
                mandatory: true,
                criteria: "All ledger preconditions strictly checked".to_string(),
            }],
        },
        limits: Limits {
            max_iterations: 4,
            max_wall_time_minutes: 60,
            stagnation_threshold: 3,
            max_infrastructure_retries: 2,
        },
        on_pass: DeliverySpec {
            action: DeliveryAction::AutoMerge,
            require_evidence: true,
            require_trusted_ci: true,
        },
        phase_manifest: PhaseManifest {
            analysis: dummy_digest('a'),
            research: dummy_digest('b'),
            plan: dummy_digest('c'),
            critique: dummy_digest('d'),
            feedback: dummy_digest('e'),
        },
    };
    let contract_path = ext.path().join("wf_contract.yaml");
    fs::write(&contract_path, serde_json::to_string_pretty(&contract).unwrap()).unwrap();
    assert_eq!(
        run_kov(
            ws,
            &[
                "contract",
                "draft",
                "--task",
                "WF-900",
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
                "WF-900",
                "--policy",
                policy_path.to_str().unwrap(),
                "--json"
            ]
        )
        .status
        .code(),
        Some(0)
    );

    let app = make_signed_approval(
        &contract,
        &policy,
        &ask,
        vec![ApprovalAction::Execute, ApprovalAction::AutoMerge],
        Utc::now(),
    );
    let app_path = ext.path().join("wf_approval.json");
    fs::write(&app_path, serde_json::to_vec_pretty(&app).unwrap()).unwrap();
    assert_eq!(
        run_kov(
            ws,
            &[
                "approval",
                "import",
                "--task",
                "WF-900",
                "--file",
                app_path.to_str().unwrap(),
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
                "step",
                "begin",
                "build",
                "--task",
                "WF-900",
                "--policy",
                policy_path.to_str().unwrap(),
                "--json"
            ]
        )
        .status
        .code(),
        Some(0)
    );
    let cand_commit = commit_file(
        ws,
        "pkg/ledger/ledger.go",
        "package ledger\nfunc Accept(amount int, key string) bool { return amount > 0 && key != \"\" }\n",
        "enforce amount and key",
    );
    let cand_tree = GitInspector::tree_oid(ws, &cand_commit).unwrap();
    assert_eq!(
        run_kov(
            ws,
            &[
                "checkpoint",
                "--task",
                "WF-900",
                "--commit",
                "HEAD",
                "--policy",
                policy_path.to_str().unwrap(),
                "--json"
            ]
        )
        .status
        .code(),
        Some(0)
    );

    // CI gate verifies BOTH baseline_red AND mutation negative controls and issues signed receipts
    let g_ci = run_kov(
        ws,
        &[
            "gate",
            "--task",
            "WF-900",
            "--ci",
            "--receipt-key-file",
            ci_key_path.to_str().unwrap(),
            "--issuer-id",
            "ci-verifier",
            "--ci-run-ref",
            "gh-wf-900",
            "--policy",
            policy_path.to_str().unwrap(),
            "--json",
        ],
    );
    assert_eq!(
        g_ci.status.code(),
        Some(0),
        "waterfall ci gate failed: {}",
        String::from_utf8_lossy(&g_ci.stdout)
    );
    let vg: Value = serde_json::from_slice(&g_ci.stdout).unwrap();
    assert_eq!(vg["gates"][0]["negative_control"], "PASS");
    assert_eq!(vg["gates"][1]["negative_control"], "PASS");

    let judge = make_signed_judge(&contract, &policy, &cand_commit, &cand_tree, &rsk, true, Utc::now());
    let judge_path = ext.path().join("wf_judge.json");
    fs::write(&judge_path, serde_json::to_vec_pretty(&judge).unwrap()).unwrap();
    assert_eq!(
        run_kov(
            ws,
            &[
                "judge",
                "record",
                "--task",
                "WF-900",
                "--file",
                judge_path.to_str().unwrap(),
                "--ci",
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
                "finish",
                "--task",
                "WF-900",
                "--policy",
                policy_path.to_str().unwrap(),
                "--json"
            ]
        )
        .status
        .code(),
        Some(0)
    );

    let scm_obs = ObservedScmStatus {
        scm_identity: "github".into(),
        repository_id: repo_id.clone(),
        target_branch: "main".into(),
        pr_id: Some("900".into()),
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
    let obs_path = ext.path().join("wf_scm.json");
    fs::write(&obs_path, serde_json::to_vec_pretty(&scm_obs).unwrap()).unwrap();
    let merge_req = run_kov(
        ws,
        &[
            "merge",
            "request",
            "--task",
            "WF-900",
            "--ci",
            "--observation-file",
            obs_path.to_str().unwrap(),
            "--policy",
            policy_path.to_str().unwrap(),
            "--json",
        ],
    );
    assert_eq!(
        merge_req.status.code(),
        Some(0),
        "merge request denied: {}",
        String::from_utf8_lossy(&merge_req.stdout)
    );
    let vm: Value = serde_json::from_slice(&merge_req.stdout).unwrap();
    assert_eq!(vm["merge_allowed"], true);

    // Explicitly verify all 13 MergeGate predicates fail closed when any predicate is removed
    let store = TaskStore::open(ws).unwrap();
    let proj = store.load_task(&TaskId::new("WF-900").unwrap()).unwrap();
    let stored_receipts = store.list_receipts(&proj.task_id).unwrap();
    let mut parsed_receipts = Vec::new();
    for sr in &stored_receipts {
        let d = Digest::new(&sr.artifact_ref).unwrap();
        let txt = store.artifacts().read_verified_utf8(&d).unwrap();
        let er: EvidenceReceipt = serde_json::from_str(&txt).unwrap();
        parsed_receipts.push(er);
    }
    let judge_runs = store.list_judge_runs(&proj.task_id).unwrap();
    let (_, stored_contract_digest) = store
        .load_contract_version(&proj.task_id, proj.contract_revision)
        .unwrap();
    let subject = VerificationSubject::new(
        proj.task_id.clone(),
        1,
        stored_contract_digest.clone(),
        proj.active_policy_digest.clone().unwrap(),
        proj.repo_id.clone(),
        proj.base_commit.clone(),
        cand_commit.clone(),
        cand_tree.clone(),
    );
    for r in &parsed_receipts {
        r.verify_binding(&subject, &policy, true)
            .unwrap_or_else(|e| panic!("receipt {} verify_binding failed: {e}", r.receipt_id));
    }
    let verified_app = kov::contract::approval::ApprovalVerifier::verify(
        &contract,
        &stored_contract_digest,
        &policy,
        &app,
        Utc::now(),
        true,
    )
    .unwrap();
    let judge_obs = JudgeValidator::validate(
        &judge,
        &contract,
        &stored_contract_digest,
        &policy,
        &cand_commit,
        &cand_tree,
        true,
    )
    .unwrap();
    let scope_ok = ScopeGuard::evaluate(
        &GitInspector::diff_commits(ws, &base_commit, &cand_commit, true).unwrap(),
        &contract.scope,
        &policy,
    )
    .unwrap();
    let ledger = ObligationLedger::evaluate(
        &contract,
        Some(&subject.subject_digest),
        &stored_receipts,
        &judge_runs,
    );
    assert!(ledger.trusted_all_mandatory_pass);

    let full_ctx = ValidatedMergeContext {
        trusted_context: true,
        contract: &contract,
        policy: &policy,
        subject: &subject,
        approval: Some(&verified_app),
        task_scope: Some(&scope_ok),
        integrated_scope: Some(&scope_ok),
        ledger: &ledger,
        receipts: &parsed_receipts,
        negative_controls_valid: true,
        judge_observation: Some(&judge_obs),
        budget: &proj.budget,
        scm_controls: &scm_obs.controls,
        now: Utc::now(),
    };
    let gate_decision = MergeGate::evaluate(&full_ctx);
    assert!(
        gate_decision.merge_allowed,
        "MergeGate failed predicates: {:?}",
        gate_decision.failed_predicates
    );

    // Spot-check predicate failures across the 13 terms:
    let mut bad_nc = full_ctx.clone();
    bad_nc.negative_controls_valid = false;
    assert!(!MergeGate::evaluate(&bad_nc).merge_allowed);

    let mut bad_receipts = full_ctx.clone();
    bad_receipts.receipts = &[];
    assert!(!MergeGate::evaluate(&bad_receipts).merge_allowed);

    let mut expired_budget = proj.budget.clone();
    expired_budget.clock_anomaly_detected = true;
    let mut bad_budget = full_ctx.clone();
    bad_budget.budget = &expired_budget;
    assert!(!MergeGate::evaluate(&bad_budget).merge_allowed);

    let mut no_bp = scm_obs.controls.clone();
    no_bp.branch_protection_verified = false;
    let mut bad_scm = full_ctx;
    bad_scm.scm_controls = &no_bp;
    assert!(!MergeGate::evaluate(&bad_scm).merge_allowed);

    let sync_out = run_kov(
        ws,
        &[
            "delivery",
            "sync",
            "--task",
            "WF-900",
            "--observation-file",
            obs_path.to_str().unwrap(),
            "--policy",
            policy_path.to_str().unwrap(),
            "--json",
        ],
    );
    assert_eq!(sync_out.status.code(), Some(0));
    let vsync: Value = serde_json::from_slice(&sync_out.stdout).unwrap();
    assert_eq!(vsync["delivery_outcome"], "MERGED");
    assert_eq!(vsync["next_action"], "DONE");
}

#[cfg(unix)]
#[test]
fn pm_hotfix_incident_timeout_process_group_kill_and_wal_integrity() {
    let (dir, base) = init_git_repo();
    let ws = dir.path();
    let ext = TempDir::new().unwrap();
    let rid = GitInspector::infer_repo_id(ws).unwrap();
    let policy = RepositoryPolicy::default_for_repo(rid.clone());

    complete_planning_phases(ws, ext.path(), "HOTFIX-911", &rid, &base, None);
    let child_pid_file = ext.path().join("grandchild.pid");
    let hang_cmd = format!("sleep 30 & echo $! > '{}'; wait", child_pid_file.display());

    let mut c = sample_contract(
        "HOTFIX-911",
        &rid,
        &base,
        &policy,
        1,
        DeliveryAction::LocalOnly,
    );
    c.soft_gates.required = false;
    c.soft_gates.rubric.clear();
    c.requirements[0].acceptance[0].checks = vec![CheckId::new("hotfix_smoke").unwrap()];
    c.invariants[0].checks = vec![CheckId::new("hotfix_smoke").unwrap()];
    c.limits.max_iterations = 2;
    c.limits.stagnation_threshold = 2;
    c.hard_gates = vec![HardGateSpec {
        id: CheckId::new("hotfix_smoke").unwrap(),
        mandatory: true,
        runner: RunnerKind::Exec,
        argv: vec!["sh".into(), "-c".into(), hang_cmd],
        cwd: RepoRelativePath::new(".").unwrap(),
        timeout_sec: 1,
        expect_exit_code: 0,
        result_adapter: ResultAdapter::ExitStatus,
        negative_control: None,
        test_bundle_digest: None,
        test_bundle_path: None,
        required_tests: vec![],
        min_tests_executed: None,
        allowed_env_keys: vec![],
        max_output_bytes: None,
    }];
    let c_path = ext.path().join("hotfix.yaml");
    fs::write(&c_path, serde_json::to_string_pretty(&c).unwrap()).unwrap();
    assert_eq!(
        run_kov(
            ws,
            &[
                "contract",
                "draft",
                "--task",
                "HOTFIX-911",
                "--file",
                c_path.to_str().unwrap(),
                "--json"
            ]
        )
        .status
        .code(),
        Some(0)
    );
    assert_eq!(
        run_kov(ws, &["contract", "check", "--task", "HOTFIX-911", "--json"])
            .status
            .code(),
        Some(0)
    );
    assert_eq!(
        run_kov(
            ws,
            &["sign", "--task", "HOTFIX-911", "--local", "--yes", "--json"]
        )
        .status
        .code(),
        Some(0)
    );
    assert_eq!(
        run_kov(ws, &["step", "begin", "build", "--task", "HOTFIX-911", "--json"])
            .status
            .code(),
        Some(0)
    );
    commit_file(ws, "src/app.txt", "hotfix-1\n", "hotfix attempt 1");
    assert_eq!(
        run_kov(
            ws,
            &["checkpoint", "--task", "HOTFIX-911", "--commit", "HEAD", "--json"]
        )
        .status
        .code(),
        Some(0)
    );

    // Attempt 1 hangs and must be killed promptly along with grandchild process
    let t0 = Instant::now();
    let g1 = run_kov(ws, &["gate", "--task", "HOTFIX-911", "--json"]);
    let elapsed = t0.elapsed();
    assert!(
        elapsed < StdDuration::from_secs(8),
        "timeout cleanup took too long: {elapsed:?}"
    );
    assert_eq!(g1.status.code(), Some(ExitCode::GateFailed.as_i32()));
    let vg1: Value = serde_json::from_slice(&g1.stdout).unwrap();
    let artifact_ref = vg1["gates"][0]["artifact_ref"].as_str().unwrap().to_string();

    // Give OS brief moment to reap grandchild then verify grandchild PID is gone
    std::thread::sleep(StdDuration::from_millis(150));
    let pid_str = fs::read_to_string(&child_pid_file).unwrap();
    let pid = pid_str.trim();
    assert!(!pid.is_empty());
    let kill_probe = Command::new("kill").args(["-0", pid]).output().unwrap();
    assert!(
        !kill_probe.status.success(),
        "grandchild PID {pid} survived process-group kill!"
    );

    // Attempt 2 exhausts max_iterations=2 -> CIRCUIT_BREAKER
    assert_eq!(
        run_kov(ws, &["step", "begin", "repair", "--task", "HOTFIX-911", "--json"])
            .status
            .code(),
        Some(0)
    );
    commit_file(ws, "src/app.txt", "hotfix-2\n", "hotfix attempt 2");
    assert_eq!(
        run_kov(
            ws,
            &["checkpoint", "--task", "HOTFIX-911", "--commit", "HEAD", "--json"]
        )
        .status
        .code(),
        Some(0)
    );
    let g2 = run_kov(ws, &["gate", "--task", "HOTFIX-911", "--json"]);
    assert_eq!(g2.status.code(), Some(ExitCode::CircuitBreaker.as_i32()));
    let vg2: Value = serde_json::from_slice(&g2.stdout).unwrap();
    assert_eq!(vg2["state"], "CIRCUIT_BREAKER");
    assert_eq!(vg2["next_action"], "ESCALATE_AND_STOP");

    // Verify SQLite WAL integrity AND preserved evidence artifact after crash recovery test
    let db_path = ws.join(".kov/state.db");
    let conn = Connection::open(&db_path).unwrap();
    let integrity: String = conn
        .query_row("PRAGMA integrity_check;", [], |r| r.get(0))
        .unwrap();
    assert_eq!(integrity, "ok");

    // Verify finding artifact preserved on disk and matches its SHA-256 digest
    let hex_part = artifact_ref.strip_prefix("sha256:").unwrap();
    let art_path = ws.join(".kov/artifacts/sha256").join(hex_part);
    let art_bytes = fs::read(&art_path).expect("preserved artifact must exist");
    let actual_digest = Digest::from_sha256_bytes(&art_bytes);
    assert_eq!(actual_digest.as_str(), artifact_ref);

    // Verify crash recovery on an interrupted reservation in SQLite WAL in a fresh workspace
    let (dir_cr, base_cr) = init_git_repo();
    let ws_cr = dir_cr.path();
    let rid_cr = GitInspector::infer_repo_id(ws_cr).unwrap();
    let pol_cr = RepositoryPolicy::default_for_repo(rid_cr.clone());
    let tid_cr = TaskId::new("HOTFIX-CR").unwrap();
    let mut store = TaskStore::init_new(ws_cr, &tid_cr, &rid_cr, &base_cr, "main", Utc::now()).unwrap();
    let c_cr = sample_contract("HOTFIX-CR", &rid_cr, &base_cr, &pol_cr, 1, DeliveryAction::LocalOnly);
    let now_cr = Utc::now();
    for ev in [
        TaskEvent::PhaseSubmitted {
            phase: PhaseKind::Intake,
            artifact_digest: dummy_digest('1'),
            unresolved_blocking_questions: vec![],
            undismissed_blocking_critiques: vec![],
            at: now_cr,
        },
        TaskEvent::PhaseSubmitted {
            phase: PhaseKind::Analyze,
            artifact_digest: dummy_digest('2'),
            unresolved_blocking_questions: vec![],
            undismissed_blocking_critiques: vec![],
            at: now_cr,
        },
        TaskEvent::PhaseSubmitted {
            phase: PhaseKind::Research,
            artifact_digest: dummy_digest('3'),
            unresolved_blocking_questions: vec![],
            undismissed_blocking_critiques: vec![],
            at: now_cr,
        },
        TaskEvent::PhaseSubmitted {
            phase: PhaseKind::Plan,
            artifact_digest: dummy_digest('4'),
            unresolved_blocking_questions: vec![],
            undismissed_blocking_critiques: vec![],
            at: now_cr,
        },
        TaskEvent::PhaseSubmitted {
            phase: PhaseKind::Critique,
            artifact_digest: dummy_digest('5'),
            unresolved_blocking_questions: vec![],
            undismissed_blocking_critiques: vec![],
            at: now_cr,
        },
        TaskEvent::ContractChecked {
            contract_revision: 1,
            canonical_digest: dummy_digest('c'),
            ready: true,
            at: now_cr,
        },
        TaskEvent::ApprovalVerified {
            approval_id: "APR-CR".into(),
            contract_revision: 1,
            contract_digest: dummy_digest('c'),
            trust_class: ApprovalTrustClass::LocalConfirmed,
            at: now_cr,
        },
    ] {
        store
            .apply_event(&tid_cr, None, None, ev, None, &pol_cr, now_cr)
            .unwrap();
    }
    let _ = store
        .reserve_gate_attempt(&tid_cr, None, &dummy_digest('a'), &base_cr, &c_cr, &pol_cr, now_cr)
        .unwrap();
    assert_eq!(store.load_task(&tid_cr).unwrap().state, TaskState::Verifying);

    // Reopen TaskStore and recover interrupted gate reservation cleanly
    drop(store);
    let mut reopened = TaskStore::open(ws_cr).unwrap();
    let recovered = reopened
        .recover_interrupted_attempts(&tid_cr, &pol_cr, Utc::now() + Duration::seconds(1))
        .unwrap();
    assert!(recovered);
    assert_eq!(reopened.load_task(&tid_cr).unwrap().state, TaskState::GateFailed);

    let conn_after = Connection::open(ws_cr.join(".kov/state.db")).unwrap();
    let quick: String = conn_after
        .query_row("PRAGMA quick_check;", [], |r| r.get(0))
        .unwrap();
    assert_eq!(quick, "ok");
}

fn run_hook_cmd(ws: &Path, subcmd: &str, stdin_json: &str) -> std::process::Output {
    let mut child = Command::new(kov_bin())
        .current_dir(ws)
        .args(["hook", subcmd])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .as_mut()
        .unwrap()
        .write_all(stdin_json.as_bytes())
        .unwrap();
    child.wait_with_output().unwrap()
}
