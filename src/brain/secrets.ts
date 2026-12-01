/**
 * GNU General Public License v3.0
 * API keys live in the OS credential store (Secret Service / Keychain / Credential Manager)
 * via the Rust `secret_get` / `secret_set` commands. localStorage is used only as a fallback
 * when no credential store is available (e.g. a bare WM without a keyring daemon).
 *
 * Keys saved by older versions in localStorage are migrated on first read.
 */

export type SecretName = "gemini_api_key" | "deepseek_api_key";

export type SecretBackend = "os" | "local";

const cache = new Map<SecretName, string>();

const hasTauri = (): boolean =>
  typeof window !== "undefined" && !!(window as any).__TAURI_INTERNALS__;

function readLocal(name: SecretName): string {
  try {
    return (localStorage.getItem(name) || "").trim();
  } catch {
    return "";
  }
}

function writeLocal(name: SecretName, value: string | null): void {
  try {
    if (value) localStorage.setItem(name, value);
    else localStorage.removeItem(name);
  } catch {}
}

async function invokeSecret<T>(cmd: "secret_get" | "secret_set", args: Record<string, string>): Promise<T> {
  const { invoke } = await import("@tauri-apps/api/core");
  return invoke<T>(cmd, args);
}

/** Drops cached values, e.g. after another window saved new keys. */
export function invalidateSecretCache(): void {
  cache.clear();
}

/** Returns the stored key ("" if none), migrating a legacy localStorage copy into the OS store. */
export async function getSecret(name: SecretName): Promise<string> {
  const cached = cache.get(name);
  if (cached !== undefined) return cached;

  const legacy = readLocal(name);
  if (!hasTauri()) return legacy;

  let value = "";
  try {
    value = ((await invokeSecret<string | null>("secret_get", { name })) || "").trim();
    if (!value && legacy) {
      await invokeSecret<void>("secret_set", { name, value: legacy });
      value = legacy;
    }
    // The OS store is authoritative from now on: remove the plain-text copy.
    if (value) writeLocal(name, null);
  } catch (e) {
    console.warn(`[secrets] OS credential store unavailable, using localStorage for ${name}:`, e);
    value = legacy;
  }
  cache.set(name, value);
  return value;
}

/** Saves (or, with an empty value, deletes) a key. Returns where it ended up. */
export async function setSecret(name: SecretName, rawValue: string): Promise<SecretBackend> {
  const value = rawValue.trim();
  cache.delete(name);
  if (hasTauri()) {
    try {
      await invokeSecret<void>("secret_set", { name, value });
      writeLocal(name, null);
      cache.set(name, value);
      return "os";
    } catch (e) {
      console.warn(`[secrets] Could not save ${name} to the OS credential store:`, e);
    }
  }
  writeLocal(name, value || null);
  cache.set(name, value);
  return "local";
}
