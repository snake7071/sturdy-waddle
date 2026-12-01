// GNU General Public License v3.0
//! Mascot as a wlr-layer-shell surface (Hyprland).
//!
//! As a regular toplevel, the mascot had to be resized *and moved* every time
//! its content changed, because Hyprland picks windows by rectangle and ignores
//! input regions — the window had to be exactly as large as what it showed.
//! The compositor moves a window instantly while the WebView repaints a frame
//! or two later, so every change made the character jump or blink.
//!
//! Layer surfaces are hit-tested by their input region. So on Hyprland the
//! mascot becomes a layer surface with a *fixed* size (the whole stage):
//! clicks through transparent parts go to the windows below via the input
//! region (`hitbox::set_hit_region`), nothing ever moves while you interact, and
//! the position is set with layer margins, committed together with the frame.
//!
//! The surface is anchored bottom-right; position = (right, bottom) margins.
//! Dragging polls the global cursor over Hyprland's IPC socket, since a layer
//! surface can't be moved by the compositor's interactive move.

use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use tauri::WebviewWindow;

static ACTIVE: AtomicBool = AtomicBool::new(false);

/// True when the mascot runs as a layer surface.
pub fn active() -> bool {
    ACTIVE.load(Ordering::SeqCst)
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
struct Position {
    right: i32,
    bottom: i32,
}

impl Default for Position {
    fn default() -> Self {
        Position { right: 40, bottom: 0 }
    }
}

#[derive(Debug, Clone, Copy, Default)]
struct Geometry {
    pos: Position,
    /// Unrounded margins (right, bottom): rescaling keeps the feet anchored
    /// without accumulating 1 px rounding drift.
    exact: (f64, f64),
    /// Current surface size (logical px).
    size: (i32, i32),
    /// Anchor (sprite feet) inside the surface, logical px.
    anchor: (f64, f64),
}

fn geometry() -> &'static Mutex<Geometry> {
    static G: OnceLock<Mutex<Geometry>> = OnceLock::new();
    G.get_or_init(|| Mutex::new(Geometry::default()))
}

fn position_file() -> std::path::PathBuf {
    crate::voice::config_dir().join("mascot_position.json")
}

fn load_position() -> Position {
    std::fs::read_to_string(position_file())
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

fn save_position(pos: Position) {
    if let Some(dir) = position_file().parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Ok(text) = serde_json::to_string(&pos) {
        let _ = std::fs::write(position_file(), text);
    }
}

// ---------------------------------------------------------------------------
// Setup
// ---------------------------------------------------------------------------

/// Turns the (not yet shown) mascot window into a layer surface. Must run on
/// the main thread before the window is first shown. Returns false when layer
/// shell isn't available (X11, GNOME, …) — the caller keeps the toplevel path.
#[cfg(target_os = "linux")]
pub fn init(window: &WebviewWindow, width: f64, height: f64) -> bool {
    use gtk::prelude::*;
    use gtk_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};

    if std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE").is_none() || std::env::var_os("COMPANION_NO_LAYER").is_some() {
        return false;
    }
    if !gtk_layer_shell::is_supported() {
        return false;
    }
    let Ok(gtk_window) = window.gtk_window() else { return false };
    if gtk_window.is_realized() {
        eprintln!("[layer] mascot window already realized — keeping a regular window");
        return false;
    }

    let pos = load_position();
    gtk_window.init_layer_shell();
    gtk_window.set_namespace("companion-mascot");
    gtk_window.set_layer(Layer::Top);
    gtk_window.set_keyboard_mode(KeyboardMode::OnDemand);
    gtk_window.set_exclusive_zone(-1);
    gtk_window.set_anchor(Edge::Right, true);
    gtk_window.set_anchor(Edge::Bottom, true);
    gtk_window.set_layer_shell_margin(Edge::Right, pos.right);
    gtk_window.set_layer_shell_margin(Edge::Bottom, pos.bottom);
    gtk_window.set_size_request(width.round() as i32, height.round() as i32);
    gtk_window.resize(width.round() as i32, height.round() as i32);

    if let Ok(mut g) = geometry().lock() {
        g.pos = pos;
        g.exact = (pos.right as f64, pos.bottom as f64);
        g.size = (width.round() as i32, height.round() as i32);
    }
    ACTIVE.store(true, Ordering::SeqCst);
    true
}

#[cfg(not(target_os = "linux"))]
pub fn init(_window: &WebviewWindow, _width: f64, _height: f64) -> bool {
    false
}

// ---------------------------------------------------------------------------
// Size / position
// ---------------------------------------------------------------------------

#[cfg(target_os = "linux")]
fn apply(window: &WebviewWindow, pos: Position, size: (i32, i32)) {
    let win = window.clone();
    let _ = window.run_on_main_thread(move || {
        use gtk::prelude::*;
        use gtk_layer_shell::{Edge, LayerShell};
        let Ok(gtk_window) = win.gtk_window() else { return };
        // Size and margins change in the same main-loop turn, so they land in
        // the same commit as the next frame — no visible jump.
        gtk_window.set_size_request(size.0, size.1);
        gtk_window.resize(size.0, size.1);
        gtk_window.set_layer_shell_margin(Edge::Right, pos.right);
        gtk_window.set_layer_shell_margin(Edge::Bottom, pos.bottom);
    });
}

#[cfg(not(target_os = "linux"))]
fn apply(_window: &WebviewWindow, _pos: Position, _size: (i32, i32)) {}

/// Minimum surface width: unscaled overlays (the size popover, 210 px) must fit
/// even when the mascot is tiny. The stage is centred inside; the extra area is
/// transparent and click-through (outside the input region), so it costs nothing.
/// Must match LAYER_MIN_WIDTH in src/mascot/useHitRegion.ts.
pub const MIN_WIDTH: f64 = 300.0;

/// Layer mode: the surface is always the whole stage (at least MIN_WIDTH wide).
/// When the stage changes size (mascot rescaled), shift the margins so the
/// anchor (the character's feet) stays at the same screen position.
pub fn set_stage(window: &WebviewWindow, stage_w: f64, stage_h: f64, anchor_x: f64, anchor_y: f64) {
    let surface_w = stage_w.max(MIN_WIDTH);
    let anchor_x = anchor_x + (surface_w - stage_w) / 2.0;
    let stage_w = surface_w;
    let new_size = (stage_w.round() as i32, stage_h.round() as i32);
    let mut g = geometry().lock().unwrap_or_else(|e| e.into_inner());
    let had_anchor = g.anchor != (0.0, 0.0);
    if g.size == new_size && g.anchor == (anchor_x, anchor_y) {
        return;
    }
    if had_anchor {
        // Bottom-right anchoring: feet_x = R - right - W + ax  → keep constant.
        let (ow, oh) = (g.size.0 as f64, g.size.1 as f64);
        let (oax, oay) = g.anchor;
        g.exact.0 += -stage_w + anchor_x + ow - oax;
        g.exact.1 += -stage_h + anchor_y + oh - oay;
        g.pos = Position { right: g.exact.0.round() as i32, bottom: g.exact.1.round() as i32 };
        save_position(g.pos);
    }
    g.size = new_size;
    g.anchor = (anchor_x, anchor_y);
    apply(window, g.pos, g.size);
    drop(g);
    refresh_pointer();
}

/// After the surface is resized/moved under a still cursor (e.g. pressing "−"
/// repeatedly), the WebView keeps stale pointer coordinates until the mouse
/// moves, so the next click misses. Re-warping the cursor to where it already
/// is makes Hyprland send a fresh motion event. Skipped while dragging.
fn refresh_pointer() {
    #[cfg(target_os = "linux")]
    std::thread::spawn(|| {
        // Let the new size/margins be committed first.
        std::thread::sleep(std::time::Duration::from_millis(60));
        if DRAGGING.load(Ordering::SeqCst) {
            return;
        }
        if let Some((x, y)) = hypr_cursor() {
            let _ = hypr_request(&format!("eval return hl.dispatch(hl.dsp.cursor.move({{ x = {x}, y = {y} }}))"));
        }
    });
}

// ---------------------------------------------------------------------------
// Dragging
// ---------------------------------------------------------------------------

static DRAGGING: AtomicBool = AtomicBool::new(false);

/// One request over Hyprland's IPC socket (what `hyprctl` does, without
/// spawning a process — cheap enough for 120 Hz polling).
#[cfg(target_os = "linux")]
fn hypr_request(cmd: &str) -> Option<String> {
    use std::io::{Read, Write};
    let sig = std::env::var("HYPRLAND_INSTANCE_SIGNATURE").ok()?;
    let runtime = std::env::var("XDG_RUNTIME_DIR").ok()?;
    let path = std::path::Path::new(&runtime).join("hypr").join(sig).join(".socket.sock");
    let mut s = std::os::unix::net::UnixStream::connect(path).ok()?;
    s.write_all(cmd.as_bytes()).ok()?;
    let mut out = String::new();
    s.read_to_string(&mut out).ok()?;
    Some(out)
}

/// Global cursor position (logical px).
#[cfg(target_os = "linux")]
fn hypr_cursor() -> Option<(f64, f64)> {
    let out = hypr_request("cursorpos")?;
    let mut it = out.trim().split(',').map(|v| v.trim().parse::<f64>());
    match (it.next(), it.next()) {
        (Some(Ok(x)), Some(Ok(y))) => Some((x, y)),
        _ => None,
    }
}

/// Geometry (x, y, width, height; logical px, global layout) of the monitor the
/// mascot is on.
#[cfg(target_os = "linux")]
fn monitor_geometry(window: &WebviewWindow) -> Option<(i32, i32, i32, i32)> {
    let (tx, rx) = std::sync::mpsc::channel();
    let win = window.clone();
    window
        .run_on_main_thread(move || {
            use gtk::prelude::*;
            let size = win.gtk_window().ok().and_then(|w| {
                let display = WidgetExt::display(&w);
                let gdk_win = w.window()?;
                let mon = display.monitor_at_window(&gdk_win)?;
                let geo = mon.geometry();
                Some((geo.x(), geo.y(), geo.width(), geo.height()))
            });
            let _ = tx.send(size);
        })
        .ok()?;
    rx.recv_timeout(std::time::Duration::from_millis(500)).ok().flatten()
}

/// Starts following the cursor. `grab_x/grab_y` is where the sprite was pressed,
/// in surface coordinates: the window is placed so that point stays under the
/// cursor (absolute, so IPC latency can't make the character slip).
/// Returns false when not in layer mode (the frontend then uses the window
/// manager's interactive move instead).
#[tauri::command]
pub fn mascot_begin_drag(window: WebviewWindow, grab_x: f64, grab_y: f64) -> bool {
    #[cfg(target_os = "linux")]
    {
        if !active() || DRAGGING.swap(true, Ordering::SeqCst) {
            return active();
        }
        let (start_pos, size) = {
            let g = geometry().lock().unwrap_or_else(|e| e.into_inner());
            (g.pos, g.size)
        };
        let win = window.clone();
        std::thread::spawn(move || {
            let Some((mon_x, mon_y, mon_w, mon_h)) = monitor_geometry(&win) else {
                DRAGGING.store(false, Ordering::SeqCst);
                return;
            };
            let started = std::time::Instant::now();
            let mut last = start_pos;
            // ~120 Hz; ends on mouse-up (mascot_end_drag) or after a minute as a safety net.
            while DRAGGING.load(Ordering::SeqCst) && started.elapsed() < std::time::Duration::from_secs(60) {
                if let Some((cx, cy)) = hypr_cursor() {
                    // Surface top-left that keeps the grab point under the cursor,
                    // converted to bottom-right margins.
                    let left = cx - mon_x as f64 - grab_x;
                    let top = cy - mon_y as f64 - grab_y;
                    // Keep at least a quarter of the stage on screen.
                    let min_r = -(size.0 * 3 / 4);
                    let max_r = mon_w - size.0 / 4;
                    let min_b = -(size.1 * 3 / 4);
                    let max_b = mon_h - size.1 / 4;
                    let pos = Position {
                        right: (mon_w as f64 - left - size.0 as f64).round().clamp(min_r as f64, max_r as f64) as i32,
                        bottom: (mon_h as f64 - top - size.1 as f64).round().clamp(min_b as f64, max_b as f64) as i32,
                    };
                    if pos != last {
                        last = pos;
                        if let Ok(mut g) = geometry().lock() {
                            g.pos = pos;
                            g.exact = (pos.right as f64, pos.bottom as f64);
                        }
                        apply(&win, pos, size);
                    }
                }
                std::thread::sleep(std::time::Duration::from_millis(8));
            }
            DRAGGING.store(false, Ordering::SeqCst);
            if std::env::var_os("COMPANION_HITBOX_DEBUG").is_some() {
                eprintln!("[layer] drag {:?} -> {:?} ({} ms), cursor at end {:?}", start_pos, last, started.elapsed().as_millis(), hypr_cursor());
            }
            save_position(last);
        });
        true
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = window;
        false
    }
}

#[tauri::command]
pub fn mascot_end_drag() {
    if std::env::var_os("COMPANION_HITBOX_DEBUG").is_some() {
        #[cfg(target_os = "linux")]
        eprintln!("[layer] end_drag at cursor {:?}", hypr_cursor());
    }
    DRAGGING.store(false, Ordering::SeqCst);
}
