/**
 * GNU General Public License v3.0
 * Speech playback — native, in Rust (src-tauri/src/voice/audio.rs).
 *
 * WebView audio isn't reliable on Linux (WebKitGTK depends on system GStreamer
 * plugins that minimal installs lack), so synthesized clips are played by the
 * Rust core via rodio. `playClip` resolves exactly when the clip ends, which
 * keeps the mascot's "talking" animation in sync with the voice.
 */

import { invoke } from "@tauri-apps/api/core";

/** Plays a synthesized clip (token from `voice_synthesize`); resolves when it ends or is stopped. */
export function playClip(token: string, volume = 1): Promise<void> {
  return invoke<void>("voice_play", { token, volume });
}

/** Stops whatever clip or sample is playing. */
export function stopPlayback(): void {
  invoke("voice_stop").catch(() => {});
}

/** Drops prefetched clips that won't be played (reply interrupted). */
export function discardClips(tokens: string[]): void {
  if (tokens.length) invoke("voice_discard", { tokens }).catch(() => {});
}

/** Plays a remote sample (voice catalog previews). */
export function playPreviewUrl(url: string, volume = 1): Promise<void> {
  return invoke<void>("voice_play_url", { url, volume });
}
