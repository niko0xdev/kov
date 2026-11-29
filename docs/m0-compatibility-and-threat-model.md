# M0 Compatibility Spike & Threat Model

**Status:** Verified baseline for MVP (`kov` v0.4.0)  
**Platform:** macOS ARM64 (`stable-aarch64-apple-darwin`)

## 1. Verified Host & Toolchain Versions
- Rust toolchain: `rustc 1.98.1` / `cargo 1.98.1` (Edition 2024, `#![forbid(unsafe_code)]`)
- Git: `git 2.54.0`
- Go (demo fixture & `go_test_json` adapter): `go 1.26.2 darwin/arm64`
- Node.js (Pi extension verification): `v22.22.2`
- Host CLIs discovered during M0:
  - Claude Code CLI: `2.1.296` (`claude plugin` available)
  - Codex CLI: `codex-cli 0.167.0` (`codex plugin` available)
  - Pi coding assistant: `1.5.0` (`pi install` available)

## 2. Dependency & Safety Choices
- **Strict YAML 1.2:** `saphyr-parser 0.4` with custom strict tree builder rejecting duplicate keys, YAML tags, anchors/aliases, merge keys (`<<`), non-finite numbers, depth > 32, input > 2 MiB, and node count > 50,000.
- **Canonicalization:** `serde_jcs 0.4` (RFC 8785) + `sha2` (SHA-256).
- **Persistence:** `rusqlite 0.43` with `default-features = false, features = ["libsqlite3-sys", "bundled"]` (avoiding `ffi-sqlite-wasm-rs`).
- **Process Containment:** `process-wrap 11` (`std` feature) providing `ProcessGroup` on Unix, `JobObject` on Windows, and `KillOnDrop` with zero `unsafe` in first-party crates.
- **Cryptography:** `ed25519-dalek 2.2` for domain-separated approval (`kov-approval-v1\0`) and receipt/verdict (`kov-receipt-v1\0` / `kov-judge-v1\0`) verification.

## 3. Trust Boundaries & Threat Model Summary
- Local hooks (`pre-edit`, `on-stop`), `.kov/state.db`, `.kov/contract.lock.json`, and local `kov sign --local` are **advisory / local-only** (`LocalObserved` / `LocalConfirmed`).
- Protected CI runs pinned `kov` against an isolated checkout and protected approval/policy/reviewer trust roots (`TrustedAttested`), enforcing all 13 conjunctive terms of `MergeGate::evaluate` before publishing a candidate-bound check or authorizing merge queue entry.
- Subprocesses spawned by `GateRunner` use sanitized environment allowlists (stripping tokens/secrets), explicit `argv` (no implicit shell), confined working directories, and process-group termination on timeout.
