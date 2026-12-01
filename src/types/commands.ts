/**
 * GNU General Public License v3.0
 * Production-ready Structured Command Contract & Redaction Pipeline
 */

import { GEMINI_TOOLS } from "../brain/tools";
import { DrawOnScreenPayload } from "./annotations";

export * from "./annotations";

// ============================================================================
// System Command Contracts (Native Tool Schema for Gemini Function Calling)
// ============================================================================

export type SecurityLevel = "safe" | "destructive" | "requires_approval";

export type PermissionMode = "safe" | "ask" | "full";

export interface BaseCommand {
  id: string;
  timestamp: number;
}

export interface OpenUrlCommand extends BaseCommand {
  type: "open_url";
  securityLevel: "safe";
  payload: {
    url: string;
  };
}

export interface LaunchAppCommand extends BaseCommand {
  type: "launch_app";
  securityLevel: "safe";
  payload: {
    appName: string;
    args?: string[];
  };
}

export interface LaunchApplicationCommand extends BaseCommand {
  type: "launch_application";
  securityLevel: "safe";
  payload: {
    appName: string;
    args?: string[];
  };
}

export interface ExecuteShellCommand extends BaseCommand {
  type: "execute_shell";
  securityLevel: "destructive";
  payload: {
    command: string;
    cwd?: string;
    requiresElevated?: boolean;
    explanation: string;
  };
}

export interface FileOperationCommand extends BaseCommand {
  type: "file_operation";
  securityLevel: "safe" | "destructive";
  payload: {
    action: "read" | "write" | "delete" | "list";
    path: string;
    content?: string;
  };
}

export interface WindowPerchCommand extends BaseCommand {
  type: "window_perch";
  securityLevel: "safe";
  payload: {
    target: "active" | "hyprland_focused" | "taskbar";
    offsetY?: number;
    offsetX?: number;
  };
}

export interface CaptureScreenCommand extends BaseCommand {
  type: "capture_screen";
  securityLevel: "safe";
  payload: {
    reason: "explicit_user_request" | "husk_build_failure" | "context_inspection";
    downscaleQuality?: number; // 0.1 to 1.0
  };
}

export interface SetTimerCommand extends BaseCommand {
  type: "set_timer";
  securityLevel: "safe";
  payload: {
    durationSeconds: number;
    label: string;
  };
}

export interface MemoryCompactionCommand extends BaseCommand {
  type: "memory_compaction";
  securityLevel: "safe";
  payload: {
    retainedSummary: string;
    purgedTurnCount: number;
  };
}

export interface SaveMemoryCommand extends BaseCommand {
  type: "save_memory";
  securityLevel: "safe";
  payload: {
    category: "preference" | "fact" | "project" | "profile" | string;
    key: string;
    content: string;
    tags?: string[];
  };
}

export interface HideCompanionCommand extends BaseCommand {
  type: "hide_companion";
  securityLevel: "safe";
  payload?: {
    reason?: string;
  };
}

export interface DrawOnScreenCommand extends BaseCommand {
  type: "draw_on_screen";
  securityLevel: "safe";
  payload: DrawOnScreenPayload;
}

export interface ClearScreenAnnotationsCommand extends BaseCommand {
  type: "clear_screen_annotations";
  securityLevel: "safe";
}

export type CompanionCommand =
  | OpenUrlCommand
  | LaunchAppCommand
  | LaunchApplicationCommand
  | ExecuteShellCommand
  | FileOperationCommand
  | WindowPerchCommand
  | CaptureScreenCommand
  | SetTimerCommand
  | SaveMemoryCommand
  | HideCompanionCommand
  | MemoryCompactionCommand
  | DrawOnScreenCommand
  | ClearScreenAnnotationsCommand;

// ============================================================================
// Tool Calling Schema Declaration for Google GenAI SDK
// ============================================================================

export const GEMINI_COMPANION_TOOL_DECLARATIONS = GEMINI_TOOLS;

// ============================================================================
// Command Dispatch Result & Approval
// ============================================================================

export interface CommandExecutionResult {
  commandId: string;
  success: boolean;
  output?: string;
  error?: string;
  requiresUserApproval?: boolean;
}

const TERMINAL_ALIASES = ["terminal", "console", "терминал", "консоль"];
const BROWSER_ALIASES = ["browser", "браузер"];

function nonEmptyArgs(args?: string[]): string[] {
  return (args || []).filter((a) => typeof a === "string" && a.trim().length > 0);
}

/**
 * Whether a command can run arbitrary code or destroy data and therefore needs the user's
 * approval in 'ask' mode (and is blocked outright in 'safe' mode).
 *
 * `launch_app` counts when it would run a command in a terminal, or pass arguments to a
 * program (e.g. `bash -c …`, `python -c …`). Opening a URL via the "browser" alias and
 * launching an app without arguments stay harmless. The Rust side enforces the same rule
 * for 'safe' mode (`check_launch_policy` in src-tauri/src/hands/mod.rs).
 */
export function requiresApproval(command: CompanionCommand): boolean {
  switch (command.type) {
    case "execute_shell":
      return true;
    case "file_operation":
      return command.payload.action === "delete" || command.payload.action === "write";
    case "launch_app":
    case "launch_application": {
      const app = (command.payload.appName || "").trim().toLowerCase();
      if (nonEmptyArgs(command.payload.args).length === 0) return false;
      return !BROWSER_ALIASES.includes(app);
    }
    default:
      return false;
  }
}

/** @deprecated use requiresApproval */
export const isDestructiveCommand = requiresApproval;

/**
 * Exact, human-readable description of what will run — shown in the approval prompt.
 * Never uses the model's own `explanation` as the primary text, since that is model-written.
 */
export function describeCommandForApproval(command: CompanionCommand): string {
  switch (command.type) {
    case "execute_shell": {
      const cwd = command.payload.cwd ? ` (в ${command.payload.cwd})` : "";
      return `$ ${command.payload.command}${cwd}`;
    }
    case "launch_app":
    case "launch_application": {
      const app = (command.payload.appName || "").trim();
      const args = nonEmptyArgs(command.payload.args);
      if (TERMINAL_ALIASES.includes(app.toLowerCase())) {
        return `Терминал: $ ${args.join(" ")}`;
      }
      return `Запуск: ${[app, ...args.map((a) => JSON.stringify(a))].join(" ")}`;
    }
    case "file_operation":
      return `Файл (${command.payload.action}): ${command.payload.path}`;
    default:
      return command.type;
  }
}
