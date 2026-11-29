use crate::contract::schema::{RepositoryPolicy, ScopeSpec};
use crate::error::{KovError, KovResult};
use crate::scm::git::{DiffChangeKind, DiffEntry};
use globset::{Glob, GlobSet, GlobSetBuilder};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ScopeViolation {
    pub path: String,
    pub code: String,
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ScopeCheckReport {
    pub passed: bool,
    pub files_changed: u64,
    pub diff_lines: u64,
    pub inconclusive: bool,
    pub violations: Vec<ScopeViolation>,
}

pub struct ScopeGuard;

impl ScopeGuard {
    /// Evaluates Git diff entries against task scope and protected repository policy (§10.2 / T09–T10).
    pub fn evaluate(
        entries: &[DiffEntry],
        scope: &ScopeSpec,
        policy: &RepositoryPolicy,
    ) -> KovResult<ScopeCheckReport> {
        let policy_forbidden = build_glob_set(&policy.protected_paths)?;
        let task_forbidden = build_glob_set(&scope.forbidden_paths)?;
        let task_allowed = build_glob_set(&scope.allowed_paths)?;

        let mut violations = Vec::new();
        let mut unique_paths = HashSet::new();
        let mut total_diff_lines: u64 = 0;
        let mut inconclusive = false;

        if scope.read_only_task && !entries.is_empty() {
            violations.push(ScopeViolation {
                path: "*".to_string(),
                code: "READ_ONLY_TASK_VIOLATION".to_string(),
                detail: "read-only task must not modify any tracked files".to_string(),
            });
        }

        for entry in entries {
            let mut paths_to_check = vec![entry.new_path.as_str()];
            if let Some(ref op) = entry.old_path {
                paths_to_check.push(op.as_str());
            }

            for p in paths_to_check {
                unique_paths.insert(p.to_string());

                if policy_forbidden.is_match(p) {
                    violations.push(ScopeViolation {
                        path: p.to_string(),
                        code: "PROTECTED_PATH_VIOLATION".to_string(),
                        detail: format!("path '{p}' is protected by repository policy"),
                    });
                    continue;
                }
                if task_forbidden.is_match(p) {
                    violations.push(ScopeViolation {
                        path: p.to_string(),
                        code: "FORBIDDEN_PATH_VIOLATION".to_string(),
                        detail: format!("path '{p}' matches scope.forbidden_paths"),
                    });
                    continue;
                }
                if !task_allowed.is_match(p) {
                    violations.push(ScopeViolation {
                        path: p.to_string(),
                        code: "OUT_OF_SCOPE_PATH".to_string(),
                        detail: format!("path '{p}' is outside scope.allowed_paths"),
                    });
                }
            }

            if matches!(entry.kind, DiffChangeKind::Renamed | DiffChangeKind::Copied)
                && !scope.allow_renames
            {
                violations.push(ScopeViolation {
                    path: entry.new_path.clone(),
                    code: "RENAME_FORBIDDEN".to_string(),
                    detail: "renames/copies are forbidden by contract scope".to_string(),
                });
            }

            if entry.is_symlink && !scope.allow_symlinks {
                violations.push(ScopeViolation {
                    path: entry.new_path.clone(),
                    code: "SYMLINK_FORBIDDEN".to_string(),
                    detail: "symlink changes are forbidden by contract scope".to_string(),
                });
            }

            if entry.is_submodule && !scope.allow_submodules {
                violations.push(ScopeViolation {
                    path: entry.new_path.clone(),
                    code: "SUBMODULE_FORBIDDEN".to_string(),
                    detail: "submodule/gitlink changes are forbidden by contract scope".to_string(),
                });
            }

            if entry.is_binary && !scope.allow_binary_changes {
                violations.push(ScopeViolation {
                    path: entry.new_path.clone(),
                    code: "BINARY_CHANGE_FORBIDDEN".to_string(),
                    detail: "binary changes are forbidden by contract scope".to_string(),
                });
            } else if !entry.is_binary {
                match (entry.added_lines, entry.deleted_lines) {
                    (Some(a), Some(d)) => {
                        total_diff_lines = total_diff_lines.saturating_add(a).saturating_add(d);
                    }
                    _ => {
                        inconclusive = true;
                        violations.push(ScopeViolation {
                            path: entry.new_path.clone(),
                            code: "DIFF_LINE_COUNT_INCONCLUSIVE".to_string(),
                            detail: "unable to determine textual line counts".to_string(),
                        });
                    }
                }
            }
        }

        let files_changed = unique_paths.len() as u64;
        if files_changed > scope.max_files_changed {
            violations.push(ScopeViolation {
                path: "*".to_string(),
                code: "MAX_FILES_EXCEEDED".to_string(),
                detail: format!(
                    "files_changed {files_changed} exceeds max_files_changed {}",
                    scope.max_files_changed
                ),
            });
        }
        if total_diff_lines > scope.max_diff_lines {
            violations.push(ScopeViolation {
                path: "*".to_string(),
                code: "MAX_DIFF_LINES_EXCEEDED".to_string(),
                detail: format!(
                    "diff_lines {total_diff_lines} exceeds max_diff_lines {}",
                    scope.max_diff_lines
                ),
            });
        }

        Ok(ScopeCheckReport {
            passed: violations.is_empty() && !inconclusive,
            files_changed,
            diff_lines: total_diff_lines,
            inconclusive,
            violations,
        })
    }

    /// Fast path path-only evaluation used by `kov hook pre-edit` (no Git subprocess).
    pub fn check_single_path(
        rel_path: &str,
        allowed_paths: &[String],
        forbidden_paths: &[String],
        policy_protected_paths: &[String],
        read_only_task: bool,
    ) -> KovResult<Option<String>> {
        if read_only_task {
            return Ok(Some("READ_ONLY_TASK".to_string()));
        }
        let policy_set = build_glob_set(policy_protected_paths)?;
        if policy_set.is_match(rel_path) {
            return Ok(Some(format!("PROTECTED_PATH: {rel_path}")));
        }
        let forbidden_set = build_glob_set(forbidden_paths)?;
        if forbidden_set.is_match(rel_path) {
            return Ok(Some(format!("FORBIDDEN_PATH: {rel_path}")));
        }
        let allowed_set = build_glob_set(allowed_paths)?;
        if !allowed_set.is_match(rel_path) {
            return Ok(Some(format!("OUT_OF_SCOPE_PATH: {rel_path}")));
        }
        Ok(None)
    }
}

fn build_glob_set(patterns: &[String]) -> KovResult<GlobSet> {
    let mut builder = GlobSetBuilder::new();
    for pat in patterns {
        let glob = Glob::new(pat).map_err(|e| {
            KovError::contract_invalid("INVALID_SCOPE_GLOB", format!("invalid glob '{pat}': {e}"))
        })?;
        builder.add(glob);
    }
    builder
        .build()
        .map_err(|e| KovError::contract_invalid("INVALID_SCOPE_GLOB", e.to_string()))
}
