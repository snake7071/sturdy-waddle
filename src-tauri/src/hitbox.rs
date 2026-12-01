// GNU General Public License v3.0
//! Input hit region for the transparent mascot window.
//!
//! The mascot window is a large transparent rectangle, but only the sprite,
//! speech bubble and open panels should catch the mouse — everything else must
//! pass clicks through to the desktop below.
//!
//! The frontend measures its interactive elements and sends them here as a list
//! of rectangles in CSS (logical) pixels relative to the window's client area.
//!
//! * **Linux (X11 & Wayland)**: the rectangles become the GTK window's input
//!   shape (`wl_surface.set_input_region` / XShape). The compositor itself routes
//!   clicks outside the shape to the windows below — no polling needed.
//! * **Windows / macOS**: there is no per-region input shape in tao, so a light
//!   background loop polls the global cursor and toggles whole-window
//!   click-through depending on whether the cursor is inside a rectangle.

use serde::Deserialize;
use std::sync::{Arc, Mutex};
use tauri::{AppHandle, Manager, WebviewWindow};

#[derive(Debug, Clone, Copy, Deserialize, PartialEq)]
pub struct HitRect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

impl HitRect {
    #[cfg_attr(target_os = "linux", allow(dead_code))]
    fn contains(&self, px: f64, py: f64) -> bool {
        px >= self.x && px < self.x + self.w && py >= self.y && py < self.y + self.h
    }
}

/// Latest hit region per window, shared with the polling loop on Windows/macOS.
#[derive(Default, Clone)]
pub struct HitRegionState {
    pub rects: Arc<Mutex<Option<Vec<HitRect>>>>,
}

#[tauri::command]
pub fn set_hit_region(
    window: WebviewWindow,
    rects: Vec<HitRect>,
    state: tauri::State<'_, HitRegionState>,
) -> Result<(), String> {
    let rects: Vec<HitRect> = rects
        .into_iter()
        .filter(|r| r.w.is_finite() && r.h.is_finite() && r.w > 0.0 && r.h > 0.0)
        .collect();

    if std::env::var_os("COMPANION_HITBOX_DEBUG").is_some() {
        eprintln!("[hitbox] {} -> {} rect(s): {:?}", window.label(), rects.len(), rects);
    }

    if let Ok(mut guard) = state.rects.lock() {
        *guard = Some(rects.clone());
    }

    #[cfg(target_os = "linux")]
    apply_linux_input_shape(&window, rects)?;

    #[cfg(not(target_os = "linux"))]
    let _ = window;

    Ok(())
}

#[cfg(target_os = "linux")]
fn apply_linux_input_shape(window: &WebviewWindow, rects: Vec<HitRect>) -> Result<(), String> {
    let win = window.clone();
    window
        .run_on_main_thread(move || {
            use gtk::cairo::{RectangleInt, Region};
            use gtk::prelude::WidgetExt;

            let Ok(gtk_window) = win.gtk_window() else {
                return;
            };
            let region = Region::create();
            for r in &rects {
                let x = r.x.floor() as i32;
                let y = r.y.floor() as i32;
                let w = (r.x + r.w).ceil() as i32 - x;
                let h = (r.y + r.h).ceil() as i32 - y;
                let _ = region.union_rectangle(&RectangleInt::new(x, y, w, h));
            }
            gtk_window.input_shape_combine_region(Some(&region));
        })
        .map_err(|e| e.to_string())
}

// ---------------------------------------------------------------------------
// Viewport: shrink the window itself to the visible content.
//
// Some compositors (notably Hyprland) pick the window under the cursor by its
// rectangle and ignore the surface input region, so a large transparent window
// still blocks clicks no matter what `set_hit_region` says. The robust fix is to
// make the window exactly as large as what it shows.
//
// The frontend lays its UI out on a fixed-size "stage" (the old full window)
// and asks for a *viewport* — the sub-rectangle of the stage that has visible
// content. This command resizes the window to the viewport and moves it so the
// stage stays put on screen, i.e. the mascot doesn't jump while the window
// grows or shrinks around it. The frontend then offsets the stage by -viewport.
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, Default)]
struct ViewportTrack {
    /// Last viewport applied to the window, in stage coordinates.
    viewport: Option<HitRect>,
    /// Anchor point (stage coordinates) that must stay fixed on screen when the
    /// stage itself changes, e.g. the sprite's feet when the mascot is rescaled.
    anchor: Option<(f64, f64)>,
}

#[derive(Default, Clone)]
pub struct ViewportState {
    track: Arc<Mutex<ViewportTrack>>,
}

/// Can this platform move + resize the mascot window from inside the app?
pub fn viewport_supported() -> bool {
    #[cfg(target_os = "linux")]
    {
        if std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE").is_some() {
            return true;
        }
        // Plain Wayland clients can't position their own toplevels. Those
        // compositors (KDE, GNOME…) honour the input region instead.
        let forced_x11 = std::env::var("GDK_BACKEND").map(|b| b.starts_with("x11")).unwrap_or(false);
        if std::env::var_os("WAYLAND_DISPLAY").is_some() && !forced_x11 {
            return false;
        }
    }
    true
}

/// Resizes/moves the mascot window to `viewport` (logical px, stage coordinates).
/// `anchor_x/anchor_y` is the stage point that must not move on screen if the
/// stage geometry changed since the last call (mascot rescaled).
///
/// Returns how the window is managed:
/// * `"viewport"` — the window now matches `viewport`; offset the stage by it;
/// * `"stage"` — layer-shell mode: the window always shows the whole stage and
///   never moves while content changes (clicks pass via the input region);
/// * `"unsupported"` — can't move/resize: keep the full stage, input region only.
#[tauri::command]
pub async fn set_mascot_viewport(
    window: WebviewWindow,
    viewport: HitRect,
    stage_w: f64,
    stage_h: f64,
    anchor_x: f64,
    anchor_y: f64,
    state: tauri::State<'_, ViewportState>,
) -> Result<String, String> {
    if crate::layer::active() {
        crate::layer::set_stage(&window, stage_w, stage_h, anchor_x, anchor_y);
        return Ok("stage".into());
    }
    if !viewport_supported() {
        return Ok("unsupported".into());
    }
    if !(viewport.w >= 1.0 && viewport.h >= 1.0) {
        return Err("empty viewport".into());
    }

    let mut track = state.track.lock().map_err(|e| e.to_string())?;
    let old = track.viewport.unwrap_or(HitRect { x: 0.0, y: 0.0, w: stage_w, h: stage_h });

    // Where the window must go relative to where it is now. If the anchor moved
    // within the stage (mascot rescaled), shift the stage so the anchor stays put.
    let (mut dx, mut dy) = (viewport.x - old.x, viewport.y - old.y);
    if let Some((old_ax, old_ay)) = track.anchor {
        dx += old_ax - anchor_x;
        dy += old_ay - anchor_y;
    }

    #[cfg(target_os = "linux")]
    let applied = if std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE").is_some() {
        hyprland_apply(dx, dy, viewport.w, viewport.h)?
    } else {
        generic_apply(&window, dx, dy, viewport.w, viewport.h)?
    };
    #[cfg(not(target_os = "linux"))]
    let applied = generic_apply(&window, dx, dy, viewport.w, viewport.h)?;

    if applied {
        track.viewport = Some(viewport);
        track.anchor = Some((anchor_x, anchor_y));
    }
    Ok(if applied { "viewport" } else { "unsupported" }.into())
}

/// X11 / Windows / macOS: the app can position its own window.
fn generic_apply(window: &WebviewWindow, dx: f64, dy: f64, w: f64, h: f64) -> Result<bool, String> {
    let scale = window.scale_factor().map_err(|e| e.to_string())?;
    let pos = window.outer_position().map_err(|e| e.to_string())?;
    window
        .set_size(tauri::Size::Logical(tauri::LogicalSize { width: w.round(), height: h.round() }))
        .map_err(|e| e.to_string())?;
    window
        .set_position(tauri::Position::Physical(tauri::PhysicalPosition {
            x: pos.x + (dx * scale).round() as i32,
            y: pos.y + (dy * scale).round() as i32,
        }))
        .map_err(|e| e.to_string())?;
    Ok(true)
}

/// Hyprland: clients can't move toplevels, so ask the compositor over IPC.
/// Targets the mascot by address — never the focused window.
#[cfg(target_os = "linux")]
fn hyprland_apply(dx: f64, dy: f64, w: f64, h: f64) -> Result<bool, String> {
    use std::process::Command;

    let out = Command::new("hyprctl")
        .args(["-j", "clients"])
        .output()
        .map_err(|e| format!("hyprctl: {e}"))?;
    let clients: serde_json::Value =
        serde_json::from_slice(&out.stdout).map_err(|e| format!("hyprctl clients: {e}"))?;
    let pid = std::process::id() as i64;
    let mascot = clients
        .as_array()
        .and_then(|list| {
            list.iter().find(|c| {
                c["pid"].as_i64() == Some(pid) && c["title"].as_str() == Some(MASCOT_TITLE)
            })
        })
        .ok_or("mascot window not found in hyprctl clients")?;

    let address = mascot["address"].as_str().ok_or("no address")?;
    let at_x = mascot["at"][0].as_f64().ok_or("no position")?;
    let at_y = mascot["at"][1].as_f64().ok_or("no position")?;

    let target = format!("address:{address}");
    let script = format!(
        "hl.dispatch(hl.dsp.window.resize({{ x = {w}, y = {h}, window = \"{target}\" }})); \
         return hl.dispatch(hl.dsp.window.move({{ x = {x}, y = {y}, window = \"{target}\" }}))",
        w = w.round() as i64,
        h = h.round() as i64,
        x = (at_x + dx).round() as i64,
        y = (at_y + dy).round() as i64,
    );
    let res = Command::new("hyprctl")
        .args(["eval", &script])
        .output()
        .map_err(|e| format!("hyprctl eval: {e}"))?;
    let stdout = String::from_utf8_lossy(&res.stdout);
    if !stdout.trim().starts_with("ok") {
        // Pre-Lua Hyprland (no `hyprctl eval`) or a rejected dispatch: report
        // "unsupported" so the frontend keeps the full window + input region.
        eprintln!("[hitbox] hyprctl eval failed, viewport disabled: {}", stdout.trim());
        return Ok(false);
    }

    // Moving a surface under a still pointer sends it no motion event, so the
    // WebView keeps stale pointer coordinates and the next click (e.g. pressing
    // "+" again without moving the mouse) lands off by the shift. Re-warping the
    // cursor to where it already is makes Hyprland deliver a fresh motion.
    let moved = dx.round() != 0.0 || dy.round() != 0.0;
    if moved {
        if let Some((cx, cy)) = hyprland_cursor_pos() {
            let (nx, ny) = (at_x + dx, at_y + dy);
            let inside = |x0: f64, y0: f64, ww: f64, hh: f64| cx >= x0 && cx < x0 + ww && cy >= y0 && cy < y0 + hh;
            let old_w = mascot["size"][0].as_f64().unwrap_or(0.0);
            let old_h = mascot["size"][1].as_f64().unwrap_or(0.0);
            if inside(nx, ny, w, h) || inside(at_x, at_y, old_w, old_h) {
                let _ = Command::new("hyprctl")
                    .args([
                        "eval",
                        &format!("return hl.dispatch(hl.dsp.cursor.move({{ x = {cx}, y = {cy} }}))"),
                    ])
                    .output();
            }
        }
    }
    Ok(true)
}

#[cfg(target_os = "linux")]
fn hyprland_cursor_pos() -> Option<(f64, f64)> {
    let out = std::process::Command::new("hyprctl").arg("cursorpos").output().ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    let mut parts = text.trim().split(',').map(|p| p.trim().parse::<f64>());
    match (parts.next(), parts.next()) {
        (Some(Ok(x)), Some(Ok(y))) => Some((x, y)),
        _ => None,
    }
}

/// Must match `title` of the mascot window in tauri.conf.json.
#[cfg(target_os = "linux")]
const MASCOT_TITLE: &str = "Companion Mascot";

/// Windows/macOS fallback: toggles whole-window click-through as the cursor
/// enters/leaves the hit region. Compiled everywhere so it stays type-checked.
#[cfg_attr(target_os = "linux", allow(dead_code))]
pub fn spawn_cursor_poller(app: AppHandle, label: &'static str) {
    let state = app.state::<HitRegionState>().inner().clone();
    std::thread::spawn(move || {
        let mut last_ignore: Option<bool> = None;
        loop {
            std::thread::sleep(std::time::Duration::from_millis(30));

            let Some(window) = app.get_webview_window(label) else {
                continue;
            };
            if !window.is_visible().unwrap_or(false) {
                last_ignore = None;
                continue;
            }
            let rects = match state.rects.lock() {
                Ok(g) => g.clone(),
                Err(_) => continue,
            };
            // Until the frontend reports a region, keep the window fully interactive.
            let Some(rects) = rects else { continue };

            let (Ok(cursor), Ok(origin), Ok(scale)) = (
                app.cursor_position(),
                window.inner_position(),
                window.scale_factor(),
            ) else {
                continue;
            };
            let lx = (cursor.x - origin.x as f64) / scale;
            let ly = (cursor.y - origin.y as f64) / scale;
            let ignore = !rects.iter().any(|r| r.contains(lx, ly));

            if last_ignore != Some(ignore) && window.set_ignore_cursor_events(ignore).is_ok() {
                last_ignore = Some(ignore);
            }
        }
    });
}
