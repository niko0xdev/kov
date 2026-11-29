use crate::contract::schema::{HardGateSpec, NegativeControl, NegativeControlKind};
use crate::error::{KovError, KovResult};
use crate::gate::result_adapter::classify_gate_output;
use crate::gate::runner::GateRunner;
use crate::scm::git::GitInspector;
use crate::types::{CheckResult, Digest, GitOid};
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use tempfile::TempDir;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NegativeControlReceipt {
    pub binding_digest: Digest,
    pub gate_id: String,
    pub kind: NegativeControlKind,
    pub base_commit: GitOid,
    pub suite_digest: Digest,
    pub environment_digest: Digest,
    pub expected_test: String,
    pub assertion_id: String,
    pub passed: bool,
    pub summary: String,
}

#[derive(Debug, Deserialize)]
struct MutationReplacementSpec {
    path: String,
    search: String,
    replace: String,
}

pub struct RedRunVerifier;

impl RedRunVerifier {
    /// Computes deterministic SHA-256 digest of a test bundle directory or file.
    pub fn compute_bundle_digest(bundle_path: &Path) -> KovResult<Digest> {
        if !bundle_path.exists() {
            return Err(KovError::contract_invalid(
                "MISSING_TEST_BUNDLE",
                format!("test bundle path does not exist: {}", bundle_path.display()),
            ));
        }
        if bundle_path.is_file() {
            let bytes = fs::read(bundle_path)?;
            return Ok(Digest::from_sha256_bytes(&bytes));
        }
        let mut files: BTreeMap<String, Vec<u8>> = BTreeMap::new();
        collect_dir_files(bundle_path, bundle_path, &mut files)?;
        let mut hasher = Sha256::new();
        for (rel, content) in files {
            hasher.update(rel.as_bytes());
            hasher.update(b"\0");
            hasher.update((content.len() as u64).to_le_bytes());
            hasher.update(&content);
        }
        Digest::new(format!("sha256:{}", hex::encode(hasher.finalize())))
    }

    pub fn binding_digest(
        repo_id: &str,
        base_commit: &GitOid,
        contract_digest: &Digest,
        policy_digest: &Digest,
        gate_id: &str,
        suite_digest: &Digest,
    ) -> Digest {
        let key = format!(
            "negctrl-v1|{}|{}|{}|{}|{}|{}",
            repo_id,
            base_commit.as_str(),
            contract_digest.as_str(),
            policy_digest.as_str(),
            gate_id,
            suite_digest.as_str()
        );
        Digest::from_sha256_bytes(key.as_bytes())
    }

    /// Executes negative control verification (§12.1 / T12, T13, T15).
    #[allow(clippy::too_many_arguments)]
    pub fn verify(
        workspace: &Path,
        repo_id: &str,
        base_commit: &GitOid,
        candidate_commit: &GitOid,
        contract_digest: &Digest,
        policy_digest: &Digest,
        gate: &HardGateSpec,
        nc: &NegativeControl,
    ) -> KovResult<NegativeControlReceipt> {
        let suite_digest = if let Some(ref bpath) = gate.test_bundle_path {
            let full = resolve_safe_path(workspace, bpath.as_str())?;
            let actual = Self::compute_bundle_digest(&full)?;
            if let Some(ref expected) = gate.test_bundle_digest
                && &actual != expected
            {
                return Err(KovError::gate_failed(
                    "TEST_BUNDLE_DIGEST_MISMATCH",
                    format!("expected bundle digest {expected}, got {actual}"),
                ));
            }
            actual
        } else if let Some(ref expected) = gate.test_bundle_digest {
            expected.clone()
        } else if let Some(ref md) = nc.mutation_patch_digest {
            md.clone()
        } else {
            return Err(KovError::contract_invalid(
                "MISSING_SUITE_DIGEST",
                format!("gate '{}' negative control missing suite/mutation digest", gate.id),
            ));
        };

        let binding = Self::binding_digest(
            repo_id,
            base_commit,
            contract_digest,
            policy_digest,
            gate.id.as_str(),
            &suite_digest,
        );

        let tmp = TempDir::new()?;
        let checkout_dir = tmp.path().join("checkout");

        match nc.kind {
            NegativeControlKind::BaselineRed => {
                GitInspector::create_disposable_checkout(workspace, base_commit, &checkout_dir)?;
                if let Some(ref bpath) = gate.test_bundle_path {
                    let full = resolve_safe_path(workspace, bpath.as_str())?;
                    apply_overlay(&full, &checkout_dir)?;
                }
            }
            NegativeControlKind::Mutation => {
                GitInspector::create_disposable_checkout(
                    workspace,
                    candidate_commit,
                    &checkout_dir,
                )?;
                if let Some(ref bpath) = gate.test_bundle_path {
                    let full = resolve_safe_path(workspace, bpath.as_str())?;
                    apply_overlay(&full, &checkout_dir)?;
                }
                let mpath = nc.mutation_patch_path.as_ref().ok_or_else(|| {
                    KovError::contract_invalid(
                        "MISSING_MUTATION_PATCH",
                        "mutation negative control requires mutation_patch_path",
                    )
                })?;
                let full_mut = resolve_safe_path(workspace, mpath.as_str())?;
                let raw_mut = fs::read(&full_mut)?;
                let actual_mut = Digest::from_sha256_bytes(&raw_mut);
                if let Some(ref exp_mut) = nc.mutation_patch_digest
                    && &actual_mut != exp_mut
                {
                    return Err(KovError::gate_failed(
                        "MUTATION_DIGEST_MISMATCH",
                        format!("mutation patch digest {actual_mut} != {exp_mut}"),
                    ));
                }
                apply_mutation(&checkout_dir, &raw_mut)?;
            }
        }

        let run_out = GateRunner::run(&checkout_dir, gate)?;
        if run_out.timed_out {
            return Ok(NegativeControlReceipt {
                binding_digest: binding,
                gate_id: gate.id.to_string(),
                kind: nc.kind,
                base_commit: base_commit.clone(),
                suite_digest,
                environment_digest: run_out.environment_digest,
                expected_test: nc.expected_test.clone(),
                assertion_id: nc.assertion_id.clone(),
                passed: false,
                summary: "negative control timed out; timeout is never valid red-run".to_string(),
            });
        }

        let classified = classify_gate_output(gate, &run_out);

        // Compile/setup errors, skipped tests, or missing tests are INVALID negative controls (T13).
        if matches!(
            classified.category.as_str(),
            "COMPILE_OR_SETUP_ERROR"
                | "REQUIRED_TEST_SKIPPED"
                | "MISSING_REQUIRED_TEST"
                | "ZERO_OR_INSUFFICIENT_TESTS"
                | "MALFORMED_REPORT"
        ) {
            return Ok(NegativeControlReceipt {
                binding_digest: binding,
                gate_id: gate.id.to_string(),
                kind: nc.kind,
                base_commit: base_commit.clone(),
                suite_digest,
                environment_digest: run_out.environment_digest,
                expected_test: nc.expected_test.clone(),
                assertion_id: nc.assertion_id.clone(),
                passed: false,
                summary: format!(
                    "invalid negative control ({}): {}",
                    classified.category, classified.summary
                ),
            });
        }

        // The named expected_test MUST have executed and failed!
        let target_failed = classified.observed_tests.iter().any(|tc| {
            let short = tc.name.rsplit("::").next().unwrap_or(&tc.name);
            (tc.name == nc.expected_test || short == nc.expected_test)
                && !tc.passed
                && !tc.skipped
                && (tc.output.contains(&nc.assertion_id)
                    || nc.expected_failure == "ASSERTION_FAILED")
        });

        let passed = classified.result == CheckResult::Fail && target_failed;
        let summary = if passed {
            format!(
                "valid {:?} negative control: test '{}' failed assertion '{}'",
                nc.kind, nc.expected_test, nc.assertion_id
            )
        } else {
            format!(
                "negative control did not catch expected failure in '{}' (result={:?}, category={})",
                nc.expected_test, classified.result, classified.category
            )
        };

        Ok(NegativeControlReceipt {
            binding_digest: binding,
            gate_id: gate.id.to_string(),
            kind: nc.kind,
            base_commit: base_commit.clone(),
            suite_digest,
            environment_digest: run_out.environment_digest,
            expected_test: nc.expected_test.clone(),
            assertion_id: nc.assertion_id.clone(),
            passed,
            summary,
        })
    }
}

/// Applies an approved test bundle overlay to a disposable checkout directory.
pub fn apply_overlay(bundle_path: &Path, checkout_dir: &Path) -> KovResult<()> {
    if bundle_path.is_file() {
        return Err(KovError::contract_invalid(
            "INVALID_BUNDLE_LAYOUT",
            "test_bundle_path must be a directory containing repo-relative test files",
        ));
    }
    let mut files = BTreeMap::new();
    collect_dir_files(bundle_path, bundle_path, &mut files)?;
    for (rel, bytes) in files {
        let dest = checkout_dir.join(&rel);
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(&dest, bytes)?;
    }
    Ok(())
}

fn collect_dir_files(
    root: &Path,
    dir: &Path,
    out: &mut BTreeMap<String, Vec<u8>>,
) -> KovResult<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        let meta = fs::symlink_metadata(&path)?;
        if meta.file_type().is_symlink() {
            return Err(KovError::policy_denied(
                "BUNDLE_SYMLINK_FORBIDDEN",
                format!("symlink forbidden in test bundle: {}", path.display()),
            ));
        }
        if meta.is_dir() {
            collect_dir_files(root, &path, out)?;
        } else if meta.is_file() {
            let rel = path
                .strip_prefix(root)
                .map_err(|e| KovError::system("PATH_STRIP_ERROR", e.to_string()))?;
            let rel_str = rel.to_string_lossy().replace('\\', "/");
            out.insert(rel_str, fs::read(&path)?);
        }
    }
    Ok(())
}

fn apply_mutation(checkout_dir: &Path, raw_mut: &[u8]) -> KovResult<()> {
    // Support either JSON search/replace spec or unified git patch
    if let Ok(spec) = serde_json::from_slice::<MutationReplacementSpec>(raw_mut) {
        crate::types::validate_repo_relative_path(&spec.path)?;
        let target = checkout_dir.join(&spec.path);
        let original = fs::read_to_string(&target)?;
        if !original.contains(&spec.search) {
            return Err(KovError::gate_failed(
                "MUTATION_SEARCH_NOT_FOUND",
                format!("mutation target snippet not found in {}", spec.path),
            ));
        }
        let mutated = original.replacen(&spec.search, &spec.replace, 1);
        fs::write(&target, mutated)?;
        return Ok(());
    }

    let tmp_patch = checkout_dir.join(".kov-mutation.patch");
    fs::write(&tmp_patch, raw_mut)?;
    let out = Command::new("git")
        .current_dir(checkout_dir)
        .args(["apply", "--check"])
        .arg(&tmp_patch)
        .output()?;
    if !out.status.success() {
        let _ = fs::remove_file(&tmp_patch);
        return Err(KovError::gate_failed(
            "MUTATION_APPLY_FAILED",
            String::from_utf8_lossy(&out.stderr).to_string(),
        ));
    }
    let apply_out = Command::new("git")
        .current_dir(checkout_dir)
        .args(["apply"])
        .arg(&tmp_patch)
        .output()?;
    let _ = fs::remove_file(&tmp_patch);
    if !apply_out.status.success() {
        return Err(KovError::gate_failed(
            "MUTATION_APPLY_FAILED",
            String::from_utf8_lossy(&apply_out.stderr).to_string(),
        ));
    }
    Ok(())
}

pub fn resolve_safe_path(workspace: &Path, rel: &str) -> KovResult<PathBuf> {
    crate::types::validate_repo_relative_path(rel)?;
    let joined = workspace.join(rel);
    let can_ws = workspace.canonicalize()?;
    let can_target = joined.canonicalize().map_err(|_| {
        KovError::contract_invalid("PATH_NOT_FOUND", format!("path '{rel}' does not exist"))
    })?;
    if !can_target.starts_with(&can_ws) {
        return Err(KovError::policy_denied(
            "PATH_ESCAPE_DENIED",
            format!("path '{rel}' escapes workspace"),
        ));
    }
    Ok(can_target)
}
