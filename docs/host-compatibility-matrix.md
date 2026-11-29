# Kov host compatibility matrix

For the setup and usage instructions for Codex CLI, Claude Code CLI, and Antigravity CLI, see the [host guide](host-guides.md). Its portable skill setup leaves hook registration to the host.

Tested on macOS ARM64 (`aarch64-apple-darwin`) against real host CLIs via `kov doctor --json` and `tests/host_integration.rs`:

| Host | Tested Version | Installation Scope | Skills | Native Hooks | Tested Wrapper / Fallback |
|---|---|---|---|---|---|
| Claude Code CLI | `2.1.296 (Claude Code)` | `user` (`~/.claude/plugins/kov`) & `project` (`.claude/plugins/kov`) | `kov`, `kov-plan`, `kov-run`, `kov-status` | `PreToolUse` (`Edit\|Write\|MultiEdit`), `Stop` | `scripts/kov-hook-claude.sh` executed in integration tests; skill-only fallback supported |
| Codex CLI | `codex-cli 0.167.0` | `user` (`~/.codex/plugins/kov`) & `project` (`.codex/plugins/kov`) | `kov`, `kov-plan`, `kov-run`, `kov-status` | `PreToolUse` (`apply_patch\|write_file\|edit_file`), `Stop` | `scripts/kov-hook-codex.sh` executed in integration tests; skill-only fallback supported |
| Pi Coding Agent | `1.5.0` | `user` (`~/.pi/agent/packages/kov`) & `project` (`.pi/packages/kov`) | `kov`, `kov-plan`, `kov-run`, `kov-status` | `tool_call`, `agent_end` | `extensions/kov.ts` TypeScript extension + `settings.json` non-destructive merge |

The table covers the installer and wrapper integration tests. Test coverage for the Claude wrapper does not establish that Claude Code accepts the plugin manifest. On Claude Code `2.1.296`, the native plugin validator rejects the relative skill paths in Kov's bundled manifest. Use the direct skills setup from the host guide. Antigravity CLI (`agy`) uses portable skills and the same Kov commands. Kov currently ships installer targets for Claude, Codex, and Pi.

## Platform containment notes

- **macOS ARM64 (tested):** Process-group containment via `process-wrap` (`ProcessGroup::leader()` + `KillOnDrop`) verified by `t16_hanging_process_and_children_contained_on_timeout`.
- **Linux x86_64 / Windows:** Supported by `process-wrap` (`ProcessGroup` on Unix, `JobObject` on Windows); platform CI verification on Linux/Windows is required before enabling `auto_merge` on those targets.
- **Trusted Merge Boundary:** Local hooks are advisory enforcement for cooperating hosts only; protected CI (`integrations/github/kov-verify.yml`) remains authoritative for merge authorization.
