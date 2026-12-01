/**
 * GNU General Public License v3.0
 * Text-to-Speech providers.
 *
 * Three interchangeable backends behind one `TTSProvider` interface:
 *  - "piper":      local voice library — Piper neural voices and character voices
 *                  (Piper + RVC) synthesized in Rust, played via Web Audio.
 *  - "system":     offline OS voice (espeak-ng/spd-say, `say`, SAPI) — robotic fallback.
 *  - "web-speech": the WebView's built-in SpeechSynthesis API (zero setup).
 */

import { isTauriRuntime, type TTSProviderId, type VoiceSettings } from "./settings";
import { voiceApi, DEFAULT_VOICE_ID } from "./registry";
import { playClip, stopPlayback } from "./player";

export interface TTSVoice {
  uri: string;
  name: string;
  lang: string;
  /** True when the voice belongs to the native OS engine. */
  system?: boolean;
}

export interface TTSProvider {
  readonly id: TTSProviderId;
  /** Returns true when this backend can actually produce audio right now. */
  isAvailable(): Promise<boolean>;
  /** Lists selectable voices (may be empty for the native backend). */
  listVoices(): Promise<TTSVoice[]>;
  /** Speaks the given text and resolves when playback finishes (or is cancelled). */
  speak(text: string, settings: VoiceSettings): Promise<void>;
  /** Stops any speech in progress. */
  stop(): void;
}

// ---------------------------------------------------------------------------
// Web Speech API backend
// ---------------------------------------------------------------------------

function getSpeechSynthesis(): SpeechSynthesis | null {
  if (typeof window === "undefined") return null;
  const synth = window.speechSynthesis;
  return synth && typeof window.SpeechSynthesisUtterance !== "undefined" ? synth : null;
}

/** Waits up to `timeoutMs` for the voice list, which loads asynchronously in most browsers. */
function loadVoices(synth: SpeechSynthesis, timeoutMs = 1500): Promise<SpeechSynthesisVoice[]> {
  return new Promise((resolve) => {
    const existing = synth.getVoices();
    if (existing.length > 0) {
      resolve(existing);
      return;
    }

    let settled = false;
    const finish = () => {
      if (settled) return;
      settled = true;
      synth.removeEventListener("voiceschanged", finish);
      resolve(synth.getVoices());
    };

    synth.addEventListener("voiceschanged", finish);
    setTimeout(finish, timeoutMs);
  });
}

export class WebSpeechTTS implements TTSProvider {
  public readonly id: TTSProviderId = "web-speech";
  private availability: Promise<boolean> | null = null;

  public isAvailable(): Promise<boolean> {
    if (!this.availability) {
      this.availability = (async () => {
        const synth = getSpeechSynthesis();
        if (!synth) return false;
        const voices = await loadVoices(synth);
        return voices.length > 0;
      })();
    }
    return this.availability;
  }

  public async listVoices(): Promise<TTSVoice[]> {
    const synth = getSpeechSynthesis();
    if (!synth) return [];
    const voices = await loadVoices(synth);
    return voices.map((v) => ({ uri: v.voiceURI, name: v.name, lang: v.lang }));
  }

  public speak(text: string, settings: VoiceSettings): Promise<void> {
    const synth = getSpeechSynthesis();
    if (!synth) return Promise.resolve();

    const trimmed = text.trim();
    if (!trimmed) return Promise.resolve();

    try {
      synth.cancel();
    } catch {
      /* ignore */
    }

    return new Promise<void>((resolve) => {
      let done = false;
      const finish = () => {
        if (done) return;
        done = true;
        resolve();
      };

      const utterance = new SpeechSynthesisUtterance(trimmed);
      utterance.rate = settings.rate;
      utterance.pitch = settings.pitch;
      utterance.volume = settings.volume;

      if (settings.voiceURI) {
        const match = synth.getVoices().find((v) => v.voiceURI === settings.voiceURI);
        if (match) {
          utterance.voice = match;
          utterance.lang = match.lang;
        }
      }

      utterance.onend = finish;
      utterance.onerror = finish;

      try {
        synth.speak(utterance);
      } catch (err) {
        console.warn("[WebSpeechTTS] speak failed:", err);
        finish();
      }
    });
  }

  public stop(): void {
    const synth = getSpeechSynthesis();
    if (!synth) return;
    try {
      synth.cancel();
    } catch {
      /* ignore */
    }
  }
}

// ---------------------------------------------------------------------------
// Native OS backend (Rust IPC)
// ---------------------------------------------------------------------------

export class SystemTTS implements TTSProvider {
  public readonly id: TTSProviderId = "system";

  public async isAvailable(): Promise<boolean> {
    if (!isTauriRuntime()) return false;
    try {
      const { invoke } = await import("@tauri-apps/api/core");
      return await invoke<boolean>("tts_available");
    } catch {
      return false;
    }
  }

  public async listVoices(): Promise<TTSVoice[]> {
    return [{ uri: "system-default", name: "Системный голос (OS)", lang: "", system: true }];
  }

  public async speak(text: string, settings: VoiceSettings): Promise<void> {
    const trimmed = text.trim();
    if (!trimmed) return;
    const { invoke } = await import("@tauri-apps/api/core");
    await invoke("tts_speak", {
      text: trimmed,
      rate: settings.rate,
      pitch: settings.pitch,
      volume: settings.volume,
    });
  }

  public stop(): void {
    if (!isTauriRuntime()) return;
    import("@tauri-apps/api/core")
      .then(({ invoke }) => invoke("tts_stop").catch(() => {}))
      .catch(() => {});
  }
}

// ---------------------------------------------------------------------------
// Local voice library: Piper neural voices + character voices (Piper → RVC)
// ---------------------------------------------------------------------------

/**
 * Synthesis (`voice_synthesize` → clip token) and playback (`voice_play`) both
 * run in Rust but are separate calls, so the engine can synthesize the next
 * sentence while the current one plays, and knows exactly when speech ends.
 */
export class LocalVoiceTTS implements TTSProvider {
  public readonly id: TTSProviderId = "piper";

  public async isAvailable(): Promise<boolean> {
    if (!isTauriRuntime()) return false;
    try {
      return await voiceApi.piperAvailable();
    } catch {
      return false;
    }
  }

  public async listVoices(): Promise<TTSVoice[]> {
    if (!isTauriRuntime()) return [];
    try {
      const voices = await voiceApi.list();
      return voices.map((v) => ({ uri: v.id, name: v.name, lang: v.lang }));
    } catch {
      return [];
    }
  }

  /** Synthesizes one line without playing it; returns a clip token. */
  public prepare(text: string, settings: VoiceSettings): Promise<string> {
    return voiceApi.synthesize(settings.voiceURI ?? DEFAULT_VOICE_ID, text, settings.rate);
  }

  public play(clip: string, settings: VoiceSettings): Promise<void> {
    return playClip(clip, settings.volume);
  }

  public async speak(text: string, settings: VoiceSettings): Promise<void> {
    const trimmed = text.trim();
    if (!trimmed) return;
    await this.play(await this.prepare(trimmed, settings), settings);
  }

  public stop(): void {
    stopPlayback();
  }
}

// ---------------------------------------------------------------------------
// Factory
// ---------------------------------------------------------------------------

const webSpeechProvider = new WebSpeechTTS();
const systemProvider = new SystemTTS();
const piperProvider = new LocalVoiceTTS();

const PROVIDER_REGISTRY: Record<TTSProviderId, TTSProvider> = {
  piper: piperProvider,
  system: systemProvider,
  "web-speech": webSpeechProvider,
};

/** Returns the provider configured by the user (no availability probing). */
export function resolveTTSProvider(settings: VoiceSettings): TTSProvider {
  return PROVIDER_REGISTRY[settings.provider] ?? piperProvider;
}

/** Providers in fallback order: the configured one first, then the best alternatives. */
export function orderedTTSProviders(settings: VoiceSettings): TTSProvider[] {
  const primary = resolveTTSProvider(settings);
  const preferred: TTSProviderId[] = ["piper", "system", "web-speech"];
  const result: TTSProvider[] = [primary];
  const seen = new Set<TTSProviderId>([primary.id]);

  for (const id of preferred) {
    if (!seen.has(id)) {
      seen.add(id);
      result.push(PROVIDER_REGISTRY[id]);
    }
  }

  return result;
}

/** Convenience helper for the dashboard voice picker. */
export async function listWebSpeechVoices(): Promise<TTSVoice[]> {
  return webSpeechProvider.listVoices();
}

/** Convenience helpers for the local voice library. */
export async function listLocalVoices(): Promise<TTSVoice[]> {
  return piperProvider.listVoices();
}

export async function isPiperAvailable(): Promise<boolean> {
  return piperProvider.isAvailable();
}

export { webSpeechProvider, systemProvider, piperProvider };
