use crate::error::{KovError, KovResult};
use crate::types::{GitOid, RepoId, validate_repo_relative_path};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DiffChangeKind {
    Added,
    Modified,
    Deleted,
    Renamed,
    Copied,
    TypeChanged,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiffEntry {
    pub kind: DiffChangeKind,
    pub old_path: Option<String>,
    pub new_path: String,
    pub old_mode: String,
    pub new_mode: String,
    pub is_symlink: bool,
    pub is_submodule: bool,
    pub is_binary: bool,
    pub added_lines: Option<u64>,
    pub deleted_lines: Option<u64>,
}

pub struct GitInspector;

impl GitInspector {
    fn git_cmd(workspace: &Path) -> Command {
        let mut cmd = Command::new("git");
        cmd.current_dir(workspace);
        cmd.env("GIT_CONFIG_NOSYSTEM", "1");
        cmd.env("GIT_TERMINAL_PROMPT", "0");
        cmd.args([
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "core.fsmonitor=false",
            "-c",
            "diff.external=",
            "-c",
            "core.autocrlf=false",
        ]);
        cmd
    }

    pub fn repo_root(workspace: &Path) -> KovResult<PathBuf> {
        let out = Self::git_cmd(workspace)
            .args(["rev-parse", "--show-toplevel"])
            .output()
            .map_err(|e| KovError::capability_unavailable("GIT_UNAVAILABLE", e.to_string()))?;
        if !out.status.success() {
            return Err(KovError::contract_invalid(
                "NOT_A_GIT_REPOSITORY",
                String::from_utf8_lossy(&out.stderr).trim().to_string(),
            ));
        }
        let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
        Ok(PathBuf::from(s))
    }

    pub fn resolve_oid(workspace: &Path, rev: &str) -> KovResult<GitOid> {
        let out = Self::git_cmd(workspace)
            .args(["rev-parse", "--verify", "--end-of-options", &format!("{rev}^{{commit}}")])
            .output()?;
        if !out.status.success() {
            return Err(KovError::contract_invalid(
                "GIT_OID_RESOLUTION_FAILED",
                format!("failed to resolve git revision '{rev}'"),
            ));
        }
        GitOid::new(String::from_utf8_lossy(&out.stdout).trim())
    }

    pub fn tree_oid(workspace: &Path, commit: &GitOid) -> KovResult<GitOid> {
        let out = Self::git_cmd(workspace)
            .args(["rev-parse", "--verify", &format!("{}^{{tree}}", commit.as_str())])
            .output()?;
        if !out.status.success() {
            return Err(KovError::contract_invalid(
                "GIT_TREE_RESOLUTION_FAILED",
                format!("failed to resolve tree for commit {commit}"),
            ));
        }
        GitOid::new(String::from_utf8_lossy(&out.stdout).trim())
    }

    pub fn current_branch(workspace: &Path) -> KovResult<String> {
        let out = Self::git_cmd(workspace)
            .args(["rev-parse", "--abbrev-ref", "HEAD"])
            .output()?;
        if !out.status.success() {
            return Ok("main".to_string());
        }
        let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
        if s == "HEAD" || s.is_empty() {
            Ok("main".to_string())
        } else {
            Ok(s)
        }
    }

    pub fn infer_repo_id(workspace: &Path) -> KovResult<RepoId> {
        let out = Self::git_cmd(workspace)
            .args(["remote", "get-url", "origin"])
            .output()?;
        if out.status.success() {
            let url = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if let Some(id) = parse_repo_id_from_remote(&url)
                && let Ok(repo_id) = RepoId::new(id)
            {
                return Ok(repo_id);
            }
        }
        let name = workspace
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("local-repo");
        RepoId::new(format!("local/{name}"))
    }

    pub fn is_ancestor(workspace: &Path, ancestor: &GitOid, descendant: &GitOid) -> KovResult<bool> {
        let status = Self::git_cmd(workspace)
            .args(["merge-base", "--is-ancestor", ancestor.as_str(), descendant.as_str()])
            .status()?;
        Ok(status.success())
    }

    /// Verifies clean product worktree, ignoring only `.kov/` internal state (§10.1 / T25).
    pub fn ensure_clean_worktree(workspace: &Path) -> KovResult<()> {
        let out = Self::git_cmd(workspace)
            .args(["status", "--porcelain=v1", "-z", "--untracked-files=all"])
            .output()?;
        if !out.status.success() {
            return Err(KovError::system(
                "GIT_STATUS_FAILED",
                String::from_utf8_lossy(&out.stderr).to_string(),
            ));
        }
        let mut dirty = Vec::new();
        for entry in out.stdout.split(|&b| b == 0) {
            if entry.is_empty() || entry.len() < 4 {
                continue;
            }
            let path_bytes = &entry[3..];
            let path = String::from_utf8_lossy(path_bytes);
            if path == ".kov" || path.starts_with(".kov/") {
                continue;
            }
            dirty.push(path.to_string());
        }
        if !dirty.is_empty() {
            return Err(KovError::gate_failed(
                "DIRTY_WORKTREE",
                format!("worktree has uncommitted changes: {}", dirty.join(", ")),
            ));
        }
        Ok(())
    }

    /// Computes structured diff entries between two commits using `--raw -z` and `--numstat -z` (§10.2).
    pub fn diff_commits(
        workspace: &Path,
        base: &GitOid,
        head: &GitOid,
        detect_renames: bool,
    ) -> KovResult<Vec<DiffEntry>> {
        let rename_flag = if detect_renames { "-M" } else { "--no-renames" };

        let raw_out = Self::git_cmd(workspace)
            .args([
                "diff",
                "--raw",
                "-z",
                rename_flag,
                "--no-ext-diff",
                "--no-textconv",
                base.as_str(),
                head.as_str(),
            ])
            .output()?;
        if !raw_out.status.success() {
            return Err(KovError::system(
                "GIT_DIFF_FAILED",
                String::from_utf8_lossy(&raw_out.stderr).to_string(),
            ));
        }

        let num_out = Self::git_cmd(workspace)
            .args([
                "diff",
                "--numstat",
                "-z",
                rename_flag,
                "--no-ext-diff",
                "--no-textconv",
                base.as_str(),
                head.as_str(),
            ])
            .output()?;
        if !num_out.status.success() {
            return Err(KovError::system(
                "GIT_NUMSTAT_FAILED",
                String::from_utf8_lossy(&num_out.stderr).to_string(),
            ));
        }

        parse_raw_and_numstat(&raw_out.stdout, &num_out.stdout)
    }

    pub fn file_at_commit(
        workspace: &Path,
        commit: &GitOid,
        rel_path: &str,
    ) -> KovResult<Option<String>> {
        validate_repo_relative_path(rel_path)?;
        let spec = format!("{}:{rel_path}", commit.as_str());
        let out = Self::git_cmd(workspace).args(["show", &spec]).output()?;
        if !out.status.success() {
            return Ok(None);
        }
        Ok(Some(String::from_utf8_lossy(&out.stdout).into_owned()))
    }

    /// Creates a clean disposable checkout of an exact commit with no ignored/untracked files (§10.1).
    pub fn create_disposable_checkout(
        workspace: &Path,
        commit: &GitOid,
        dest: &Path,
    ) -> KovResult<()> {
        let clone_out = Command::new("git")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_TERMINAL_PROMPT", "0")
            .args([
                "-c",
                "core.hooksPath=/dev/null",
                "clone",
                "--quiet",
                "--no-checkout",
                "--no-hardlinks",
            ])
            .arg(workspace)
            .arg(dest)
            .output()?;
        if !clone_out.status.success() {
            return Err(KovError::system(
                "GIT_CLONE_FAILED",
                String::from_utf8_lossy(&clone_out.stderr).to_string(),
            ));
        }
        let co_out = Command::new("git")
            .current_dir(dest)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_TERMINAL_PROMPT", "0")
            .args(["-c", "core.hooksPath=/dev/null", "checkout", "--quiet", commit.as_str()])
            .output()?;
        if !co_out.status.success() {
            return Err(KovError::system(
                "GIT_CHECKOUT_FAILED",
                String::from_utf8_lossy(&co_out.stderr).to_string(),
            ));
        }
        Ok(())
    }

    pub fn create_worktree(
        workspace: &Path,
        worktree_dir: &Path,
        branch: &str,
        base_commit: &GitOid,
    ) -> KovResult<()> {
        if worktree_dir.exists() {
            return Err(KovError::revision_conflict(
                "WORKTREE_EXISTS",
                format!("worktree path already exists: {}", worktree_dir.display()),
            ));
        }
        let out = Self::git_cmd(workspace)
            .args(["worktree", "add", "-b", branch])
            .arg(worktree_dir)
            .arg(base_commit.as_str())
            .output()?;
        if !out.status.success() {
            return Err(KovError::system(
                "GIT_WORKTREE_FAILED",
                String::from_utf8_lossy(&out.stderr).to_string(),
            ));
        }
        Ok(())
    }
}

fn parse_repo_id_from_remote(url: &str) -> Option<String> {
    let trimmed = url.trim().trim_end_matches(".git");
    if let Some(idx) = trimmed.find(':')
        && !trimmed.contains("://")
    {
        return Some(trimmed[idx + 1..].trim_start_matches('/').to_string());
    }
    if let Some(pos) = trimmed.find("://") {
        let rest = &trimmed[pos + 3..];
        if let Some(slash) = rest.find('/') {
            return Some(rest[slash + 1..].trim_start_matches('/').to_string());
        }
    }
    None
}

fn parse_raw_and_numstat(raw: &[u8], numstat: &[u8]) -> KovResult<Vec<DiffEntry>> {
    // Parse numstat -z first into map keyed by new path (or old->new key)
    let mut num_map: HashMap<String, (Option<u64>, Option<u64>, bool)> = HashMap::new();
    let num_tokens: Vec<&[u8]> = numstat.split(|&b| b == 0).collect();
    let mut i = 0;
    while i < num_tokens.len() {
        let tok = num_tokens[i];
        if tok.is_empty() {
            i += 1;
            continue;
        }
        let line = std::str::from_utf8(tok).map_err(|_| {
            KovError::gate_failed("UNSUPPORTED_PATH_ENCODING", "non-UTF-8 git numstat output")
        })?;
        let parts: Vec<&str> = line.splitn(3, '\t').collect();
        if parts.len() != 3 {
            i += 1;
            continue;
        }
        let is_binary = parts[0] == "-" && parts[1] == "-";
        let added = if is_binary {
            None
        } else {
            parts[0].parse::<u64>().ok()
        };
        let deleted = if is_binary {
            None
        } else {
            parts[1].parse::<u64>().ok()
        };
        let path_part = parts[2];
        let key = if path_part.is_empty() && i + 2 < num_tokens.len() {
            // Rename/copy in numstat -z emits `added\tdeleted\t\0old\0new\0`
            let new_p = std::str::from_utf8(num_tokens[i + 2]).map_err(|_| {
                KovError::gate_failed("UNSUPPORTED_PATH_ENCODING", "non-UTF-8 rename path")
            })?;
            i += 3;
            new_p.to_string()
        } else {
            i += 1;
            path_part.to_string()
        };
        num_map.insert(key, (added, deleted, is_binary));
    }

    // Parse raw -z
    let mut entries = Vec::new();
    let raw_tokens: Vec<&[u8]> = raw.split(|&b| b == 0).collect();
    let mut j = 0;
    while j < raw_tokens.len() {
        let tok = raw_tokens[j];
        if tok.is_empty() {
            j += 1;
            continue;
        }
        let meta = std::str::from_utf8(tok).map_err(|_| {
            KovError::gate_failed("UNSUPPORTED_PATH_ENCODING", "non-UTF-8 git raw metadata")
        })?;
        if !meta.starts_with(':') {
            j += 1;
            continue;
        }
        // Format: :old_mode new_mode old_oid new_oid status[score]
        let fields: Vec<&str> = meta[1..].split_whitespace().collect();
        if fields.len() < 5 {
            j += 1;
            continue;
        }
        let old_mode = fields[0].to_string();
        let new_mode = fields[1].to_string();
        let status_code = fields[4];
        let status_ch = status_code.chars().next().unwrap_or('M');

        let (kind, old_path, new_path) = match status_ch {
            'R' | 'C' => {
                if j + 2 >= raw_tokens.len() {
                    return Err(KovError::system(
                        "GIT_RAW_PARSE_ERROR",
                        "truncated rename/copy record in git diff --raw -z",
                    ));
                }
                let op = std::str::from_utf8(raw_tokens[j + 1]).map_err(|_| {
                    KovError::gate_failed("UNSUPPORTED_PATH_ENCODING", "non-UTF-8 old path")
                })?;
                let np = std::str::from_utf8(raw_tokens[j + 2]).map_err(|_| {
                    KovError::gate_failed("UNSUPPORTED_PATH_ENCODING", "non-UTF-8 new path")
                })?;
                j += 3;
                let k = if status_ch == 'R' {
                    DiffChangeKind::Renamed
                } else {
                    DiffChangeKind::Copied
                };
                (k, Some(op.to_string()), np.to_string())
            }
            _ => {
                if j + 1 >= raw_tokens.len() {
                    return Err(KovError::system(
                        "GIT_RAW_PARSE_ERROR",
                        "truncated path record in git diff --raw -z",
                    ));
                }
                let p = std::str::from_utf8(raw_tokens[j + 1]).map_err(|_| {
                    KovError::gate_failed("UNSUPPORTED_PATH_ENCODING", "non-UTF-8 path")
                })?;
                j += 2;
                let k = match status_ch {
                    'A' => DiffChangeKind::Added,
                    'D' => DiffChangeKind::Deleted,
                    'T' => DiffChangeKind::TypeChanged,
                    _ => DiffChangeKind::Modified,
                };
                (k, None, p.to_string())
            }
        };

        validate_repo_relative_path(&new_path)?;
        if let Some(ref op) = old_path {
            validate_repo_relative_path(op)?;
        }

        let is_symlink = old_mode == "120000" || new_mode == "120000";
        let is_submodule = old_mode == "160000" || new_mode == "160000";
        let (added_lines, deleted_lines, is_binary) = num_map
            .get(&new_path)
            .cloned()
            .unwrap_or((Some(0), Some(0), false));

        entries.push(DiffEntry {
            kind,
            old_path,
            new_path,
            old_mode,
            new_mode,
            is_symlink,
            is_submodule,
            is_binary,
            added_lines,
            deleted_lines,
        });
    }
    Ok(entries)
}
