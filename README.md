# Kov

Kov is a Rust command-line tool for running software changes against a human-approved task contract. A contract records what may change, what must pass, and how the change may be delivered. Kov checks the committed Git candidate and records the evidence against the exact contract, policy, and candidate it verified.

Use Kov directly from the terminal or with Claude Code, Codex CLI, Antigravity CLI, or Pi. The host agent plans and implements the work. Kov validates state transitions and evaluates the checks.

![An approved task contract and a Git candidate enter Kov, which checks the change and provides an evidence report and the next permitted action.](docs/images/kov-overview.svg)

[I wanted a receipt for AI-written code](https://niko0xdev.github.io/kov/blog/) is the story behind Kov.

## Use Kov with Codex, Claude Code, Antigravity, or Pi

### Quick setup

Choose your coding agent to install Kov and its skills on macOS ARM64 or Linux x86-64.

<details open>
<summary>Claude Code</summary>

```sh
curl -fsSL https://github.com/niko0xdev/kov100x/releases/latest/download/setup.sh | bash -s -- claude
```

In a new Claude Code session, type `/kov`.

</details>

<details>
<summary>Codex</summary>

```sh
curl -fsSL https://github.com/niko0xdev/kov100x/releases/latest/download/setup.sh | bash -s -- codex
```

In a new Codex session, select `$kov` or use `/skills`.

</details>

<details>
<summary>Antigravity CLI (AGY)</summary>

```sh
curl -fsSL https://github.com/niko0xdev/kov100x/releases/latest/download/setup.sh | bash -s -- agy
```

In a new Antigravity session, type `/kov`.

</details>

<details>
<summary>Pi</summary>

```sh
curl -fsSL https://github.com/niko0xdev/kov100x/releases/latest/download/setup.sh | bash -s -- pi
```

In a new Pi session, type `/skill:kov`. See the [Pi skills guide](https://docs.pi.dev/latest/skills).

</details>

The installer checks the binary's SHA-256 checksum, installs Kov in `~/.local/bin`, and sets up the selected agent. Ensure that directory is on `PATH` when launching your agent. See the [latest Kov release](https://github.com/niko0xdev/kov100x/releases/latest).

### Set up from one prompt

Paste this into the agent you want to configure:

```text
Install Kov for this agent. Open https://github.com/niko0xdev/kov100x#quick-setup
and run the command for this host. Report the installation result and
how to invoke the Kov skill in a new session.
```

### Install from source

From a checkout of this repository with Git and the pinned Rust toolchain installed:

```sh
cargo install --path . --locked
kov setup claude
```

Use `kov setup codex`, `kov setup agy`, or `kov setup pi` for the other hosts. Ensure Cargo's binary directory is on `PATH`, usually with `export PATH="$HOME/.cargo/bin:$PATH"`. If your installed Kov lacks the `setup` subcommand, reinstall with `cargo install --path . --locked --force`.

`kov setup` installs the four embedded skills and their references. Running it again reuses identical files. If it reports a different file at a target path, back up and move that file before retrying.

### Run a first task

Use the [scratch repository setup](docs/getting-started.md#start-a-task) to create task `DEMO-001`. From that workspace, launch your chosen host. Invoke the Kov skill using the instruction for your agent in [Quick setup](#quick-setup).

```text
Use Kov for task DEMO-001. First run kov status and kov next with the
explicit task ID. Plan a one-line README change that adds
"Getting started with Kov" below the heading. Allow changes only to
README.md. Use grep -Fx to check for that exact line and set delivery
to local_only. Keep planning files under .kov/. Stop when Kov shows
WAIT_APPROVAL. Show me the checked contract digest, scope, and gate
command. I will review and record approval from my terminal.
```

The host prepares and submits the phase artefacts and checks the contract. Give it the path to your Kov source checkout if it needs the policy or phase fixtures. It can read the installed `kov-plan/shared/references/` directory and run `kov schema export --out .kov/schemas` for the contract and phase artefact schemas. When testing this example, check that the proposed command is equivalent to `grep -Fx 'Getting started with Kov' README.md`.

In a separate terminal in the same workspace, inspect the contract and state:

```sh
kov next --task DEMO-001 --json
kov contract show --task DEMO-001 --json
```

When the next action is `WAIT_APPROVAL` and you agree to the checked contract, record your local confirmation yourself:

```sh
kov sign --task DEMO-001 --local --yes --json
```

Then send the host a follow-up:

```text
I recorded local approval for DEMO-001. Check kov next and follow the
approved contract. Commit the README change, checkpoint HEAD, and run
the gate. When Kov calls for finish, export the evidence and report the
candidate commit, delivery outcome, and evidence paths. If a check
fails, report the finding and follow the permitted repair action.
```

### Verify the result

```sh
kov status --task DEMO-001 --json
kov report --task DEMO-001 --json
git log -1 --oneline
```

A successful run reports `LOCAL_DONE` and writes `.kov/evidence.json` and `.kov/evidence.md`. Inspect the report for the candidate and the mandatory check result. `LOCAL_DONE` records local completion. See the [GitHub integration guide](integrations/github/README.md) for the additional wiring required for trusted delivery.

#### Resume in a different host

Open the **same Git worktree** that holds the task's `.kov/state.db`. Attach the new host and read the next action. The example switches to Antigravity. Use `--host codex`, `--host claude`, or `--host pi` for the other CLIs.

```sh
kov task attach --task DEMO-001 --host agy --session-ref agy-demo --json
kov next --task DEMO-001 --json
```

Invoke the Kov skill in the new host and give it the task ID. It can read the checked contract, approval state, and findings from Kov before taking the next action.

### Troubleshooting

| Symptom | Check |
| --- | --- |
| The host cannot find `kov` | Check `command -v kov` in the launch shell, then start a fresh host session from that shell. |
| Kov is absent from the skill picker | Run the matching `kov setup` command, check the reported destination, and open a new agent session. |
| `kov doctor` reports an uninstalled host | The installer probes its bundled integrations. Check direct skills in the host's skill picker. |
| The gate never runs | Check `kov next` for approval or checkpoint requirements and `git status --short` for a dirty working tree. |
| A task disappears after switching hosts | Open the original worktree and pass the same task ID. A fresh clone has its own workspace state. |

Quick setup installs portable skills. The host's permission settings govern tool execution, and Kov evaluates task state and committed evidence through its CLI. See the [compatibility matrix](docs/host-compatibility-matrix.md) for bundled hook coverage.

## Documentation

| I want to… | Start here |
| --- | --- |
| Run Kov directly from the terminal | [CLI getting started guide](docs/getting-started.md) |
| Understand the components, task lifecycle, and evidence flow | [Architecture diagrams](docs/architecture/README.md) |
| Inspect the SQLite schema and recovery behaviour | [Persistence and migrations](docs/architecture-and-migrations.md) |
| Check host support and tested versions | [Host compatibility matrix](docs/host-compatibility-matrix.md) |
| Integrate with protected GitHub CI | [GitHub integration and wiring required](integrations/github/README.md) |
| Inspect contracts or build an integration | [JSON schemas](schemas/), [example policies](policies/), and [CLI protocol](assets/skills/shared/references/cli-protocol.md) |
| Review test coverage, performance, and trust assumptions | [Acceptance report](docs/acceptance-report.md), [benchmarks](docs/benchmarks.md), and [threat model](docs/m0-compatibility-and-threat-model.md) |

## Local and trusted delivery

Choose `local_only` while trying Kov. With human confirmation via `kov sign --local --yes`, the workflow can produce `LOCAL_DONE` and an evidence report. Automatic merge requires authenticated approval, candidate-bound trusted evidence, and protected branch and queue controls. The GitHub workflow in this repository is a reference that requires additional wiring before use.

## Contributing

See the [contribution guide](CONTRIBUTING.md) for building, testing, and submitting changes. Report vulnerabilities through the [security policy](SECURITY.md).

## Development

- `src/` contains the CLI, state reducer, contract compiler, verification gates, and persistence code.
- `assets/` contains the embedded skills and host integrations.
- `tests/` contains acceptance, property, host integration, and end-to-end tests.

Run `cargo test --locked` from the Kov checkout. Use `bash scripts/package-binary.sh` on each supported native platform to produce a release binary and its SHA-256 file in `dist/`. The Go end-to-end fixture uses a Go toolchain on `PATH`.

Kov is licensed under [Apache 2.0](LICENSE).
