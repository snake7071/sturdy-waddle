/**
 * GNU General Public License v3.0
 * Direct Client-to-API Gemini Integration via official @google/genai SDK
 * Real-time streaming with Thinking Mode (Chain-of-Thought reasoning) and strict 3-step Tool Calling.
 */

import { GoogleGenAI } from "@google/genai";
import { sanitizeForLLM } from "./sanitizer";
import { CompanionCommand, PermissionMode } from "../types/commands";
import { getFilteredGeminiTools } from "./tools";
import { BrainProvider, CommandExecutor, SendPromptResult } from "./provider";
import { getTemperature, getMaxOutputTokens } from "./settings";
import { getSecret } from "./secrets";
import {
  ChatLogMessage,
  ConversationMemory,
  SystemProfile,
  buildSystemPrompt,
  fallbackReply,
  fetchMemoryContext,
  mapFunctionCallToCommand,
  readStoredPermissionMode,
  sanitizeToolOutput,
  unsupportedToolResult,
} from "./common";

export type { SystemProfile };

const DEFAULT_MODEL = "gemini-3.5-flash";
const FALLBACK_MODEL = "gemini-3.1-flash-lite";
/** How long the primary model may take to start streaming before we switch to the fallback. */
const PRIMARY_START_TIMEOUT_MS = 6000;

function isAuthError(err: any): boolean {
  const text = `${err?.status ?? ""} ${err?.code ?? ""} ${err?.message ?? err ?? ""}`.toLowerCase();
  return (
    text.includes("api key") ||
    text.includes("401") ||
    text.includes("403") ||
    text.includes("unauthenticated") ||
    text.includes("permission_denied")
  );
}

function readThinkingBudget(fallback: number): number {
  const raw = typeof window !== "undefined" ? localStorage.getItem("gemini_thinking_budget") : null;
  const parsed = raw !== null ? parseInt(raw, 10) : NaN;
  if (!Number.isFinite(parsed)) return fallback;
  if (parsed < 0) return -1; // -1 = dynamic thinking
  return Math.min(parsed, 24576);
}

function readModelName(fallback: string): string {
  if (typeof window === "undefined") return fallback;
  let stored = localStorage.getItem("gemini_model_name");
  // Retired model generations are migrated to the current default.
  if (stored && (stored.includes("2.0") || stored.includes("2.5"))) {
    stored = DEFAULT_MODEL;
    try {
      localStorage.setItem("gemini_model_name", DEFAULT_MODEL);
    } catch {}
  }
  return (stored && stored.trim()) || fallback;
}

export interface BrainPart {
  text?: string;
  inlineData?: {
    mimeType: string;
    data: string;
  };
  functionCall?: {
    id?: string;
    name: string;
    args: Record<string, any>;
  };
  functionResponse?: {
    id?: string;
    name: string;
    response: Record<string, any>;
  };
}

export interface BrainTurn {
  role: "user" | "model";
  parts: BrainPart[];
}

export interface BrainConfig {
  modelName?: string;
  userName?: string;
  persona?: string;
  systemProfile?: SystemProfile;
  thinkingBudget?: number;
  maxShortTermHistoryTurns?: number;
  permissionMode?: PermissionMode;
}

export type { CommandExecutor };

/**
 * Extracts a human-friendly message from Gemini API errors, preventing raw JSON dumps.
 */
function formatGeminiError(err: any): string {
  if (!err) return "Google AI servers are overloaded. Please try again in a few seconds.";

  const rawMessage = typeof err === "string" ? err : err.message || String(err);
  let errorCode: number | undefined = err.status || err.code;
  let statusText: string | undefined = err.statusText;
  let parsedMsg = rawMessage;

  // Attempt to parse embedded JSON payload
  const jsonMatch = rawMessage.match(/\{[\s\S]*\}/);
  if (jsonMatch) {
    try {
      const parsed = JSON.parse(jsonMatch[0]);
      if (parsed.error) {
        errorCode = parsed.error.code || errorCode;
        statusText = parsed.error.status || statusText;
        parsedMsg = parsed.error.message || parsedMsg;
      }
    } catch {
      // ignore JSON parse failure
    }
  }

  const combined = `${errorCode ?? ""} ${statusText ?? ""} ${parsedMsg} ${rawMessage}`.toLowerCase();

  if (
    combined.includes("503") ||
    combined.includes("overloaded") ||
    combined.includes("high demand") ||
    combined.includes("unavailable")
  ) {
    return "Google AI servers are overloaded. Please try again in a few seconds.";
  }

  if (
    combined.includes("429") ||
    combined.includes("resource_exhausted") ||
    combined.includes("quota")
  ) {
    return "Достигнут суточный лимит запросов Gemini API. Попробуйте модель gemini-3.5-flash или gemini-3.1-flash-lite.";
  }

  if (
    combined.includes("401") ||
    combined.includes("403") ||
    combined.includes("unauthenticated") ||
    combined.includes("permission_denied") ||
    combined.includes("api key not valid")
  ) {
    return "Invalid or unauthorized API key.";
  }

  if (combined.includes("abort") || combined.includes("cancelled")) {
    return "Request was cancelled.";
  }

  // Strip JSON brackets and trim
  const clean = parsedMsg.replace(/\{.*?\}|\[.*?\]/g, "").replace(/\s+/g, " ").trim();
  return clean || "Google AI servers are overloaded. Please try again in a few seconds.";
}

export class GeminiBrain implements BrainProvider {
  private memory: ConversationMemory;
  private config: BrainConfig;
  private permissionMode: PermissionMode;
  private onMemoryCompactionGlitch?: (summary: string) => void;

  constructor(
    config: BrainConfig = {},
    onMemoryCompactionGlitch?: (summary: string) => void
  ) {
    this.config = {
      modelName: DEFAULT_MODEL,
      thinkingBudget: 1024,
      maxShortTermHistoryTurns: 25,
      ...config,
    };
    this.permissionMode = config.permissionMode || readStoredPermissionMode();
    this.onMemoryCompactionGlitch = onMemoryCompactionGlitch;
    this.memory = new ConversationMemory(this.config.maxShortTermHistoryTurns || 25);
  }

  public clearHistory(): void {
    this.memory.clear();
  }

  public syncHistory(messages: ChatLogMessage[]): void {
    this.memory.sync(messages);
  }

  public setPermissionMode(mode: PermissionMode): void {
    this.permissionMode = mode;
  }

  public getPermissionMode(): PermissionMode {
    return this.permissionMode;
  }

  public setSystemProfile(profile: SystemProfile): void {
    this.config.systemProfile = profile;
  }

  /**
   * Tests connection to Gemini API with a lightweight ping
   */
  public static async testConnection(
    apiKey: string,
    modelName?: string
  ): Promise<{ success: boolean; message: string; latencyMs?: number }> {
    const trimmed = (apiKey || "").trim();
    if (!trimmed) {
      return { success: false, message: "API ключ Google Gemini не указан." };
    }
    const model = (modelName || "gemini-3.5-flash").trim();
    const startTime = Date.now();
    try {
      const client = new GoogleGenAI({ apiKey: trimmed });
      await client.models.generateContent({
        model,
        contents: "ping",
        config: { maxOutputTokens: 2 },
      });
      const latencyMs = Date.now() - startTime;
      return {
        success: true,
        message: `Подключение к Gemini успешно! Задержка: ${latencyMs}ms (${model})`,
        latencyMs,
      };
    } catch (err: any) {
      const formatted = formatGeminiError(err);
      return { success: false, message: formatted };
    }
  }

  /**
   * Dynamic getter that resolves the Gemini client on demand.
   * Priority: OS credential store -> VITE_GEMINI_API_KEY (dev builds only, so release
   * bundles never embed a key).
   */
  public async getGeminiClient(): Promise<GoogleGenAI> {
    const envKey = import.meta.env.DEV ? (import.meta.env.VITE_GEMINI_API_KEY as string | undefined) : "";
    const apiKey = (await getSecret("gemini_api_key")) || (envKey || "").trim();

    if (!apiKey) {
      throw new Error("Gemini API key is missing. Click the settings gear to add it.");
    }

    return new GoogleGenAI({ apiKey });
  }

  /**
   * Sends a prompt with streaming, thinking, and an agentic tool loop.
   */
  public async sendPrompt(
    rawPrompt: string,
    imageBase64?: string,
    onChunk?: (accumulatedText: string) => void,
    commandExecutor?: CommandExecutor,
    onThinking?: (thoughtText: string) => void
  ): Promise<SendPromptResult> {
    const ai = await this.getGeminiClient();
    const sanitizedPrompt = sanitizeForLLM(rawPrompt);

    // Finish a compaction started after the previous reply (normally already done).
    if (this.memory.isCompacting) this.onMemoryCompactionGlitch?.("Уплотняю память...");
    await this.memory.settle();
    const memoryContext = await fetchMemoryContext(sanitizedPrompt);

    const systemInstruction = buildSystemPrompt({
      profile: this.config.systemProfile,
      userName: this.config.userName,
      configPersona: this.config.persona,
      permissionMode: this.permissionMode,
      memoryContext,
      conversationSummary: this.memory.summary,
    });

    const currentParts: BrainPart[] = [{ text: sanitizedPrompt }];
    if (imageBase64) {
      const mimeType = imageBase64.startsWith("data:image/png") ? "image/png" : "image/jpeg";
      currentParts.push({
        inlineData: { mimeType, data: imageBase64.replace(/^data:image\/\w+;base64,/, "") },
      });
    }

    const currentConversation: BrainTurn[] = [
      ...this.memory.turns.map(
        (t): BrainTurn => ({ role: t.role === "user" ? "user" : "model", parts: [{ text: t.text }] })
      ),
      { role: "user", parts: currentParts },
    ];

    const primaryModel = readModelName(this.config.modelName || DEFAULT_MODEL);
    const thinkingBudget = readThinkingBudget(this.config.thinkingBudget ?? 1024);

    const buildStreamConfig = (model: string, allowTools: boolean, abortSignal?: AbortSignal) => {
      const cfg: any = {
        systemInstruction,
        temperature: getTemperature(),
        maxOutputTokens: getMaxOutputTokens(),
      };
      if (abortSignal) cfg.abortSignal = abortSignal;
      if (allowTools) {
        cfg.tools = [{ functionDeclarations: getFilteredGeminiTools(this.permissionMode, !!imageBase64) as any }];
      }
      if (thinkingBudget !== 0 && !model.includes("flash-lite")) {
        cfg.thinkingConfig = { thinkingBudget, includeThoughts: true };
      }
      return cfg;
    };

    const startStream = async (contents: BrainTurn[], allowTools: boolean) => {
      const controller = new AbortController();
      let timer: ReturnType<typeof setTimeout> | undefined;
      try {
        const timeout = new Promise<never>((_, reject) => {
          timer = setTimeout(() => {
            controller.abort();
            reject(new Error("Primary model connection timeout"));
          }, PRIMARY_START_TIMEOUT_MS);
        });
        return await Promise.race([
          ai.models.generateContentStream({
            model: primaryModel,
            contents: contents as any,
            config: buildStreamConfig(primaryModel, allowTools, controller.signal),
          }),
          timeout,
        ]);
      } catch (err: any) {
        // A bad key fails on every model; only overload/timeouts warrant the fallback.
        if (isAuthError(err) || primaryModel === FALLBACK_MODEL) throw err;
        controller.abort();
        console.warn(`[GeminiBrain] Primary model (${primaryModel}) failed:`, err?.message, `→ ${FALLBACK_MODEL}`);
        return await ai.models.generateContentStream({
          model: FALLBACK_MODEL,
          contents: contents as any,
          config: buildStreamConfig(FALLBACK_MODEL, allowTools),
        });
      } finally {
        if (timer) clearTimeout(timer);
      }
    };

    /** Consumes a stream, reporting text/thoughts and collecting function calls. */
    const readStream = async (stream: AsyncIterable<any>) => {
      let text = "";
      const calls: Array<{ id?: string; name: string; args: Record<string, any> }> = [];
      const seen = new Set<string>();
      const modelParts: any[] = [];
      for await (const chunk of stream) {
        let chunkText = "";
        const parts = chunk.candidates?.[0]?.content?.parts;
        if (parts) {
          for (const part of parts) {
            // Keep the raw parts (incl. thoughtSignature on function calls) to replay them.
            if (part.functionCall || (part.text && !part.thought)) modelParts.push(part);
            if (part.thought) {
              if (part.text) onThinking?.(part.text);
            } else if (part.text) {
              chunkText += part.text;
            }
          }
        } else if (chunk.text) {
          chunkText = chunk.text;
        }
        if (chunkText) {
          text += chunkText;
          onChunk?.(text);
        }
        for (const fc of chunk.functionCalls || []) {
          if (!fc.name) continue;
          const key = `${fc.id || ""}:${fc.name}:${JSON.stringify(fc.args || {})}`;
          if (seen.has(key)) continue;
          seen.add(key);
          calls.push({ id: fc.id, name: fc.name, args: fc.args || {} });
        }
      }
      return { text, calls, modelParts };
    };

    const MAX_TOOL_ITERATIONS = 5;
    const allExecutedCommands: CompanionCommand[] = [];
    let finalText = "";

    for (let iteration = 1; iteration <= MAX_TOOL_ITERATIONS; iteration++) {
      let result: Awaited<ReturnType<typeof readStream>>;
      try {
        result = await readStream(await startStream(currentConversation, true));
      } catch (err: any) {
        console.error(`[GeminiBrain] Request error on iteration ${iteration}:`, err);
        if (iteration === 1 || !finalText) {
          throw new Error(formatGeminiError(err));
        }
        break;
      }

      if (result.text.trim()) {
        finalText = result.text.trim();
      }
      if (result.calls.length === 0 || !commandExecutor) {
        break;
      }

      // Every function call gets exactly one functionResponse, matched by id and name.
      const toolResponses: BrainPart[] = [];
      for (const fc of result.calls) {
        const cmd = mapFunctionCallToCommand(fc.name, fc.args);
        let response: { success: boolean; output: string };
        let attachedImage: string | null = null;
        if (!cmd) {
          response = unsupportedToolResult(fc.name);
        } else {
          allExecutedCommands.push(cmd);
          try {
            const execResult = await commandExecutor(cmd);
            let output = execResult.output;
            if (cmd.type === "capture_screen" && execResult.success && output.includes("base64,")) {
              attachedImage = output.replace(/^data:image\/\w+;base64,/, "");
              output = "Снимок экрана получен и прикреплён.";
            }
            response = { success: execResult.success, output: sanitizeToolOutput(output) };
          } catch (err: any) {
            response = { success: false, output: sanitizeToolOutput(err?.message || String(err)) };
          }
        }
        toolResponses.push({ functionResponse: { id: fc.id, name: fc.name, response } });
        if (attachedImage) {
          toolResponses.push({ inlineData: { mimeType: "image/jpeg", data: attachedImage } });
        }
      }

      currentConversation.push({
        role: "model",
        parts:
          result.modelParts.length > 0
            ? result.modelParts
            : [
                ...(result.text ? [{ text: result.text }] : []),
                ...result.calls.map((fc) => ({ functionCall: { id: fc.id, name: fc.name, args: fc.args } })),
              ],
      });
      currentConversation.push({ role: "user", parts: toolResponses });

      // Out of tool rounds: one last pass without tools so the model summarizes what it found.
      if (iteration === MAX_TOOL_ITERATIONS) {
        try {
          const last = await readStream(await startStream(currentConversation, false));
          if (last.text.trim()) finalText = last.text.trim();
        } catch (finalErr) {
          console.warn("[GeminiBrain] Error in final summary stream:", finalErr);
        }
      }
    }

    const finalResponse = finalText || fallbackReply(allExecutedCommands);

    this.memory.commit(sanitizedPrompt, finalResponse);
    this.memory.scheduleCompaction(async (prompt) => {
      const resp = await ai.models.generateContent({
        model: FALLBACK_MODEL,
        contents: prompt,
        config: { maxOutputTokens: 400, temperature: 0.3 },
      });
      return resp.text || "";
    });

    return { responseText: finalResponse, toolCalls: allExecutedCommands };
  }
}
