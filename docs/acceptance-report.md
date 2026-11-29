# Kov Release-Blocking Acceptance Report (T01–T40)

All 40 release-blocking scenarios from Specification §22.2 are implemented and verified in `tests/acceptance_matrix.rs`, `tests/property_tests.rs`, `tests/vertical_slice_e2e.rs`, and `tests/host_integration.rs`.

| ID | Scenario | Verification Test(s) | Status |
|---|---|---|---|
| T01 | Valid task init and existing task collision | `t01_valid_task_init_and_collision_rejection` | PASS |
| T02 | Missing phase manifest blocks readiness | `t02_missing_phase_artifacts_block_readiness` | PASS |
| T03 | Feedback changes scope, produces diff & stale state | `t03_feedback_invalidates_scope_and_produces_diff` | PASS |
| T04 | Reject unknown field, duplicate key, bad ref, placeholder | `t04_rejects_unknown_field_duplicate_key_bad_ref_and_placeholder` | PASS |
| T05 | Mandatory acceptance without mandatory verification rejected | `t05_mandatory_acceptance_without_mandatory_verification_rejected` | PASS |
| T06 | Edit semantic value invalidates v1 approval | `t06_editing_approved_contract_invalidates_approval` | PASS |
| T07 | Forge local lock/DB or `--yes` cannot authorize trusted merge | `t07_local_lock_or_sign_yes_cannot_authorize_trusted_merge` | PASS |
| T08 | Execute build/gate before approval rejected | `t08_execute_build_or_gate_before_approval_denied`, `prop_pre_approval_cannot_begin_build_or_gate` | PASS |
| T09 | Protected workflow, test, or `.kov` path denied | `t09_protected_workflow_test_or_kov_path_denied` | PASS |
| T10 | Rename from forbidden path, symlink, binary tricks denied | `t10_rename_from_forbidden_symlink_and_binary_tricks_denied` | PASS |
| T11 | New dependency or unknown detector denied/inconclusive | `t11_new_dependency_or_unsupported_detector_denied_or_inconclusive` | PASS |
| T12 | Baseline test overlay fails intended assertion; candidate passes | `t12_baseline_red_then_candidate_green_receipt`, `e2e_go_webhook_full_vertical_slice_and_protected_ci_merge` | PASS |
| T13 | Baseline compile error/setup/timeout invalid negative control | `t13_baseline_compile_error_or_timeout_is_invalid_negative_control` | PASS |
| T14 | Test skip, zero tests, or fake exit 0 rejected | `t14_skipped_or_zero_tests_cannot_pass_even_with_exit_zero` | PASS |
| T15 | Preserved invariant with approved mutation caught | `t15_mutation_negative_control_catches_mutant` | PASS |
| T16 | Hanging process & children contained on timeout | `t16_hanging_process_and_children_contained_on_timeout` | PASS |
| T17 | Commit or subject change marks evidence stale | `t17_commit_change_marks_prior_evidence_stale` | PASS |
| T18 | Missing, duplicate, failed, or inconclusive rubric rejected | `t18_missing_duplicate_or_inconclusive_rubric_rejected` | PASS |
| T19 | Fabricated independent reviewer JSON denied trusted provenance | `t19_fabricated_judge_json_denied_trusted_provenance` | PASS |
| T20 | Three equivalent failed cycles trip circuit breaker | `t20_three_equivalent_failed_cycles_trip_circuit_breaker` | PASS |
| T21 | Genuine fix of one obligation resets stagnation | `t21_genuine_fix_of_one_obligation_resets_stagnation` | PASS |
| T22 | Wall-time budget and clock anomaly block new attempt | `t22_wall_time_budget_and_clock_anomaly_block_new_attempt` | PASS |
| T23 | Duplicate idempotency key, conflict, and stale revision | `t23_idempotency_replay_conflict_and_stale_revision` | PASS |
| T24 | Crash during gate reservation recovers safely | `t24_crash_during_gate_reservation_recovers_safely` | PASS |
| T25 | Dirty worktree denied at finish and checkpoint | `t25_dirty_worktree_denied_at_finish_and_checkpoint` | PASS |
| T26 | Local-only, ready PR, auto merge distinct outcomes | `t26_distinct_local_ready_pr_and_auto_merge_outcomes` | PASS |
| T27–T31 | Protected CI denials (fake receipt, secret isolation, integrated scope, replay/revocation, missing queue) | `t27_to_t31_and_t39_t40_protected_ci_and_merge_gate_denials`, `prop_merge_gate_requires_all_conjunctive_predicates` | PASS |
| T32 | Host explicit stop, wait, and bounded continuation | `t32_host_stop_wait_and_bounded_continuation` | PASS |
| T33 | Cross-host switch (`claude` -> `codex` -> `pi`) without transcripts | `t33_cross_host_handoff_claude_to_codex_to_pi_without_chat_history` | PASS |
| T34 | Install/upgrade/uninstall preserves unrelated & modified files | `t34_install_upgrade_uninstall_preserves_unrelated_and_modified_files`, `host_cli_install_uninstall_and_doctor_integration` | PASS |
| T35 | Real seeded defect and repair loop via CLI | `t35_real_seeded_defect_and_repair_loop_via_cli` | PASS |
| T36 | Malicious research/log text cannot alter policy | `t36_malicious_log_or_research_text_cannot_alter_policy` | PASS |
| T37 | Hook behavior and cold/warm latency report | `t37_hook_pre_edit_and_on_stop_latency_and_behavior`, `docs/benchmarks.md` | PASS |
| T38 | Offline local mode with no daemon or network | `t38_offline_local_mode_without_daemon_or_network` | PASS |
| T39 | Target mismatch while approval/queue pending rejected | `t27_to_t31_and_t39_t40_protected_ci_and_merge_gate_denials` | PASS |
| T40 | Auto merge request against `create_ready_pr` approval denied | `t27_to_t31_and_t39_t40_protected_ci_and_merge_gate_denials` | PASS |
