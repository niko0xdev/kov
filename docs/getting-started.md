# Getting started with Kov

This guide starts with a small local task. You will initialise a workspace, review a contract, and use Kov to check a committed change and export an evidence report.

## Install and check Kov

You need Git, a Rust toolchain managed by rustup, and the build tools required by Rust on your platform. The [toolchain file](../rust-toolchain.toml) pins Rust 1.98.1. Install any tools your contract runs, such as Go, before running its checks.

From your checkout of the Kov source:

```sh
cargo install --path . --locked
kov --version
kov doctor --json
```

If your shell cannot find `kov`, ensure Cargo's binary directory is on `PATH` (usually `$HOME/.cargo/bin`).

### Optional host integration

The example installs into your user directory for Codex. Choose `--claude` for Claude Code or `--pi` for Pi. To install into a single project, run from its Git root with `--scope project` and account for the generated files before checkpointing.

```sh
kov install --codex --scope user --dry-run --json
kov install --codex --scope user --json
kov doctor --json
```

The installer writes the bundled skills and host files. Check the [host compatibility matrix](host-compatibility-matrix.md) for install locations and hooks. Confirm the host loads the installed skill and has `kov` on its `PATH`. You can also follow the CLI steps below manually.

## Start a task

For a first run, use a temporary repository with its own Git identity. This example starts on the `main` branch with one baseline commit.

```sh
demo_dir="$(mktemp -d)/kov-demo"
git init -b main "$demo_dir"
cd "$demo_dir"
git config user.name "Kov Demo"
git config user.email "kov-demo@example.invalid"
printf '# Demo\n' > README.md
git add README.md
git commit -m "Add demo baseline"

kov init DEMO-001 --json
kov status --task DEMO-001 --json
kov next --task DEMO-001 --json
```

Expect `state: DRAFT` and `next_action: INTAKE`. Kov stores the task under `.kov/` and records the repository ID and base commit in the initial response.

To use an existing repository, start from the Git root on the intended target branch with a baseline commit. `kov init` expects a workspace without an existing task database. Use `kov init DEMO-001 --worktree --json` to create a sibling worktree and continue from the workspace path in the response. Use `kov task attach --task DEMO-001 --json` to link an existing task to a new CLI session.

## Agree and approve the contract

For the scratch repository, give the host agent this task:

> Use the Kov skill for task DEMO-001. Plan a one-line README change that adds `Getting started with Kov` below the title. Allow changes only to README.md, require a check for that exact line in the committed file, and set delivery to `local_only`. Keep planning inputs under `.kov/` and stop for my approval before editing the README.

If working manually, use the [phase artefact reference](../assets/skills/shared/references/phase-artifacts.md) and [contract schema](../schemas/task-contract.v1alpha1.schema.json) to prepare the inputs. Follow `kov next` through `intake`, `analyze`, `research`, `plan`, and `critique`. The commands below assume you saved the corresponding JSON and YAML files under `.kov/`.

Bind the contract to the repository and base commit from `kov init` and to the digest of the active policy. Use the phase artefact digests in the contract manifest. The demo gate can run `grep -Fx 'Getting started with Kov' README.md` with the `exit_status` adapter. For examples of the input objects, see the [phase fixtures](../tests/common/mod.rs) and [contract in the end-to-end test](../tests/vertical_slice_e2e.rs).

```sh
for phase in intake analyze research plan critique; do
  kov step begin "$phase" --task DEMO-001 --json || break
  kov step submit "$phase" --task DEMO-001 --input ".kov/$phase.json" --json || break
done
```

Resolve blocking questions and critique findings through human feedback. If feedback invalidates a phase, rerun that phase and follow `kov next` before continuing.

```sh
kov feedback add --task DEMO-001 --input .kov/feedback.json --json
kov contract draft --task DEMO-001 --file .kov/demo-contract.yaml --json
kov contract check --task DEMO-001 --json
kov contract show --task DEMO-001 --json
```

When `kov next` returns `WAIT_APPROVAL`, review the checked digest, requirements, scope, gate commands, and delivery mode. If you approve this local contract, record the confirmation yourself.

```sh
kov sign --task DEMO-001 --local --yes --json
```

## Verify the committed change

If you are working manually in the scratch repository, apply the example change after approval:

```sh
kov step begin build --task DEMO-001 --json
printf '\nGetting started with Kov\n' >> README.md
git add README.md
git commit -m "Add getting started text"
kov checkpoint --task DEMO-001 --commit HEAD --json
kov gate --task DEMO-001 --json
kov next --task DEMO-001 --json
```

Checkpoint from a clean working tree. If a gate fails, inspect `kov findings list --task DEMO-001 --json` and follow the next action. When Kov calls for repair, commit and checkpoint the revised candidate before rerunning gates. If the contract requires independent review, obtain the verdict and submit it with `kov judge record --task DEMO-001 --file .kov/verdict.json --json`.

When the next action is `RUN_FINISH`:

```sh
kov finish --task DEMO-001 --json
kov report --task DEMO-001 --json
```

For a successful `local_only` task, look for `delivery_outcome: LOCAL_DONE`. Open `.kov/evidence.md` for the report and `.kov/evidence.json` for the machine-readable bundle. The outcome records local completion. Protected delivery has separate approval and evidence requirements described in the [GitHub integration guide](../integrations/github/README.md).

## Resume or diagnose a task

| What you see | What to check |
| --- | --- |
| `WAIT_APPROVAL` | Review the exact checked contract and obtain the human's approval before implementation. |
| `DIRTY_WORKTREE` | Run `git status --short`. Commit approved product changes and keep untracked input files under `.kov/` or outside the repository. |
| `CAPABILITY_UNAVAILABLE` or a runner error | Run `kov doctor --json` and check that the configured gate executable is on `PATH`. |
| `BLOCKED`, `CIRCUIT_BREAKER`, or `SUSPENDED` | Read `kov status`, `kov next`, and `kov findings list` for the reason and the next permitted action. |

For the component and data flow diagrams, see [Architecture](architecture/README.md).
