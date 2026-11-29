use crate::contract::schema::ScopeSpec;
use crate::error::KovResult;
use crate::gate::scope::ScopeViolation;
use crate::scm::git::{DiffEntry, GitInspector};
use crate::types::GitOid;
use std::collections::BTreeSet;
use std::path::Path;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DependencyCheckResult {
    pub passed: bool,
    pub inconclusive: bool,
    pub violations: Vec<ScopeViolation>,
}

pub struct DependencyGuard;

impl DependencyGuard {
    /// Inspects dependency manifest/lockfile diffs against `scope.allow_new_dependencies` (T11).
    /// Unsupported manifest ecosystems return `inconclusive = true` rather than silent pass.
    pub fn evaluate(
        workspace: &Path,
        base: &GitOid,
        head: &GitOid,
        entries: &[DiffEntry],
        scope: &ScopeSpec,
    ) -> KovResult<DependencyCheckResult> {
        if scope.allow_new_dependencies {
            return Ok(DependencyCheckResult {
                passed: true,
                inconclusive: false,
                violations: Vec::new(),
            });
        }

        let mut violations = Vec::new();
        let mut inconclusive = false;

        for entry in entries {
            let file_name = entry
                .new_path
                .rsplit('/')
                .next()
                .unwrap_or(entry.new_path.as_str());

            let kind = classify_manifest(file_name);
            match kind {
                ManifestKind::None => continue,
                ManifestKind::Unknown => {
                    inconclusive = true;
                    violations.push(ScopeViolation {
                        path: entry.new_path.clone(),
                        code: "UNSUPPORTED_DEPENDENCY_DETECTOR".to_string(),
                        detail: format!(
                            "cannot safely inspect unknown dependency manifest '{}'",
                            entry.new_path
                        ),
                    });
                }
                ManifestKind::GoMod => {
                    let old_deps = GitInspector::file_at_commit(workspace, base, &entry.new_path)?
                        .map(|s| parse_go_mod_requires(&s))
                        .unwrap_or_default();
                    let new_deps = GitInspector::file_at_commit(workspace, head, &entry.new_path)?
                        .map(|s| parse_go_mod_requires(&s))
                        .unwrap_or_default();
                    check_added_deps(&entry.new_path, &old_deps, &new_deps, scope, &mut violations);
                }
                ManifestKind::CargoToml => {
                    let old_deps = GitInspector::file_at_commit(workspace, base, &entry.new_path)?
                        .map(|s| parse_cargo_toml_deps(&s))
                        .unwrap_or_default();
                    let new_deps = GitInspector::file_at_commit(workspace, head, &entry.new_path)?
                        .map(|s| parse_cargo_toml_deps(&s))
                        .unwrap_or_default();
                    check_added_deps(&entry.new_path, &old_deps, &new_deps, scope, &mut violations);
                }
                ManifestKind::PackageJson => {
                    let old_deps = GitInspector::file_at_commit(workspace, base, &entry.new_path)?
                        .map(|s| parse_package_json_deps(&s))
                        .unwrap_or_default();
                    let new_deps = GitInspector::file_at_commit(workspace, head, &entry.new_path)?
                        .map(|s| parse_package_json_deps(&s))
                        .unwrap_or_default();
                    check_added_deps(&entry.new_path, &old_deps, &new_deps, scope, &mut violations);
                }
                ManifestKind::RequirementsTxt => {
                    let old_deps = GitInspector::file_at_commit(workspace, base, &entry.new_path)?
                        .map(|s| parse_requirements_txt(&s))
                        .unwrap_or_default();
                    let new_deps = GitInspector::file_at_commit(workspace, head, &entry.new_path)?
                        .map(|s| parse_requirements_txt(&s))
                        .unwrap_or_default();
                    check_added_deps(&entry.new_path, &old_deps, &new_deps, scope, &mut violations);
                }
                ManifestKind::LockfileOnly => {
                    violations.push(ScopeViolation {
                        path: entry.new_path.clone(),
                        code: "LOCKFILE_CHANGE_DENIED".to_string(),
                        detail: format!(
                            "lockfile '{}' modified while allow_new_dependencies is false",
                            entry.new_path
                        ),
                    });
                }
            }
        }

        Ok(DependencyCheckResult {
            passed: violations.is_empty() && !inconclusive,
            inconclusive,
            violations,
        })
    }
}

enum ManifestKind {
    None,
    GoMod,
    CargoToml,
    PackageJson,
    RequirementsTxt,
    LockfileOnly,
    Unknown,
}

fn classify_manifest(file_name: &str) -> ManifestKind {
    match file_name {
        "go.mod" => ManifestKind::GoMod,
        "Cargo.toml" => ManifestKind::CargoToml,
        "package.json" => ManifestKind::PackageJson,
        "requirements.txt" => ManifestKind::RequirementsTxt,
        "go.sum" | "Cargo.lock" | "package-lock.json" | "pnpm-lock.yaml" | "yarn.lock" => {
            ManifestKind::LockfileOnly
        }
        "pom.xml" | "build.gradle" | "build.gradle.kts" | "Gemfile" | "Gemfile.lock"
        | "composer.json" | "poetry.lock" | "Pipfile" => ManifestKind::Unknown,
        _ => ManifestKind::None,
    }
}

fn check_added_deps(
    path: &str,
    old_deps: &BTreeSet<String>,
    new_deps: &BTreeSet<String>,
    scope: &ScopeSpec,
    violations: &mut Vec<ScopeViolation>,
) {
    for dep in new_deps.difference(old_deps) {
        if !scope.allowed_dependency_additions.contains(dep) {
            violations.push(ScopeViolation {
                path: path.to_string(),
                code: "NEW_DEPENDENCY_DENIED".to_string(),
                detail: format!("dependency '{dep}' added/updated in '{path}' is forbidden"),
            });
        }
    }
}

fn parse_go_mod_requires(content: &str) -> BTreeSet<String> {
    let mut set = BTreeSet::new();
    let mut in_block = false;
    for line in content.lines() {
        let l = line.split("//").next().unwrap_or("").trim();
        if l.is_empty() {
            continue;
        }
        if l.starts_with("require (") {
            in_block = true;
            continue;
        }
        if in_block {
            if l == ")" {
                in_block = false;
                continue;
            }
            if let Some(pkg) = l.split_whitespace().next() {
                set.insert(format!("{pkg}@{}", l.split_whitespace().nth(1).unwrap_or("")));
            }
        } else if let Some(rest) = l.strip_prefix("require ") {
            let mut parts = rest.split_whitespace();
            if let Some(pkg) = parts.next() {
                set.insert(format!("{pkg}@{}", parts.next().unwrap_or("")));
            }
        }
    }
    set
}

fn parse_cargo_toml_deps(content: &str) -> BTreeSet<String> {
    let mut set = BTreeSet::new();
    if let Ok(val) = toml::from_str::<toml::Value>(content) {
        for sec in ["dependencies", "dev-dependencies", "build-dependencies"] {
            if let Some(tbl) = val.get(sec).and_then(|v| v.as_table()) {
                for (k, v) in tbl {
                    set.insert(format!("{sec}:{k}={v}"));
                }
            }
        }
    }
    set
}

fn parse_package_json_deps(content: &str) -> BTreeSet<String> {
    let mut set = BTreeSet::new();
    if let Ok(val) = serde_json::from_str::<serde_json::Value>(content) {
        for sec in ["dependencies", "devDependencies", "peerDependencies"] {
            if let Some(obj) = val.get(sec).and_then(|v| v.as_object()) {
                for (k, v) in obj {
                    set.insert(format!("{sec}:{k}={v}"));
                }
            }
        }
    }
    set
}

fn parse_requirements_txt(content: &str) -> BTreeSet<String> {
    content
        .lines()
        .map(|l| l.split('#').next().unwrap_or("").trim())
        .filter(|l| !l.is_empty())
        .map(ToString::to_string)
        .collect()
}
