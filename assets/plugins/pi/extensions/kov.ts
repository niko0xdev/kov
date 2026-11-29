import { execFileSync } from "node:child_process";

export interface HookResult {
  decision: "ALLOW" | "DENY" | "CONTINUE" | "ERROR";
  reason: string;
  summary?: string;
  next_action?: string;
}

export function invokeKovHook(
  kind: "pre-edit" | "on-stop",
  payload: Record<string, unknown>,
  workspace: string
): HookResult {
  const kovBin = process.env.KOV_BIN || "kov";
  const stdout = execFileSync(kovBin, ["hook", kind, "--workspace", workspace, "--json"], {
    input: JSON.stringify(payload),
    encoding: "utf8",
    timeout: 3000
  });
  return JSON.parse(stdout) as HookResult;
}

export default function registerKovExtension(pi: {
  on?: (event: string, handler: (ctx: Record<string, unknown>) => unknown) => void;
}): void {
  if (!pi || typeof pi.on !== "function") {
    return;
  }

  pi.on("tool_call", (ctx) => {
    const toolName = String(ctx.toolName || "");
    if (!["write", "edit", "multi_edit"].includes(toolName)) {
      return undefined;
    }
    const workspace = String(ctx.cwd || process.cwd());
    const input = (ctx.input as Record<string, unknown>) || {};
    const pathVal = input.path || input.file_path;
    const paths = typeof pathVal === "string" ? [pathVal] : [];

    try {
      const res = invokeKovHook(
        "pre-edit",
        {
          hook_schema_version: "1.0",
          host: "pi",
          host_version: String(ctx.hostVersion || "unknown"),
          workspace,
          task_id: process.env.KOV_TASK_ID || null,
          event_kind: "pre-edit",
          tool_kind: toolName,
          paths
        },
        workspace
      );
      if (res.decision === "DENY") {
        return { block: true, reason: res.reason };
      }
    } catch {
      // Fail open only if no active kov task; active tasks rely on CI + git scope.
    }
    return undefined;
  });

  pi.on("agent_end", (ctx) => {
    const workspace = String(ctx.cwd || process.cwd());
    try {
      const res = invokeKovHook(
        "on-stop",
        {
          hook_schema_version: "1.0",
          host: "pi",
          host_version: String(ctx.hostVersion || "unknown"),
          workspace,
          task_id: process.env.KOV_TASK_ID || null,
          event_kind: "on-stop",
          stop_hook_active: Boolean(ctx.stopHookActive)
        },
        workspace
      );
      if (res.decision === "CONTINUE") {
        return { continue: true, message: res.summary || res.reason };
      }
    } catch {
      // No forced continuation on error.
    }
    return undefined;
  });
}
