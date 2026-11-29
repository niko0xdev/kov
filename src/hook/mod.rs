use crate::gate::scope::ScopeGuard;
use crate::state::machine::TaskState;
use crate::store::sqlite::HookCache;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::Read;
use std::path::{Component, Path, PathBuf};

const MAX_HOOK_STDIN_BYTES: u64 = 64 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum HookEventKind {
    PreEdit,
    OnStop,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum HookDecision {
    Allow,
    Deny,
    Continue,
    Error,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct HookRequest {
    pub hook_schema_version: String,
    pub host: String,
    #[serde(default)]
    pub host_version: Option<String>,
    pub workspace: String,
    #[serde(default)]
    pub task_id: Option<String>,
    pub event_kind: HookEventKind,
    #[serde(default)]
    pub tool_kind: Option<String>,
    #[serde(default)]
    pub paths: Vec<String>,
    #[serde(default)]
    pub stop_hook_active: bool,
    #[serde(default)]
    pub cancellation_reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct HookResponse {
    pub hook_schema_version: String,
    pub decision: HookDecision,
    pub reason: String,
    #[serde(default)]
    pub summary: Option<String>,
    #[serde(default)]
    pub task_id: Option<String>,
    #[serde(default)]
    pub state: Option<TaskState>,
}

pub fn read_bounded_stdin() -> Result<String, String> {
    let stdin = std::io::stdin();
    let mut handle = stdin.lock().take(MAX_HOOK_STDIN_BYTES + 1);
    let mut buf = Vec::new();
    handle.read_to_end(&mut buf).map_err(|e| e.to_string())?;
    if buf.len() as u64 > MAX_HOOK_STDIN_BYTES {
        return Err("hook stdin payload exceeds 64 KiB limit".to_string());
    }
    String::from_utf8(buf).map_err(|e| format!("non-UTF-8 hook stdin: {e}"))
}

/// Fast-path hook evaluator (§18.2 / NFR-03 / T37):
/// Reads `.kov/hook-cache.json` directly with zero Git subprocesses and zero YAML parsing.
pub fn evaluate_hook(workspace: &Path, expected_kind: HookEventKind, raw_stdin: &str) -> HookResponse {
    let trimmed = raw_stdin.trim();
    if trimmed.is_empty() {
        return HookResponse {
            hook_schema_version: "1.0".to_string(),
            decision: HookDecision::Error,
            reason: "EMPTY_HOOK_REQUEST".to_string(),
            summary: Some("hook stdin payload is empty".to_string()),
            task_id: None,
            state: None,
        };
    }

    let req: HookRequest = match serde_json::from_str(trimmed) {
        Ok(r) => r,
        Err(e) => {
            return HookResponse {
                hook_schema_version: "1.0".to_string(),
                decision: HookDecision::Error,
                reason: "MALFORMED_HOOK_REQUEST".to_string(),
                summary: Some(e.to_string()),
                task_id: None,
                state: None,
            };
        }
    };

    if req.hook_schema_version != "1.0" || req.event_kind != expected_kind {
        return HookResponse {
            hook_schema_version: "1.0".to_string(),
            decision: HookDecision::Error,
            reason: "HOOK_SCHEMA_OR_KIND_MISMATCH".to_string(),
            summary: Some("unsupported hook_schema_version or mismatched event_kind".to_string()),
            task_id: req.task_id,
            state: None,
        };
    }

    let ws_root = if !req.workspace.is_empty() {
        PathBuf::from(&req.workspace)
    } else {
        workspace.to_path_buf()
    };

    let kov_dir = ws_root.join(".kov");
    let db_path = kov_dir.join("state.db");
    if !db_path.exists() {
        return HookResponse {
            hook_schema_version: "1.0".to_string(),
            decision: HookDecision::Allow,
            reason: "NO_ACTIVE_TASK".to_string(),
            summary: None,
            task_id: None,
            state: None,
        };
    }

    let cache_path = kov_dir.join("hook-cache.json");
    let cache: HookCache = match fs::read_to_string(&cache_path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
    {
        Some(c) => c,
        None => {
            // Active task exists, but cache is missing/corrupt: fail safe for pre-edit, allow stop.
            let dec = if expected_kind == HookEventKind::PreEdit {
                HookDecision::Error
            } else {
                HookDecision::Allow
            };
            return HookResponse {
                hook_schema_version: "1.0".to_string(),
                decision: dec,
                reason: "HOOK_CACHE_MISSING_OR_INVALID".to_string(),
                summary: Some("run `kov status` to refresh hook cache".to_string()),
                task_id: req.task_id,
                state: None,
            };
        }
    };

    if let Some(ref req_tid) = req.task_id
        && req_tid != cache.task_id.as_str()
    {
        return HookResponse {
            hook_schema_version: "1.0".to_string(),
            decision: HookDecision::Allow,
            reason: "TASK_ID_DIFFERENT".to_string(),
            summary: None,
            task_id: Some(cache.task_id.to_string()),
            state: Some(cache.state),
        };
    }

    match expected_kind {
        HookEventKind::PreEdit => eval_pre_edit(&ws_root, &cache, &req.paths),
        HookEventKind::OnStop => eval_on_stop(&cache, &req),
    }
}

fn eval_pre_edit(ws_root: &Path, cache: &HookCache, paths: &[String]) -> HookResponse {
    if cache.state.is_pre_signing() {
        return HookResponse {
            hook_schema_version: "1.0".to_string(),
            decision: HookDecision::Deny,
            reason: "PRE_APPROVAL_EDIT_DENIED".to_string(),
            summary: Some(format!(
                "task {} is in {} phase; cannot edit product files before approval",
                cache.task_id,
                cache.state.as_str()
            )),
            task_id: Some(cache.task_id.to_string()),
            state: Some(cache.state),
        };
    }

    if !matches!(
        cache.state,
        TaskState::Signed | TaskState::Building | TaskState::GateFailed
    ) {
        return HookResponse {
            hook_schema_version: "1.0".to_string(),
            decision: HookDecision::Deny,
            reason: "EDIT_DISALLOWED_IN_STATE".to_string(),
            summary: Some(format!(
                "edits are not permitted while task {} is in state {}",
                cache.task_id,
                cache.state.as_str()
            )),
            task_id: Some(cache.task_id.to_string()),
            state: Some(cache.state),
        };
    }

    for raw in paths {
        let Some(rel) = normalize_to_workspace_rel(ws_root, raw) else {
            return HookResponse {
                hook_schema_version: "1.0".to_string(),
                decision: HookDecision::Deny,
                reason: "PATH_OUTSIDE_WORKSPACE".to_string(),
                summary: Some(format!("path '{raw}' escapes workspace")),
                task_id: Some(cache.task_id.to_string()),
                state: Some(cache.state),
            };
        };
        match ScopeGuard::check_single_path(
            &rel,
            &cache.allowed_paths,
            &cache.forbidden_paths,
            &cache.policy_protected_paths,
            cache.read_only_task,
        ) {
            Ok(None) => {}
            Ok(Some(violation)) => {
                return HookResponse {
                    hook_schema_version: "1.0".to_string(),
                    decision: HookDecision::Deny,
                    reason: "SCOPE_VIOLATION".to_string(),
                    summary: Some(violation),
                    task_id: Some(cache.task_id.to_string()),
                    state: Some(cache.state),
                };
            }
            Err(e) => {
                return HookResponse {
                    hook_schema_version: "1.0".to_string(),
                    decision: HookDecision::Error,
                    reason: e.reason_code().to_string(),
                    summary: Some(e.message().to_string()),
                    task_id: Some(cache.task_id.to_string()),
                    state: Some(cache.state),
                };
            }
        }
    }

    HookResponse {
        hook_schema_version: "1.0".to_string(),
        decision: HookDecision::Allow,
        reason: "WITHIN_APPROVED_SCOPE".to_string(),
        summary: None,
        task_id: Some(cache.task_id.to_string()),
        state: Some(cache.state),
    }
}

fn eval_on_stop(cache: &HookCache, req: &HookRequest) -> HookResponse {
    // Never force continuation on human stop, recursion, wait, or terminal/blocked states (T32).
    if req.stop_hook_active
        || req
            .cancellation_reason
            .as_deref()
            .is_some_and(|r| !r.is_empty())
    {
        return HookResponse {
            hook_schema_version: "1.0".to_string(),
            decision: HookDecision::Allow,
            reason: "EXPLICIT_STOP_OR_BOUNDED_CONTINUATION".to_string(),
            summary: None,
            task_id: Some(cache.task_id.to_string()),
            state: Some(cache.state),
        };
    }

    let actionable = matches!(
        cache.state,
        TaskState::Signed
            | TaskState::Building
            | TaskState::GateFailed
            | TaskState::GatePassed
            | TaskState::Judged
    ) && cache.iterations_used < cache.max_iterations;

    if actionable {
        let next_hint = match cache.state {
            TaskState::Signed | TaskState::Building => "implement scoped changes, checkpoint, and run `kov gate`",
            TaskState::GateFailed => "repair remaining failed obligations and re-run `kov gate`",
            TaskState::GatePassed => {
                if cache.judge_required && !cache.is_judge_current {
                    "delegate independent judge and submit `kov judge record`"
                } else {
                    "run `kov finish` to complete delivery"
                }
            }
            TaskState::Judged => "run `kov finish` to complete delivery",
            _ => "check `kov next`",
        };
        return HookResponse {
            hook_schema_version: "1.0".to_string(),
            decision: HookDecision::Continue,
            reason: "ACTIVE_WORK_REMAINS".to_string(),
            summary: Some(format!(
                "Kov task {} is in {} ({}/{}); {}",
                cache.task_id,
                cache.state.as_str(),
                cache.iterations_used,
                cache.max_iterations,
                next_hint
            )),
            task_id: Some(cache.task_id.to_string()),
            state: Some(cache.state),
        };
    }

    HookResponse {
        hook_schema_version: "1.0".to_string(),
        decision: HookDecision::Allow,
        reason: "STOP_ALLOWED".to_string(),
        summary: cache.last_blocker_reason.clone(),
        task_id: Some(cache.task_id.to_string()),
        state: Some(cache.state),
    }
}

fn normalize_to_workspace_rel(ws_root: &Path, raw: &str) -> Option<String> {
    if raw.is_empty() || raw.contains('\0') {
        return None;
    }
    let p = Path::new(raw);
    let rel_path = if p.is_absolute() {
        p.strip_prefix(ws_root).ok()?
    } else {
        p
    };
    let mut parts = Vec::new();
    for comp in rel_path.components() {
        match comp {
            Component::Normal(s) => parts.push(s.to_string_lossy().into_owned()),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    if parts.is_empty() {
        None
    } else {
        Some(parts.join("/"))
    }
}
