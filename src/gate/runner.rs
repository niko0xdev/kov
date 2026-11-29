use crate::contract::schema::HardGateSpec;
use crate::error::{KovError, KovResult, redact_secrets};
use crate::types::Digest;
use process_wrap::std::*;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::io::Read;
use std::path::Path;
use std::process::Stdio;
use std::time::{Duration, Instant};

const DEFAULT_MAX_OUTPUT_BYTES: usize = 1024 * 1024;
const SAFE_ENV_KEYS: &[&str] = &[
    "PATH",
    "HOME",
    "TMPDIR",
    "TEMP",
    "TMP",
    "LANG",
    "LC_ALL",
    "GOPATH",
    "GOMODCACHE",
    "GOCACHE",
    "GOROOT",
    "CARGO_HOME",
    "RUSTUP_HOME",
    "USER",
];

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RunnerOutput {
    pub exit_code: Option<i32>,
    pub timed_out: bool,
    pub duration_ms: u64,
    pub stdout: String,
    pub stderr: String,
    pub stdout_truncated: bool,
    pub stderr_truncated: bool,
    pub environment_digest: Digest,
}

pub struct GateRunner;

impl GateRunner {
    /// Executes a deterministic verification command inside `checkout_root` with sanitized env,
    /// non-deadlocking bounded pipe readers, and process-group/job-object timeout containment (§11.2 / T16).
    pub fn run(checkout_root: &Path, gate: &HardGateSpec) -> KovResult<RunnerOutput> {
        if gate.argv.is_empty() {
            return Err(KovError::contract_invalid(
                "EMPTY_ARGV",
                format!("gate '{}' has empty argv", gate.id),
            ));
        }

        let cwd = if gate.cwd.as_str() == "." {
            checkout_root.to_path_buf()
        } else {
            checkout_root.join(gate.cwd.as_str())
        };
        let canonical_checkout = checkout_root.canonicalize()?;
        let canonical_cwd = cwd.canonicalize().map_err(|_| {
            KovError::contract_invalid(
                "INVALID_GATE_CWD",
                format!("gate '{}' cwd '{}' does not exist", gate.id, gate.cwd),
            )
        })?;
        if !canonical_cwd.starts_with(&canonical_checkout) {
            return Err(KovError::policy_denied(
                "CWD_ESCAPE_DENIED",
                format!("gate '{}' cwd escapes checkout root", gate.id),
            ));
        }

        let mut allow_keys: BTreeSet<&str> = SAFE_ENV_KEYS.iter().copied().collect();
        for k in &gate.allowed_env_keys {
            // Never inherit credential/token/signing keys even if requested without sanitization
            let upper = k.to_ascii_uppercase();
            if upper.contains("TOKEN")
                || upper.contains("SECRET")
                || upper.contains("KEY")
                || upper.contains("PASSWORD")
            {
                continue;
            }
            allow_keys.insert(k.as_str());
        }

        let mut env_pairs: Vec<(String, String)> = Vec::new();
        for key in &allow_keys {
            if let Ok(val) = std::env::var(key) {
                env_pairs.push(((*key).to_string(), val));
            }
        }
        let env_json = serde_json::to_vec(&env_pairs)?;
        let environment_digest = Digest::from_sha256_bytes(&env_json);

        let prog = &gate.argv[0];
        let args = &gate.argv[1..];

        let mut cmd = CommandWrap::with_new(prog, |c| {
            c.args(args);
            c.current_dir(&canonical_cwd);
            c.env_clear();
            for (k, v) in &env_pairs {
                c.env(k, v);
            }
            c.stdin(Stdio::null());
            c.stdout(Stdio::piped());
            c.stderr(Stdio::piped());
        });

        #[cfg(unix)]
        {
            cmd.wrap(ProcessGroup::leader());
        }
        #[cfg(windows)]
        {
            cmd.wrap(JobObject);
        }
        cmd.wrap(KillOnDrop);

        let started = Instant::now();
        let mut child = cmd.spawn().map_err(|e| {
            KovError::capability_unavailable(
                "RUNNER_SPAWN_FAILED",
                format!("failed to spawn '{}': {e}", prog),
            )
        })?;

        let max_bytes = gate.max_output_bytes.unwrap_or(DEFAULT_MAX_OUTPUT_BYTES);
        let stdout_pipe = child.stdout().take();
        let stderr_pipe = child.stderr().take();

        let out_handle = std::thread::spawn(move || read_bounded(stdout_pipe, max_bytes));
        let err_handle = std::thread::spawn(move || read_bounded(stderr_pipe, max_bytes));

        let timeout = Duration::from_secs(gate.timeout_sec);
        let mut timed_out = false;
        let exit_status = loop {
            if let Some(status) = child.try_wait()? {
                break Some(status);
            }
            if started.elapsed() >= timeout {
                timed_out = true;
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
            std::thread::sleep(Duration::from_millis(15));
        };

        let duration_ms = started.elapsed().as_millis() as u64;
        let (stdout_bytes, stdout_truncated) = out_handle.join().unwrap_or_default();
        let (stderr_bytes, stderr_truncated) = err_handle.join().unwrap_or_default();

        let stdout = redact_secrets(&String::from_utf8_lossy(&stdout_bytes));
        let stderr = redact_secrets(&String::from_utf8_lossy(&stderr_bytes));

        Ok(RunnerOutput {
            exit_code: exit_status.and_then(|s| s.code()),
            timed_out,
            duration_ms,
            stdout,
            stderr,
            stdout_truncated,
            stderr_truncated,
            environment_digest,
        })
    }
}

fn read_bounded<R: Read>(pipe: Option<R>, max_bytes: usize) -> (Vec<u8>, bool) {
    let Some(mut reader) = pipe else {
        return (Vec::new(), false);
    };
    let mut buf = Vec::new();
    let mut chunk = [0u8; 8192];
    let mut truncated = false;
    loop {
        match reader.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                if buf.len() < max_bytes {
                    let remaining = max_bytes - buf.len();
                    let take = remaining.min(n);
                    buf.extend_from_slice(&chunk[..take]);
                    if take < n {
                        truncated = true;
                    }
                } else {
                    truncated = true;
                }
            }
            Err(_) => break,
        }
    }
    (buf, truncated)
}
