# Kov (`kov`) — Task Contract & Deterministic Gatekeeper

**Code by contract. Merge by evidence.**

Kov is a lightweight, single-binary Rust CLI (`#![forbid(unsafe_code)]`) that locks human-approved task contracts, enforces Git scope and dependency guards, runs bounded deterministic verification gates and negative controls (`baseline_red` and `mutation`), validates independent judge verdicts, and enforces a 13-term conjunctive merge gate in protected CI.

Kov does **not** launch coding agents, route LLMs, or run a background daemon. Your host agent (`Claude Code`, `Codex CLI`, `Pi`) owns reasoning and the SDLC loop; Kov owns validated state and deterministic gate decisions.

## Quickstart

```bash
# Build release binary
cargo build --release

# Check host CLIs, Git, runners, and workspace health
./target/release/kov doctor --json

# Install skills and thin native plugins
./target/release/kov install --claude --scope user
./target/release/kov install --codex --scope user
./target/release/kov install --pi --scope user
```

## Core Workflow

**Think → Research → Plan → Critique → Human feedback → Sign → Build → Gate → Judge → Repair → Prove → Merge**

1. `kov init TASK-402 --json`
2. `kov step begin <phase>` / `kov step submit <phase> --input <artifact.json>` (`intake`, `analyze`, `research`, `plan`, `critique`)
3. `kov feedback add --input <feedback.json>`
4. `kov contract draft --file <contract.yaml>` && `kov contract check`
5. Human signs exact canonical digest: `kov sign --local --yes` (local) or `kov approval import --file <signed-approval.json>` (trusted Ed25519 authority)
6. Implement within scope, commit cleanly, and run:
   - `kov checkpoint --commit HEAD`
   - `kov gate` (or `kov gate --ci --receipt-key-file ...`)
   - `kov judge record --file <verdict.json>` (when soft rubric is required)
   - `kov finish`
   - `kov delivery sync` / `kov merge request --ci`

## Repository Layout

- `src/`: Rust library & CLI implementation (`contract`, `state`, `store`, `gate`, `judge`, `evidence`, `scm`, `hook`, `install`, `cli`)
- `assets/`: Embedded Agent Skills (`kov`, `kov-plan`, `kov-run`, `kov-status`) and Claude/Codex/Pi plugin wrappers
- `schemas/`: Generated versioned JSON Schemas (`kov schema export --out schemas`)
- `policies/`: Example repository policies (`default-policy.yaml`, `strict-ci-policy.yaml`)
- `integrations/github/`: Reference protected CI workflow separating untrusted candidate execution from trusted merge verification
- `tests/`: Property tests (`proptest`), all 40 release-blocking acceptance tests (`T01`–`T40`), Go payment webhook E2E vertical slice, and host integration tests
- `docs/`: M0 threat model, architecture & migrations, host compatibility matrix, measured benchmarks, and T01–T40 acceptance report

## Explicit MVP Limitations

- Local mode (`local_only` / `kov sign --local`) is convenience only and cannot authorize `auto_merge`.
- `auto_merge` requires protected GitHub branch rulesets, single-PR merge queue serialization (`merge_group`), and external Ed25519 trust roots outside builder write access.
- Cross-platform containment and latency were measured on macOS ARM64; Linux x86_64 and Windows release builds should run the verification suite on target runners before enabling trusted CI there.
