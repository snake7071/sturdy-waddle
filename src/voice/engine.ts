/**
 * GNU General Public License v3.0
 * VoiceEngine — the single entry point used by the UI to speak model replies.
 *
 * Responsibilities:
 *  - read the live voice settings on every call (no stale closures),
 *  - clean Markdown/code out of the text before speaking,
 *  - split long replies into sentence-sized chunks,
 *  - pick the configured TTS backend and fall back to the other one,
 *  - interrupt the previous line when a new one arrives,
 *  - expose a "speaking" signal so the mascot can react.
 */

import { getVoiceSettings, type VoiceSettings } from "./settings";
import { orderedTTSProviders, LocalVoiceTTS, type TTSProvider } from "./tts";
import { discardClips } from "./player";

/** Removes Markdown, code blocks and bare URLs so the text reads naturally aloud. */
function cleanForSpeech(text: string): string {
  return text
    .replace(/```[\s\S]*?```/g, " ")
    .replace(/`([^`]+)`/g, "$1")
    .replace(/!\[[^\]]*\]\([^)]*\)/g, " ")
    .replace(/\[([^\]]+)\]\([^)]*\)/g, "$1")
    .replace(/https?:\/\/\S+/g, " ")
    .replace(/<[^>]+>/g, " ")
    .replace(/[*_#>~|]/g, " ")
    .replace(/\s+/g, " ")
    .trim();
}

/** Splits a long line into chunks on sentence boundaries (with a hard word split). */
function chunkForSpeech(text: string, maxChars = 220): string[] {
  const sentences = text
    .split(/(?<=[.!?…;:])\s+/)
    .map((s) => s.trim())
    .filter(Boolean);

  const chunks: string[] = [];
  let current = "";

  const flush = () => {
    if (current.trim()) chunks.push(current.trim());
    current = "";
  };

  for (const sentence of sentences) {
    if (!current) {
      current = sentence;
    } else if (current.length + 1 + sentence.length <= maxChars) {
      current = `${current} ${sentence}`;
    } else {
      flush();
      current = sentence;
    }

    // A single sentence can still exceed the limit (long unpunctuated text).
    while (current.length > maxChars) {
      const cut = current.lastIndexOf(" ", maxChars);
      const idx = cut > 40 ? cut : maxChars;
      chunks.push(current.slice(0, idx).trim());
      current = current.slice(idx).trim();
    }
  }

  flush();
  return chunks;
}

/**
 * Splits a reply for pipelined synthesis. The first chunk is just the first
 * sentence so the voice starts quickly; later chunks stay sentence-sized
 * because character voices (RVC on CPU) synthesize at roughly real-time speed —
 * chunk N+1 is only ready in time if it isn't much longer than chunk N.
 */
export function planSpeechChunks(text: string): string[] {
  const sentences = chunkForSpeech(text, 120);
  if (sentences.length === 0) return [];
  const [head, ...tail] = text.split(/(?<=[.!?…])\s+/);
  // A very short opener ("Хорошо!") is merged with the next sentence.
  let first = head?.trim() ?? "";
  let restText = tail.join(" ");
  if (first.length < 20 && tail.length > 0) {
    first = `${first} ${tail[0]}`.trim();
    restText = tail.slice(1).join(" ");
  }
  if (!first || first.length > 160) return sentences;
  return [first, ...chunkForSpeech(restText, 120)];
}

export class VoiceEngine {
  private speaking = false;
  private generation = 0;
  private currentProvider: TTSProvider | null = null;
  private lastError: string | null = null;
  private listeners = new Set<(speaking: boolean) => void>();

  /** Subscribe to speaking start/stop. Returns an unsubscribe function. */
  public onSpeakingChange(listener: (speaking: boolean) => void): () => void {
    this.listeners.add(listener);
    return () => {
      this.listeners.delete(listener);
    };
  }

  public isSpeaking(): boolean {
    return this.speaking;
  }

  private setSpeaking(value: boolean): void {
    if (this.speaking === value) return;
    this.speaking = value;
    for (const listener of this.listeners) {
      try {
        listener(value);
      } catch (err) {
        console.warn("[VoiceEngine] speaking listener failed:", err);
      }
    }
  }

  /** Cancels any in-flight speech and invalidates the current queue. */
  public stop(): void {
    this.generation++;
    if (this.currentProvider) {
      this.currentProvider.stop();
      this.currentProvider = null;
    }
    this.setSpeaking(false);
  }

  /** Speaks an assistant reply, honoring the enabled/autoSpeak settings. */
  public async speakReply(text: string): Promise<boolean> {
    const settings = getVoiceSettings();
    if (!settings.enabled || !settings.autoSpeak) return false;
    return this.speakWith(settings, text);
  }

  /** Speaks text on demand (dashboard "test voice"), ignoring autoSpeak. */
  public async speakPreview(text: string): Promise<boolean> {
    const settings = getVoiceSettings();
    if (!settings.enabled) return false;
    return this.speakWith(settings, text);
  }

  /** Last playback error, if the most recent attempt failed. */
  public getLastError(): string | null {
    return this.lastError;
  }

  private async speakWith(settings: VoiceSettings, text: string): Promise<boolean> {
    const cleaned = cleanForSpeech(text);
    if (!cleaned) return false;

    this.lastError = null;

    // Interrupt the previous line and take a fresh generation token.
    this.stop();
    const gen = this.generation;

    for (const provider of orderedTTSProviders(settings)) {
      if (gen !== this.generation) return false;

      const available = await provider.isAvailable().catch(() => false);
      if (gen !== this.generation) return false;
      if (!available) continue;

      // Local voices: synthesize sentence N+1 while sentence N plays, so long
      // replies start after the first sentence instead of after the whole text.
      if (provider instanceof LocalVoiceTTS) {
        const outcome = await this.speakPipelined(provider, settings, cleaned, gen);
        if (outcome !== "failed") return outcome === "spoke";
        continue; // nothing was played — try the next backend
      }

      // The native backend plays one utterance at a time and interrupts itself,
      // so send the whole reply as a single line. Web Speech resolves per chunk,
      // which lets long answers start sooner.
      const chunks = provider.id === "system" ? [cleaned] : chunkForSpeech(cleaned);
      if (chunks.length === 0) return false;

      this.currentProvider = provider;
      this.setSpeaking(true);

      let spoke = false;
      let failed = false;

      for (const chunk of chunks) {
        if (gen !== this.generation) break;
        try {
          await provider.speak(chunk, settings);
          spoke = true;
        } catch (err) {
          this.lastError = err instanceof Error ? err.message : String(err);
          console.warn(`[VoiceEngine] ${provider.id} failed:`, err);
          failed = true;
          break;
        }
      }

      // A newer request superseded this one: leave state to that request.
      if (gen !== this.generation) return spoke;

      if (!failed || spoke) {
        this.currentProvider = null;
        this.setSpeaking(false);
        return spoke;
      }

      // The provider failed before producing any audio — try the next backend.
      this.currentProvider = null;
      this.setSpeaking(false);
    }

    if (!this.lastError) {
      this.lastError =
        "Нет доступного голоса. Откройте вкладку «Голоса» и установите Piper.";
    }
    return false;
  }

  /**
   * Plays `text` with a local voice, sentence by sentence, preparing the next
   * sentence while the current one plays. Returns "failed" only when nothing
   * could be played (so the caller can fall back to another backend).
   */
  private async speakPipelined(
    provider: LocalVoiceTTS,
    settings: VoiceSettings,
    text: string,
    gen: number
  ): Promise<"spoke" | "silent" | "failed"> {
    const chunks = planSpeechChunks(text);
    if (chunks.length === 0) return "silent";

    this.currentProvider = provider;
    let spoke = false;
    let next: Promise<string> = provider.prepare(chunks[0], settings);
    // Interrupted mid-reply: free the clip prepared for the next sentence.
    const dropNext = () => next.then((clip) => discardClips([clip])).catch(() => {});

    for (let i = 0; i < chunks.length; i++) {
      let clip: string;
      try {
        clip = await next;
      } catch (err) {
        this.lastError = err instanceof Error ? err.message : String(err);
        console.warn("[VoiceEngine] local voice failed:", err);
        if (gen === this.generation) {
          this.currentProvider = null;
          this.setSpeaking(false);
        }
        return spoke ? "spoke" : "failed";
      }
      if (gen !== this.generation) {
        discardClips([clip]);
        return spoke ? "spoke" : "silent";
      }

      const hasNext = i + 1 < chunks.length;
      if (hasNext) {
        next = provider.prepare(chunks[i + 1], settings);
        next.catch(() => {}); // handled when awaited; avoid unhandled-rejection noise
      }
      this.setSpeaking(true);
      try {
        await provider.play(clip, settings);
      } catch (err) {
        this.lastError = err instanceof Error ? err.message : String(err);
        console.warn("[VoiceEngine] playback failed:", err);
        if (hasNext) void dropNext();
        if (gen === this.generation) {
          this.currentProvider = null;
          this.setSpeaking(false);
        }
        return spoke ? "spoke" : "failed";
      }
      spoke = true;
      if (gen !== this.generation) {
        if (hasNext) void dropNext();
        return "spoke";
      }
    }

    this.currentProvider = null;
    this.setSpeaking(false);
    return spoke ? "spoke" : "silent";
  }

  public dispose(): void {
    this.stop();
    this.listeners.clear();
  }
}

let singleton: VoiceEngine | null = null;

/** Shared engine instance for the whole window. */
export function getVoiceEngine(): VoiceEngine {
  if (!singleton) singleton = new VoiceEngine();
  return singleton;
}
