mod common;

use chrono::{Duration, Utc};
use common::{dummy_digest, make_signed_approval, make_signed_judge, sample_contract, sample_policy, test_signing_key};
use kov::contract::approval::{ApprovalAction, ApprovalTrustClass, ApprovalVerifier};
use kov::contract::compiler::ContractCompiler;
use kov::contract::schema::PhaseKind;
use kov::evidence::ledger::ObligationLedger;
use kov::evidence::merge_gate::{MergeGate, ScmQueueControls, ValidatedMergeContext};
use kov::evidence::receipt::EvidenceReceipt;
use kov::evidence::subject::VerificationSubject;
use kov::gate::scope::ScopeCheckReport;
use kov::judge::JudgeValidator;
use kov::state::budget::BudgetState;
use kov::state::event::TaskEvent;
use kov::state::machine::{StateReducer, TaskProjection, TaskState};
use kov::store::sqlite::StoredReceipt;
use kov::types::{
    CheckId, CheckResult, DeliveryAction, GitOid, ObligationId, RepoId, TaskId, TrustLevel,
    validate_repo_relative_path,
};
use proptest::prelude::*;

proptest! {
    #[test]
    fn prop_pre_approval_cannot_begin_build_or_gate(
        phase_idx in 0usize..6usize
    ) {
        let tid = TaskId::new("PROP-1").unwrap();
        let rid = RepoId::new("org/repo").unwrap();
        let base = GitOid::new("a".repeat(40)).unwrap();
        let mut proj = TaskProjection::new(tid, rid, base.clone(), "main".to_string());
        let pre_states = [
            TaskState::Draft,
            TaskState::Analyzing,
            TaskState::Researching,
            TaskState::Planning,
            TaskState::Critiquing,
            TaskState::DraftValid,
        ];
        proj.state = pre_states[phase_idx];
        let now = Utc::now();
        let build_ev = TaskEvent::PhaseBegun { phase: PhaseKind::Build, at: now };
        prop_assert!(StateReducer::apply(&proj, &build_ev).is_err());

        let gate_ev = TaskEvent::GateAttemptReserved {
            attempt_no: 1,
            subject_digest: dummy_digest('f'),
            candidate_commit: base,
            at: now,
        };
        prop_assert!(StateReducer::apply(&proj, &gate_ev).is_err());
    }

    #[test]
    fn prop_policy_monotonicity_never_relaxes_caps(
        extra_iters in 1u64..100,
        extra_files in 1u64..100,
        extra_lines in 1u64..1000
    ) {
        let rid = RepoId::new("org/repo").unwrap();
        let base = GitOid::new("b".repeat(40)).unwrap();
        let (_, apk) = test_signing_key(1);
        let (_, rpk) = test_signing_key(2);
        let (_, cpk) = test_signing_key(3);
        let pol = sample_policy(&rid, &apk, &rpk, &cpk);
        let mut contract = sample_contract("PROP-2", &rid, &base, &pol, 1, DeliveryAction::LocalOnly);

        contract.limits.max_iterations = pol.max_iterations_cap + extra_iters;
        let rep = ContractCompiler::validate(&contract, &pol, None);
        prop_assert!(!rep.ready);

        contract.limits.max_iterations = 1;
        contract.scope.max_files_changed = pol.max_files_changed_cap + extra_files;
        let rep2 = ContractCompiler::validate(&contract, &pol, None);
        prop_assert!(!rep2.ready);

        contract.scope.max_files_changed = 1;
        contract.scope.max_diff_lines = pol.max_diff_lines_cap + extra_lines;
        let rep3 = ContractCompiler::validate(&contract, &pol, None);
        prop_assert!(!rep3.ready);
    }

    #[test]
    fn prop_path_safety_rejects_traversal_and_absolute(
        seg in "[a-z0-9_]{1,12}"
    ) {
        let p_abs = format!("/{}", seg);
        let p_up = format!("../{}", seg);
        let p_mid = format!("{}/../x", seg);
        let p_nul = format!("{}\0x", seg);
        let p_bs = format!("{}\\x", seg);
        let p_ok = format!("src/{}.rs", seg);
        prop_assert!(validate_repo_relative_path(&p_abs).is_err());
        prop_assert!(validate_repo_relative_path(&p_up).is_err());
        prop_assert!(validate_repo_relative_path(&p_mid).is_err());
        prop_assert!(validate_repo_relative_path(&p_nul).is_err());
        prop_assert!(validate_repo_relative_path(&p_bs).is_err());
        prop_assert!(validate_repo_relative_path(&p_ok).is_ok());
    }

    #[test]
    fn prop_merge_gate_requires_all_conjunctive_predicates(
        disable_idx in 0usize..8usize
    ) {
        let rid = RepoId::new("org/repo").unwrap();
        let base = GitOid::new("1".repeat(40)).unwrap();
        let cand = GitOid::new("2".repeat(40)).unwrap();
        let tree = GitOid::new("3".repeat(40)).unwrap();
        let (ask, apk) = test_signing_key(11);
        let (rsk, rpk) = test_signing_key(12);
        let (csk, cpk) = test_signing_key(13);
        let pol = sample_policy(&rid, &apk, &rpk, &cpk);
        let contract = sample_contract("PROP-3", &rid, &base, &pol, 1, DeliveryAction::AutoMerge);
        let now = Utc::now();
        let snap = ContractCompiler::compile_struct(
            contract.clone(),
            serde_json::to_string(&contract).unwrap().as_bytes(),
            &pol,
        ).unwrap();
        let subject = VerificationSubject::new(
            contract.metadata.task_id.clone(),
            1,
            snap.canonical_digest.clone(),
            snap.policy_digest.clone(),
            rid.clone(),
            base.clone(),
            cand.clone(),
            tree.clone(),
        );
        let approval_rec = make_signed_approval(
            &contract,
            &pol,
            &ask,
            vec![ApprovalAction::Execute, ApprovalAction::AutoMerge],
            now,
        );
        let mut verified_app = ApprovalVerifier::verify(
            &contract,
            &snap.canonical_digest,
            &pol,
            &approval_rec,
            now,
            true,
        ).unwrap();

        let mut receipt = EvidenceReceipt {
            schema_version: "1.0".to_string(),
            receipt_id: "R-1".to_string(),
            task_id: contract.metadata.task_id.clone(),
            contract_revision: 1,
            contract_digest: snap.canonical_digest.clone(),
            policy_digest: snap.policy_digest.clone(),
            repository_id: rid.clone(),
            base_commit: base.clone(),
            candidate_commit: cand.clone(),
            candidate_tree: tree.clone(),
            check_id: CheckId::new("hard_check").unwrap(),
            obligation_ids: vec![ObligationId::new("AC-001").unwrap()],
            verifier_digest: dummy_digest('9'),
            suite_digest: dummy_digest('8'),
            environment_digest: dummy_digest('7'),
            result: CheckResult::Pass,
            negative_control_receipt: None,
            trust_level: TrustLevel::TrustedAttested,
            issuer_id: "ci-verifier".to_string(),
            ci_run_ref: "run-1".to_string(),
            issued_at: now,
            artifacts: vec![],
            signature_or_authority_ref: String::new(),
        };
        receipt.sign_ed25519(&csk).unwrap();
        let stored_rec = StoredReceipt {
            receipt_digest: receipt.digest().unwrap().to_string(),
            subject_digest: subject.subject_digest.to_string(),
            check_id: "hard_check".to_string(),
            issuer_ref: "ci-verifier".to_string(),
            trust_class: TrustLevel::TrustedAttested,
            artifact_ref: dummy_digest('1').to_string(),
            result: CheckResult::Pass,
        };

        let verdict = make_signed_judge(&contract, &pol, &cand, &tree, &rsk, true, now);
        let mut judge_obs = JudgeValidator::validate(
            &verdict,
            &contract,
            &snap.canonical_digest,
            &pol,
            &cand,
            &tree,
            true,
        ).unwrap();

        let stored_judge = kov::store::sqlite::StoredJudgeRun {
            judge_record_digest: judge_obs.judge_record_digest.to_string(),
            subject_digest: subject.subject_digest.to_string(),
            rubric_digest: verdict.rubric_digest.to_string(),
            reviewer_ref: "reviewer-bot".to_string(),
            trust_class: TrustLevel::TrustedAttested,
            result: "PASS".to_string(),
        };

        let ledger = ObligationLedger::evaluate(&contract, Some(&subject.subject_digest), &[stored_rec], &[stored_judge]);
        let scope_ok = ScopeCheckReport {
            passed: true,
            files_changed: 1,
            diff_lines: 10,
            inconclusive: false,
            violations: vec![],
        };
        let mut controls = ScmQueueControls {
            branch_protection_verified: true,
            merge_queue_verified: true,
            single_pr_group_verified: true,
            target_branch_matches: true,
            repository_matches: true,
            lineage_verified: true,
        };
        let mut budget = BudgetState {
            execution_started_at: Some(now - Duration::minutes(5)),
            ..Default::default()
        };

        let mut trusted_context = true;
        let mut neg_ctrl = true;
        let mut integrated_ok = scope_ok.clone();

        match disable_idx {
            0 => trusted_context = false,
            1 => verified_app.trust_class = ApprovalTrustClass::LocalConfirmed,
            2 => controls.merge_queue_verified = false,
            3 => controls.branch_protection_verified = false,
            4 => neg_ctrl = false,
            5 => judge_obs.trust_class = TrustLevel::LocalObserved,
            6 => integrated_ok.passed = false,
            7 => budget.clock_anomaly_detected = true,
            _ => {}
        }

        let ctx = ValidatedMergeContext {
            trusted_context,
            contract: &contract,
            policy: &pol,
            subject: &subject,
            approval: Some(&verified_app),
            task_scope: Some(&scope_ok),
            integrated_scope: Some(&integrated_ok),
            ledger: &ledger,
            receipts: &[receipt],
            negative_controls_valid: neg_ctrl,
            judge_observation: Some(&judge_obs),
            budget: &budget,
            scm_controls: &controls,
            now,
        };
        let dec = MergeGate::evaluate(&ctx);
        prop_assert!(!dec.merge_allowed, "disable_idx={disable_idx} should deny merge");
    }
}
