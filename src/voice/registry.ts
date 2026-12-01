/**
 * GNU General Public License v3.0
 * Voice library: typed wrappers around the Rust voice registry
 * (src-tauri/src/voice/registry.rs, rvc.rs, download.rs).
 */

import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";

export type VoiceKind = "piper" | "rvc";

export interface RvcParams {
  model: string;
  index: string | null;
  /** Semitones, −24…24. */
  pitch: number;
  /** 0…1 — how strongly the index shapes the timbre. */
  indexRate: number;
  /** 0…0.5 — protection of consonants/breaths. */
  protect: number;
}

export interface VoiceProfile {
  id: string;
  name: string;
  kind: VoiceKind;
  /** Piper model stem; for character voices, the base voice that speaks the text. */
  piperModel: string;
  speaker: number | null;
  rvc: RvcParams | null;
  source: string;
  sourceUrl: string | null;
  license: string | null;
}

export interface VoiceInfo extends VoiceProfile {
  lang: string;
  langNative: string;
  quality: string;
  speakers: { id: number; name: string }[];
  ready: boolean;
  issue: string | null;
  sizeBytes: number;
  /** Character voice ships an index file (can be toggled). */
  hasIndex: boolean;
}

export interface ImportOutcome {
  voice: VoiceInfo;
  /** Character voice: show the setup step (base voice, pitch). */
  needsSetup: boolean;
}

export interface HfVariant {
  label: string;
  kind: "rvc" | "piper" | "zip";
  file: string;
  size: number;
  extra: string | null;
  extraSize: number;
}

export interface HfModel {
  id: string;
  author: string;
  downloads: number;
  likes: number;
  license: string | null;
  tags: string[];
  variants: HfVariant[];
}

export interface DownloadProgress {
  job: string;
  stage: string;
  received: number;
  total: number;
  done: boolean;
  error: string | null;
}

export interface RuntimeStatus {
  installed: boolean;
  sizeBytes: number;
  path: string;
}

/** Default voice id (installed by "Install Piper"). */
export const DEFAULT_VOICE_ID = "piper-ru-ru-irina-medium";

/** Same slug rule as the Rust side (`registry::slug`). */
export function slugify(input: string): string {
  return input
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, "-")
    .replace(/^-+|-+$/g, "")
    .slice(0, 48)
    .replace(/-+$/g, "");
}

/** Voice id of a Piper model stem, e.g. "ru_RU-irina-medium" → "piper-ru-ru-irina-medium". */
export function piperVoiceId(stem: string): string {
  return `piper-${slugify(stem)}`;
}

export function newJobId(prefix = "job"): string {
  return `${prefix}-${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 7)}`;
}

export function formatBytes(bytes: number): string {
  if (!bytes) return "—";
  if (bytes >= 1e9) return `${(bytes / 1e9).toFixed(1)} ГБ`;
  if (bytes >= 1e6) return `${Math.round(bytes / 1e6)} МБ`;
  return `${Math.max(1, Math.round(bytes / 1e3))} КБ`;
}

export function errorText(err: unknown): string {
  return err instanceof Error ? err.message : String(err);
}

export const voiceApi = {
  list: () => invoke<VoiceInfo[]>("voice_list"),
  update: (profile: VoiceProfile) => invoke<VoiceInfo>("voice_update", { profile }),
  remove: (id: string) => invoke<void>("voice_delete", { id }),
  /** Returns a clip token for `playClip`. */
  synthesize: (id: string, text: string, rate: number) =>
    invoke<string>("voice_synthesize", { id, text, rate }),

  warmup: (id: string) => invoke<void>("voice_warmup", { id }),

  piperAvailable: () => invoke<boolean>("tts_piper_available"),
  setupPiper: (job: string) => invoke<string>("tts_piper_setup", { job }),
  installPiper: (key: string, onnxPath: string, job: string) =>
    invoke<string>("voice_install_piper", { key, onnxPath, job }),

  importFiles: (paths: string[]) => invoke<ImportOutcome>("voice_import", { paths }),
  importUrl: (url: string, job: string, name?: string) =>
    invoke<ImportOutcome>("voice_import_url", { url, job, name: name ?? null }),

  searchHf: (query: string) => invoke<HfModel[]>("voice_search_hf", { query }),
  hfModel: (repo: string) => invoke<HfModel>("voice_hf_model", { repo }),
  installHf: (model: HfModel, variant: HfVariant, withExtra: boolean, job: string) =>
    invoke<ImportOutcome>("voice_install_hf", {
      repo: model.id,
      file: variant.file,
      extra: withExtra ? variant.extra : null,
      name: null,
      license: model.license,
      job,
    }),

  cancel: (job: string) => invoke<void>("voice_download_cancel", { job }),
  runtimeStatus: () => invoke<RuntimeStatus>("voice_runtime_status"),
  installRuntime: (job: string) => invoke<void>("voice_runtime_install", { job }),
  removeRuntime: () => invoke<void>("voice_runtime_remove"),
};

export function onDownloadProgress(handler: (p: DownloadProgress) => void): Promise<UnlistenFn> {
  return listen<DownloadProgress>("voice-download-progress", (e) => handler(e.payload));
}

/** "https://huggingface.co/owner/repo[/tree/main/…]" → "owner/repo". */
export function hfRepoFromUrl(url: string): string | null {
  const m = url.trim().match(/^https?:\/\/(?:www\.)?huggingface\.co\/([A-Za-z0-9_.-]+)\/([A-Za-z0-9_.-]+)\/?(?:$|tree\/|blob\/|#|\?)/);
  if (!m || m[1] === "datasets" || m[1] === "spaces") return null;
  return `${m[1]}/${m[2]}`;
}

/**
 * Preloads the active character voice in the background so the first reply
 * doesn't wait for the RVC worker's cold start.
 */
export function warmupActiveVoice(settings: { enabled: boolean; provider: string; voiceURI: string | null }): void {
  if (!settings.enabled || settings.provider !== "piper" || !settings.voiceURI?.startsWith("rvc-")) return;
  voiceApi.warmup(settings.voiceURI).catch((err) => console.warn("[voice] warmup failed:", err));
}
