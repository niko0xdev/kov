#!/usr/bin/env bash
set -euo pipefail

HOOK_KIND="${1:-pre-edit}"
KOV_BIN="${KOV_BIN:-kov}"

if ! command -v "$KOV_BIN" >/dev/null 2>&1; then
  exit 0
fi

PAYLOAD="$(cat)"
WORKSPACE="${PWD}"

if command -v python3 >/dev/null 2>&1; then
  REQ=$(printf '%s' "$PAYLOAD" | python3 -c '
import json, sys, os
raw = sys.stdin.read().strip()
data = json.loads(raw) if raw else {}
ti = data.get("tool_input") or {}
paths = []
for k in ("file_path", "path", "target_file"):
    v = ti.get(k)
    if isinstance(v, str) and v:
        paths.append(v)
req = {
    "hook_schema_version": "1.0",
    "host": "claude",
    "host_version": os.environ.get("CLAUDE_CODE_VERSION", "unknown"),
    "workspace": data.get("cwd") or os.environ.get("PWD", "."),
    "task_id": os.environ.get("KOV_TASK_ID"),
    "event_kind": sys.argv[1],
    "tool_kind": data.get("tool_name"),
    "paths": paths,
    "stop_hook_active": bool(data.get("stop_hook_active", False)),
    "cancellation_reason": data.get("stop_reason")
}
print(json.dumps(req))
' "$HOOK_KIND")
else
  REQ="{\"hook_schema_version\":\"1.0\",\"host\":\"claude\",\"host_version\":\"unknown\",\"workspace\":\"${WORKSPACE}\",\"event_kind\":\"${HOOK_KIND}\",\"paths\":[]}"
fi

RESP=$(printf '%s' "$REQ" | "$KOV_BIN" hook "$HOOK_KIND" --workspace "$WORKSPACE" --json 2>/dev/null || echo '{"decision":"ERROR","reason":"HOOK_EXEC_FAILED"}')

if command -v python3 >/dev/null 2>&1; then
  printf '%s' "$RESP" | python3 -c '
import json, sys
resp = json.loads(sys.stdin.read())
dec = resp.get("decision", "ALLOW")
reason = resp.get("reason", "")
if sys.argv[1] == "pre-edit":
    if dec == "DENY":
        out = {"hookSpecificOutput": {"hookEventName": "PreToolUse", "permissionDecision": "deny", "permissionDecisionReason": reason}}
        print(json.dumps(out))
    elif dec == "ERROR":
        sys.stderr.write(reason + "\n")
        sys.exit(2)
else:
    if dec == "CONTINUE":
        out = {"decision": "block", "reason": resp.get("summary") or reason}
        print(json.dumps(out))
' "$HOOK_KIND"
fi
