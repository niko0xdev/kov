# Kov

Kov is a Rust command-line tool for running software changes against a human-approved task contract. A contract records what may change, what must pass, and how the change may be delivered. Kov checks the committed Git candidate and records the evidence against the exact contract, policy, and candidate it verified.

Use Kov directly from the terminal or with Claude Code, Codex CLI, Antigravity CLI, or Pi. The host agent plans and implements the work. Kov validates state transitions and evaluates the checks.

## Quick start

From a Kov source checkout with Git and the pinned Rust toolchain installed:

```sh
cargo install --path . --locked
kov --version
kov doctor --json
```

Open the [getting started guide](docs/getting-started.md) to initialise a task in a scratch repository, install a host integration if needed, and take a local task through approval, verification, and evidence export.

## Documentation

| I want to… | Start here |
| --- | --- |
| Understand the components, task lifecycle, and evidence flow | [Architecture diagrams](docs/architecture/README.md) |
| Inspect the SQLite schema and recovery behaviour | [Persistence and migrations](docs/architecture-and-migrations.md) |
| Install and use Kov with Codex, Claude Code, or Antigravity | [Host setup and usage](docs/host-guides.md) |
| Check host support and tested versions | [Host compatibility matrix](docs/host-compatibility-matrix.md) |
| Integrate with protected GitHub CI | [GitHub integration and wiring required](integrations/github/README.md) |
| Inspect contracts or build an integration | [JSON schemas](schemas/), [example policies](policies/), and [CLI protocol](assets/skills/shared/references/cli-protocol.md) |
| Review test coverage, performance, and trust assumptions | [Acceptance report](docs/acceptance-report.md), [benchmarks](docs/benchmarks.md), and [threat model](docs/m0-compatibility-and-threat-model.md) |

## Local and trusted delivery

Choose `local_only` while trying Kov. With human confirmation via `kov sign --local --yes`, the workflow can produce `LOCAL_DONE` and an evidence report. Automatic merge requires authenticated approval, candidate-bound trusted evidence, and protected branch and queue controls. The GitHub workflow in this repository is a reference that requires additional wiring before use.

## Development

- `src/` contains the CLI, state reducer, contract compiler, verification gates, and persistence code.
- `assets/` contains the embedded skills and host integrations.
- `tests/` contains acceptance, property, host integration, and end-to-end tests.

Run `cargo test --locked` from the Kov checkout. The Go end-to-end fixture uses a Go toolchain on `PATH`.

Kov is licensed under [Apache 2.0](LICENSE).
