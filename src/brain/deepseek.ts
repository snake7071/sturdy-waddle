/**
 * GNU General Public License v3.0
 * Direct DeepSeek API Integration (OpenAI-compatible chat completions)
 * Supports real-time streaming, DeepSeek Reasoner thinking tokens,
 * companion tool calling, and dynamic key resolution.
 */

import { sanitizeForLLM } from "./sanitizer";
import { CompanionCommand, PermissionMode } from "../types/commands";
import { getFilteredOpenAITools } from "./tools";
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

export interface DeepSeekMessage {
  role: "system" | "user" | "assistant" | "tool";
  content?: string | any[] | null;
  reasoning_content?: string;
  tool_calls?: Array<{
    id: string;
    type: "function";
    function: {
      name: string;
      arguments: string;
    };
  }>;
  tool_call_id?: string;
}

export interface DeepSeekBrainConfig {
  modelName?: string;
  baseUrl?: string;
  userName?: string;
  persona?: string;
  systemProfile?: SystemProfile;
  maxShortTermHistoryTurns?: number;
  permissionMode?: PermissionMode;
}

export type { CommandExecutor };

export function formatDeepSeekError(err: any): string {
  if (!err) return "DeepSeek AI servers are busy. Please try again in a few seconds.";
  const rawMessage = typeof err === "string" ? err : err.message || String(err);
  let parsedMsg = rawMessage;

  const jsonMatch = rawMessage.match(/\{[\s\S]*\}/);
  if (jsonMatch) {
    try {
      const parsed = JSON.parse(jsonMatch[0]);
      if (parsed.error?.message) {
        parsedMsg = parsed.error.message;
      }
    } catch {}
  }

  const lower = parsedMsg.toLowerCase();
  if (
    lower.includes("401") ||
    lower.includes("invalid api key") ||
    lower.includes("authentication") ||
    lower.includes("unauthorized")
  ) {
    return "Неверный API ключ DeepSeek. Проверьте ключ в настройках.";
  }
  if (
    lower.includes("402") ||
    lower.includes("insufficient balance") ||
    lower.includes("payment required")
  ) {
    return "Недостаточно средств на балансе аккаунта DeepSeek. Пополните баланс на platform.deepseek.com.";
  }
  if (
    lower.includes("429") ||
    lower.includes("rate limit") ||
    lower.includes("too many requests")
  ) {
    return "Превышен лимит запросов к DeepSeek API. Попробуйте через несколько секунд.";
  }
  if (
    lower.includes("503") ||
    lower.includes("overloaded") ||
    lower.includes("server error") ||
    lower.includes("unavailable")
  ) {
    return "Серверы DeepSeek временно перегружены. Попробуйте снова через минуту.";
  }

  const clean = parsedMsg.replace(/\{.*?\}|\[.*?\]/g, "").replace(/\s+/g, " ").trim();
  return clean || "DeepSeek servers are busy. Please try again.";
}

export class DeepSeekBrain implements BrainProvider {
  private memory: ConversationMemory;
  private config: DeepSeekBrainConfig;
  private permissionMode: PermissionMode;
  private onMemoryCompactionGlitch?: (summary: string) => void;

  constructor(
    config: DeepSeekBrainConfig = {},
    onMemoryCompactionGlitch?: (summary: string) => void
  ) {
    this.config = {
      modelName: "deepseek-chat",
      baseUrl: "https://api.deepseek.com",
      maxShortTermHistoryTurns: 20,
      ...config,
    };
    this.permissionMode = config.permissionMode || readStoredPermissionMode();
    this.onMemoryCompactionGlitch = onMemoryCompactionGlitch;
    this.memory = new ConversationMemory(this.config.maxShortTermHistoryTurns || 20);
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

  public async getApiKey(): Promise<string> {
    // The .env fallback is for `npm run dev` only, so release bundles never embed a key.
    const envKey = import.meta.env.DEV ? (import.meta.env.VITE_DEEPSEEK_API_KEY as string | undefined) : "";
    const apiKey = (await getSecret("deepseek_api_key")) || (envKey || "").trim();

    if (!apiKey) {
      throw new Error("DeepSeek API key is missing. Open settings to add it.");
    }

    return apiKey;
  }

  public getModelName(): string {
    const saved = typeof window !== "undefined" ? localStorage.getItem("deepseek_model_name") : null;
    return (saved && saved.trim()) || this.config.modelName || "deepseek-chat";
  }

  public getBaseUrl(): string {
    const saved = typeof window !== "undefined" ? localStorage.getItem("deepseek_base_url") : null;
    const base = ((saved && saved.trim()) || this.config.baseUrl || "https://api.deepseek.com").replace(/\/+$/, "");
    // The API key is sent as a bearer token to this URL: refuse plain HTTP except for local servers.
    if (/^http:\/\//i.test(base) && !/^http:\/\/(localhost|127\.0\.0\.1|\[::1\])(:\d+)?(\/|$)/i.test(base)) {
      throw new Error("DeepSeek base URL must use https:// (plain http is only allowed for localhost).");
    }
    if (!/^https?:\/\//i.test(base)) {
      throw new Error(`Invalid DeepSeek base URL: ${base}`);
    }
    return base;
  }

  private async postChat(baseUrl: string, apiKey: string, payload: any): Promise<Response> {
    const response = await fetch(`${baseUrl}/chat/completions`, {
      method: "POST",
      headers: {
        "Content-Type": "application/json",
        Authorization: `Bearer ${apiKey}`,
      },
      body: JSON.stringify(payload),
    });
    if (!response.ok) {
      let errBody = "";
      try {
        errBody = await response.text();
      } catch {}
      throw new Error(formatDeepSeekError(`HTTP ${response.status}: ${errBody}`));
    }
    return response;
  }

  private summarizer(baseUrl: string, apiKey: string) {
    return async (prompt: string): Promise<string> => {
      const resp = await this.postChat(baseUrl, apiKey, {
        model: "deepseek-chat",
        messages: [{ role: "user", content: prompt }],
        max_tokens: 400,
        temperature: 0.3,
      });
      const json = await resp.json();
      return json.choices?.[0]?.message?.content || "";
    };
  }

  public async sendPrompt(
    rawPrompt: string,
    imageBase64?: string,
    onChunk?: (accumulatedText: string) => void,
    commandExecutor?: CommandExecutor,
    onThinking?: (thoughtText: string) => void
  ): Promise<SendPromptResult> {
    const apiKey = await this.getApiKey();
    const model = this.getModelName();
    const baseUrl = this.getBaseUrl();
    const isReasoner = model.includes("reasoner");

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

    let userContent: any = sanitizedPrompt;
    if (imageBase64) {
      const formattedUrl = imageBase64.startsWith("data:")
        ? imageBase64
        : `data:image/jpeg;base64,${imageBase64}`;
      userContent = [
        { type: "text", text: sanitizedPrompt },
        { type: "image_url", image_url: { url: formattedUrl } },
      ];
    }

    const currentReqMessages: DeepSeekMessage[] = [
      { role: "system", content: systemInstruction },
      ...this.memory.turns.map((t) => ({ role: t.role, content: t.text } as DeepSeekMessage)),
      { role: "user", content: userContent },
    ];

    const executeChatStream = (reqMessages: DeepSeekMessage[], allowTools: boolean) => {
      const payload: any = {
        model,
        messages: reqMessages.map((m) => {
          const item: any = { role: m.role, content: m.content ?? "" };
          if (m.tool_calls) item.tool_calls = m.tool_calls;
          if (m.tool_call_id) item.tool_call_id = m.tool_call_id;
          return item;
        }),
        stream: true,
      };
      // Reasoner models reject tools, temperature and max_tokens.
      if (!isReasoner) {
        payload.max_tokens = getMaxOutputTokens();
        payload.temperature = getTemperature();
        if (allowTools) {
          payload.tools = getFilteredOpenAITools(this.permissionMode, !!imageBase64);
        }
      }
      return this.postChat(baseUrl, apiKey, payload);
    };

    const decoder = new TextDecoder();
    /** Reads an SSE stream, reporting text/reasoning and collecting tool calls. */
    const readStream = async (response: Response, collectTools: boolean) => {
      let text = "";
      let thoughts = "";
      const toolCalls: Record<number, { id: string; type: "function"; function: { name: string; arguments: string } }> = {};
      const reader = response.body?.getReader();
      if (!reader) throw new Error("No response body received from DeepSeek API.");
      let buffer = "";
      let done = false;
      while (!done) {
        const chunk = await reader.read();
        if (chunk.done) break;
        buffer += decoder.decode(chunk.value, { stream: true });
        const lines = buffer.split("\n");
        buffer = lines.pop() || "";
        for (const line of lines) {
          const trimmed = line.trim();
          if (!trimmed || trimmed.startsWith(":")) continue;
          if (trimmed === "data: [DONE]") {
            done = true;
            break;
          }
          if (!trimmed.startsWith("data: ")) continue;
          let data: any;
          try {
            data = JSON.parse(trimmed.slice(6));
          } catch {
            continue; // partial JSON line
          }
          const delta = data.choices?.[0]?.delta;
          if (!delta) continue;
          if (delta.reasoning_content) {
            thoughts += delta.reasoning_content;
            onThinking?.(thoughts);
          }
          if (delta.content) {
            text += delta.content;
            onChunk?.(text);
          }
          if (collectTools && Array.isArray(delta.tool_calls)) {
            for (const tc of delta.tool_calls) {
              const idx = tc.index ?? 0;
              const existing = toolCalls[idx];
              if (!existing) {
                toolCalls[idx] = {
                  id: tc.id || `call_${Date.now()}_${idx}`,
                  type: "function",
                  function: { name: tc.function?.name || "", arguments: tc.function?.arguments || "" },
                };
              } else {
                if (tc.id) existing.id = tc.id;
                if (tc.function?.name) existing.function.name += tc.function.name;
                if (tc.function?.arguments) existing.function.arguments += tc.function.arguments;
              }
            }
          }
        }
      }
      return { text, toolCalls: Object.values(toolCalls) };
    };

    // Agentic loop: the model may call tools, see their results and call more tools.
    const MAX_TOOL_ITERATIONS = 5;
    const allExecutedCommands: CompanionCommand[] = [];
    let finalResponseText = "";

    for (let iteration = 1; iteration <= MAX_TOOL_ITERATIONS; iteration++) {
      let result: Awaited<ReturnType<typeof readStream>>;
      try {
        const response = await executeChatStream(currentReqMessages, true);
        result = await readStream(response, true);
      } catch (err: any) {
        console.error(`[DeepSeekBrain] Request error on iteration ${iteration}:`, err);
        if (iteration === 1 || !finalResponseText) {
          throw new Error(formatDeepSeekError(err));
        }
        break;
      }

      if (result.text.trim()) {
        finalResponseText = result.text.trim();
      }
      if (result.toolCalls.length === 0 || !commandExecutor) {
        break;
      }

      currentReqMessages.push({
        role: "assistant",
        content: result.text.trim() || null,
        tool_calls: result.toolCalls,
      });

      // Every tool call gets exactly one response with its own id, even unknown tools.
      let capturedScreenshot: string | null = null;
      for (const tc of result.toolCalls) {
        let argsObj: any = {};
        try {
          argsObj = JSON.parse(tc.function.arguments || "{}");
        } catch {
          console.warn("[DeepSeekBrain] Malformed tool arguments:", tc.function.arguments);
        }
        const cmd = mapFunctionCallToCommand(tc.function.name, argsObj);
        let response: { success: boolean; output: string };
        if (!cmd) {
          response = unsupportedToolResult(tc.function.name);
        } else {
          allExecutedCommands.push(cmd);
          try {
            const execRes = await commandExecutor(cmd);
            let output = execRes.output;
            if (cmd.type === "capture_screen" && execRes.success && output.includes("base64,")) {
              capturedScreenshot = output;
              output = "Снимок экрана сделан и прикреплён следующим сообщением.";
            }
            response = { success: execRes.success, output: sanitizeToolOutput(output) };
          } catch (err: any) {
            response = { success: false, output: sanitizeToolOutput(err?.message || String(err)) };
          }
        }
        currentReqMessages.push({ role: "tool", tool_call_id: tc.id, content: JSON.stringify(response) });
      }

      if (capturedScreenshot) {
        currentReqMessages.push({
          role: "user",
          content: [
            { type: "text", text: "Вот снимок экрана, который был только что захвачен. Изучи его и ответь на мой вопрос." },
            { type: "image_url", image_url: { url: capturedScreenshot } },
          ],
        });
      }

      // Out of tool rounds: one last pass without tools so the model summarizes what it found.
      if (iteration === MAX_TOOL_ITERATIONS) {
        try {
          const response = await executeChatStream(currentReqMessages, false);
          const last = await readStream(response, false);
          if (last.text.trim()) finalResponseText = last.text.trim();
        } catch (e) {
          console.warn("[DeepSeekBrain] Error in final summary stream:", e);
        }
      }
    }

    const finalResponse = finalResponseText || fallbackReply(allExecutedCommands);

    this.memory.commit(sanitizedPrompt, finalResponse);
    this.memory.scheduleCompaction(this.summarizer(baseUrl, apiKey));

    return { responseText: finalResponse, toolCalls: allExecutedCommands };
  }

  /**
   * Tests connection to DeepSeek API with a fast lightweight ping
   */
  public static async testConnection(
    apiKey: string,
    modelName?: string,
    baseUrl?: string
  ): Promise<{ success: boolean; message: string; latencyMs?: number }> {
    const trimmedKey = (apiKey || "").trim();
    if (!trimmedKey) {
      return { success: false, message: "API ключ DeepSeek не указан." };
    }
    const model = (modelName || "deepseek-chat").trim();
    const base = ((baseUrl || "https://api.deepseek.com").trim()).replace(/\/+$/, "");

    const startTime = Date.now();
    try {
      const response = await fetch(`${base}/chat/completions`, {
        method: "POST",
        headers: {
          "Content-Type": "application/json",
          Authorization: `Bearer ${trimmedKey}`,
        },
        body: JSON.stringify({
          model,
          messages: [{ role: "user", content: "ping" }],
          max_tokens: 2,
        }),
      });

      const latencyMs = Date.now() - startTime;

      if (!response.ok) {
        let errText = "";
        try {
          errText = await response.text();
        } catch {}
        return {
          success: false,
          message: formatDeepSeekError(`HTTP ${response.status}: ${errText}`),
        };
      }

      return {
        success: true,
        message: `Подключение к DeepSeek успешно! Задержка: ${latencyMs}ms (${model})`,
        latencyMs,
      };
    } catch (err: any) {
      return {
        success: false,
        message: formatDeepSeekError(err),
      };
    }
  }
}
