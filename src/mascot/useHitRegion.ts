/**
 * GNU General Public License v3.0
 * useHitRegion — keeps the mascot window's native input region in sync with
 * what is actually drawn, so the transparent parts of the window let clicks
 * fall through to the desktop.
 *
 * Elements opt in with a `data-hitbox` attribute:
 *  - `data-hitbox`          → the element's bounding box,
 *  - `data-hitbox="sprite"` → the opaque silhouette of the <img> inside it
 *                             (sampled from the image's alpha channel).
 * Elements that are `display: none`, `visibility: hidden` or `pointer-events: none` are skipped.
 */

import { useEffect, useRef, type RefObject } from "react";
import { invoke } from "@tauri-apps/api/core";

interface HitRect {
  x: number;
  y: number;
  w: number;
  h: number;
}

/** Row height (CSS px) of one silhouette band. Smaller = tighter outline, more rects. */
const BAND = 4;
/** Extra room above the silhouette: the idle "breathing" animation lifts the sprite by up to 3px. */
const SPRITE_BOB = 3;
/** Alpha (0–255) above which a pixel counts as part of the character. */
const ALPHA_THRESHOLD = 24;

/**
 * Horizontal opaque spans of an image, one per BAND rows, in units relative to
 * the drawn image (0–1). Cached per URL; null when the image can't be sampled.
 */
const silhouetteCache = new Map<string, Promise<Array<[number, number, number, number]> | null>>();

function sampleSilhouette(img: HTMLImageElement): Promise<Array<[number, number, number, number]> | null> {
  const src = img.currentSrc || img.src;
  const cached = silhouetteCache.get(src);
  if (cached) return cached;

  const task = (async () => {
    if (!img.complete || !img.naturalWidth) {
      await new Promise<void>((resolve) => {
        img.addEventListener("load", () => resolve(), { once: true });
        img.addEventListener("error", () => resolve(), { once: true });
      });
    }
    const nw = img.naturalWidth;
    const nh = img.naturalHeight;
    if (!nw || !nh) return null;

    // Sample at a bounded resolution; the band grid is coarse anyway.
    const scale = Math.min(1, 256 / Math.max(nw, nh));
    const cw = Math.max(1, Math.round(nw * scale));
    const ch = Math.max(1, Math.round(nh * scale));
    try {
      const canvas = document.createElement("canvas");
      canvas.width = cw;
      canvas.height = ch;
      const ctx = canvas.getContext("2d", { willReadFrequently: true });
      if (!ctx) return null;
      ctx.drawImage(img, 0, 0, cw, ch);
      const data = ctx.getImageData(0, 0, cw, ch).data;

      const rowsPerBand = Math.max(1, Math.round((ch * BAND) / 256));
      const spans: Array<[number, number, number, number]> = [];
      for (let y0 = 0; y0 < ch; y0 += rowsPerBand) {
        const y1 = Math.min(ch, y0 + rowsPerBand);
        let minX = cw;
        let maxX = -1;
        for (let y = y0; y < y1; y++) {
          const row = y * cw * 4;
          for (let x = 0; x < cw; x++) {
            if (data[row + x * 4 + 3] > ALPHA_THRESHOLD) {
              if (x < minX) minX = x;
              if (x > maxX) maxX = x;
            }
          }
        }
        if (maxX >= minX) {
          spans.push([minX / cw, y0 / ch, (maxX + 1) / cw, y1 / ch]);
        }
      }
      return spans;
    } catch {
      // Tainted canvas or decode failure → fall back to the element box.
      return null;
    }
  })();

  silhouetteCache.set(src, task);
  return task;
}

/**
 * Bounding box of the opaque pixels of `img`, as fractions (0–1) of the drawn
 * image. Null when the image can't be sampled.
 */
export async function spriteContentBounds(
  img: HTMLImageElement
): Promise<{ left: number; top: number; right: number; bottom: number } | null> {
  const spans = await sampleSilhouette(img);
  if (!spans || !spans.length) return null;
  let left = 1;
  let top = 1;
  let right = 0;
  let bottom = 0;
  for (const [x0, y0, x1, y1] of spans) {
    left = Math.min(left, x0);
    top = Math.min(top, y0);
    right = Math.max(right, x1);
    bottom = Math.max(bottom, y1);
  }
  return { left, top, right, bottom };
}

/** Where an `object-fit: contain` image of natural size nw×nh paints inside `box`. */
function containedImageBox(img: HTMLImageElement, box: DOMRect): DOMRect {
  const nw = img.naturalWidth;
  const nh = img.naturalHeight;
  if (!nw || !nh || !box.width || !box.height) return box;
  const s = Math.min(box.width / nw, box.height / nh);
  const w = nw * s;
  const h = nh * s;
  return new DOMRect(box.left + (box.width - w) / 2, box.top + (box.height - h) / 2, w, h);
}

/**
 * Opacity is deliberately ignored: fade-ins start at 0, and while an element is
 * still outside the (shrunk) window its animation may never tick. Hidden UI is
 * expected to use `pointer-events: none` (as the action rail does).
 */
function isInteractive(el: HTMLElement): boolean {
  const style = getComputedStyle(el);
  return style.display !== "none" && style.visibility !== "hidden" && style.pointerEvents !== "none";
}

async function collectRects(root: HTMLElement): Promise<HitRect[]> {
  const rects: HitRect[] = [];
  const nodes = root.querySelectorAll<HTMLElement>("[data-hitbox]");

  for (const el of nodes) {
    if (!isInteractive(el)) continue;

    if (el.dataset.hitbox === "sprite") {
      const img = el.querySelector("img");
      const spans = img ? await sampleSilhouette(img) : null;
      if (img && spans) {
        // Measure the hitbox wrapper, not the <img>: the wrapper isn't animated, so
        // the box is stable, yet it still includes the ancestor scale transform.
        const wrapper = el.getBoundingClientRect();
        const box = containedImageBox(img, wrapper);
        const bob = SPRITE_BOB * (el.offsetWidth ? wrapper.width / el.offsetWidth : 1);
        for (const [x0, y0, x1, y1] of spans) {
          rects.push({
            x: box.left + x0 * box.width,
            y: box.top + y0 * box.height - bob,
            w: (x1 - x0) * box.width,
            h: (y1 - y0) * box.height + bob,
          });
        }
        continue;
      }
    }

    const r = el.getBoundingClientRect();
    if (r.width > 0 && r.height > 0) {
      rects.push({ x: r.left, y: r.top, w: r.width, h: r.height });
    }
  }
  return rects;
}

function sameRects(a: HitRect[] | null, b: HitRect[]): boolean {
  if (!a || a.length !== b.length) return false;
  for (let i = 0; i < a.length; i++) {
    if (
      Math.round(a[i].x) !== Math.round(b[i].x) ||
      Math.round(a[i].y) !== Math.round(b[i].y) ||
      Math.round(a[i].w) !== Math.round(b[i].w) ||
      Math.round(a[i].h) !== Math.round(b[i].h)
    ) {
      return false;
    }
  }
  return true;
}

/** Extra margin around the content box. Kept at 0: on Hyprland any margin is a click-blocking dead zone. */
const VIEWPORT_PAD = 0;
/** Viewport edges snap outward to this grid (px). */
const VIEWPORT_GRID = 1;
/** Minimum layer-surface width (must match layer::MIN_WIDTH in Rust). */
const LAYER_MIN_WIDTH = 300;
/** Shrinking waits this long for the layout to settle (growing is immediate). */
const SHRINK_DELAY_MS = 350;

function viewportFor(rects: HitRect[], offset: { x: number; y: number }): HitRect | null {
  if (!rects.length) return null;
  let x0 = Infinity;
  let y0 = Infinity;
  let x1 = -Infinity;
  let y1 = -Infinity;
  for (const r of rects) {
    x0 = Math.min(x0, r.x + offset.x);
    y0 = Math.min(y0, r.y + offset.y);
    x1 = Math.max(x1, r.x + offset.x + r.w);
    y1 = Math.max(y1, r.y + offset.y + r.h);
  }
  const snapDown = (v: number) => Math.floor(v / VIEWPORT_GRID) * VIEWPORT_GRID;
  const snapUp = (v: number) => Math.ceil(v / VIEWPORT_GRID) * VIEWPORT_GRID;
  // Not clamped to the stage: unscaled overlays (e.g. the size popover under the
  // sprite's feet) may legitimately extend past it.
  x0 = snapDown(x0 - VIEWPORT_PAD);
  y0 = snapDown(y0 - VIEWPORT_PAD);
  x1 = snapUp(x1 + VIEWPORT_PAD);
  y1 = snapUp(y1 + VIEWPORT_PAD);
  if (x1 - x0 < 1 || y1 - y0 < 1) return null;
  return { x: x0, y: y0, w: x1 - x0, h: y1 - y0 };
}

function contains(outer: HitRect, inner: HitRect): boolean {
  return (
    inner.x >= outer.x &&
    inner.y >= outer.y &&
    inner.x + inner.w <= outer.x + outer.w &&
    inner.y + inner.h <= outer.y + outer.h
  );
}

/**
 * Keeps the mascot window tight around its visible UI.
 *
 * The component lays out on a fixed-size *stage* (`stageW × stageH`, the old full
 * window). This hook:
 *  1. measures the `data-hitbox` elements and sends them as the window's input
 *     region (precise shapes on compositors that honour it);
 *  2. shrinks/grows the window itself to their bounding box (the *viewport*) and
 *     shifts the stage by `-viewport` so nothing moves on screen. Needed where the
 *     compositor ignores input regions (Hyprland picks windows by rectangle).
 *
 * The stage offset is written straight to `rootRef.style.left/top`, so the
 * component must not manage those two properties itself.
 */
export interface StageGeometry {
  /** Stage size in window px (already scaled). */
  stageW: number;
  stageH: number;
  /** Stage point that stays fixed on screen when the stage is rescaled (the sprite's feet). */
  anchorX: number;
  anchorY: number;
}

export function useHitRegion(rootRef: RefObject<HTMLElement | null>, geometry: StageGeometry): void {
  const { stageW, stageH } = geometry;
  const stageRef = useRef(geometry);
  stageRef.current = geometry;
  const scheduleRef = useRef<() => void>(() => {});

  // Stage resized (mascot scale changed) → refit.
  useEffect(() => {
    scheduleRef.current();
  }, [stageW, stageH]);

  useEffect(() => {
    const root = rootRef.current;
    if (!root) return;

    let last: HitRect[] | null = null;
    let frame = 0;
    let running = false;
    let dirty = false;
    let disposed = false;

    // Viewport state. `offset` is what the DOM currently shows (stage → window).
    let viewportMode = true;
    // Layer-shell mode (Hyprland): the window is the whole stage and never moves;
    // only stage size changes (rescale) are reported.
    let stageMode = false;
    let reportedStage = "";
    let applied: HitRect | null = null;
    let appliedStage = { w: 0, h: 0 };
    let appliedAt = 0;
    const offset = { x: 0, y: 0 };
    let shrinkTimer: ReturnType<typeof setTimeout> | null = null;

    const setOffset = (x: number, y: number) => {
      offset.x = x;
      offset.y = y;
      root.style.left = `${-x}px`;
      root.style.top = `${-y}px`;
    };

    const applyViewport = async (vp: HitRect) => {
      if (shrinkTimer) {
        clearTimeout(shrinkTimer);
        shrinkTimer = null;
      }
      const { stageW: w, stageH: h, anchorX, anchorY } = stageRef.current;
      try {
        const mode = await invoke<string>("set_mascot_viewport", {
          viewport: vp,
          stageW: w,
          stageH: h,
          anchorX,
          anchorY,
        });
        if (disposed) return;
        if (mode === "stage") {
          stageMode = true;
          reportedStage = `${w}x${h}@${anchorX},${anchorY}`;
          applied = null;
          // The layer surface is at least LAYER_MIN_WIDTH wide; centre the stage in it.
          setOffset(-Math.max(0, LAYER_MIN_WIDTH - w) / 2, 0);
        } else if (mode === "viewport") {
          applied = vp;
          appliedStage = { w, h };
          appliedAt = performance.now();
          setOffset(vp.x, vp.y);
        } else {
          // Platform can't move/resize the window: keep the full stage and rely on
          // the input region alone.
          viewportMode = false;
          applied = null;
          setOffset(0, 0);
        }
      } catch (err) {
        console.warn("[useHitRegion] set_mascot_viewport failed:", err);
      }
    };

    const updateViewport = async (rects: HitRect[]) => {
      if (!viewportMode) return;
      if (stageMode) {
        const { stageW: w, stageH: h, anchorX, anchorY } = stageRef.current;
        if (`${w}x${h}@${anchorX},${anchorY}` !== reportedStage) {
          await applyViewport({ x: 0, y: 0, w, h });
        }
        return;
      }
      const { stageW: w, stageH: h } = stageRef.current;
      const target = viewportFor(rects, offset);
      if (!target) return;

      // The compositor may have reset the window size (e.g. a size rule re-applied
      // when the window was re-shown from the tray). Re-assert once things settle.
      const sizeDrifted =
        applied !== null &&
        performance.now() - appliedAt > 500 &&
        (Math.abs(window.innerWidth - applied.w) > 1 || Math.abs(window.innerHeight - applied.h) > 1);

      // A rescaled stage changes the coordinate system — refit right away.
      const stageChanged = appliedStage.w !== w || appliedStage.h !== h;

      if (applied && sameRects([applied], [target]) && !sizeDrifted && !stageChanged) {
        if (shrinkTimer) {
          clearTimeout(shrinkTimer);
          shrinkTimer = null;
        }
        return;
      }

      if (applied && !sizeDrifted && !stageChanged && contains(applied, target) && !shrinkDue) {
        // Shrinking: wait until the layout has been quiet for a moment (closing
        // animations, text reflow), then run one more pass that applies it.
        if (shrinkTimer) clearTimeout(shrinkTimer);
        shrinkTimer = setTimeout(() => {
          shrinkTimer = null;
          shrinkDue = true;
          schedule();
        }, SHRINK_DELAY_MS);
        return;
      }
      shrinkDue = false;
      await applyViewport(target);
    };

    // True only on the pass triggered by the shrink timer.
    let shrinkDue = false;

    const update = async () => {
      if (running) {
        dirty = true;
        return;
      }
      running = true;
      try {
        do {
          dirty = false;
          const rects = await collectRects(root);
          if (disposed) return;
          if (!sameRects(last, rects)) {
            last = rects;
            await invoke("set_hit_region", { rects }).catch((err) =>
              console.warn("[useHitRegion] set_hit_region failed:", err)
            );
          }
          if (disposed) return;
          await updateViewport(rects);
          // The window offset changed → rects (window coords) are stale; re-measure.
          if (!sameRects(last, await collectRects(root))) dirty = true;
        } while (dirty && !disposed);
      } finally {
        running = false;
      }
    };

    const schedule = () => {
      if (frame) return;
      frame = requestAnimationFrame(() => {
        frame = 0;
        void update();
      });
    };

    scheduleRef.current = schedule;

    const resizeObserver = new ResizeObserver(schedule);
    resizeObserver.observe(root);

    // Panels open/close, bubble text streams in, the rail toggles its classes…
    const mutationObserver = new MutationObserver(schedule);
    mutationObserver.observe(root, {
      subtree: true,
      childList: true,
      characterData: true,
      attributes: true,
      attributeFilter: ["class", "style", "src", "data-hitbox"],
    });

    // Entry animations (scale/translate) settle after the DOM change itself.
    root.addEventListener("animationend", schedule, true);
    root.addEventListener("transitionend", schedule, true);
    root.addEventListener("load", schedule, true); // sprite image swapped
    window.addEventListener("resize", schedule);

    schedule();

    return () => {
      disposed = true;
      scheduleRef.current = () => {};
      if (frame) cancelAnimationFrame(frame);
      if (shrinkTimer) clearTimeout(shrinkTimer);
      resizeObserver.disconnect();
      mutationObserver.disconnect();
      root.removeEventListener("animationend", schedule, true);
      root.removeEventListener("transitionend", schedule, true);
      root.removeEventListener("load", schedule, true);
      window.removeEventListener("resize", schedule);
    };
  }, [rootRef]);
}
