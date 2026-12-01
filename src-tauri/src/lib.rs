// GNU General Public License v3.0
// Production-ready AI Desktop Companion Tauri Core

pub mod brain;
pub mod hands;
pub mod hitbox;
pub mod layer;
pub mod husk;
pub mod ipc;
pub mod secrets;
pub mod voice;

use brain::MemoryStore;
use hands::create_os_controller;
use hands::indexer::AppIndexer;
use ipc::AppState;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{Emitter, Manager};
use tauri_plugin_global_shortcut::{
    Builder as ShortcutBuilder, GlobalShortcutExt, Shortcut, ShortcutState,
};

#[derive(Clone)]
pub struct ShortcutStateMap(pub Arc<Mutex<HashMap<Shortcut, String>>>);

#[tauri::command]
fn show_dashboard(app: tauri::AppHandle) {
    if let Some(dashboard) = app.get_webview_window("dashboard") {
        let _ = dashboard.show();
        let _ = dashboard.unminimize();
        let _ = dashboard.set_focus();
        let _ = dashboard.set_size(tauri::Size::Logical(tauri::LogicalSize {
            width: 1000.0,
            height: 720.0,
        }));
    } else {
        if let Ok(w) = tauri::WebviewWindowBuilder::new(
            &app,
            "dashboard",
            tauri::WebviewUrl::App("index.html?window=dashboard".into()),
        )
        .title("Companion Dashboard")
        .inner_size(1000.0, 720.0)
        .min_inner_size(650.0, 450.0)
        .resizable(true)
        .decorations(true)
        .build()
        {
            let w_clone = w.clone();
            w.on_window_event(move |event| {
                if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                    api.prevent_close();
                    let _ = w_clone.hide();
                }
            });
            let _ = w.show();
            let _ = w.set_focus();
        }
    }
}

#[tauri::command]
fn hide_mascot(app: tauri::AppHandle) {
    if let Some(mascot) = app.get_webview_window("mascot") {
        let _ = mascot.hide();
    }
}

#[tauri::command]
fn toggle_mascot(app: tauri::AppHandle) {
    if let Some(mascot) = app.get_webview_window("mascot") {
        if mascot.is_visible().unwrap_or(true) {
            let _ = mascot.hide();
        } else {
            let _ = mascot.show();
            let _ = mascot.unminimize();
            let _ = mascot.set_focus();
        }
    }
}

#[tauri::command]
fn quit_app(app: tauri::AppHandle) {
    app.exit(0);
}

#[tauri::command]
fn hide_overlay(app: tauri::AppHandle) -> Result<(), String> {
    if let Some(overlay) = app.get_webview_window("overlay") {
        let _ = overlay.hide();
    }
    Ok(())
}

#[tauri::command]
fn draw_on_screen(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
    payload: serde_json::Value,
) -> Result<(), String> {
    let overlay = if let Some(w) = app.get_webview_window("overlay") {
        w
    } else {
        tauri::WebviewWindowBuilder::new(
            &app,
            "overlay",
            tauri::WebviewUrl::App("index.html?window=overlay".into()),
        )
        .title("Screen Annotation Overlay")
        .transparent(true)
        .decorations(false)
        .always_on_top(true)
        .skip_taskbar(true)
        .shadow(false)
        .focusable(false)
        .fullscreen(true)
        .visible(false)
        .build()
        .map_err(|e| e.to_string())?
    };

    // Store the payload so the overlay can fetch it on mount, even if the WebView has not
    // finished loading yet (otherwise the very first draw-on-screen event is silently dropped).
    if let Ok(mut pending) = state.pending_annotation.lock() {
        *pending = Some(payload.clone());
    }

    // Cover the screen. Native fullscreen on macOS switches to a new Space, which breaks a
    // click-through annotation overlay, so use simple (borderless) fullscreen there instead.
    #[cfg(target_os = "macos")]
    let _ = overlay.set_simple_fullscreen(true);
    #[cfg(not(target_os = "macos"))]
    let _ = overlay.set_fullscreen(true);
    let _ = overlay.show();
    let _ = overlay.set_always_on_top(true);
    let _ = app.emit("draw-on-screen", payload);
    // Delay set_ignore_cursor_events so the Wayland surface is fully committed,
    // then refocus the previously-active window via hyprctl.
    let overlay_clone = overlay.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_millis(150)).await;
        let _ = overlay_clone.set_ignore_cursor_events(true);
        let _ = std::process::Command::new("hyprctl")
            .args(["dispatch", "focuscurrentorlast"])
            .output();
    });
    Ok(())
}

/// Called once by the overlay window on mount: returns and clears any draw payload that was
/// emitted before the overlay finished loading. Guarantees the first annotation is rendered.
#[tauri::command]
fn take_pending_annotation(state: tauri::State<'_, AppState>) -> Result<Option<serde_json::Value>, String> {
    let mut pending = state
        .pending_annotation
        .lock()
        .map_err(|e| e.to_string())?;
    Ok(pending.take())
}

#[tauri::command]
fn clear_screen_annotations(app: tauri::AppHandle) -> Result<(), String> {
    let _ = app.emit("clear-screen-annotations", ());
    if let Some(overlay) = app.get_webview_window("overlay") {
        let _ = overlay.hide();
    }
    Ok(())
}

#[tauri::command]
fn update_global_shortcuts(
    app: tauri::AppHandle,
    shortcuts: HashMap<String, String>,
) -> Result<(), String> {
    let gs = app.global_shortcut();
    let _ = gs.unregister_all();

    if let Some(state_map) = app.try_state::<ShortcutStateMap>() {
        let mut map = state_map.0.lock().map_err(|e| e.to_string())?;
        map.clear();
        for (action, key_str) in shortcuts {
            let trimmed = key_str.trim();
            if trimmed.is_empty() {
                continue;
            }
            if let Ok(sc) = trimmed.parse::<Shortcut>() {
                if gs.register(sc.clone()).is_ok() {
                    map.insert(sc, action);
                }
            }
        }
    }
    Ok(())
}

#[tauri::command]
fn set_mascot_scale(app: tauri::AppHandle, scale: f64) -> Result<(), String> {
    let clamped_scale = scale.clamp(0.5, 3.0);

    // Where the app can move/resize its window, the mascot frontend fits the
    // window to its content (hitbox::set_mascot_viewport) as soon as it gets the
    // event below. Otherwise grow the window to the full stage.
    if !hitbox::viewport_supported() && !layer::active() {
        // Must match STAGE_W/STAGE_H in src/mascot/scale.ts.
        let width = (380.0 * clamped_scale).round();
        let height = (620.0 * clamped_scale).round();
        if let Some(mascot) = app.get_webview_window("mascot") {
            let _ = mascot.set_size(tauri::Size::Logical(tauri::LogicalSize { width, height }));
        }
    }

    let _ = app.emit("mascot-scale-changed", clamped_scale);
    Ok(())
}

#[cfg(target_os = "linux")]
fn ensure_hyprland_rules() {
    if std::env::var("HYPRLAND_INSTANCE_SIGNATURE").is_err() {
        return;
    }
    let home = match std::env::var("HOME") {
        Ok(h) => std::path::PathBuf::from(h),
        Err(_) => return,
    };

    let custom_rules_path = home.join(".config/hypr/custom/rules.lua");
    let mut should_reload = false;

    if custom_rules_path.parent().map(|p| p.exists()).unwrap_or(false) {
        let existing = std::fs::read_to_string(&custom_rules_path).unwrap_or_default();
        let mut companion_rules = String::new();
        if !existing.contains("Companion Mascot") {
            companion_rules.push_str(r#"
-- Companion Window Rules (Wayland / Hyprland)
hl.window_rule({match = {class = "^(companion)$", title = "^(Companion Mascot)$" }, float = true})
hl.window_rule({match = {class = "^(companion)$", title = "^(Companion Mascot)$" }, size = { 380, 520 }})
hl.window_rule({match = {class = "^(companion)$", title = "^(Companion Mascot)$" }, pin = true})
hl.window_rule({match = {class = "^(companion)$", title = "^(Companion Mascot)$" }, no_shadow = true})
hl.window_rule({match = {class = "^(companion)$", title = "^(Companion Mascot)$" }, no_blur = true})
hl.window_rule({match = {class = "^(companion)$", title = "^(Companion Mascot)$" }, border_size = 0})

hl.window_rule({match = {class = "^(companion)$", title = "^(Companion Dashboard)$" }, float = true})
hl.window_rule({match = {class = "^(companion)$", title = "^(Companion Dashboard)$" }, size = { 1000, 720 }})
hl.window_rule({match = {class = "^(companion)$", title = "^(Companion Dashboard)$" }, center = true})
"#);
        } else if !existing.contains("border_size = 0") {
            // Existing mascot block predates the border-removal rule; append just the missing one.
            companion_rules.push_str(r#"
hl.window_rule({match = {class = "^(companion)$", title = "^(Companion Mascot)$" }, border_size = 0})
"#);
        }
        if !existing.contains("Companion Mascot)$\" }, no_anim") {
            // The mascot window is resized/moved to fit its content; animating that reads as jitter.
            companion_rules.push_str(r#"
hl.window_rule({match = {class = "^(companion)$", title = "^(Companion Mascot)$" }, no_anim = true})
"#);
        }
        if !existing.contains("companion-mascot") {
            // On Hyprland the mascot is a layer surface: no open/close animation.
            companion_rules.push_str(r#"
hl.layer_rule({match = {namespace = "^(companion-mascot)$" }, no_anim = true})
"#);
        }
        if !existing.contains("Screen Annotation Overlay") {
            companion_rules.push_str(r#"
-- Screen Annotation Overlay Rules (Transparent, click-through, covering whole screen)
hl.window_rule({match = {class = "^(companion)$", title = "^(Screen Annotation Overlay)$" }, float = true})
hl.window_rule({match = {class = "^(companion)$", title = "^(Screen Annotation Overlay)$" }, pin = true})
hl.window_rule({match = {class = "^(companion)$", title = "^(Screen Annotation Overlay)$" }, no_shadow = true})
hl.window_rule({match = {class = "^(companion)$", title = "^(Screen Annotation Overlay)$" }, no_blur = true})
hl.window_rule({match = {class = "^(companion)$", title = "^(Screen Annotation Overlay)$" }, no_focus = true})
hl.window_rule({match = {class = "^(companion)$", title = "^(Screen Annotation Overlay)$" }, no_initial_focus = true})
hl.window_rule({match = {class = "^(companion)$", title = "^(Screen Annotation Overlay)$" }, move = {0, 0} })
hl.window_rule({match = {class = "^(companion)$", title = "^(Screen Annotation Overlay)$" }, size = {"(monitor_w)", "(monitor_h)"} })
"#);
        }
        if !companion_rules.is_empty() {
            let new_content = format!("{}{}", existing, companion_rules);
            if std::fs::write(&custom_rules_path, new_content).is_ok() {
                should_reload = true;
            }
        }
    } else {
        let hyprland_conf = home.join(".config/hypr/hyprland.conf");
        if hyprland_conf.exists() {
            let existing = std::fs::read_to_string(&hyprland_conf).unwrap_or_default();
            let mut companion_rules = String::new();
            if !existing.contains("Companion Mascot") {
                companion_rules.push_str(r#"
# Companion Window Rules (Wayland / Hyprland)
windowrulev2 = float, class:^(companion)$, title:^(Companion Mascot)$
windowrulev2 = size 380 520, class:^(companion)$, title:^(Companion Mascot)$
windowrulev2 = pin, class:^(companion)$, title:^(Companion Mascot)$
windowrulev2 = noborder, class:^(companion)$, title:^(Companion Mascot)$
windowrulev2 = noshadow, class:^(companion)$, title:^(Companion Mascot)$
windowrulev2 = noblur, class:^(companion)$, title:^(Companion Mascot)$
windowrulev2 = float, class:^(companion)$, title:^(Companion Dashboard)$
windowrulev2 = size 1000 720, class:^(companion)$, title:^(Companion Dashboard)$
windowrulev2 = center, class:^(companion)$, title:^(Companion Dashboard)$
"#);
            } else {
                // Existing mascot block predates the no-border/no-shadow/no-blur rules; append any that are missing.
                if !existing.contains("noborder, class:^(companion)$, title:^(Companion Mascot)") {
                    companion_rules.push_str(r#"windowrulev2 = noborder, class:^(companion)$, title:^(Companion Mascot)$
"#);
                }
                if !existing.contains("noshadow, class:^(companion)$, title:^(Companion Mascot)") {
                    companion_rules.push_str(r#"windowrulev2 = noshadow, class:^(companion)$, title:^(Companion Mascot)$
"#);
                }
                if !existing.contains("noblur, class:^(companion)$, title:^(Companion Mascot)") {
                    companion_rules.push_str(r#"windowrulev2 = noblur, class:^(companion)$, title:^(Companion Mascot)$
"#);
                }
            }
            if !existing.contains("Screen Annotation Overlay") {
                companion_rules.push_str(r#"
windowrulev2 = float, class:^(companion)$, title:^(Screen Annotation Overlay)$
windowrulev2 = pin, class:^(companion)$, title:^(Screen Annotation Overlay)$
windowrulev2 = noborder, class:^(companion)$, title:^(Screen Annotation Overlay)$
windowrulev2 = noshadow, class:^(companion)$, title:^(Screen Annotation Overlay)$
windowrulev2 = noblur, class:^(companion)$, title:^(Screen Annotation Overlay)$
windowrulev2 = nofocus, class:^(companion)$, title:^(Screen Annotation Overlay)$
windowrulev2 = move 0 0, class:^(companion)$, title:^(Screen Annotation Overlay)$
windowrulev2 = size 100% 100%, class:^(companion)$, title:^(Screen Annotation Overlay)$
"#);
            }
            if !companion_rules.is_empty() {
                let new_content = format!("{}\n{}", existing, companion_rules);
                if std::fs::write(&hyprland_conf, new_content).is_ok() {
                    should_reload = true;
                }
            }
        }
    }

    if should_reload {
        let _ = std::process::Command::new("hyprctl").arg("reload").output();
    }
}

#[tauri::command]
fn open_devtools(_app: tauri::AppHandle) {
    #[cfg(debug_assertions)]
    if let Some(mascot) = _app.get_webview_window("mascot") {
        mascot.open_devtools();
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let shortcut_map = Arc::new(Mutex::new(HashMap::<Shortcut, String>::new()));
    let map_clone = shortcut_map.clone();

    let shortcut_plugin = ShortcutBuilder::new().with_handler(move |app, shortcut, event| {
        if event.state() == ShortcutState::Pressed {
            let action = {
                let lock = map_clone.lock().ok();
                lock.and_then(|m| m.get(shortcut).cloned())
            };
            if let Some(act) = action {
                match act.as_str() {
                    "toggle_mascot" => {
                        toggle_mascot(app.clone());
                    }
                    "open_settings" => {
                        show_dashboard(app.clone());
                    }
                    "toggle_history" => {
                        let _ = app.emit("toggle-history", ());
                    }
                    "quit_app" => {
                        app.exit(0);
                    }
                    _ => {}
                }
            }
        }
    });

    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(shortcut_plugin.build())
        .manage(ShortcutStateMap(shortcut_map.clone()))
        .setup(move |app| {
            let app_handle = app.handle().clone();

            // 1. Initialize SQLite Long-Term Memory Store
            let db_path = if let Ok(data_dir) = app.path().app_data_dir() {
                let _ = std::fs::create_dir_all(&data_dir);
                data_dir.join("companion_memory.db")
            } else {
                let mut p = std::env::temp_dir();
                p.push("companion_memory.db");
                p
            };
            println!("[MemoryStore] SQLite path: {:?}", db_path);
            let memory_store = Arc::new(
                MemoryStore::new(db_path.to_str().unwrap_or("companion_memory.db"))
                    .expect("Failed to initialize SQLite memory database"),
            );

            // 2. Initialize OS Controller using native platform factory
            let os_controller = create_os_controller(memory_store.clone());

            // 3. Register Global App State
            app.manage(AppState {
                os_controller,
                memory_store: memory_store.clone(),
                pending_annotation: Arc::new(Mutex::new(None)),
            });

            // Native voice state (holds the speaking child process)
            app.manage(voice::VoiceState::default());

            // Mascot input hit region (click-through outside the visible UI)
            app.manage(hitbox::HitRegionState::default());
            app.manage(hitbox::ViewportState::default());
            #[cfg(not(target_os = "linux"))]
            hitbox::spawn_cursor_poller(app.handle().clone(), "mascot");

            #[cfg(target_os = "linux")]
            ensure_hyprland_rules();

            // The mascot starts hidden (tauri.conf.json) so that, on Hyprland, it can
            // become a layer surface before it is first shown (see layer.rs).
            if let Some(mascot) = app.get_webview_window("mascot") {
                let _ = mascot.set_size(tauri::Size::Logical(tauri::LogicalSize {
                    width: 380.0,
                    height: 620.0,
                }));
                if layer::init(&mascot, 380.0, 620.0) {
                    eprintln!("[layer] mascot runs as a layer surface");
                }
                let _ = mascot.show();
            }

            // 4. Hook close request on dashboard window so it hides instead of destroying
            if let Some(dashboard) = app.get_webview_window("dashboard") {
                let d_clone = dashboard.clone();
                dashboard.on_window_event(move |event| {
                    if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                        api.prevent_close();
                        let _ = d_clone.hide();
                    }
                });
            }

            // 5. Build System Tray Menu & Tray Icon
            let toggle_item = MenuItem::with_id(
                &app_handle,
                "toggle_mascot",
                "Показать / Скрыть компаньона",
                true,
                None::<&str>,
            )?;
            let settings_item =
                MenuItem::with_id(&app_handle, "settings", "Настройки", true, None::<&str>)?;
            let quit_item =
                MenuItem::with_id(&app_handle, "quit", "Выход", true, None::<&str>)?;
            let tray_menu =
                Menu::with_items(&app_handle, &[&toggle_item, &settings_item, &quit_item])?;

            let mut tray_builder = TrayIconBuilder::with_id("main-tray")
                .tooltip("AI Desktop Companion")
                .menu(&tray_menu)
                .show_menu_on_left_click(false)
                .on_menu_event(move |app, event| match event.id.as_ref() {
                    "toggle_mascot" => {
                        toggle_mascot(app.clone());
                    }
                    "settings" => {
                        show_dashboard(app.clone());
                    }
                    "quit" => {
                        app.exit(0);
                    }
                    _ => {}
                })
                .on_tray_icon_event(|tray, event| {
                    if let TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    } = event
                    {
                        let app = tray.app_handle();
                        toggle_mascot(app.clone());
                    }
                });

            if let Some(icon) = app.default_window_icon() {
                tray_builder = tray_builder.icon(icon.clone());
            }
            tray_builder.build(app)?;

            // 6. Register initial default global shortcuts
            let default_shortcuts = [
                ("toggle_mascot", "Ctrl+Shift+H"),
                ("open_settings", "Ctrl+Shift+S"),
                ("toggle_history", "Ctrl+Shift+L"),
                ("quit_app", "Ctrl+Shift+Q"),
            ];
            let gs = app_handle.global_shortcut();
            if let Ok(mut initial_map) = shortcut_map.lock() {
                for (act, key) in default_shortcuts {
                    if let Ok(sc) = key.parse::<Shortcut>() {
                        if gs.register(sc.clone()).is_ok() {
                            initial_map.insert(sc, act.to_string());
                        }
                    }
                }
            }

            // 7. Lazy First-Run App Indexing (Non-blocking background thread)
            let store_indexer = memory_store.clone();
            tauri::async_runtime::spawn(async move {
                if store_indexer.count_installed_apps().unwrap_or(0) == 0 {
                    println!("[AppIndexer] First-run detected: performing background XDG desktop application indexing...");
                    let apps = AppIndexer::scan();
                    let count = apps.len();
                    if let Ok(inserted) = store_indexer.upsert_installed_apps(&apps) {
                        println!("[AppIndexer] Background scan complete: indexed {} of {} applications into SQLite.", inserted, count);
                    }
                }
            });

            // 8. Spawn Async Husk Mode Socket Listener
            let husk_handle = app_handle.clone();
            tauri::async_runtime::spawn(async move {
                if let Err(err) = husk::start_husk_listener(husk_handle).await {
                    eprintln!("[HuskMode] Fatal error in socket listener: {}", err);
                }
            });

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            secrets::secret_get,
            secrets::secret_set,
            ipc::get_system_context,
            ipc::refresh_system_index,
            ipc::get_active_window,
            ipc::open_url,
            ipc::launch_app,
            ipc::launch_application,
            ipc::execute_sandboxed_shell,
            ipc::save_memory_entry,
            ipc::search_memory,
            ipc::get_all_memories,
            ipc::delete_memory,
            ipc::get_relevant_memory_context,
            ipc::set_window_clickthrough,
            ipc::get_permission_mode,
            ipc::set_permission_mode,
            hands::vision::capture_screen_snapshot,
            show_dashboard,
            hide_mascot,
            toggle_mascot,
            set_mascot_scale,
            quit_app,
            update_global_shortcuts,
            open_devtools,
            hide_overlay,
            draw_on_screen,
            take_pending_annotation,
            clear_screen_annotations,
            voice::tts_available,
            voice::tts_piper_available,
            voice::tts_piper_setup,
            voice::tts_speak,
            voice::tts_stop,
            voice::download::voice_download_cancel,
            voice::registry::voice_list,
            voice::registry::voice_update,
            voice::registry::voice_delete,
            voice::registry::voice_synthesize,
            voice::registry::voice_warmup,
            voice::audio::voice_play,
            voice::audio::voice_play_url,
            voice::audio::voice_stop,
            voice::audio::voice_discard,
            voice::registry::voice_install_piper,
            voice::registry::voice_import,
            voice::registry::voice_import_url,
            voice::registry::voice_search_hf,
            voice::registry::voice_hf_model,
            voice::registry::voice_install_hf,
            voice::rvc::voice_runtime_status,
            voice::rvc::voice_runtime_install,
            voice::rvc::voice_runtime_remove,
            hitbox::set_hit_region,
            hitbox::set_mascot_viewport,
            layer::mascot_begin_drag,
            layer::mascot_end_drag,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_shortcut_parsing() {
        let valid_keys = [
            "Ctrl+Shift+H",
            "Ctrl+Shift+S",
            "Ctrl+Shift+L",
            "Ctrl+Shift+Q",
            "Alt+H",
            "CommandOrControl+Shift+H",
        ];
        for k in valid_keys {
            assert!(
                k.parse::<Shortcut>().is_ok(),
                "Failed to parse valid shortcut: {}",
                k
            );
        }

        let invalid_keys = ["", "InvalidKeyCombo123", "   "];
        for k in invalid_keys {
            assert!(
                k.parse::<Shortcut>().is_err(),
                "Expected parse error for invalid shortcut: {}",
                k
            );
        }
    }

    #[test]
    fn test_shortcut_state_map() {
        let map = Arc::new(Mutex::new(HashMap::<Shortcut, String>::new()));
        let sc: Shortcut = "Ctrl+Shift+H".parse().unwrap();
        {
            let mut lock = map.lock().unwrap();
            lock.insert(sc.clone(), "toggle_mascot".to_string());
        }

        let lock = map.lock().unwrap();
        assert_eq!(lock.get(&sc).map(|s| s.as_str()), Some("toggle_mascot"));
    }
}
