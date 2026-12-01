/**
 * GNU General Public License v3.0
 * Voice settings (TTS + STT) persisted in localStorage and shared across windows.
 */

export type TTSProviderId = "piper" | "system" | "web-speech";

export interface VoiceSettings {
  /** Master switch: when false the mascot stays silent. */
  enabled: boolean;
  /** Automatically speak model replies. */
  autoSpeak: boolean;
  /** Which TTS backend to use. */
  provider: TTSProviderId;
  /** Selected Web Speech voice URI (null = browser default). */
  voiceURI: string | null;
  /** Speech rate, 0.5 – 2.0 (1.0 = normal). */
  rate: number;
  /** Pitch, 0 – 2 (1.0 = normal). */
  pitch: number;
  /** Volume, 0 – 1. */
  volume: number;
}

const STORAGE_KEYS = {
  enabled: "companion_voice_enabled",
  autoSpeak: "companion_voice_autospeak",
  provider: "companion_voice_provider",
  voiceURI: "companion_voice_uri",
  rate: "companion_voice_rate",
  pitch: "companion_voice_pitch",
  volume: "companion_voice_volume",
} as const;

export const VOICE_DEFAULTS: VoiceSettings = {
  enabled: true,
  autoSpeak: true,
  // Local neural voice (Piper) by default — fully offline, like Capri.
  provider: "piper",
  voiceURI: null,
  rate: 1.0,
  pitch: 1.0,
  volume: 1.0,
};

/** Returns the default voice id for a provider (null = let the provider decide). */
export function defaultVoiceForProvider(_provider: TTSProviderId): string | null {
  return null;
}

function clamp(value: number, min: number, max: number): number {
  if (!Number.isFinite(value)) return min;
  return Math.min(max, Math.max(min, value));
}

function normalizeProvider(raw: string | null | undefined): TTSProviderId {
  return raw === "system" || raw === "web-speech" ? raw : "piper";
}

function readBool(key: string, fallback: boolean): boolean {
  if (typeof window === "undefined") return fallback;
  const raw = localStorage.getItem(key);
  if (raw === null) return fallback;
  return raw === "true";
}

function readNumber(key: string, fallback: number, min: number, max: number): number {
  if (typeof window === "undefined") return fallback;
  const raw = localStorage.getItem(key);
  if (raw === null || raw.trim() === "") return fallback;
  return clamp(Number(raw), min, max);
}

/**
 * Before the voice library, the "piper" provider stored a raw model stem
 * ("ru_RU-irina-medium"); it now stores a voice id ("piper-ru-ru-irina-medium").
 */
function migrateVoiceId(provider: TTSProviderId, raw: string | null): string | null {
  const value = raw && raw.trim() ? raw.trim() : null;
  if (!value || provider !== "piper") return value;
  if (/^(piper|rvc)-[a-z0-9-]+$/.test(value)) return value;
  return `piper-${value
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, "-")
    .replace(/^-+|-+$/g, "")}`;
}

/** Reads the current voice settings, applying defaults and safe clamping. */
export function getVoiceSettings(): VoiceSettings {
  if (typeof window === "undefined") return { ...VOICE_DEFAULTS };
  const providerRaw = localStorage.getItem(STORAGE_KEYS.provider);
  const voiceRaw = localStorage.getItem(STORAGE_KEYS.voiceURI);

  return {
    enabled: readBool(STORAGE_KEYS.enabled, VOICE_DEFAULTS.enabled),
    autoSpeak: readBool(STORAGE_KEYS.autoSpeak, VOICE_DEFAULTS.autoSpeak),
    provider: normalizeProvider(providerRaw),
    voiceURI: migrateVoiceId(normalizeProvider(providerRaw), voiceRaw),
    rate: readNumber(STORAGE_KEYS.rate, VOICE_DEFAULTS.rate, 0.5, 2.0),
    pitch: readNumber(STORAGE_KEYS.pitch, VOICE_DEFAULTS.pitch, 0.0, 2.0),
    volume: readNumber(STORAGE_KEYS.volume, VOICE_DEFAULTS.volume, 0.0, 1.0),
  };
}

/** Persists a partial settings patch and returns the merged result. */
export function saveVoiceSettings(patch: Partial<VoiceSettings>): VoiceSettings {
  const next: VoiceSettings = { ...getVoiceSettings(), ...patch };

  // Normalize before writing so stored values are always valid.
  next.rate = clamp(next.rate, 0.5, 2.0);
  next.pitch = clamp(next.pitch, 0.0, 2.0);
  next.volume = clamp(next.volume, 0.0, 1.0);
  next.provider = normalizeProvider(next.provider);
  if (typeof next.voiceURI === "string" && !next.voiceURI.trim()) {
    next.voiceURI = null;
  }

  if (typeof window !== "undefined") {
    try {
      localStorage.setItem(STORAGE_KEYS.enabled, String(next.enabled));
      localStorage.setItem(STORAGE_KEYS.autoSpeak, String(next.autoSpeak));
      localStorage.setItem(STORAGE_KEYS.provider, next.provider);
      localStorage.setItem(STORAGE_KEYS.voiceURI, next.voiceURI ?? "");
      localStorage.setItem(STORAGE_KEYS.rate, String(next.rate));
      localStorage.setItem(STORAGE_KEYS.pitch, String(next.pitch));
      localStorage.setItem(STORAGE_KEYS.volume, String(next.volume));
    } catch (err) {
      console.warn("[VoiceSettings] Failed to persist voice settings:", err);
    }
  }

  return next;
}

/** True when running inside the Tauri webview (Rust IPC is available). */
export function isTauriRuntime(): boolean {
  return typeof window !== "undefined" && Boolean((window as any).__TAURI_INTERNALS__);
}
