# Kov Benchmarks & Resource Report

Measured via `cargo run --release --example bench_suite` executing the stripped release binary `target/release/kov` as an external subprocess.

## Environment & Build Configuration
- **OS / Architecture:** macOS ARM64 (`aarch64-apple-darwin`)
- **Toolchain:** `rustc 1.98.1`, Edition 2024
- **Release Profile:** `opt-level = "z"`, `lto = "thin"`, `codegen-units = 1`, `strip = true`, `panic = "abort"`
- **Binary Size:** `4,023,904` bytes (**3.84 MiB**) — target `<= 20 MiB` (NFR-04)
- **Peak RSS (subprocess):** **7,232 KiB** (measured via `/usr/bin/time -l`)
- **Offline / No-Daemon:** Verified (`0` background daemons; SQLite WAL local store)

## Measured Subprocess Latency (N = 50 warm samples)

| Benchmark Case | Cold (ms) | Warm p50 (ms) | Warm p95 (ms) | Warm p99 (ms) | Target |
|---|---:|---:|---:|---:|---|
| `kov hook pre-edit` (no active task) | — | 4.41 | 5.37 | 6.02 | p95 < 15 ms (NFR-03) |
| `kov hook pre-edit` (signed allow) | 4.96 | 4.30 | 5.97 | 6.15 | p95 < 15 ms (NFR-03) |
| `kov hook pre-edit` (protected deny) | — | 4.52 | 5.61 | 5.75 | p95 < 15 ms (NFR-03) |
| `kov hook on-stop` | — | 4.60 | 5.76 | 6.22 | p95 < 15 ms (NFR-03) |
| `kov next --json` | — | 10.68 | 13.98 | 14.95 | p95 <= 50 ms (NFR-04) |
| `kov status --json` | — | 10.12 | 11.93 | 12.31 | p95 <= 50 ms (NFR-04) |

## Limitations
- Benchmarks reflect Apple Silicon macOS local filesystem cache and exclude host coding agents or external compilers/test runners (`go test`, `cargo test`).
- Linux x86_64 and Windows latency/containment figures must be measured on their respective release CI runners.
