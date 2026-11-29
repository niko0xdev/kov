use crate::error::{KovError, KovResult};
use crate::store::artifacts::atomic_write_bytes;
use crate::types::Digest;
use clap::ValueEnum;
use include_dir::{Dir, include_dir};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::process::Command;

pub static EMBEDDED_ASSETS: Dir<'_> = include_dir!("$CARGO_MANIFEST_DIR/assets");

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum SetupHost {
    Claude,
    Codex,
    #[value(alias = "antigravity")]
    Agy,
    Pi,
}

impl SetupHost {
    pub fn skill_root(self, home_dir: &Path) -> PathBuf {
        home_dir.join(match self {
            Self::Claude => ".claude/skills",
            Self::Codex => ".agents/skills",
            Self::Agy => ".gemini/config/skills",
            Self::Pi => ".pi/agent/skills",
        })
    }
}

pub fn setup_skills(destination: &Path) -> KovResult<usize> {
    let mut files = BTreeMap::new();
    for skill in ["kov", "kov-plan", "kov-run", "kov-status"] {
        collect_embedded_subtree(
            &format!("skills/{skill}"),
            &destination.join(skill),
            &mut files,
        )?;
    }
    for skill in ["kov-plan", "kov-run"] {
        collect_embedded_subtree(
            "skills/shared",
            &destination.join(skill).join("shared"),
            &mut files,
        )?;
    }

    let mut pending = Vec::new();
    for (path, bytes) in &files {
        if !skill_file_matches(path, bytes)? {
            pending.push((path, bytes));
        }
    }

    let mut installed = 0;
    for (path, bytes) in pending {
        let parent = path
            .parent()
            .expect("embedded skill files have a parent directory");
        fs::create_dir_all(parent)?;
        let mut temp = tempfile::NamedTempFile::new_in(parent)?;
        temp.write_all(bytes)?;
        temp.as_file().sync_all()?;
        match temp.persist_noclobber(path) {
            Ok(_) => installed += 1,
            Err(err) if err.error.kind() == ErrorKind::AlreadyExists => {
                if !skill_file_matches(path, bytes)? {
                    return Err(err.error.into());
                }
            }
            Err(err) => return Err(err.error.into()),
        }
    }
    Ok(installed)
}

fn skill_file_matches(path: &Path, expected: &[u8]) -> KovResult<bool> {
    match fs::symlink_metadata(path) {
        Ok(meta)
            if meta.is_file() && meta.len() == expected.len() as u64 && fs::read(path)? == expected =>
        {
            Ok(true)
        }
        Ok(_) => Err(KovError::revision_conflict(
            "SKILL_FILE_CONFLICT",
            format!(
                "Kov found a different file at {}. Back it up and move it before running setup again.",
                path.display()
            ),
        )),
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(false),
        Err(err) => Err(err.into()),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum HostTarget {
    Claude,
    Codex,
    Pi,
}

impl HostTarget {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::Codex => "codex",
            Self::Pi => "pi",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum InstallScope {
    User,
    Project,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InstallManifest {
    pub schema_version: String,
    pub protocol_version: String,
    pub kov_version: String,
    pub host: HostTarget,
    pub scope: InstallScope,
    pub files: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct InstallReport {
    pub host: HostTarget,
    pub scope: InstallScope,
    pub destination: String,
    pub dry_run: bool,
    pub installed_files: Vec<String>,
    pub skipped_modified_files: Vec<String>,
    pub removed_files: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ToolCapability {
    pub name: String,
    pub available: bool,
    pub version: Option<String>,
    pub path: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct HostInstallationStatus {
    pub host: HostTarget,
    pub cli_available: bool,
    pub cli_version: Option<String>,
    pub user_installed: bool,
    pub project_installed: bool,
    pub hook_supported: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct DoctorReport {
    pub kov_version: String,
    pub protocol_version: String,
    pub os: String,
    pub arch: String,
    pub tools: Vec<ToolCapability>,
    pub hosts: Vec<HostInstallationStatus>,
    pub workspace_initialized: bool,
    pub hook_cache_present: bool,
    pub recommendations: Vec<String>,
}

pub fn install_host(
    host: HostTarget,
    scope: InstallScope,
    home_dir: &Path,
    workspace: &Path,
    dry_run: bool,
) -> KovResult<InstallReport> {
    let dest_root = resolve_install_root(host, scope, home_dir, workspace);
    let mut files_to_write: BTreeMap<PathBuf, Vec<u8>> = BTreeMap::new();

    // Shared canonical skills installed into `<dest_root>/skills/`
    let skills_root = dest_root.join("skills");
    collect_embedded_subtree("skills", &skills_root, &mut files_to_write)?;

    // Host-specific plugin files installed into `<dest_root>/`
    let plugin_prefix = format!("plugins/{}", host.as_str());
    collect_embedded_subtree(&plugin_prefix, &dest_root, &mut files_to_write)?;

    let mut installed_files = Vec::new();
    let mut manifest_files = BTreeMap::new();

    for (path, bytes) in &files_to_write {
        let digest = Digest::from_sha256_bytes(bytes).to_string();
        let rel = path
            .strip_prefix(&dest_root)
            .unwrap_or(path)
            .to_string_lossy()
            .replace('\\', "/");
        manifest_files.insert(rel, digest);
        installed_files.push(path.display().to_string());
        if !dry_run {
            atomic_write_bytes(path, bytes)?;
            #[cfg(unix)]
            if path.extension().and_then(|e| e.to_str()) == Some("sh") {
                use std::os::unix::fs::PermissionsExt;
                let mut perms = fs::metadata(path)?.permissions();
                perms.set_mode(0o755);
                fs::set_permissions(path, perms)?;
            }
        }
    }

    if !dry_run {
        let manifest = InstallManifest {
            schema_version: "1.0".to_string(),
            protocol_version: "1.0".to_string(),
            kov_version: env!("CARGO_PKG_VERSION").to_string(),
            host,
            scope,
            files: manifest_files,
        };
        let manifest_path = dest_root.join(".kov-install-manifest.json");
        atomic_write_bytes(&manifest_path, &serde_json::to_vec_pretty(&manifest)?)?;
        installed_files.push(manifest_path.display().to_string());

        // Non-destructively ensure Pi settings reference the local package if Pi is targeted
        if host == HostTarget::Pi {
            merge_pi_settings(scope, home_dir, workspace, &dest_root)?;
        }
    }

    Ok(InstallReport {
        host,
        scope,
        destination: dest_root.display().to_string(),
        dry_run,
        installed_files,
        skipped_modified_files: Vec::new(),
        removed_files: Vec::new(),
    })
}

pub fn uninstall_host(
    host: HostTarget,
    scope: InstallScope,
    home_dir: &Path,
    workspace: &Path,
) -> KovResult<InstallReport> {
    let dest_root = resolve_install_root(host, scope, home_dir, workspace);
    let manifest_path = dest_root.join(".kov-install-manifest.json");
    if !manifest_path.exists() {
        return Ok(InstallReport {
            host,
            scope,
            destination: dest_root.display().to_string(),
            dry_run: false,
            installed_files: Vec::new(),
            skipped_modified_files: Vec::new(),
            removed_files: Vec::new(),
        });
    }

    let raw = fs::read_to_string(&manifest_path)?;
    let manifest: InstallManifest = serde_json::from_str(&raw)?;

    let mut removed_files = Vec::new();
    let mut skipped_modified_files = Vec::new();

    for (rel, expected_digest) in &manifest.files {
        let path = dest_root.join(rel);
        if !path.exists() {
            continue;
        }
        let actual_digest = Digest::from_sha256_bytes(&fs::read(&path)?).to_string();
        if &actual_digest != expected_digest {
            // Preserve user-modified files rather than deleting them (§18.3 / T34).
            skipped_modified_files.push(path.display().to_string());
            continue;
        }
        fs::remove_file(&path)?;
        removed_files.push(path.display().to_string());
    }

    if skipped_modified_files.is_empty() {
        let _ = fs::remove_file(&manifest_path);
        remove_empty_dirs(&dest_root);
    }

    if host == HostTarget::Pi {
        unmerge_pi_settings(scope, home_dir, workspace, &dest_root)?;
    }

    Ok(InstallReport {
        host,
        scope,
        destination: dest_root.display().to_string(),
        dry_run: false,
        installed_files: Vec::new(),
        skipped_modified_files,
        removed_files,
    })
}

pub fn run_doctor(home_dir: &Path, workspace: &Path) -> DoctorReport {
    let tools = vec![
        probe_tool("git", &["--version"]),
        probe_tool("go", &["version"]),
        probe_tool("cargo", &["--version"]),
        probe_tool("gh", &["--version"]),
        probe_tool("node", &["--version"]),
        probe_tool("python3", &["--version"]),
    ];

    let claude = probe_tool("claude", &["--version"]);
    let codex = probe_tool("codex", &["--version"]);
    let pi = probe_tool("pi", &["--version"]);

    let hosts = vec![
        HostInstallationStatus {
            host: HostTarget::Claude,
            cli_available: claude.available,
            cli_version: claude.version,
            user_installed: resolve_install_root(HostTarget::Claude, InstallScope::User, home_dir, workspace)
                .join(".kov-install-manifest.json")
                .exists(),
            project_installed: resolve_install_root(HostTarget::Claude, InstallScope::Project, home_dir, workspace)
                .join(".kov-install-manifest.json")
                .exists(),
            hook_supported: true,
        },
        HostInstallationStatus {
            host: HostTarget::Codex,
            cli_available: codex.available,
            cli_version: codex.version,
            user_installed: resolve_install_root(HostTarget::Codex, InstallScope::User, home_dir, workspace)
                .join(".kov-install-manifest.json")
                .exists(),
            project_installed: resolve_install_root(HostTarget::Codex, InstallScope::Project, home_dir, workspace)
                .join(".kov-install-manifest.json")
                .exists(),
            hook_supported: true,
        },
        HostInstallationStatus {
            host: HostTarget::Pi,
            cli_available: pi.available,
            cli_version: pi.version,
            user_installed: resolve_install_root(HostTarget::Pi, InstallScope::User, home_dir, workspace)
                .join(".kov-install-manifest.json")
                .exists(),
            project_installed: resolve_install_root(HostTarget::Pi, InstallScope::Project, home_dir, workspace)
                .join(".kov-install-manifest.json")
                .exists(),
            hook_supported: true,
        },
    ];

    let kov_dir = workspace.join(".kov");
    let workspace_initialized = kov_dir.join("state.db").exists();
    let hook_cache_present = kov_dir.join("hook-cache.json").exists();

    let mut recommendations = Vec::new();
    if !tools.iter().any(|t| t.name == "git" && t.available) {
        recommendations.push("Install git >= 2.30 for repository scope and candidate tracking".to_string());
    }
    if !workspace_initialized {
        recommendations.push("Run `kov init <TASK_ID>` inside a Git repository to start a task".to_string());
    }

    DoctorReport {
        kov_version: env!("CARGO_PKG_VERSION").to_string(),
        protocol_version: "1.0".to_string(),
        os: std::env::consts::OS.to_string(),
        arch: std::env::consts::ARCH.to_string(),
        tools,
        hosts,
        workspace_initialized,
        hook_cache_present,
        recommendations,
    }
}

pub fn resolve_install_root(
    host: HostTarget,
    scope: InstallScope,
    home_dir: &Path,
    workspace: &Path,
) -> PathBuf {
    match (host, scope) {
        (HostTarget::Claude, InstallScope::User) => home_dir.join(".claude").join("plugins").join("kov"),
        (HostTarget::Claude, InstallScope::Project) => workspace.join(".claude").join("plugins").join("kov"),
        (HostTarget::Codex, InstallScope::User) => home_dir.join(".codex").join("plugins").join("kov"),
        (HostTarget::Codex, InstallScope::Project) => workspace.join(".codex").join("plugins").join("kov"),
        (HostTarget::Pi, InstallScope::User) => home_dir.join(".pi").join("agent").join("packages").join("kov"),
        (HostTarget::Pi, InstallScope::Project) => workspace.join(".pi").join("packages").join("kov"),
    }
}

fn collect_embedded_subtree(
    asset_prefix: &str,
    dest_root: &Path,
    out: &mut BTreeMap<PathBuf, Vec<u8>>,
) -> KovResult<()> {
    let dir = EMBEDDED_ASSETS.get_dir(asset_prefix).ok_or_else(|| {
        KovError::system(
            "MISSING_EMBEDDED_ASSET",
            format!("embedded asset directory '{asset_prefix}' not found"),
        )
    })?;
    walk_embedded_dir(dir, Path::new(asset_prefix), dest_root, out);
    Ok(())
}

fn walk_embedded_dir(
    dir: &Dir<'_>,
    base: &Path,
    dest_root: &Path,
    out: &mut BTreeMap<PathBuf, Vec<u8>>,
) {
    for file in dir.files() {
        let rel = file.path().strip_prefix(base).unwrap_or(file.path());
        out.insert(dest_root.join(rel), file.contents().to_vec());
    }
    for sub in dir.dirs() {
        walk_embedded_dir(sub, base, dest_root, out);
    }
}

fn merge_pi_settings(
    scope: InstallScope,
    home_dir: &Path,
    workspace: &Path,
    pkg_path: &Path,
) -> KovResult<()> {
    let settings_path = match scope {
        InstallScope::User => home_dir.join(".pi").join("agent").join("settings.json"),
        InstallScope::Project => workspace.join(".pi").join("settings.json"),
    };
    let mut root: serde_json::Value = if settings_path.exists() {
        serde_json::from_str(&fs::read_to_string(&settings_path)?)
            .unwrap_or_else(|_| serde_json::json!({}))
    } else {
        serde_json::json!({})
    };
    let pkg_str = pkg_path.display().to_string();
    if let Some(obj) = root.as_object_mut() {
        let arr = obj
            .entry("packages")
            .or_insert_with(|| serde_json::Value::Array(Vec::new()));
        if let Some(list) = arr.as_array_mut()
            && !list.iter().any(|v| v.as_str() == Some(&pkg_str))
        {
            list.push(serde_json::Value::String(pkg_str));
        }
    }
    atomic_write_bytes(&settings_path, &serde_json::to_vec_pretty(&root)?)
}

fn unmerge_pi_settings(
    scope: InstallScope,
    home_dir: &Path,
    workspace: &Path,
    pkg_path: &Path,
) -> KovResult<()> {
    let settings_path = match scope {
        InstallScope::User => home_dir.join(".pi").join("agent").join("settings.json"),
        InstallScope::Project => workspace.join(".pi").join("settings.json"),
    };
    if !settings_path.exists() {
        return Ok(());
    }
    let Ok(mut root) = serde_json::from_str::<serde_json::Value>(&fs::read_to_string(&settings_path)?) else {
        return Ok(());
    };
    let pkg_str = pkg_path.display().to_string();
    if let Some(arr) = root.get_mut("packages").and_then(|v| v.as_array_mut()) {
        arr.retain(|v| v.as_str() != Some(&pkg_str));
    }
    atomic_write_bytes(&settings_path, &serde_json::to_vec_pretty(&root)?)
}

fn remove_empty_dirs(dir: &Path) {
    if !dir.is_dir() {
        return;
    }
    if let Ok(entries) = fs::read_dir(dir) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_dir() {
                remove_empty_dirs(&p);
            }
        }
    }
    let _ = fs::remove_dir(dir);
}

fn probe_tool(name: &str, args: &[&str]) -> ToolCapability {
    let path = which_tool(name);
    let Ok(out) = Command::new(name).args(args).output() else {
        return ToolCapability {
            name: name.to_string(),
            available: false,
            version: None,
            path,
        };
    };
    let raw = if out.stdout.is_empty() {
        String::from_utf8_lossy(&out.stderr).trim().to_string()
    } else {
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    };
    let version = raw.lines().next().map(str::trim).map(ToString::to_string);
    ToolCapability {
        name: name.to_string(),
        available: out.status.success(),
        version,
        path,
    }
}

fn which_tool(name: &str) -> Option<String> {
    let paths = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&paths) {
        let candidate = dir.join(name);
        if candidate.is_file() {
            return Some(candidate.display().to_string());
        }
    }
    None
}
