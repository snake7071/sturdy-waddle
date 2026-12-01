/**
 * GNU General Public License v3.0
 * Mascot size: shared constants and persistence for the mascot window and the dashboard.
 *
 * The mascot UI is laid out once at base size on a STAGE_W × STAGE_H stage and
 * scaled as a whole with a CSS transform, so the sprite, buttons, bubble and chat
 * bar always keep their proportions and positions relative to each other.
 */

/** Base stage size in CSS px (scale 1). Must match the fallback size in lib.rs. */
export const STAGE_W = 380;
export const STAGE_H = 620;

/** Base sprite box (square). */
export const SPRITE_SIZE = 256;

/** Room kept under the sprite for the chat bar (base px). */
export const CHAT_RESERVE = 48;

export const MASCOT_SCALE_MIN = 0.5;
export const MASCOT_SCALE_MAX = 2.5;
export const MASCOT_SCALE_STEP = 0.05;
export const MASCOT_SCALE_DEFAULT = 1.0;

const STORAGE_KEY = "companion_mascot_scale";

export function clampMascotScale(value: number): number {
  if (!Number.isFinite(value)) return MASCOT_SCALE_DEFAULT;
  const clamped = Math.min(MASCOT_SCALE_MAX, Math.max(MASCOT_SCALE_MIN, value));
  return Math.round(clamped * 100) / 100;
}

export function loadMascotScale(): number {
  try {
    const saved = localStorage.getItem(STORAGE_KEY);
    return saved ? clampMascotScale(parseFloat(saved)) : MASCOT_SCALE_DEFAULT;
  } catch {
    return MASCOT_SCALE_DEFAULT;
  }
}

export function saveMascotScale(value: number): void {
  try {
    localStorage.setItem(STORAGE_KEY, clampMascotScale(value).toString());
  } catch {
    /* storage unavailable — the value still applies for this session */
  }
}
