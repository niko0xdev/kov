use crate::cli::args::*;
use crate::cli::envelope::{CliEnvelope, FindingSummary, GateOutcomeSummary};
use crate::contract::approval::{
    ApprovalAction, ApprovalRecord, ApprovalVerifier, VerifiedApproval,
};
use crate::contract::canonical::{diff_contracts, to_canonical_json_bytes};
use crate::contract::compiler::ContractCompiler;
use crate::contract::schema::{
    AnalyzePayload, CritiquePayload, FeedbackPayload, IntakePayload, PhaseArtifactEnvelope,
    PhaseKind, PlanPayload, RepositoryPolicy, ResearchPayload, TaskContract,
};
use crate::contract::validation::PhaseReadinessContext;
use crate::contract::yaml::{parse_json_strict, parse_yaml_strict};
use crate::error::{ExitCode, KovError, KovResult, redact_secrets};
use crate::evidence::ledger::ObligationLedger;
use crate::evidence::merge_gate::{MergeGate, ScmQueueControls, ValidatedMergeContext};
use crate::evidence::receipt::{EvidenceReceipt, ReceiptArtifact};
use crate::evidence::report::{build_evidence_bundle, render_evidence_markdown};
use crate::evidence::subject::VerificationSubject;
use crate::gate::breaker::{compute_failure_signature, normalize_failure_text};
use crate::gate::dependencies::DependencyGuard;
use crate::gate::red_run::{RedRunVerifier, apply_overlay, resolve_safe_path};
use crate::gate::result_adapter::classify_gate_output;
use crate::gate::runner::GateRunner;
use crate::gate::scope::ScopeGuard;
use crate::hook::{HookDecision, HookEventKind, evaluate_hook, read_bounded_stdin};
use crate::install::{install_host, run_doctor, setup_skills, uninstall_host};
use crate::judge::{JudgeValidator, JudgeVerdict};
use crate::scm::delivery::{GitHubCliScmAdapter, ObservedScmStatus, ScmPort};
use crate::scm::git::GitInspector;
use crate::state::event::TaskEvent;
use crate::state::machine::{StateReducer, TaskProjection, TaskState};
use crate::state::next::NextActionDecision;
use crate::store::artifacts::atomic_write_bytes;
use crate::store::sqlite::{StoredFinding, TaskStore};
use crate::types::{ActorId, CheckResult, DeliveryAction, Digest, RepoId, TaskId, TrustLevel};
use chrono::{DateTime, Duration, Utc};
use ed25519_dalek::{SigningKey, pkcs8::DecodePrivateKey};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use tempfile::TempDir;
use uuid::Uuid;

pub struct ExecutionOutput {
    pub exit_code: ExitCode,
    pub envelope_json: Option<String>,
    pub raw_stdout: Option<String>,
    pub human_text: String,
}

pub struct CommandService;

impl CommandService {
    pub fn execute(cli: &Cli) -> KovResult<ExecutionOutput> {
        if cli.json && cli.human {
            return Err(KovError::contract_invalid(
                "CONFLICTING_OUTPUT_FLAGS",
                "--json and --human are mutually exclusive",
            ));
        }
        if cli.protocol_version != "1.0" {
            return Err(KovError::contract_invalid(
                "UNSUPPORTED_PROTOCOL_VERSION",
                format!("unsupported protocol version '{}'", cli.protocol_version),
            ));
        }

        let workspace = match &cli.workspace {
            Some(w) => w.clone(),
            None => std::env::current_dir()?,
        };
        let now = Utc::now();
        let request_id = format!("req-{}", Uuid::new_v4().simple());

        match &cli.command {
            Commands::Hook(h) => Self::exec_hook(&workspace, h),
            Commands::Setup { host } => {
                let destination = host.skill_root(&resolve_home_dir()?);
                let installed = setup_skills(&destination)?;
                let env = base_envelope("setup", &request_id, None, "OK", "SKILLS_READY", None)
                    .with_data(json!({ "destination": destination, "files_installed": installed }));
                Ok(wrap_ok(
                    env,
                    format!(
                        "Kov skills are ready in {}. Start a new agent session to use them.",
                        destination.display()
                    ),
                ))
            }
            Commands::Install(args) => Self::exec_install(&workspace, args, &request_id),
            Commands::Uninstall(args) => Self::exec_uninstall(&workspace, args, &request_id),
            Commands::Doctor => Self::exec_doctor(&workspace, &request_id),
            Commands::Schema(s) => Self::exec_schema(s, &request_id),
            Commands::Init(args) => Self::exec_init(&workspace, args, &request_id, now),
            _ => Self::exec_task_command(cli, &workspace, &request_id, now),
        }
    }

    fn exec_hook(workspace: &Path, cmd: &HookCmd) -> KovResult<ExecutionOutput> {
        let kind = match cmd.kind {
            HookSubcmd::PreEdit => HookEventKind::PreEdit,
            HookSubcmd::OnStop => HookEventKind::OnStop,
        };
        let stdin_raw = read_bounded_stdin()
            .map_err(|e| KovError::contract_invalid("HOOK_STDIN_ERROR", e))?;
        let resp = evaluate_hook(workspace, kind, &stdin_raw);
        let json_str = serde_json::to_string(&resp)?;
        let exit_code = match resp.decision {
            HookDecision::Allow | HookDecision::Deny | HookDecision::Continue => ExitCode::Ok,
            HookDecision::Error => ExitCode::SystemError,
        };
        Ok(ExecutionOutput {
            exit_code,
            envelope_json: None,
            raw_stdout: Some(json_str),
            human_text: format!("{:?}: {}", resp.decision, resp.reason),
        })
    }

    fn exec_install(workspace: &Path, args: &InstallArgs, req_id: &str) -> KovResult<ExecutionOutput> {
        let hosts = args.selected_hosts();
        if hosts.is_empty() {
            return Err(KovError::contract_invalid(
                "MISSING_HOST_TARGET",
                "specify at least one of --claude, --codex, or --pi",
            ));
        }
        let home_dir = resolve_home_dir()?;
        let scope = args.scope.into();
        let mut reports = Vec::new();
        for host in hosts {
            reports.push(install_host(host, scope, &home_dir, workspace, args.dry_run)?);
        }
        let env = base_envelope("install", req_id, None, "OK", "INSTALLED", None)
            .with_data(serde_json::to_value(&reports)?);
        Ok(wrap_ok(env, "Host assets installed."))
    }

    fn exec_uninstall(
        workspace: &Path,
        args: &InstallArgs,
        req_id: &str,
    ) -> KovResult<ExecutionOutput> {
        let hosts = args.selected_hosts();
        if hosts.is_empty() {
            return Err(KovError::contract_invalid(
                "MISSING_HOST_TARGET",
                "specify at least one of --claude, --codex, or --pi",
            ));
        }
        let home_dir = resolve_home_dir()?;
        let scope = args.scope.into();
        let mut reports = Vec::new();
        for host in hosts {
            reports.push(uninstall_host(host, scope, &home_dir, workspace)?);
        }
        let env = base_envelope("uninstall", req_id, None, "OK", "UNINSTALLED", None)
            .with_data(serde_json::to_value(&reports)?);
        Ok(wrap_ok(env, "Host assets uninstalled."))
    }

    fn exec_doctor(workspace: &Path, req_id: &str) -> KovResult<ExecutionOutput> {
        let home_dir = resolve_home_dir()?;
        let report = run_doctor(&home_dir, workspace);
        let env = base_envelope("doctor", req_id, None, "OK", "DOCTOR_OK", None)
            .with_data(serde_json::to_value(&report)?);
        Ok(wrap_ok(
            env,
            format!("kov {} ({}/{})", report.kov_version, report.os, report.arch),
        ))
    }

    fn exec_schema(cmd: &SchemaCmd, req_id: &str) -> KovResult<ExecutionOutput> {
        let SchemaSubcmd::Export { out } = &cmd.action;
        fs::create_dir_all(out)?;
        let schemas: Vec<(&str, serde_json::Value)> = vec![
            (
                "task-contract.v1alpha1.schema.json",
                serde_json::to_value(schemars::schema_for!(TaskContract))?,
            ),
            (
                "approval-record.v1.schema.json",
                serde_json::to_value(schemars::schema_for!(ApprovalRecord))?,
            ),
            (
                "judge-verdict.v1.schema.json",
                serde_json::to_value(schemars::schema_for!(JudgeVerdict))?,
            ),
            (
                "evidence-receipt.v1.schema.json",
                serde_json::to_value(schemars::schema_for!(EvidenceReceipt))?,
            ),
            (
                "cli-envelope.v1.schema.json",
                serde_json::to_value(schemars::schema_for!(CliEnvelope))?,
            ),
            (
                "phase-artifact.v1.schema.json",
                serde_json::to_value(schemars::schema_for!(PhaseArtifactEnvelope<Value>))?,
            ),
            (
                "hook-protocol.v1.schema.json",
                serde_json::to_value(schemars::schema_for!(crate::hook::HookRequest))?,
            ),
            (
                "repository-policy.v1.schema.json",
                serde_json::to_value(schemars::schema_for!(RepositoryPolicy))?,
            ),
        ];
        let mut written = Vec::new();
        for (name, val) in schemas {
            let path = out.join(name);
            atomic_write_bytes(&path, &serde_json::to_vec_pretty(&val)?)?;
            written.push(path.display().to_string());
        }
        let env = base_envelope("schema export", req_id, None, "OK", "SCHEMAS_EXPORTED", None)
            .with_data(json!({ "files": written }));
        Ok(wrap_ok(env, format!("Exported {} schemas", written.len())))
    }

    fn exec_init(
        workspace: &Path,
        args: &InitArgs,
        req_id: &str,
        now: DateTime<Utc>,
    ) -> KovResult<ExecutionOutput> {
        let task_id = TaskId::new(&args.task_id)?;
        let repo_root = GitInspector::repo_root(workspace)?;
        let base_commit = GitInspector::resolve_oid(&repo_root, "HEAD")?;
        let target_branch = GitInspector::current_branch(&repo_root)?;
        let repo_id = GitInspector::infer_repo_id(&repo_root)?;

        let target_ws = if args.worktree {
            let wt_dir = repo_root
                .parent()
                .unwrap_or(&repo_root)
                .join(format!("kov-wt-{}", task_id.as_str()));
            let branch = format!("kov/{}", task_id.as_str().to_lowercase());
            GitInspector::create_worktree(&repo_root, &wt_dir, &branch, &base_commit)?;
            wt_dir
        } else {
            repo_root
        };

        let store = TaskStore::init_new(
            &target_ws,
            &task_id,
            &repo_id,
            &base_commit,
            &target_branch,
            now,
        )?;
        let proj = store.load_task(&task_id)?;
        let decision = StateReducer::next(&proj, now, Vec::new(), Vec::new(), false, false);
        let env = envelope_from_proj("init", req_id, &proj, Some(decision), "OK", "INITIALIZED")
            .with_data(json!({
                "workspace": target_ws.display().to_string(),
                "base_commit": base_commit.as_str(),
                "repository_id": repo_id.as_str()
            }));
        Ok(wrap_ok(
            env,
            format!("Initialized task {} at {}", task_id, target_ws.display()),
        ))
    }

    fn exec_task_command(
        cli: &Cli,
        workspace: &Path,
        req_id: &str,
        now: DateTime<Utc>,
    ) -> KovResult<ExecutionOutput> {
        let mut store = TaskStore::open(workspace)?;
        let task_id = store.resolve_task_id(cli.task.as_deref())?;
        let proj = store.load_task(&task_id)?;
        let policy = load_effective_policy(cli.policy.as_deref(), workspace, &proj.repo_id)?;

        // Idempotency replay check for mutating commands
        let mut idemp_payload_digest: Option<Digest> = None;
        if let Some(ref key) = cli.idempotency_key {
            let fingerprint_input = format!("{:?}|{:?}|{:?}", cli.command, cli.task, cli.expected_revision);
            let pd = Digest::from_sha256_bytes(fingerprint_input.as_bytes());
            if let Some(cached) = store.check_idempotency(&task_id, key, &pd)? {
                let env: CliEnvelope = serde_json::from_str(&cached)?;
                let exit = exit_from_status(&env.status, env.state);
                return Ok(ExecutionOutput {
                    exit_code: exit,
                    envelope_json: Some(cached),
                    raw_stdout: None,
                    human_text: format!("Replayed idempotent result ({})", env.reason_code),
                });
            }
            idemp_payload_digest = Some(pd);
        }

        let output = match &cli.command {
            Commands::Task(t) => match &t.action {
                TaskSubcmd::Attach { host, session_ref } => {
                    store.link_session(
                        host,
                        session_ref,
                        &task_id,
                        &workspace.display().to_string(),
                        now,
                    )?;
                    let decision = compute_next(&store, &proj, &policy, now)?;
                    let env = envelope_from_proj(
                        "task attach",
                        req_id,
                        &proj,
                        Some(decision),
                        "OK",
                        "ATTACHED",
                    );
                    wrap_ok(env, format!("Attached task {task_id} ({})", proj.state.as_str()))
                }
            },
            Commands::Next => {
                let decision = compute_next(&store, &proj, &policy, now)?;
                let env = envelope_from_proj(
                    "next",
                    req_id,
                    &proj,
                    Some(decision.clone()),
                    "OK",
                    "NEXT_ACTION",
                );
                wrap_ok(
                    env,
                    format!(
                        "Task {} state={} next_action={:?}",
                        task_id,
                        proj.state.as_str(),
                        decision.next_action
                    ),
                )
            }
            Commands::Step(s) => Self::exec_step(
                &mut store,
                &proj,
                &policy,
                cli.expected_revision,
                cli.idempotency_key.as_deref(),
                s,
                req_id,
                now,
            )?,
            Commands::Feedback(f) => Self::exec_feedback(
                &mut store,
                &proj,
                &policy,
                cli.expected_revision,
                cli.idempotency_key.as_deref(),
                f,
                req_id,
                now,
            )?,
            Commands::Contract(c) => Self::exec_contract(
                &mut store,
                &proj,
                &policy,
                cli.expected_revision,
                cli.idempotency_key.as_deref(),
                c,
                req_id,
                now,
            )?,
            Commands::Sign(s) => Self::exec_sign(
                &mut store,
                &proj,
                &policy,
                cli.expected_revision,
                cli.idempotency_key.as_deref(),
                s,
                req_id,
                now,
            )?,
            Commands::Approval(a) => Self::exec_approval(
                &mut store,
                &proj,
                &policy,
                cli.expected_revision,
                cli.idempotency_key.as_deref(),
                a,
                req_id,
                now,
            )?,
            Commands::Checkpoint(c) => Self::exec_checkpoint(
                &mut store,
                workspace,
                &proj,
                &policy,
                cli.expected_revision,
                cli.idempotency_key.as_deref(),
                c,
                req_id,
                now,
            )?,
            Commands::Gate(g) => Self::exec_gate(
                &mut store,
                workspace,
                &proj,
                &policy,
                cli.expected_revision,
                g,
                req_id,
                now,
            )?,
            Commands::Judge(j) => Self::exec_judge(
                &mut store,
                &proj,
                &policy,
                cli.expected_revision,
                cli.idempotency_key.as_deref(),
                j,
                req_id,
                now,
            )?,
            Commands::Findings(f) => {
                let FindingsSubcmd::List = f.action;
                let findings = store.list_findings(&task_id)?;
                let summaries: Vec<FindingSummary> = findings
                    .iter()
                    .map(|sf| FindingSummary {
                        id: sf.finding_id.clone(),
                        check_id: sf.fingerprint.clone(),
                        obligation_ids: sf.obligation_refs.clone(),
                        category: sf.severity.clone(),
                        summary: format!("attempt {} ({})", sf.attempt_no, sf.state),
                        artifact_ref: sf.artifact_ref.clone(),
                    })
                    .collect();
                let mut env =
                    envelope_from_proj("findings list", req_id, &proj, None, "OK", "FINDINGS_LIST");
                env.findings = summaries;
                env.data = Some(serde_json::to_value(&findings)?);
                wrap_ok(env, format!("{} finding(s)", findings.len()))
            }
            Commands::Finish => Self::exec_finish(
                &mut store,
                workspace,
                &proj,
                &policy,
                cli.expected_revision,
                cli.idempotency_key.as_deref(),
                req_id,
                now,
            )?,
            Commands::Delivery(d) => Self::exec_delivery(
                &mut store,
                workspace,
                &proj,
                &policy,
                cli.expected_revision,
                cli.idempotency_key.as_deref(),
                d,
                req_id,
                now,
            )?,
            Commands::Merge(m) => Self::exec_merge(
                &mut store,
                workspace,
                &proj,
                &policy,
                m,
                req_id,
                now,
            )?,
            Commands::Status(s) => Self::exec_status(&store, &proj, &policy, s, req_id, now)?,
            Commands::Report(r) => Self::exec_report(&store, &proj, &policy, r, req_id, now)?,
            Commands::Amend(a) => Self::exec_amend(
                &mut store,
                &proj,
                &policy,
                cli.expected_revision,
                cli.idempotency_key.as_deref(),
                a,
                req_id,
                now,
            )?,
            Commands::Suspend(r) => {
                let ev = TaskEvent::Suspended {
                    reason: r.reason.clone(),
                    at: now,
                };
                let updated = store.apply_event(
                    &task_id,
                    cli.expected_revision,
                    cli.idempotency_key.as_deref(),
                    ev,
                    None,
                    &policy,
                    now,
                )?;
                let decision = compute_next(&store, &updated, &policy, now)?;
                let env = envelope_from_proj(
                    "suspend",
                    req_id,
                    &updated,
                    Some(decision),
                    "OK",
                    "SUSPENDED",
                );
                wrap_ok(env, format!("Task {task_id} suspended"))
            }
            Commands::Cancel(r) => {
                let ev = TaskEvent::Cancelled {
                    reason: r.reason.clone(),
                    at: now,
                };
                let updated = store.apply_event(
                    &task_id,
                    cli.expected_revision,
                    cli.idempotency_key.as_deref(),
                    ev,
                    None,
                    &policy,
                    now,
                )?;
                let decision = compute_next(&store, &updated, &policy, now)?;
                let env = envelope_from_proj(
                    "cancel",
                    req_id,
                    &updated,
                    Some(decision),
                    "OK",
                    "CANCELLED",
                );
                wrap_ok(env, format!("Task {task_id} cancelled"))
            }
            Commands::Resume(r) => {
                let ev = TaskEvent::Resumed {
                    reason: r.reason.clone(),
                    granted_extra_iterations: r.extra_iterations,
                    granted_extra_minutes: r.extra_minutes,
                    at: now,
                };
                let updated = store.apply_event(
                    &task_id,
                    cli.expected_revision,
                    cli.idempotency_key.as_deref(),
                    ev,
                    None,
                    &policy,
                    now,
                )?;
                let decision = compute_next(&store, &updated, &policy, now)?;
                let env = envelope_from_proj(
                    "resume",
                    req_id,
                    &updated,
                    Some(decision),
                    "OK",
                    "RESUMED",
                );
                wrap_ok(env, format!("Task {task_id} resumed ({})", updated.state.as_str()))
            }
            Commands::Hook(_)
            | Commands::Setup { .. }
            | Commands::Install(_)
            | Commands::Uninstall(_)
            | Commands::Doctor
            | Commands::Schema(_)
            | Commands::Init(_) => unreachable!(),
        };

        if let (Some(key), Some(pd), Some(env_json)) =
            (&cli.idempotency_key, &idemp_payload_digest, &output.envelope_json)
        {
            store.record_idempotent_result(&task_id, key, pd, env_json, now)?;
        }

        Ok(output)
    }

    #[allow(clippy::too_many_arguments)]
    fn exec_step(
        store: &mut TaskStore,
        proj: &TaskProjection,
        policy: &RepositoryPolicy,
        expected_rev: Option<u64>,
        idemp_key: Option<&str>,
        cmd: &StepCmd,
        req_id: &str,
        now: DateTime<Utc>,
    ) -> KovResult<ExecutionOutput> {
        match &cmd.action {
            StepSubcmd::Begin { phase } => {
                let pk = to_phase_kind(*phase);
                let ev = TaskEvent::PhaseBegun { phase: pk, at: now };
                let updated = store.apply_event(
                    &proj.task_id,
                    expected_rev,
                    idemp_key,
                    ev,
                    None,
                    policy,
                    now,
                )?;
                let decision = compute_next(store, &updated, policy, now)?;
                let env = envelope_from_proj(
                    "step begin",
                    req_id,
                    &updated,
                    Some(decision),
                    "OK",
                    "PHASE_BEGUN",
                );
                Ok(wrap_ok(env, format!("Begun phase {}", pk.as_str())))
            }
            StepSubcmd::Submit { phase, input } => {
                let pk = to_phase_kind(*phase);
                let raw = fs::read_to_string(input)?;
                let (unresolved_qs, unresolved_critiques, contract_rev) = match pk {
                    PhaseKind::Intake => {
                        let env_art: PhaseArtifactEnvelope<IntakePayload> =
                            parse_json_strict(&raw)?;
                        validate_phase_envelope(&env_art.task_id, &proj.task_id, env_art.phase, pk)?;
                        (Vec::new(), Vec::new(), env_art.contract_revision)
                    }
                    PhaseKind::Analyze => {
                        let env_art: PhaseArtifactEnvelope<AnalyzePayload> =
                            parse_json_strict(&raw)?;
                        validate_phase_envelope(&env_art.task_id, &proj.task_id, env_art.phase, pk)?;
                        let qs = env_art
                            .payload
                            .open_questions
                            .iter()
                            .filter(|q| q.blocking && !q.resolved)
                            .map(|q| q.id.clone())
                            .collect();
                        (qs, Vec::new(), env_art.contract_revision)
                    }
                    PhaseKind::Research => {
                        let env_art: PhaseArtifactEnvelope<ResearchPayload> =
                            parse_json_strict(&raw)?;
                        validate_phase_envelope(&env_art.task_id, &proj.task_id, env_art.phase, pk)?;
                        (Vec::new(), Vec::new(), env_art.contract_revision)
                    }
                    PhaseKind::Plan => {
                        let env_art: PhaseArtifactEnvelope<PlanPayload> =
                            parse_json_strict(&raw)?;
                        validate_phase_envelope(&env_art.task_id, &proj.task_id, env_art.phase, pk)?;
                        (Vec::new(), Vec::new(), env_art.contract_revision)
                    }
                    PhaseKind::Critique => {
                        let env_art: PhaseArtifactEnvelope<CritiquePayload> =
                            parse_json_strict(&raw)?;
                        validate_phase_envelope(&env_art.task_id, &proj.task_id, env_art.phase, pk)?;
                        let cs = env_art
                            .payload
                            .findings
                            .iter()
                            .filter(|f| f.blocking && f.disposition != "resolved" && f.disposition != "dismissed")
                            .map(|f| f.id.clone())
                            .collect();
                        (Vec::new(), cs, env_art.contract_revision)
                    }
                    PhaseKind::Feedback => {
                        let env_art: PhaseArtifactEnvelope<FeedbackPayload> =
                            parse_json_strict(&raw)?;
                        validate_phase_envelope(&env_art.task_id, &proj.task_id, env_art.phase, pk)?;
                        (Vec::new(), Vec::new(), env_art.contract_revision)
                    }
                    PhaseKind::Build | PhaseKind::Repair => {
                        return Err(KovError::invalid_transition(
                            "USE_CHECKPOINT_FOR_BUILD",
                            "use `kov checkpoint` for build/repair candidates",
                        ));
                    }
                };

                let digest = store.save_phase_artifact(contract_rev, pk, raw.as_bytes())?;
                let ev = TaskEvent::PhaseSubmitted {
                    phase: pk,
                    artifact_digest: digest.clone(),
                    unresolved_blocking_questions: unresolved_qs,
                    undismissed_blocking_critiques: unresolved_critiques,
                    at: now,
                };
                let updated = store.apply_event(
                    &proj.task_id,
                    expected_rev,
                    idemp_key,
                    ev,
                    None,
                    policy,
                    now,
                )?;
                let decision = compute_next(store, &updated, policy, now)?;
                let mut env = envelope_from_proj(
                    "step submit",
                    req_id,
                    &updated,
                    Some(decision),
                    "OK",
                    "PHASE_SUBMITTED",
                );
                env.data = Some(json!({ "artifact_digest": digest.as_str() }));
                Ok(wrap_ok(env, format!("Submitted phase {}", pk.as_str())))
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn exec_feedback(
        store: &mut TaskStore,
        proj: &TaskProjection,
        policy: &RepositoryPolicy,
        expected_rev: Option<u64>,
        idemp_key: Option<&str>,
        cmd: &FeedbackCmd,
        req_id: &str,
        now: DateTime<Utc>,
    ) -> KovResult<ExecutionOutput> {
        let FeedbackSubcmd::Add { input, invalidates } = &cmd.action;
        let raw = fs::read_to_string(input)?;
        let env_art: PhaseArtifactEnvelope<FeedbackPayload> = parse_json_strict(&raw)?;
        validate_phase_envelope(
            &env_art.task_id,
            &proj.task_id,
            env_art.phase,
            PhaseKind::Feedback,
        )?;
        let digest = store.save_phase_artifact(
            env_art.contract_revision,
            PhaseKind::Feedback,
            raw.as_bytes(),
        )?;
        let ev = TaskEvent::FeedbackAdded {
            decision_id: env_art.payload.decision_id,
            artifact_digest: digest,
            invalidates_phase: invalidates.map(to_phase_kind),
            unresolved: env_art.payload.unresolved,
            at: now,
        };
        let updated = store.apply_event(
            &proj.task_id,
            expected_rev,
            idemp_key,
            ev,
            None,
            policy,
            now,
        )?;
        let decision = compute_next(store, &updated, policy, now)?;
        let env = envelope_from_proj(
            "feedback add",
            req_id,
            &updated,
            Some(decision),
            "OK",
            "FEEDBACK_ADDED",
        );
        Ok(wrap_ok(env, "Feedback recorded."))
    }

    #[allow(clippy::too_many_arguments)]
    fn exec_contract(
        store: &mut TaskStore,
        proj: &TaskProjection,
        policy: &RepositoryPolicy,
        expected_rev: Option<u64>,
        idemp_key: Option<&str>,
        cmd: &ContractCmd,
        req_id: &str,
        now: DateTime<Utc>,
    ) -> KovResult<ExecutionOutput> {
        match &cmd.action {
            ContractSubcmd::Draft { file } => {
                let raw_yaml = fs::read_to_string(file)?;
                let contract = ContractCompiler::parse_yaml(&raw_yaml)?;
                if contract.metadata.task_id != proj.task_id {
                    return Err(KovError::contract_invalid(
                        "TASK_ID_MISMATCH",
                        "contract metadata.task_id does not match initialized task",
                    ));
                }
                let canonical_bytes = to_canonical_json_bytes(&contract)?;
                let canonical_json = String::from_utf8(canonical_bytes.clone()).map_err(|e| {
                    KovError::contract_invalid("CANONICALIZATION_ERROR", e.to_string())
                })?;
                let canon_digest = Digest::from_sha256_bytes(&canonical_bytes);
                let raw_digest = Digest::from_sha256_bytes(raw_yaml.as_bytes());
                let policy_digest = policy.policy_digest()?;

                let snapshot = crate::contract::compiler::ContractSnapshot {
                    contract: contract.clone(),
                    canonical_json,
                    canonical_digest: canon_digest.clone(),
                    raw_digest: raw_digest.clone(),
                    policy_digest: policy_digest.clone(),
                };
                store.save_contract_version(&snapshot, &raw_yaml, false)?;

                let ev = TaskEvent::ContractDrafted {
                    contract_revision: contract.metadata.revision,
                    canonical_digest: canon_digest,
                    raw_digest,
                    policy_digest,
                    delivery_action: contract.on_pass.action,
                    judge_required: contract.soft_gates.required,
                    max_iterations: contract.limits.max_iterations,
                    max_wall_time_minutes: contract.limits.max_wall_time_minutes,
                    stagnation_threshold: contract.limits.stagnation_threshold,
                    max_infrastructure_retries: contract.limits.max_infrastructure_retries,
                    at: now,
                };
                let updated = store.apply_event(
                    &proj.task_id,
                    expected_rev,
                    idemp_key,
                    ev,
                    Some(&contract),
                    policy,
                    now,
                )?;
                let decision = compute_next(store, &updated, policy, now)?;
                let env = envelope_from_proj(
                    "contract draft",
                    req_id,
                    &updated,
                    Some(decision),
                    "OK",
                    "CONTRACT_DRAFTED",
                );
                Ok(wrap_ok(
                    env,
                    format!("Drafted contract rev {}", contract.metadata.revision),
                ))
            }
            ContractSubcmd::Check => {
                let (contract, canon_digest) =
                    store.load_contract_version(&proj.task_id, proj.contract_revision)?;
                let phase_ctx = PhaseReadinessContext {
                    has_intake: proj.intake_done,
                    has_analysis: proj.analysis_done,
                    has_research: proj.research_done,
                    has_plan: proj.plan_done,
                    has_critique: proj.critique_done,
                    has_feedback: proj.feedback_done,
                    unresolved_blocking_questions: proj.unresolved_blocking_questions.clone(),
                    undismissed_blocking_critiques: proj.undismissed_blocking_critiques.clone(),
                };
                let report = ContractCompiler::validate(&contract, policy, Some(&phase_ctx));
                let ev = TaskEvent::ContractChecked {
                    contract_revision: contract.metadata.revision,
                    canonical_digest: canon_digest,
                    ready: report.ready,
                    at: now,
                };
                let updated = store.apply_event(
                    &proj.task_id,
                    expected_rev,
                    idemp_key,
                    ev,
                    Some(&contract),
                    policy,
                    now,
                )?;
                let decision = compute_next(store, &updated, policy, now)?;
                if !report.ready {
                    let mut env = envelope_from_proj(
                        "contract check",
                        req_id,
                        &updated,
                        Some(decision),
                        "FAIL",
                        "READINESS_FAILED",
                    );
                    env.data = Some(serde_json::to_value(&report)?);
                    return Ok(ExecutionOutput {
                        exit_code: ExitCode::ContractInvalid,
                        envelope_json: Some(serde_json::to_string(&env)?),
                        raw_stdout: None,
                        human_text: format!(
                            "Contract check failed with {} blocking issue(s)",
                            report.blocking_issues.len()
                        ),
                    });
                }
                let mut env = envelope_from_proj(
                    "contract check",
                    req_id,
                    &updated,
                    Some(decision),
                    "OK",
                    "CONTRACT_READY",
                );
                env.data = Some(serde_json::to_value(&report)?);
                Ok(wrap_ok(env, "Contract readiness passed."))
            }
            ContractSubcmd::Show { revision } => {
                let (contract, canon_digest) =
                    store.load_contract_version(&proj.task_id, *revision)?;
                let mut env =
                    envelope_from_proj("contract show", req_id, proj, None, "OK", "CONTRACT_SHOWN");
                env.contract_digest = Some(canon_digest.to_string());
                env.data = Some(serde_json::to_value(&contract)?);
                Ok(wrap_ok(
                    env,
                    format!(
                        "Contract {} rev {} digest {}",
                        contract.metadata.task_id, contract.metadata.revision, canon_digest
                    ),
                ))
            }
            ContractSubcmd::Diff { from, to } => {
                let (c_from, _) = store.load_contract_version(&proj.task_id, Some(*from))?;
                let (c_to, _) = store.load_contract_version(&proj.task_id, Some(*to))?;
                let diff = diff_contracts(&c_from, &c_to)?;
                let env =
                    envelope_from_proj("contract diff", req_id, proj, None, "OK", "CONTRACT_DIFF")
                        .with_data(serde_json::to_value(&diff)?);
                Ok(wrap_ok(
                    env,
                    format!("Diff rev {from} -> {to}: {} change(s)", diff.changes.len()),
                ))
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn exec_sign(
        store: &mut TaskStore,
        proj: &TaskProjection,
        policy: &RepositoryPolicy,
        expected_rev: Option<u64>,
        idemp_key: Option<&str>,
        args: &SignArgs,
        req_id: &str,
        now: DateTime<Utc>,
    ) -> KovResult<ExecutionOutput> {
        let (contract, canon_digest) =
            store.load_contract_version(&proj.task_id, proj.contract_revision)?;
        if contract.on_pass.action == DeliveryAction::AutoMerge {
            return Err(KovError::policy_denied(
                "LOCAL_SIGN_INSUFFICIENT_FOR_AUTO_MERGE",
                "kov sign --local cannot authorize auto_merge; import a cryptographic approval record",
            ));
        }
        if !args.local && !args.yes {
            return Err(KovError::contract_invalid(
                "SIGN_CONFIRMATION_REQUIRED",
                "pass --local --yes to record local human confirmation, or use `kov approval import`",
            ));
        }
        let policy_digest = policy.policy_digest()?;
        let mut actions = vec![ApprovalAction::Execute];
        if contract.on_pass.action == DeliveryAction::CreateReadyPr {
            actions.push(ApprovalAction::CreateReadyPr);
        }
        let approval = ApprovalRecord {
            schema_version: "1.0".to_string(),
            approval_id: format!("APR-LOCAL-{}", Uuid::new_v4().simple()),
            task_id: proj.task_id.clone(),
            contract_revision: contract.metadata.revision,
            contract_digest: canon_digest.clone(),
            policy_digest,
            repository_id: contract.repository.id.clone(),
            target_branch: contract.repository.target_branch.clone(),
            base_commit: contract.repository.base_commit.clone(),
            approver_id: ActorId::new(&args.approver)?,
            authority_id: "local-tty".to_string(),
            authorized_actions: actions,
            issued_at: now,
            expires_at: now + Duration::hours(24),
            signature_or_authority_ref: "local-confirmation".to_string(),
        };
        let verified =
            ApprovalVerifier::verify(&contract, &canon_digest, policy, &approval, now, false)?;
        store.save_approval(&approval, verified.trust_class)?;
        let ev = TaskEvent::ApprovalVerified {
            approval_id: verified.approval_id,
            contract_revision: contract.metadata.revision,
            contract_digest: canon_digest,
            trust_class: verified.trust_class,
            at: now,
        };
        let updated = store.apply_event(
            &proj.task_id,
            expected_rev,
            idemp_key,
            ev,
            Some(&contract),
            policy,
            now,
        )?;
        let decision = compute_next(store, &updated, policy, now)?;
        let env = envelope_from_proj(
            "sign",
            req_id,
            &updated,
            Some(decision),
            "OK",
            "LOCAL_SIGNED",
        );
        Ok(wrap_ok(env, "Local approval recorded (LocalConfirmed)."))
    }

    #[allow(clippy::too_many_arguments)]
    fn exec_approval(
        store: &mut TaskStore,
        proj: &TaskProjection,
        policy: &RepositoryPolicy,
        expected_rev: Option<u64>,
        idemp_key: Option<&str>,
        cmd: &ApprovalCmd,
        req_id: &str,
        now: DateTime<Utc>,
    ) -> KovResult<ExecutionOutput> {
        let ApprovalSubcmd::Import { file } = &cmd.action;
        let raw = fs::read_to_string(file)?;
        let approval: ApprovalRecord = parse_json_strict(&raw)?;
        let (contract, canon_digest) =
            store.load_contract_version(&proj.task_id, proj.contract_revision)?;
        let require_trusted = contract.on_pass.action == DeliveryAction::AutoMerge;
        let verified = ApprovalVerifier::verify(
            &contract,
            &canon_digest,
            policy,
            &approval,
            now,
            require_trusted,
        )?;
        store.save_approval(&approval, verified.trust_class)?;
        let ev = TaskEvent::ApprovalVerified {
            approval_id: verified.approval_id.clone(),
            contract_revision: contract.metadata.revision,
            contract_digest: canon_digest,
            trust_class: verified.trust_class,
            at: now,
        };
        let updated = store.apply_event(
            &proj.task_id,
            expected_rev,
            idemp_key,
            ev,
            Some(&contract),
            policy,
            now,
        )?;
        let decision = compute_next(store, &updated, policy, now)?;
        let env = envelope_from_proj(
            "approval import",
            req_id,
            &updated,
            Some(decision),
            "OK",
            "APPROVAL_VERIFIED",
        )
        .with_data(serde_json::to_value(&verified)?);
        Ok(wrap_ok(
            env,
            format!("Approval {} verified ({:?})", verified.approval_id, verified.trust_class),
        ))
    }

    #[allow(clippy::too_many_arguments)]
    fn exec_checkpoint(
        store: &mut TaskStore,
        workspace: &Path,
        proj: &TaskProjection,
        policy: &RepositoryPolicy,
        expected_rev: Option<u64>,
        idemp_key: Option<&str>,
        args: &CheckpointArgs,
        req_id: &str,
        now: DateTime<Utc>,
    ) -> KovResult<ExecutionOutput> {
        if proj.approval_id.is_none() || proj.state.is_pre_signing() {
            return Err(KovError::invalid_transition(
                "NOT_SIGNED",
                "cannot checkpoint candidate before contract approval",
            ));
        }
        GitInspector::ensure_clean_worktree(workspace)?;
        let commit_id = GitInspector::resolve_oid(workspace, &args.commit)?;
        let tree_id = GitInspector::tree_oid(workspace, &commit_id)?;
        if !GitInspector::is_ancestor(workspace, &proj.base_commit, &commit_id)? {
            return Err(KovError::contract_invalid(
                "BASELINE_NOT_ANCESTOR",
                "approved base_commit must be an ancestor of candidate commit",
            ));
        }
        let (contract, _) = store.load_contract_version(&proj.task_id, proj.contract_revision)?;
        store.record_candidate(&proj.task_id, &commit_id, &tree_id, &proj.base_commit, now)?;

        let ev = TaskEvent::CandidateCheckpointed {
            commit_id: commit_id.clone(),
            tree_id,
            at: now,
        };
        let updated = store.apply_event(
            &proj.task_id,
            expected_rev,
            idemp_key,
            ev,
            Some(&contract),
            policy,
            now,
        )?;
        let decision = compute_next(store, &updated, policy, now)?;
        let env = envelope_from_proj(
            "checkpoint",
            req_id,
            &updated,
            Some(decision),
            "OK",
            "CHECKPOINTED",
        );
        Ok(wrap_ok(env, format!("Checkpointed candidate {commit_id}")))
    }

    #[allow(clippy::too_many_arguments)]
    fn exec_gate(
        store: &mut TaskStore,
        workspace: &Path,
        proj: &TaskProjection,
        policy: &RepositoryPolicy,
        expected_rev: Option<u64>,
        args: &GateArgs,
        req_id: &str,
        now: DateTime<Utc>,
    ) -> KovResult<ExecutionOutput> {
        // Recover any interrupted reservation first (T24).
        let _ = store.recover_interrupted_attempts(&proj.task_id, policy, now)?;
        let proj = store.load_task(&proj.task_id)?;

        if proj.approval_id.is_none() || proj.state.is_pre_signing() {
            return Err(KovError::invalid_transition(
                "NOT_SIGNED",
                "cannot run gate before contract approval",
            ));
        }

        let (contract, contract_digest) =
            store.load_contract_version(&proj.task_id, proj.contract_revision)?;
        let approval = store.load_latest_approval(&proj.task_id)?.ok_or_else(|| {
            KovError::contract_invalid("MISSING_APPROVAL", "no stored approval record")
        })?;
        // Revalidate approval & policy on every privileged gate transition (§6.1 / T06 / T07).
        let _ = ApprovalVerifier::verify(
            &contract,
            &contract_digest,
            policy,
            &approval,
            now,
            args.ci,
        )?;

        if !args.ci {
            GitInspector::ensure_clean_worktree(workspace)?;
        }

        let candidate_commit = match &proj.candidate_commit {
            Some(c) => c.clone(),
            None => GitInspector::resolve_oid(workspace, "HEAD")?,
        };
        let candidate_tree = GitInspector::tree_oid(workspace, &candidate_commit)?;
        if !GitInspector::is_ancestor(workspace, &proj.base_commit, &candidate_commit)? {
            return Err(KovError::contract_invalid(
                "BASELINE_NOT_ANCESTOR",
                "approved base_commit must be an ancestor of candidate commit",
            ));
        }

        let policy_digest = policy.policy_digest()?;
        let subject = VerificationSubject::new(
            proj.task_id.clone(),
            contract.metadata.revision,
            contract_digest.clone(),
            policy_digest.clone(),
            proj.repo_id.clone(),
            proj.base_commit.clone(),
            candidate_commit.clone(),
            candidate_tree.clone(),
        );

        // Short reservation transaction (no DB lock across subprocess execution).
        let (_, reserved) = store.reserve_gate_attempt(
            &proj.task_id,
            expected_rev,
            &subject.subject_digest,
            &candidate_commit,
            &contract,
            policy,
            now,
        )?;

        let receipt_signing_key = if args.ci {
            args.receipt_key_file
                .as_ref()
                .map(|p| load_signing_key(p))
                .transpose()?
        } else {
            None
        };

        // Execute scope + dependency checks
        let diff_entries = GitInspector::diff_commits(
            workspace,
            &proj.base_commit,
            &candidate_commit,
            contract.scope.allow_renames,
        )?;
        let mut scope_report =
            ScopeGuard::evaluate(&diff_entries, &contract.scope, policy)?;
        let dep_res = DependencyGuard::evaluate(
            workspace,
            &proj.base_commit,
            &candidate_commit,
            &diff_entries,
            &contract.scope,
        )?;
        if !dep_res.passed {
            scope_report.passed = false;
            scope_report.inconclusive |= dep_res.inconclusive;
            scope_report.violations.extend(dep_res.violations);
        }

        let mut gate_outcomes = Vec::new();
        let mut findings_out = Vec::new();
        let mut failed_checks = Vec::new();
        let mut failed_categories = Vec::new();
        let mut raw_failure_msgs = Vec::new();
        let mut any_blocked = false;
        let mut any_mandatory_fail = !scope_report.passed;

        if !scope_report.passed {
            for (idx, v) in scope_report.violations.iter().enumerate() {
                let fid = format!("F-SCOPE-{}-{idx}", reserved.attempt_no);
                failed_categories.push(v.code.clone());
                raw_failure_msgs.push(v.detail.clone());
                let sf = StoredFinding {
                    finding_id: fid.clone(),
                    attempt_no: reserved.attempt_no,
                    obligation_refs: Vec::new(),
                    fingerprint: v.code.clone(),
                    severity: "high".to_string(),
                    state: "OPEN".to_string(),
                    artifact_ref: None,
                };
                store.save_finding(&proj.task_id, &sf)?;
                findings_out.push(FindingSummary {
                    id: fid,
                    check_id: "scope_guard".to_string(),
                    obligation_ids: Vec::new(),
                    category: v.code.clone(),
                    summary: v.detail.clone(),
                    artifact_ref: None,
                });
            }
        }

        // Map check_id -> obligation IDs for failure attribution
        let check_obligations = build_check_to_obligations(&contract);
        let verifier_digest = current_binary_digest()?;

        // Prepare clean disposable candidate checkout so local ignored files never pollute verification.
        let tmp_checkout = TempDir::new()?;
        let checkout_dir = tmp_checkout.path().join("candidate");
        GitInspector::create_disposable_checkout(workspace, &candidate_commit, &checkout_dir)?;

        if scope_report.passed {
            for gate in &contract.hard_gates {
                // Verify negative control if configured
                let mut nc_status_label = None;
                let mut nc_receipt_digest = None;
                if let Some(ref nc) = gate.negative_control {
                    let suite_digest = if let Some(ref bp) = gate.test_bundle_path {
                        let full = resolve_safe_path(workspace, bp.as_str())?;
                        let d = RedRunVerifier::compute_bundle_digest(&full)?;
                        if let Some(ref exp) = gate.test_bundle_digest
                            && &d != exp
                        {
                            any_mandatory_fail = true;
                            failed_checks.push(gate.id.to_string());
                            failed_categories.push("TEST_BUNDLE_DIGEST_MISMATCH".to_string());
                            raw_failure_msgs.push(format!("bundle digest mismatch for {}", gate.id));
                            gate_outcomes.push(GateOutcomeSummary {
                                id: gate.id.to_string(),
                                result: CheckResult::Fail,
                                exit_code: None,
                                duration_ms: 0,
                                negative_control: Some("FAIL".to_string()),
                                error_hash: None,
                                artifact_ref: None,
                            });
                            continue;
                        }
                        d
                    } else {
                        gate.test_bundle_digest
                            .clone()
                            .or_else(|| nc.mutation_patch_digest.clone())
                            .unwrap_or_else(|| contract_digest.clone())
                    };

                    let binding = RedRunVerifier::binding_digest(
                        proj.repo_id.as_str(),
                        &proj.base_commit,
                        &contract_digest,
                        &policy_digest,
                        gate.id.as_str(),
                        &suite_digest,
                    );
                    if let Some(cached_nc) = store.find_cached_negative_control(&binding)? {
                        nc_status_label = Some("PASS".to_string());
                        nc_receipt_digest = Some(cached_nc);
                    } else {
                        let nc_res = RedRunVerifier::verify(
                            workspace,
                            proj.repo_id.as_str(),
                            &proj.base_commit,
                            &candidate_commit,
                            &contract_digest,
                            &policy_digest,
                            gate,
                            nc,
                        )?;
                        let nc_bytes = serde_json::to_vec_pretty(&nc_res)?;
                        let nc_art = store.artifacts().put_bytes(&nc_bytes)?;
                        let se_dig = Digest::from_sha256_bytes(
                            format!(
                                "{}|{}",
                                nc_res.suite_digest.as_str(),
                                nc_res.environment_digest.as_str()
                            )
                            .as_bytes(),
                        );
                        store.save_negative_control(
                            &nc_res.binding_digest,
                            &proj.task_id,
                            &proj.base_commit,
                            gate.id.as_str(),
                            &se_dig,
                            if nc_res.passed { "PASS" } else { "FAIL" },
                            &nc_art,
                        )?;
                        if !nc_res.passed {
                            nc_status_label = Some("FAIL".to_string());
                            any_mandatory_fail = true;
                            failed_checks.push(gate.id.to_string());
                            failed_categories.push("INVALID_NEGATIVE_CONTROL".to_string());
                            raw_failure_msgs.push(nc_res.summary.clone());
                            let obs = check_obligations
                                .get(gate.id.as_str())
                                .cloned()
                                .unwrap_or_default();
                            let fid = format!("F-NC-{}-{}", reserved.attempt_no, gate.id);
                            store.save_finding(
                                &proj.task_id,
                                &StoredFinding {
                                    finding_id: fid.clone(),
                                    attempt_no: reserved.attempt_no,
                                    obligation_refs: obs.clone(),
                                    fingerprint: "INVALID_NEGATIVE_CONTROL".to_string(),
                                    severity: "high".to_string(),
                                    state: "OPEN".to_string(),
                                    artifact_ref: Some(nc_art.to_string()),
                                },
                            )?;
                            findings_out.push(FindingSummary {
                                id: fid,
                                check_id: gate.id.to_string(),
                                obligation_ids: obs,
                                category: "INVALID_NEGATIVE_CONTROL".to_string(),
                                summary: nc_res.summary,
                                artifact_ref: Some(nc_art.to_string()),
                            });
                            gate_outcomes.push(GateOutcomeSummary {
                                id: gate.id.to_string(),
                                result: CheckResult::Fail,
                                exit_code: None,
                                duration_ms: 0,
                                negative_control: nc_status_label,
                                error_hash: None,
                                artifact_ref: Some(nc_art.to_string()),
                            });
                            continue;
                        }
                        nc_status_label = Some("PASS".to_string());
                        nc_receipt_digest = Some(nc_art);
                    }
                }

                // Apply test bundle overlay cleanly for this gate if present
                let gate_dir = tmp_checkout.path().join(format!("gate-{}", gate.id));
                if let Some(ref bp) = gate.test_bundle_path {
                    GitInspector::create_disposable_checkout(workspace, &candidate_commit, &gate_dir)?;
                    let full = resolve_safe_path(workspace, bp.as_str())?;
                    apply_overlay(&full, &gate_dir)?;
                }
                let run_dir = if gate.test_bundle_path.is_some() {
                    &gate_dir
                } else {
                    &checkout_dir
                };

                let run_res = GateRunner::run(run_dir, gate);
                match run_res {
                    Err(err) if err.exit_code() == ExitCode::CapabilityUnavailable => {
                        any_blocked = true;
                        any_mandatory_fail = true;
                        failed_checks.push(gate.id.to_string());
                        failed_categories.push(err.reason_code().to_string());
                        raw_failure_msgs.push(err.message().to_string());
                        gate_outcomes.push(GateOutcomeSummary {
                            id: gate.id.to_string(),
                            result: CheckResult::Blocked,
                            exit_code: None,
                            duration_ms: 0,
                            negative_control: nc_status_label,
                            error_hash: None,
                            artifact_ref: None,
                        });
                    }
                    Err(err) => return Err(err),
                    Ok(run_out) => {
                        let classified = classify_gate_output(gate, &run_out);
                        let log_payload = json!({
                            "gate_id": gate.id.as_str(),
                            "exit_code": run_out.exit_code,
                            "timed_out": run_out.timed_out,
                            "duration_ms": run_out.duration_ms,
                            "stdout": run_out.stdout,
                            "stderr": run_out.stderr,
                            "classified": classified,
                        });
                        let log_art = store
                            .artifacts()
                            .put_bytes(&serde_json::to_vec_pretty(&log_payload)?)?;

                        let obs_strs = check_obligations
                            .get(gate.id.as_str())
                            .cloned()
                            .unwrap_or_default();
                        let obs_ids = obs_strs
                            .iter()
                            .filter_map(|s| crate::types::ObligationId::new(s).ok())
                            .collect();

                        let mut receipt = EvidenceReceipt {
                            schema_version: "1.0".to_string(),
                            receipt_id: format!("REC-{}-{}-{}", proj.task_id, reserved.attempt_no, gate.id),
                            task_id: proj.task_id.clone(),
                            contract_revision: contract.metadata.revision,
                            contract_digest: contract_digest.clone(),
                            policy_digest: policy_digest.clone(),
                            repository_id: proj.repo_id.clone(),
                            base_commit: proj.base_commit.clone(),
                            candidate_commit: candidate_commit.clone(),
                            candidate_tree: candidate_tree.clone(),
                            check_id: gate.id.clone(),
                            obligation_ids: obs_ids,
                            verifier_digest: verifier_digest.clone(),
                            suite_digest: gate
                                .test_bundle_digest
                                .clone()
                                .unwrap_or_else(|| contract_digest.clone()),
                            environment_digest: run_out.environment_digest.clone(),
                            result: classified.result,
                            negative_control_receipt: nc_receipt_digest,
                            trust_level: TrustLevel::LocalObserved,
                            issuer_id: args.issuer_id.clone(),
                            ci_run_ref: args.ci_run_ref.clone(),
                            issued_at: now,
                            artifacts: vec![ReceiptArtifact {
                                digest: log_art.clone(),
                                media_type: "application/json".to_string(),
                                role: "gate-log".to_string(),
                            }],
                            signature_or_authority_ref: "local-observed".to_string(),
                        };
                        if let Some(ref sk) = receipt_signing_key {
                            receipt.sign_ed25519(sk)?;
                        }
                        let rec_bytes = serde_json::to_vec_pretty(&receipt)?;
                        let rec_art = store.artifacts().put_bytes(&rec_bytes)?;
                        let rec_dig = receipt.digest()?;
                        store.save_receipt(
                            &proj.task_id,
                            &rec_dig,
                            &subject.subject_digest,
                            gate.id.as_str(),
                            &receipt.issuer_id,
                            receipt.trust_level,
                            &rec_art,
                            receipt.result,
                        )?;

                        let error_hash = if classified.result != CheckResult::Pass {
                            let norm = normalize_failure_text(
                                &classified.summary,
                                Some(&workspace.display().to_string()),
                            );
                            let eh = Digest::from_sha256_bytes(norm.as_bytes()).to_string();
                            if gate.mandatory {
                                any_mandatory_fail = true;
                            }
                            failed_checks.push(gate.id.to_string());
                            failed_categories.push(classified.category.clone());
                            raw_failure_msgs.push(norm);
                            let fid = format!("F-{}-{}", reserved.attempt_no, gate.id);
                            store.save_finding(
                                &proj.task_id,
                                &StoredFinding {
                                    finding_id: fid.clone(),
                                    attempt_no: reserved.attempt_no,
                                    obligation_refs: obs_strs.clone(),
                                    fingerprint: eh.clone(),
                                    severity: if gate.mandatory { "high" } else { "low" }.to_string(),
                                    state: "OPEN".to_string(),
                                    artifact_ref: Some(log_art.to_string()),
                                },
                            )?;
                            findings_out.push(FindingSummary {
                                id: fid,
                                check_id: gate.id.to_string(),
                                obligation_ids: obs_strs,
                                category: classified.category.clone(),
                                summary: classified.summary.clone(),
                                artifact_ref: Some(log_art.to_string()),
                            });
                            Some(eh)
                        } else {
                            None
                        };

                        gate_outcomes.push(GateOutcomeSummary {
                            id: gate.id.to_string(),
                            result: classified.result,
                            exit_code: run_out.exit_code,
                            duration_ms: run_out.duration_ms,
                            negative_control: nc_status_label,
                            error_hash,
                            artifact_ref: Some(log_art.to_string()),
                        });
                    }
                }
            }
        }

        let passed = !any_mandatory_fail && !any_blocked;
        if passed {
            store.resolve_all_open_findings(&proj.task_id)?;
        }

        let mut failed_obligations = Vec::new();
        for fc in &failed_checks {
            if let Some(obs) = check_obligations.get(fc.as_str()) {
                failed_obligations.extend(obs.clone());
            }
        }
        if !scope_report.passed {
            failed_obligations.push("SCOPE".to_string());
        }
        failed_obligations.sort();
        failed_obligations.dedup();

        let failure_sig = if passed {
            String::new()
        } else {
            let norm_all = normalize_failure_text(
                &raw_failure_msgs.join("\n"),
                Some(&workspace.display().to_string()),
            );
            compute_failure_signature(
                &failed_obligations,
                &failed_checks,
                &failed_categories,
                &norm_all,
            )
        };

        let amendment_required = !scope_report.passed && !scope_report.inconclusive;
        let updated = store.finalize_gate_attempt(
            &proj.task_id,
            &reserved,
            passed,
            any_blocked,
            false,
            amendment_required,
            failed_obligations,
            failure_sig,
            None,
            &contract,
            policy,
            now,
        )?;
        let decision = compute_next(store, &updated, policy, now)?;

        let (exit_code, status_str, reason_code) = if passed {
            (ExitCode::Ok, "PASS", "ALL_HARD_GATES_PASSED")
        } else if updated.state == TaskState::CircuitBreaker {
            (ExitCode::CircuitBreaker, "FAIL", "CIRCUIT_BREAKER_TRIPPED")
        } else if updated.state == TaskState::AmendmentRequired {
            (ExitCode::PolicyDenied, "FAIL", "AMENDMENT_REQUIRED")
        } else if any_blocked {
            (
                ExitCode::CapabilityUnavailable,
                "BLOCKED",
                "CAPABILITY_UNAVAILABLE",
            )
        } else {
            (ExitCode::GateFailed, "FAIL", "REQUIRED_GATE_FAILED")
        };

        let mut env = envelope_from_proj(
            "gate",
            req_id,
            &updated,
            Some(decision),
            status_str,
            reason_code,
        );
        env.scope_check = Some(scope_report);
        env.gates = gate_outcomes;
        env.findings = findings_out;

        Ok(ExecutionOutput {
            exit_code,
            envelope_json: Some(serde_json::to_string(&env)?),
            raw_stdout: None,
            human_text: format!(
                "Gate attempt {} finished: {} ({})",
                reserved.attempt_no, status_str, reason_code
            ),
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn exec_judge(
        store: &mut TaskStore,
        proj: &TaskProjection,
        policy: &RepositoryPolicy,
        expected_rev: Option<u64>,
        idemp_key: Option<&str>,
        cmd: &JudgeCmd,
        req_id: &str,
        now: DateTime<Utc>,
    ) -> KovResult<ExecutionOutput> {
        let JudgeSubcmd::Record { file, ci } = &cmd.action;
        let raw = fs::read_to_string(file)?;
        let verdict: JudgeVerdict = parse_json_strict(&raw)?;
        let (contract, contract_digest) =
            store.load_contract_version(&proj.task_id, proj.contract_revision)?;
        let commit = proj.candidate_commit.as_ref().ok_or_else(|| {
            KovError::invalid_transition("NO_CANDIDATE", "no candidate checkpoint recorded")
        })?;
        let tree = proj.candidate_tree.as_ref().ok_or_else(|| {
            KovError::invalid_transition("NO_CANDIDATE_TREE", "no candidate tree recorded")
        })?;
        let subject_digest = proj.current_subject_digest.as_ref().ok_or_else(|| {
            KovError::invalid_transition("NO_SUBJECT", "no current verification subject")
        })?;

        let obs = JudgeValidator::validate(
            &verdict,
            &contract,
            &contract_digest,
            policy,
            commit,
            tree,
            *ci && policy.require_independent_reviewer_for_trusted,
        )?;

        let result_str = if obs.overall_passed {
            "PASS"
        } else if !obs.inconclusive_rubric_ids.is_empty() {
            "INCONCLUSIVE"
        } else {
            "FAIL"
        };
        let _ = store.artifacts().put_bytes(raw.as_bytes())?;
        store.save_judge_run(
            &proj.task_id,
            &obs.judge_record_digest,
            subject_digest,
            &verdict.rubric_digest,
            &verdict.reviewer.identity,
            obs.trust_class,
            result_str,
        )?;

        let ev = TaskEvent::JudgeRecorded {
            subject_digest: subject_digest.clone(),
            passed: obs.overall_passed,
            at: now,
        };
        let updated = store.apply_event(
            &proj.task_id,
            expected_rev,
            idemp_key,
            ev,
            Some(&contract),
            policy,
            now,
        )?;
        let decision = compute_next(store, &updated, policy, now)?;

        let exit_code = if obs.overall_passed {
            ExitCode::Ok
        } else if updated.state == TaskState::CircuitBreaker {
            ExitCode::CircuitBreaker
        } else {
            ExitCode::GateFailed
        };
        let status = if obs.overall_passed { "PASS" } else { "FAIL" };
        let reason = if obs.overall_passed {
            "JUDGE_PASSED"
        } else {
            "JUDGE_REJECTED"
        };
        let mut env = envelope_from_proj("judge record", req_id, &updated, Some(decision), status, reason);
        env.data = Some(serde_json::to_value(&obs)?);
        Ok(ExecutionOutput {
            exit_code,
            envelope_json: Some(serde_json::to_string(&env)?),
            raw_stdout: None,
            human_text: format!("Judge verdict recorded: {reason}"),
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn exec_finish(
        store: &mut TaskStore,
        workspace: &Path,
        proj: &TaskProjection,
        policy: &RepositoryPolicy,
        expected_rev: Option<u64>,
        idemp_key: Option<&str>,
        req_id: &str,
        now: DateTime<Utc>,
    ) -> KovResult<ExecutionOutput> {
        GitInspector::ensure_clean_worktree(workspace)?;
        let head_oid = GitInspector::resolve_oid(workspace, "HEAD")?;
        if proj.candidate_commit.as_ref() != Some(&head_oid) {
            return Err(KovError::gate_failed(
                "CANDIDATE_DRIFT_AT_FINISH",
                "HEAD commit does not match last verified checkpoint",
            ));
        }

        let (contract, _) = store.load_contract_version(&proj.task_id, proj.contract_revision)?;
        let subject_digest = proj.current_subject_digest.clone().ok_or_else(|| {
            KovError::gate_failed("NO_CURRENT_SUBJECT", "no verified candidate subject")
        })?;
        let receipts = store.list_receipts(&proj.task_id)?;
        let judge_runs = store.list_judge_runs(&proj.task_id)?;
        let ledger = ObligationLedger::evaluate(
            &contract,
            Some(&subject_digest),
            &receipts,
            &judge_runs,
        );
        if !ledger.local_all_mandatory_pass {
            return Err(KovError::gate_failed(
                "OBLIGATIONS_INCOMPLETE",
                format!(
                    "mandatory obligations not passing: {}",
                    ledger.pending_mandatory_ids.join(", ")
                ),
            ));
        }

        let ev = TaskEvent::FinishEvaluated {
            subject_digest,
            delivery_action: contract.on_pass.action,
            trusted_ci_required: contract.on_pass.require_trusted_ci,
            at: now,
        };
        let updated = store.apply_event(
            &proj.task_id,
            expected_rev,
            idemp_key,
            ev,
            Some(&contract),
            policy,
            now,
        )?;

        let findings = store.list_findings(&proj.task_id)?;
        let delivery_outcome = match updated.state {
            TaskState::LocalDone => Some("LOCAL_DONE".to_string()),
            TaskState::LocalReady => Some("LOCAL_READY".to_string()),
            TaskState::CiRequired => Some("CI_REQUIRED".to_string()),
            _ => None,
        };
        let bundle = build_evidence_bundle(
            &updated,
            Some(&contract),
            ledger,
            None,
            &receipts,
            &judge_runs,
            &findings,
            true,
            false,
            delivery_outcome.clone(),
            now,
        );
        let ev_json = serde_json::to_vec_pretty(&bundle)?;
        let ev_md = render_evidence_markdown(&bundle);
        atomic_write_bytes(&store.kov_dir().join("evidence.json"), &ev_json)?;
        atomic_write_bytes(&store.kov_dir().join("evidence.md"), ev_md.as_bytes())?;

        let decision = compute_next(store, &updated, policy, now)?;
        let mut env = envelope_from_proj(
            "finish",
            req_id,
            &updated,
            Some(decision),
            "OK",
            "FINISH_EVALUATED",
        );
        env.local_ready = true;
        env.merge_allowed = false;
        env.delivery_outcome = delivery_outcome;
        env.data = Some(json!({
            "evidence_json": store.kov_dir().join("evidence.json").display().to_string(),
            "evidence_md": store.kov_dir().join("evidence.md").display().to_string()
        }));
        Ok(wrap_ok(
            env,
            format!("Finish evaluated: state={}", updated.state.as_str()),
        ))
    }

    #[allow(clippy::too_many_arguments)]
    fn exec_delivery(
        store: &mut TaskStore,
        workspace: &Path,
        proj: &TaskProjection,
        policy: &RepositoryPolicy,
        expected_rev: Option<u64>,
        idemp_key: Option<&str>,
        cmd: &DeliveryCmd,
        req_id: &str,
        now: DateTime<Utc>,
    ) -> KovResult<ExecutionOutput> {
        let DeliverySubcmd::Sync {
            pr,
            observation_file,
        } = &cmd.action;
        let obs: ObservedScmStatus = if let Some(path) = observation_file {
            parse_json_strict(&fs::read_to_string(path)?)?
        } else {
            let adapter = GitHubCliScmAdapter;
            adapter.observe_delivery(workspace, pr.as_deref())?
        };

        let obs_id = format!("OBS-{}", Uuid::new_v4().simple());
        let status_label = if obs.merged {
            "MERGED"
        } else if obs.merge_queued {
            "MERGE_QUEUED"
        } else if obs.trusted_checks_failed {
            "FAILED"
        } else if !obs.is_draft && obs.trusted_checks_passed {
            "PR_READY"
        } else {
            "PENDING"
        };
        store.save_delivery_observation(
            &proj.task_id,
            &obs_id,
            &obs.scm_identity,
            obs.pr_id.as_deref(),
            obs.head_sha.as_ref().map(|h| h.as_str()),
            obs.group_sha.as_ref().map(|g| g.as_str()),
            obs.merge_sha.as_ref().map(|m| m.as_str()),
            &obs.target_branch,
            status_label,
            None,
        )?;

        let ev = TaskEvent::DeliveryObserved {
            pr_id: obs.pr_id.clone(),
            ready_pr: !obs.is_draft,
            merge_queued: obs.merge_queued,
            trusted_checks_passed: obs.trusted_checks_passed,
            merged: obs.merged,
            failed: obs.trusted_checks_failed,
            failure_signature: if obs.trusted_checks_failed {
                Some("TRUSTED_CI_CHECKS_FAILED".to_string())
            } else {
                None
            },
            at: now,
        };
        let updated = store.apply_event(
            &proj.task_id,
            expected_rev,
            idemp_key,
            ev,
            None,
            policy,
            now,
        )?;
        let decision = compute_next(store, &updated, policy, now)?;
        let mut env = envelope_from_proj(
            "delivery sync",
            req_id,
            &updated,
            Some(decision),
            "OK",
            "DELIVERY_SYNCED",
        );
        env.observed_scm_status = Some(serde_json::to_value(&obs)?);
        env.delivery_outcome = if updated.state.is_terminal() || updated.state == TaskState::PrReady {
            Some(updated.state.as_str().to_string())
        } else {
            None
        };
        Ok(wrap_ok(
            env,
            format!("Delivery synced: state={}", updated.state.as_str()),
        ))
    }

    fn exec_merge(
        store: &mut TaskStore,
        workspace: &Path,
        proj: &TaskProjection,
        policy: &RepositoryPolicy,
        cmd: &MergeCmd,
        req_id: &str,
        now: DateTime<Utc>,
    ) -> KovResult<ExecutionOutput> {
        let MergeSubcmd::Request {
            observation_file,
            integrated_head,
            target_parent,
            ci,
        } = &cmd.action;

        let (contract, contract_digest) =
            store.load_contract_version(&proj.task_id, proj.contract_revision)?;
        let approval_rec = store.load_latest_approval(&proj.task_id)?;
        let verified_approval: Option<VerifiedApproval> = approval_rec
            .as_ref()
            .and_then(|a| {
                ApprovalVerifier::verify(&contract, &contract_digest, policy, a, now, *ci).ok()
            });

        let candidate_commit = proj.candidate_commit.clone().ok_or_else(|| {
            KovError::gate_failed("NO_CANDIDATE", "no verified candidate commit")
        })?;
        let candidate_tree = proj.candidate_tree.clone().ok_or_else(|| {
            KovError::gate_failed("NO_CANDIDATE_TREE", "no candidate tree")
        })?;
        let policy_digest = policy.policy_digest()?;
        let subject = VerificationSubject::new(
            proj.task_id.clone(),
            contract.metadata.revision,
            contract_digest.clone(),
            policy_digest,
            proj.repo_id.clone(),
            proj.base_commit.clone(),
            candidate_commit.clone(),
            candidate_tree.clone(),
        );

        let task_entries = GitInspector::diff_commits(
            workspace,
            &proj.base_commit,
            &candidate_commit,
            contract.scope.allow_renames,
        )?;
        let task_scope = ScopeGuard::evaluate(&task_entries, &contract.scope, policy)?;

        let integrated_scope = match (target_parent, integrated_head) {
            (Some(tp), Some(ih)) => {
                let tp_oid = GitInspector::resolve_oid(workspace, tp)?;
                let ih_oid = GitInspector::resolve_oid(workspace, ih)?;
                let entries = GitInspector::diff_commits(
                    workspace,
                    &tp_oid,
                    &ih_oid,
                    contract.scope.allow_renames,
                )?;
                Some(ScopeGuard::evaluate(&entries, &contract.scope, policy)?)
            }
            _ => Some(task_scope.clone()),
        };

        let stored_receipts = store.list_receipts(&proj.task_id)?;
        let mut parsed_receipts = Vec::new();
        for sr in &stored_receipts {
            if let Ok(d) = Digest::new(&sr.artifact_ref)
                && let Ok(txt) = store.artifacts().read_verified_utf8(&d)
                && let Ok(er) = serde_json::from_str::<EvidenceReceipt>(&txt)
            {
                parsed_receipts.push(er);
            }
        }

        let judge_runs = store.list_judge_runs(&proj.task_id)?;
        let ledger = ObligationLedger::evaluate(
            &contract,
            Some(&subject.subject_digest),
            &stored_receipts,
            &judge_runs,
        );

        let scm_obs: Option<ObservedScmStatus> = match observation_file {
            Some(p) => Some(parse_json_strict(&fs::read_to_string(p)?)?),
            None => None,
        };
        let default_controls = ScmQueueControls {
            branch_protection_verified: false,
            merge_queue_verified: false,
            single_pr_group_verified: false,
            target_branch_matches: true,
            repository_matches: true,
            lineage_verified: GitInspector::is_ancestor(
                workspace,
                &proj.base_commit,
                &candidate_commit,
            )
            .unwrap_or(false),
        };
        let controls = scm_obs
            .as_ref()
            .map(|o| &o.controls)
            .unwrap_or(&default_controls);

        let negative_controls_valid = contract
            .hard_gates
            .iter()
            .filter(|g| g.negative_control.is_some())
            .all(|g| {
                parsed_receipts.iter().any(|r| {
                    r.check_id == g.id
                        && r.result == CheckResult::Pass
                        && r.negative_control_receipt.is_some()
                })
            });

        let judge_obs = judge_runs.first().and_then(|jr| {
            if jr.subject_digest == subject.subject_digest.as_str() {
                Some(crate::judge::ValidatedJudgeObservation {
                    judge_record_digest: Digest::new(&jr.judge_record_digest).ok()?,
                    trust_class: jr.trust_class,
                    overall_passed: jr.result == "PASS",
                    passed_rubric_ids: Vec::new(),
                    failed_rubric_ids: Vec::new(),
                    inconclusive_rubric_ids: Vec::new(),
                    findings: Vec::new(),
                })
            } else {
                None
            }
        });

        let merge_ctx = ValidatedMergeContext {
            trusted_context: *ci,
            contract: &contract,
            policy,
            subject: &subject,
            approval: verified_approval.as_ref(),
            task_scope: Some(&task_scope),
            integrated_scope: integrated_scope.as_ref(),
            ledger: &ledger,
            receipts: &parsed_receipts,
            negative_controls_valid,
            judge_observation: judge_obs.as_ref(),
            budget: &proj.budget,
            scm_controls: controls,
            now,
        };

        let decision = MergeGate::evaluate(&merge_ctx);
        let next = compute_next(store, proj, policy, now)?;

        if !decision.merge_allowed {
            let mut env = envelope_from_proj(
                "merge request",
                req_id,
                proj,
                Some(next),
                "DENIED",
                "MERGE_POLICY_DENIED",
            );
            env.merge_allowed = false;
            env.data = Some(serde_json::to_value(&decision)?);
            return Ok(ExecutionOutput {
                exit_code: ExitCode::PolicyDenied,
                envelope_json: Some(serde_json::to_string(&env)?),
                raw_stdout: None,
                human_text: format!(
                    "Merge denied: {}",
                    decision.failed_predicates.join(", ")
                ),
            });
        }

        let mut env = envelope_from_proj(
            "merge request",
            req_id,
            proj,
            Some(next),
            "OK",
            "MERGE_ELIGIBLE",
        );
        env.local_ready = true;
        env.merge_allowed = true;
        env.data = Some(serde_json::to_value(&decision)?);
        Ok(wrap_ok(env, "Merge eligibility verified."))
    }

    fn exec_status(
        store: &TaskStore,
        proj: &TaskProjection,
        policy: &RepositoryPolicy,
        args: &StatusArgs,
        req_id: &str,
        now: DateTime<Utc>,
    ) -> KovResult<ExecutionOutput> {
        let decision = compute_next(store, proj, policy, now)?;
        let ledger_data = if let Ok((c, _)) =
            store.load_contract_version(&proj.task_id, proj.contract_revision)
        {
            let receipts = store.list_receipts(&proj.task_id)?;
            let judge_runs = store.list_judge_runs(&proj.task_id)?;
            let ledger = ObligationLedger::evaluate(
                &c,
                proj.current_subject_digest.as_ref(),
                &receipts,
                &judge_runs,
            );
            Some(json!({
                "counts": ledger.counts_summary(),
                "local_all_mandatory_pass": ledger.local_all_mandatory_pass,
                "trusted_all_mandatory_pass": ledger.trusted_all_mandatory_pass,
                "pending_mandatory_ids": ledger.pending_mandatory_ids
            }))
        } else {
            None
        };

        let mut env = envelope_from_proj(
            "status",
            req_id,
            proj,
            Some(decision.clone()),
            "OK",
            "STATUS",
        );
        if !args.short {
            env.data = ledger_data;
        }
        Ok(wrap_ok(
            env,
            format!(
                "Task {} | state={} | rev={} | iter={}/{} | next={:?}",
                proj.task_id,
                proj.state.as_str(),
                proj.revision,
                proj.budget.iterations_used,
                proj.budget.max_iterations,
                decision.next_action
            ),
        ))
    }

    fn exec_report(
        store: &TaskStore,
        proj: &TaskProjection,
        policy: &RepositoryPolicy,
        args: &ReportArgs,
        req_id: &str,
        now: DateTime<Utc>,
    ) -> KovResult<ExecutionOutput> {
        let contract = store
            .load_contract_version(&proj.task_id, proj.contract_revision)
            .ok()
            .map(|(c, _)| c);
        let receipts = store.list_receipts(&proj.task_id)?;
        let judge_runs = store.list_judge_runs(&proj.task_id)?;
        let findings = store.list_findings(&proj.task_id)?;
        let ledger = match &contract {
            Some(c) => ObligationLedger::evaluate(
                c,
                proj.current_subject_digest.as_ref(),
                &receipts,
                &judge_runs,
            ),
            None => ObligationLedger {
                rows: Vec::new(),
                local_all_mandatory_pass: false,
                trusted_all_mandatory_pass: false,
                pending_mandatory_ids: Vec::new(),
            },
        };
        let local_ready = ledger.local_all_mandatory_pass && proj.is_evidence_current();
        let delivery_outcome = if proj.state.is_terminal() {
            Some(proj.state.as_str().to_string())
        } else {
            None
        };
        let bundle = build_evidence_bundle(
            proj,
            contract.as_ref(),
            ledger,
            None,
            &receipts,
            &judge_runs,
            &findings,
            local_ready,
            false,
            delivery_outcome.clone(),
            now,
        );
        let md = render_evidence_markdown(&bundle);
        let out_dir = args.out_dir.as_deref().unwrap_or_else(|| store.kov_dir());
        atomic_write_bytes(
            &out_dir.join("evidence.json"),
            &serde_json::to_vec_pretty(&bundle)?,
        )?;
        atomic_write_bytes(&out_dir.join("evidence.md"), md.as_bytes())?;

        let decision = compute_next(store, proj, policy, now)?;
        let mut env =
            envelope_from_proj("report", req_id, proj, Some(decision), "OK", "REPORT_WRITTEN");
        env.local_ready = local_ready;
        env.delivery_outcome = delivery_outcome;
        env.data = Some(serde_json::to_value(&bundle)?);
        Ok(wrap_ok(env, md))
    }

    #[allow(clippy::too_many_arguments)]
    fn exec_amend(
        store: &mut TaskStore,
        proj: &TaskProjection,
        policy: &RepositoryPolicy,
        expected_rev: Option<u64>,
        idemp_key: Option<&str>,
        cmd: &AmendCmd,
        req_id: &str,
        now: DateTime<Utc>,
    ) -> KovResult<ExecutionOutput> {
        let AmendSubcmd::Propose { input } = &cmd.action;
        let raw_yaml = fs::read_to_string(input)?;
        let proposed = ContractCompiler::parse_yaml(&raw_yaml)?;
        if proposed.metadata.task_id != proj.task_id {
            return Err(KovError::contract_invalid(
                "TASK_ID_MISMATCH",
                "amended contract metadata.task_id does not match initialized task",
            ));
        }
        let next_rev = proj.contract_revision.unwrap_or(0) + 1;
        if proposed.metadata.revision < next_rev {
            return Err(KovError::contract_invalid(
                "AMEND_REVISION_NOT_BUMPED",
                format!(
                    "amended contract revision {} must be >= {next_rev}",
                    proposed.metadata.revision
                ),
            ));
        }

        let canonical_bytes = to_canonical_json_bytes(&proposed)?;
        let canonical_json = String::from_utf8(canonical_bytes.clone())
            .map_err(|e| KovError::contract_invalid("CANONICALIZATION_ERROR", e.to_string()))?;
        let canon_digest = Digest::from_sha256_bytes(&canonical_bytes);
        let raw_digest = Digest::from_sha256_bytes(raw_yaml.as_bytes());
        let policy_digest = policy.policy_digest()?;

        let snapshot = crate::contract::compiler::ContractSnapshot {
            contract: proposed.clone(),
            canonical_json,
            canonical_digest: canon_digest.clone(),
            raw_digest: raw_digest.clone(),
            policy_digest: policy_digest.clone(),
        };
        store.save_contract_version(&snapshot, &raw_yaml, false)?;

        let ev = TaskEvent::AmendmentProposed {
            proposed_revision: proposed.metadata.revision,
            reason: format!("proposed revision {} ({})", proposed.metadata.revision, canon_digest),
            canonical_digest: Some(canon_digest),
            policy_digest: Some(policy_digest),
            delivery_action: Some(proposed.on_pass.action),
            judge_required: Some(proposed.soft_gates.required),
            max_iterations: Some(proposed.limits.max_iterations),
            max_wall_time_minutes: Some(proposed.limits.max_wall_time_minutes),
            stagnation_threshold: Some(proposed.limits.stagnation_threshold),
            max_infrastructure_retries: Some(proposed.limits.max_infrastructure_retries),
            at: now,
        };
        let updated = store.apply_event(
            &proj.task_id,
            expected_rev,
            idemp_key,
            ev,
            Some(&proposed),
            policy,
            now,
        )?;
        let decision = compute_next(store, &updated, policy, now)?;
        let env = envelope_from_proj(
            "amend propose",
            req_id,
            &updated,
            Some(decision),
            "OK",
            "AMENDMENT_PROPOSED",
        );
        Ok(wrap_ok(
            env,
            format!("Amendment revision {} proposed.", proposed.metadata.revision),
        ))
    }
}

fn compute_next(
    store: &TaskStore,
    proj: &TaskProjection,
    _policy: &RepositoryPolicy,
    now: DateTime<Utc>,
) -> KovResult<NextActionDecision> {
    let pending = if let Ok((c, _)) =
        store.load_contract_version(&proj.task_id, proj.contract_revision)
    {
        let receipts = store.list_receipts(&proj.task_id)?;
        let judge_runs = store.list_judge_runs(&proj.task_id)?;
        ObligationLedger::evaluate(
            &c,
            proj.current_subject_digest.as_ref(),
            &receipts,
            &judge_runs,
        )
        .pending_mandatory_ids
    } else {
        Vec::new()
    };
    let open_findings: Vec<String> = store
        .list_findings(&proj.task_id)?
        .into_iter()
        .filter(|f| f.state == "OPEN")
        .map(|f| f.finding_id)
        .collect();
    let trusted_ci_required = proj.delivery_action == DeliveryAction::AutoMerge;
    let trusted_ci_passed = proj.state == TaskState::PrReady || proj.state == TaskState::Merged;
    Ok(StateReducer::next(
        proj,
        now,
        pending,
        open_findings,
        trusted_ci_required,
        trusted_ci_passed,
    ))
}

fn load_effective_policy(
    explicit_path: Option<&Path>,
    workspace: &Path,
    repo_id: &RepoId,
) -> KovResult<RepositoryPolicy> {
    let path = if let Some(p) = explicit_path {
        Some(p.to_path_buf())
    } else {
        let local = workspace.join("policies").join("default-policy.yaml");
        if local.exists() { Some(local) } else { None }
    };
    if let Some(p) = path {
        let raw = fs::read_to_string(&p)?;
        if p.extension().and_then(|e| e.to_str()) == Some("json") {
            parse_json_strict(&raw)
        } else {
            parse_yaml_strict(&raw)
        }
    } else {
        Ok(RepositoryPolicy::default_for_repo(repo_id.clone()))
    }
}

fn load_signing_key(path: &Path) -> KovResult<SigningKey> {
    let raw = fs::read_to_string(path)?;
    let trimmed = raw.trim();
    if trimmed.contains("BEGIN PRIVATE KEY") {
        return SigningKey::from_pkcs8_pem(trimmed).map_err(|e| {
            KovError::policy_denied("INVALID_SIGNING_KEY", format!("PKCS8 PEM error: {e}"))
        });
    }
    let bytes = hex::decode(trimmed).map_err(|e| {
        KovError::policy_denied("INVALID_SIGNING_KEY", format!("hex key error: {e}"))
    })?;
    let arr: [u8; 32] = bytes.try_into().map_err(|_| {
        KovError::policy_denied("INVALID_SIGNING_KEY", "Ed25519 private key must be 32 bytes")
    })?;
    Ok(SigningKey::from_bytes(&arr))
}

fn current_binary_digest() -> KovResult<Digest> {
    let exe = std::env::current_exe()?;
    let bytes = fs::read(exe)?;
    Ok(Digest::from_sha256_bytes(&bytes))
}

fn build_check_to_obligations(contract: &TaskContract) -> HashMap<String, Vec<String>> {
    let mut map: HashMap<String, Vec<String>> = HashMap::new();
    for req in &contract.requirements {
        for ac in &req.acceptance {
            for chk in &ac.checks {
                map.entry(chk.to_string())
                    .or_default()
                    .push(ac.id.to_string());
            }
        }
    }
    for inv in &contract.invariants {
        for chk in &inv.checks {
            map.entry(chk.to_string())
                .or_default()
                .push(inv.id.to_string());
        }
    }
    for con in &contract.constraints {
        for chk in &con.checks {
            map.entry(chk.to_string())
                .or_default()
                .push(con.id.to_string());
        }
    }
    map
}

fn to_phase_kind(p: CliPhase) -> PhaseKind {
    match p {
        CliPhase::Intake => PhaseKind::Intake,
        CliPhase::Analyze => PhaseKind::Analyze,
        CliPhase::Research => PhaseKind::Research,
        CliPhase::Plan => PhaseKind::Plan,
        CliPhase::Critique => PhaseKind::Critique,
        CliPhase::Feedback => PhaseKind::Feedback,
        CliPhase::Build => PhaseKind::Build,
        CliPhase::Repair => PhaseKind::Repair,
    }
}

fn validate_phase_envelope(
    env_task: &TaskId,
    expected_task: &TaskId,
    actual_phase: PhaseKind,
    expected_phase: PhaseKind,
) -> KovResult<()> {
    if env_task != expected_task {
        return Err(KovError::contract_invalid(
            "PHASE_TASK_MISMATCH",
            "artifact task_id does not match target task",
        ));
    }
    if actual_phase != expected_phase {
        return Err(KovError::contract_invalid(
            "PHASE_KIND_MISMATCH",
            format!(
                "artifact phase '{}' does not match submitted phase '{}'",
                actual_phase.as_str(),
                expected_phase.as_str()
            ),
        ));
    }
    Ok(())
}

fn resolve_home_dir() -> KovResult<PathBuf> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .ok_or_else(|| {
            KovError::capability_unavailable("HOME_UNSET", "HOME directory environment variable is unset")
        })
}

fn base_envelope(
    cmd: &str,
    req_id: &str,
    task_id: Option<String>,
    status: &str,
    reason_code: &str,
    state: Option<TaskState>,
) -> CliEnvelope {
    CliEnvelope {
        protocol_version: "1.0".to_string(),
        command: cmd.to_string(),
        request_id: req_id.to_string(),
        task_id,
        revision: None,
        status: status.to_string(),
        reason_code: reason_code.to_string(),
        state,
        contract_digest: None,
        candidate_sha: None,
        iteration: None,
        max_iterations: None,
        next_action: None,
        action_details: None,
        scope_check: None,
        gates: Vec::new(),
        findings: Vec::new(),
        local_ready: false,
        merge_allowed: false,
        delivery_outcome: None,
        observed_scm_status: None,
        data: None,
    }
}

fn envelope_from_proj(
    cmd: &str,
    req_id: &str,
    proj: &TaskProjection,
    decision: Option<NextActionDecision>,
    status: &str,
    reason_code: &str,
) -> CliEnvelope {
    let mut env = base_envelope(
        cmd,
        req_id,
        Some(proj.task_id.to_string()),
        status,
        reason_code,
        Some(proj.state),
    );
    env.revision = Some(proj.revision);
    env.contract_digest = proj.active_contract_digest.as_ref().map(|d| d.to_string());
    env.candidate_sha = proj.candidate_commit.as_ref().map(|c| c.to_string());
    env.iteration = Some(proj.budget.iterations_used);
    env.max_iterations = Some(proj.budget.max_iterations);
    env.local_ready = matches!(
        proj.state,
        TaskState::LocalReady
            | TaskState::LocalDone
            | TaskState::CiRequired
            | TaskState::PrReady
            | TaskState::MergeQueued
            | TaskState::Merged
    );
    env.delivery_outcome = if proj.state.is_terminal() {
        Some(proj.state.as_str().to_string())
    } else {
        None
    };
    if let Some(d) = decision {
        env.next_action = Some(d.next_action);
        env.action_details = Some(d.action_details);
    }
    env
}

impl CliEnvelope {
    fn with_data(mut self, data: Value) -> Self {
        self.data = Some(data);
        self
    }
}

fn wrap_ok(env: CliEnvelope, human: impl Into<String>) -> ExecutionOutput {
    let json = serde_json::to_string(&env).unwrap_or_else(|_| "{}".to_string());
    ExecutionOutput {
        exit_code: ExitCode::Ok,
        envelope_json: Some(json),
        raw_stdout: None,
        human_text: redact_secrets(&human.into()),
    }
}

fn exit_from_status(status: &str, state: Option<TaskState>) -> ExitCode {
    if status == "OK" || status == "PASS" {
        ExitCode::Ok
    } else if state == Some(TaskState::CircuitBreaker) {
        ExitCode::CircuitBreaker
    } else {
        ExitCode::GateFailed
    }
}
