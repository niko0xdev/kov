# Use Kov with Codex, Claude Code, or Antigravity

Set up the Kov CLI once, then install its skills for the host you use. The skills guide planning and implementation. The Kov CLI keeps task state, checks the committed candidate, and exports evidence.

1. [Install Kov](#install-kov).
2. Choose [Codex CLI](#codex-cli), [Claude Code CLI](#claude-code-cli), or [Antigravity CLI](#antigravity-cli-agy).
3. [Copy the Kov skills](#copy-the-kov-skills) into the selected host's skill directory.
4. [Run a first task](#run-a-first-task) and [verify the result](#verify-the-result).

## Install Kov

The shell examples use POSIX syntax for macOS and Linux. Use the host's Windows installation instructions if applicable. Install Git, rustup, and the system build tools required by Rust, then open a checkout of this repository. The checkout must remain available while you copy the skills.

```sh
kov_source="$(pwd -P)"
cargo install --path "$kov_source" --locked
```

Ensure Cargo's binary directory is on the shell's `PATH`. With the default Cargo configuration, run:

```sh
export PATH="$HOME/.cargo/bin:$PATH"
command -v kov
kov --version
kov doctor --json
```

Launch the host from a shell with the same `PATH` so its terminal tools can find `kov`. Install any executables referenced by your contract's gates. The example below needs Git and `grep`.

## Codex CLI

If Codex is missing, install it with npm, then sign in with your ChatGPT account:

```sh
npm install --global @openai/codex
codex --version
codex login
codex login status
```

Set the destination and run [Copy the Kov skills](#copy-the-kov-skills) in the same shell:

```sh
kov_skill_root="$HOME/.agents/skills"
```

Start `codex` from the task's Git workspace. Type `/skills` and select `kov`, or mention `$kov` in the task prompt. For a shared project installation, use `<project>/.agents/skills` and commit the skill files before creating the Kov task. See the [Codex CLI documentation](https://learn.chatgpt.com/docs/codex/cli) and [OpenAI skills guide](https://developers.openai.com/plugins/build/skills).

## Claude Code CLI

If Claude Code is missing, use Anthropic's installer, then complete sign-in.

```sh
curl -fsSL https://claude.ai/install.sh | bash
claude --version
claude auth login
claude auth status
```

Set the destination and run [Copy the Kov skills](#copy-the-kov-skills) in the same shell:

```sh
kov_skill_root="$HOME/.claude/skills"
```

Start `claude` from the task's Git workspace. Start a prompt with `/kov`. You can also invoke the individual skills with `/kov-plan`, `/kov-run`, or `/kov-status`. For a shared project installation, use `<project>/.claude/skills` and commit the skill files before creating the Kov task. See the [Claude Code quickstart](https://code.claude.com/docs/en/quickstart) and [Claude Code skills guide](https://code.claude.com/docs/en/skills).

## Antigravity CLI (AGY)

If Antigravity CLI is missing, use Google's installer:

```sh
curl -fsSL https://antigravity.google/cli/install.sh | bash
agy --version
```

On the first `agy` launch, follow the account sign-in and workspace trust prompts. Set the destination and run [Copy the Kov skills](#copy-the-kov-skills) in the same shell:

```sh
kov_skill_root="$HOME/.gemini/config/skills"
```

Start `agy` from the task's Git workspace and invoke `/kov`. If the session was already open when you copied the skills, use `/skills reload` or start a new session. A shared project can use `<project>/.agents/skills`, which Codex also reads. Commit project-scoped skills before creating the Kov task. See the [Antigravity CLI quickstart](https://antigravity.google/docs/getting-started?tab=cli), [authentication guide](https://antigravity.google/docs/install?tab=cli), and [Antigravity skills guide](https://antigravity.google/docs/skills).

## Copy the Kov skills

Use the `kov_source` and `kov_skill_root` variables from the preceding steps. This copies the four skills and the supporting references. Existing skill directories are kept intact.

```sh
(
  set -eu
  : "${kov_source:?Set kov_source to the Kov checkout}"
  : "${kov_skill_root:?Set kov_skill_root for the selected host}"
  for skill in kov kov-plan kov-run kov-status; do
    if [ -e "$kov_skill_root/$skill" ] || [ -L "$kov_skill_root/$skill" ]; then
      printf 'Skill already exists at %s\n' "$kov_skill_root/$skill" >&2
      exit 1
    fi
  done
  mkdir -p "$kov_skill_root"
  for skill in kov kov-plan kov-run kov-status; do
    cp -R "$kov_source/assets/skills/$skill" "$kov_skill_root/$skill"
  done
  for skill in kov-plan kov-run; do
    cp -R "$kov_source/assets/skills/shared" "$kov_skill_root/$skill/shared"
  done
)
```

Repeat with a different destination to enable Kov in another host. To upgrade, rebuild Kov from the desired revision with `cargo install --path "$kov_source" --locked --force`, compare your installed skill directories with that revision, and replace the four directories after preserving any local edits. To remove the skills, remove only those four Kov directories from the selected skill root. To remove the binary, use `cargo uninstall kov`.

## Run a first task

Use the [scratch repository setup](getting-started.md#start-a-task) to create task `DEMO-001`. From that workspace, launch your chosen host. Select `$kov` in Codex or start the prompt with `/kov` in Claude Code or Antigravity.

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

## Verify the result

```sh
kov status --task DEMO-001 --json
kov report --task DEMO-001 --json
git log -1 --oneline
```

A successful run reports `LOCAL_DONE` and writes `.kov/evidence.json` and `.kov/evidence.md`. Inspect the report for the candidate and the mandatory check result. `LOCAL_DONE` records local completion. See the [GitHub integration guide](../integrations/github/README.md) for the additional wiring required for trusted delivery.

### Resume in a different host

Open the **same Git worktree** that holds the task's `.kov/state.db`. Attach the new host and read the next action. The example switches to Antigravity. Use `--host codex` or `--host claude` for the other CLIs.

```sh
kov task attach --task DEMO-001 --host agy --session-ref agy-demo --json
kov next --task DEMO-001 --json
```

Invoke the Kov skill in the new host and give it the task ID. It can read the checked contract, approval state, and findings from Kov before taking the next action.

## Troubleshooting

| Symptom | Check |
| --- | --- |
| The host cannot find `kov` | Check `command -v kov` in the launch shell, then start a fresh host session from that shell. |
| Kov is absent from the skill picker | Check for `<skill-root>/kov/SKILL.md`, verify the active workspace and profile, and restart or reload skills. |
| The bundled plugin is missing or fails to load | Use direct skill discovery above. `kov install --codex` and `kov install --claude` stage files. The bundled Claude manifest's skill paths fail validation in Claude Code 2.1.296. |
| `kov doctor` reports an uninstalled host | The installer probes its bundled integrations. Check direct skills in the host's skill picker. |
| The gate never runs | Check `kov next` for approval or checkpoint requirements and `git status --short` for a dirty working tree. |
| A task disappears after switching hosts | Open the original worktree and pass the same task ID. A fresh clone has its own workspace state. |

These three guides use portable skills. The host's permission settings govern tool execution, and Kov evaluates task state and committed evidence through its CLI. See the [compatibility matrix](host-compatibility-matrix.md) for bundled hook coverage.
