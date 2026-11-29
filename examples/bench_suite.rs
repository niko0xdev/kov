use std::fs;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Instant;
use tempfile::TempDir;

fn percentile(sorted: &[f64], p: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let idx = ((sorted.len() as f64 - 1.0) * p).round() as usize;
    sorted[idx.min(sorted.len() - 1)]
}

fn bench_cmd(bin: &Path, cwd: &Path, args: &[&str], stdin_data: Option<&str>, iters: usize) -> Vec<f64> {
    let mut times = Vec::with_capacity(iters);
    for _ in 0..iters {
        let start = Instant::now();
        let mut cmd = Command::new(bin);
        cmd.current_dir(cwd).args(args).stdout(Stdio::piped()).stderr(Stdio::piped());
        if stdin_data.is_some() {
            cmd.stdin(Stdio::piped());
        } else {
            cmd.stdin(Stdio::null());
        }
        let mut child = cmd.spawn().expect("spawn kov");
        if let Some(s) = stdin_data {
            child.stdin.as_mut().unwrap().write_all(s.as_bytes()).unwrap();
        }
        let _ = child.wait_with_output().unwrap();
        times.push(start.elapsed().as_secs_f64() * 1000.0);
    }
    times.sort_by(|a, b| a.partial_cmp(b).unwrap());
    times
}

fn main() {
    let release_bin = Path::new(env!("CARGO_MANIFEST_DIR")).join("target/release/kov");
    if !release_bin.exists() {
        eprintln!("Release binary not found at {}; run `cargo build --release` first.", release_bin.display());
        std::process::exit(1);
    }
    let bin_bytes = fs::metadata(&release_bin).unwrap().len();
    let bin_mib = (bin_bytes as f64) / (1024.0 * 1024.0);

    // Setup no-task and active-task workspaces
    let no_task_dir = TempDir::new().unwrap();
    let task_dir = TempDir::new().unwrap();
    let ws = task_dir.path();
    Command::new("git").current_dir(ws).args(["init", "-b", "main"]).output().unwrap();
    Command::new("git").current_dir(ws).args(["config", "user.email", "b@e.com"]).output().unwrap();
    Command::new("git").current_dir(ws).args(["config", "user.name", "Bench"]).output().unwrap();
    fs::write(ws.join("a.txt"), "hi").unwrap();
    Command::new("git").current_dir(ws).args(["add", "."]).output().unwrap();
    Command::new("git").current_dir(ws).args(["commit", "-m", "init"]).output().unwrap();
    Command::new(&release_bin).current_dir(ws).args(["init", "BENCH-1", "--json"]).output().unwrap();

    // Update hook cache directly to simulate Signed state
    let cache_path = ws.join(".kov/hook-cache.json");
    let mut cache: serde_json::Value = serde_json::from_str(&fs::read_to_string(&cache_path).unwrap()).unwrap();
    cache["state"] = serde_json::json!("SIGNED");
    cache["allowed_paths"] = serde_json::json!(["src/**"]);
    fs::write(&cache_path, serde_json::to_vec(&cache).unwrap()).unwrap();

    let no_task_payload = serde_json::json!({
        "hook_schema_version": "1.0",
        "host": "claude",
        "workspace": no_task_dir.path().display().to_string(),
        "event_kind": "pre-edit",
        "paths": ["src/app.txt"]
    })
    .to_string();

    let allow_payload = serde_json::json!({
        "hook_schema_version": "1.0",
        "host": "claude",
        "workspace": ws.display().to_string(),
        "event_kind": "pre-edit",
        "paths": ["src/app.txt"]
    })
    .to_string();

    let deny_payload = serde_json::json!({
        "hook_schema_version": "1.0",
        "host": "claude",
        "workspace": ws.display().to_string(),
        "event_kind": "pre-edit",
        "paths": [".github/workflows/ci.yml"]
    })
    .to_string();

    let stop_payload = serde_json::json!({
        "hook_schema_version": "1.0",
        "host": "claude",
        "workspace": ws.display().to_string(),
        "event_kind": "on-stop",
        "stop_hook_active": false
    })
    .to_string();

    // Cold first sample
    let cold_hook = bench_cmd(&release_bin, ws, &["hook", "pre-edit", "--json"], Some(&allow_payload), 1);

    // Warm samples (N=50)
    let warm_no_task = bench_cmd(&release_bin, no_task_dir.path(), &["hook", "pre-edit", "--json"], Some(&no_task_payload), 50);
    let warm_allow = bench_cmd(&release_bin, ws, &["hook", "pre-edit", "--json"], Some(&allow_payload), 50);
    let warm_deny = bench_cmd(&release_bin, ws, &["hook", "pre-edit", "--json"], Some(&deny_payload), 50);
    let warm_stop = bench_cmd(&release_bin, ws, &["hook", "on-stop", "--json"], Some(&stop_payload), 50);
    let warm_next = bench_cmd(&release_bin, ws, &["next", "--task", "BENCH-1", "--json"], None, 50);
    let warm_status = bench_cmd(&release_bin, ws, &["status", "--task", "BENCH-1", "--json"], None, 50);

    // Measure peak RSS via `/usr/bin/time -l` on macOS
    let rss_out = Command::new("/usr/bin/time")
        .arg("-l")
        .arg(&release_bin)
        .args(["hook", "pre-edit", "--workspace", ws.to_str().unwrap(), "--json"])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .and_then(|mut c| {
            c.stdin.as_mut().unwrap().write_all(allow_payload.as_bytes())?;
            c.wait_with_output()
        })
        .ok();

    let max_rss_kb = rss_out
        .as_ref()
        .and_then(|o| {
            let s = String::from_utf8_lossy(&o.stderr);
            s.lines()
                .find(|l| l.contains("maximum resident set size"))
                .and_then(|l| l.split_whitespace().next())
                .and_then(|n| n.parse::<u64>().ok())
                .map(|bytes| bytes / 1024)
        })
        .unwrap_or(0);

    let report = serde_json::json!({
        "binary_bytes": bin_bytes,
        "binary_mib": (bin_mib * 100.0).round() / 100.0,
        "peak_rss_kib": max_rss_kb,
        "samples": 50,
        "cold_hook_pre_edit_ms": cold_hook[0],
        "warm_hook_no_task_ms": { "p50": percentile(&warm_no_task, 0.50), "p95": percentile(&warm_no_task, 0.95), "p99": percentile(&warm_no_task, 0.99) },
        "warm_hook_allow_ms": { "p50": percentile(&warm_allow, 0.50), "p95": percentile(&warm_allow, 0.95), "p99": percentile(&warm_allow, 0.99) },
        "warm_hook_deny_ms": { "p50": percentile(&warm_deny, 0.50), "p95": percentile(&warm_deny, 0.95), "p99": percentile(&warm_deny, 0.99) },
        "warm_hook_on_stop_ms": { "p50": percentile(&warm_stop, 0.50), "p95": percentile(&warm_stop, 0.95), "p99": percentile(&warm_stop, 0.99) },
        "warm_next_ms": { "p50": percentile(&warm_next, 0.50), "p95": percentile(&warm_next, 0.95), "p99": percentile(&warm_next, 0.99) },
        "warm_status_ms": { "p50": percentile(&warm_status, 0.50), "p95": percentile(&warm_status, 0.95), "p99": percentile(&warm_status, 0.99) },
    });
    println!("{}", serde_json::to_string_pretty(&report).unwrap());
}
