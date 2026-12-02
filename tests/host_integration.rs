mod common;

use common::{commit_file, init_git_repo, kov_bin, run_kov};
use serde_json::{Value, json};
use std::fs;
use std::path::Path;
use std::process::Command;
use tempfile::TempDir;

#[test]
fn host_cli_install_uninstall_and_doctor_integration() {
    let home = TempDir::new().unwrap();
    let (ws_dir, _) = init_git_repo();
    let ws = ws_dir.path();

    // Install for claude, codex, pi in isolated HOME
    let inst = Command::new(kov_bin())
        .current_dir(ws)
        .env("HOME", home.path())
        .args(["install", "--claude", "--codex", "--pi", "--scope", "user", "--json"])
        .output()
        .unwrap();
    assert_eq!(inst.status.code(), Some(0));
    assert!(home.path().join(".claude/plugins/kov/.claude-plugin/plugin.json").exists());
    assert!(home.path().join(".codex/plugins/kov/.codex-plugin/plugin.json").exists());
    assert!(home.path().join(".pi/agent/packages/kov/package.json").exists());

    // Live doctor check reports real installed CLIs on host
    let doc = Command::new(kov_bin())
        .current_dir(ws)
        .env("HOME", home.path())
        .args(["doctor", "--json"])
        .output()
        .unwrap();
    assert_eq!(doc.status.code(), Some(0));
    let dv: Value = serde_json::from_slice(&doc.stdout).unwrap();
    assert_eq!(dv["status"], "OK");
    assert!(dv["data"]["hosts"].as_array().unwrap().len() == 3);

    // Execute real native hook wrappers (Claude & Codex) with kov binary on PATH (Unix sh)
    #[cfg(unix)]
    {
        use std::io::Write;
        use std::process::Stdio;

        let claude_hook = home.path().join(".claude/plugins/kov/scripts/kov-hook-claude.sh");
        let codex_hook = home.path().join(".codex/plugins/kov/scripts/kov-hook-codex.sh");

        run_kov(ws, &["init", "HOST-1", "--json"]);
        let hook_payload = json!({
            "cwd": ws.display().to_string(),
            "tool_name": "Edit",
            "tool_input": { "file_path": "src/app.txt" }
        })
        .to_string();

        for script in [&claude_hook, &codex_hook] {
            let mut child = Command::new("bash")
                .arg(script)
                .arg("pre-edit")
                .current_dir(ws)
                .env("KOV_BIN", kov_bin())
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .unwrap();
            child.stdin.as_mut().unwrap().write_all(hook_payload.as_bytes()).unwrap();
            let out = child.wait_with_output().unwrap();
            let stdout = String::from_utf8_lossy(&out.stdout);
            assert!(stdout.contains("deny"), "expected pre-approval deny from {}: {stdout}", script.display());
        }
    }

    // Uninstall cleanly
    let un = Command::new(kov_bin())
        .current_dir(ws)
        .env("HOME", home.path())
        .args(["uninstall", "--claude", "--codex", "--pi", "--scope", "user", "--json"])
        .output()
        .unwrap();
    assert_eq!(un.status.code(), Some(0));
    assert!(!home.path().join(".claude/plugins/kov/.claude-plugin/plugin.json").exists());
    let _ = commit_file;
}

#[test]
fn exported_schemas_match_live_schemars_output_without_drift() {
    let tmp = TempDir::new().unwrap();
    let out = Command::new(kov_bin())
        .args(["schema", "export", "--out", tmp.path().to_str().unwrap(), "--json"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0));

    let checked_in = Path::new(env!("CARGO_MANIFEST_DIR")).join("schemas");
    for entry in fs::read_dir(&checked_in).unwrap() {
        let entry = entry.unwrap();
        let name = entry.file_name();
        let expected = fs::read_to_string(entry.path())
            .unwrap()
            .replace("\r\n", "\n");
        let actual = fs::read_to_string(tmp.path().join(&name))
            .unwrap()
            .replace("\r\n", "\n");
        assert_eq!(
            expected,
            actual,
            "schema drift detected in schemas/{}",
            name.to_string_lossy()
        );
    }
}

#[test]
fn setup_installs_portable_skills_and_preserves_existing_files() {
    let home = TempDir::new().unwrap();
    let workspace = TempDir::new().unwrap();
    let setup = |host| {
        Command::new(kov_bin())
            .current_dir(workspace.path())
            .env("HOME", home.path())
            .args(["setup", host, "--json"])
            .output()
            .unwrap()
    };

    for (host, root) in [
        ("claude", ".claude/skills"),
        ("codex", ".agents/skills"),
        ("agy", ".gemini/config/skills"),
        ("pi", ".pi/agent/skills"),
    ] {
        let first = setup(host);
        assert!(
            first.status.success(),
            "{}",
            String::from_utf8_lossy(&first.stdout)
        );
        let dest = home.path().join(root);
        for skill in ["kov", "kov-plan", "kov-run", "kov-status"] {
            assert!(dest.join(skill).join("SKILL.md").is_file());
        }
        assert!(dest.join("kov-plan/shared/references/phase-artifacts.md").is_file());
        assert!(dest.join("kov-run/shared/references/repair-and-judge.md").is_file());
        let repeat = setup(host);
        assert!(repeat.status.success());
        let report: Value = serde_json::from_slice(&repeat.stdout).unwrap();
        assert_eq!(report["data"]["files_installed"], 0);

        let edited = dest.join("kov/SKILL.md");
        let missing = dest.join("kov-status/SKILL.md");
        fs::write(&edited, "Local instructions").unwrap();
        fs::remove_file(&missing).unwrap();
        let conflict = setup(host);
        assert!(!conflict.status.success());
        let report: Value = serde_json::from_slice(&conflict.stdout).unwrap();
        assert_eq!(report["reason_code"], "SKILL_FILE_CONFLICT");
        assert_eq!(fs::read_to_string(edited).unwrap(), "Local instructions");
        assert!(!missing.exists(), "a known conflict must be reported before any write");
    }
}
