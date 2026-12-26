pub mod ai;
pub mod autostart;
pub mod config;
pub mod db;
pub mod mdx;
pub mod net;
pub mod paths;
pub mod updater;

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use percent_encoding::percent_decode_str;
use serde::Serialize;
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{
    AppHandle, Emitter, LogicalSize, Manager, RunEvent, Size, State, WebviewUrl, WebviewWindow,
    WebviewWindowBuilder, WindowEvent,
};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut, ShortcutState};

use crate::config::{AiConfig, AppConfig, NetworkConfig};
use crate::db::{Database, DefinitionResult, DictionaryInfo, HistoryItem, SuggestionItem, VocabItem};
use crate::paths::AppPaths;
use crate::updater::{UpdateCheckResult, CURRENT_VERSION};

pub struct AppState {
    pub paths: AppPaths,
    pub db: Arc<Database>,
    pub config: Mutex<AppConfig>,
    pub hidden_since: Mutex<Option<Instant>>,
    pub active_hotkey: Mutex<Option<String>>,
    pub allow_exit: AtomicBool,
}

#[derive(Debug, Clone, Serialize)]
pub struct RuntimeInfo {
    pub version: String,
    pub is_portable: bool,
    pub data_dir: String,
    pub local_dicts_dir: String,
    pub exe_path: String,
    pub platform: String,
}

fn attach_window_behaviors(window: &WebviewWindow, app_handle: AppHandle) {
    let win_clone = window.clone();
    window.on_window_event(move |event| {
        if let WindowEvent::CloseRequested { api, .. } = event {
            // Hide to system tray instead of exiting
            api.prevent_close();
            let _ = win_clone.hide();
            if let Some(state) = app_handle.try_state::<AppState>() {
                *state.hidden_since.lock().unwrap() = Some(Instant::now());
            }
        }
    });
}

pub fn show_or_create_main_window(app: &AppHandle, target_mode: Option<&str>) {
    if let Some(state) = app.try_state::<AppState>() {
        *state.hidden_since.lock().unwrap() = None;
    }

    if let Some(win) = app.get_webview_window("main") {
        let _ = win.unminimize();
        let _ = win.show();
        let _ = win.set_focus();
        if let Some(mode) = target_mode {
            let _ = apply_window_mode_size(&win, mode);
            let _ = win.emit("app://set-mode", mode);
        }
        let _ = win.emit("app://focus-search", ());
        return;
    }

    // Re-create WebView window after deep-sleep destruction
    let (default_mode, always_on_top) = app
        .try_state::<AppState>()
        .map(|s| {
            let cfg = s.config.lock().unwrap();
            (
                target_mode
                    .map(|m| m.to_string())
                    .unwrap_or_else(|| cfg.default_window_mode.clone()),
                cfg.always_on_top,
            )
        })
        .unwrap_or_else(|| ("mini".to_string(), false));

    let (w, h) = if default_mode == "workspace" {
        (900.0, 600.0)
    } else {
        (430.0, 540.0)
    };

    if let Ok(win) = WebviewWindowBuilder::new(app, "main", WebviewUrl::App("index.html".into()))
        .title("LexBuddy")
        .inner_size(w, h)
        .min_inner_size(380.0, 360.0)
        .decorations(false)
        .resizable(true)
        .center()
        .shadow(true)
        .always_on_top(always_on_top)
        .visible(true)
        .build()
    {
        attach_window_behaviors(&win, app.clone());
        let _ = win.set_focus();
    }
}

pub fn toggle_main_window(app: &AppHandle) {
    if let Some(win) = app.get_webview_window("main") {
        let visible = win.is_visible().unwrap_or(false);
        let minimized = win.is_minimized().unwrap_or(false);
        if visible && !minimized {
            let _ = win.hide();
            if let Some(state) = app.try_state::<AppState>() {
                *state.hidden_since.lock().unwrap() = Some(Instant::now());
            }
            return;
        }
    }
    show_or_create_main_window(app, None);
}

fn apply_window_mode_size(win: &WebviewWindow, mode: &str) -> Result<(), String> {
    let (w, h) = if mode == "workspace" {
        (900.0, 600.0)
    } else {
        (430.0, 540.0)
    };
    win.set_size(Size::Logical(LogicalSize::new(w, h)))
        .map_err(|e| e.to_string())?;
    Ok(())
}

fn register_hotkey(app: &AppHandle, hotkey_str: &str) -> Result<(), String> {
    let shortcut: Shortcut = hotkey_str
        .parse()
        .map_err(|e| format!("无效的快捷键 '{}': {}", hotkey_str, e))?;

    let state = app.state::<AppState>();
    let mut prev_guard = state.active_hotkey.lock().unwrap();
    if let Some(prev) = prev_guard.take() {
        if let Ok(prev_sc) = prev.parse::<Shortcut>() {
            let _ = app.global_shortcut().unregister(prev_sc);
        }
    }

    app.global_shortcut()
        .register(shortcut)
        .map_err(|e| format!("注册全局快捷键 '{}' 失败（可能已被占用）: {}", hotkey_str, e))?;
    *prev_guard = Some(hotkey_str.to_string());
    Ok(())
}

// ==================== Tauri Commands ====================

#[tauri::command]
fn get_runtime_info(state: State<'_, AppState>) -> RuntimeInfo {
    RuntimeInfo {
        version: CURRENT_VERSION.to_string(),
        is_portable: state.paths.is_portable,
        data_dir: state.paths.data_dir.to_string_lossy().to_string(),
        local_dicts_dir: state.paths.local_dicts_dir.to_string_lossy().to_string(),
        exe_path: state.paths.exe_path.to_string_lossy().to_string(),
        platform: std::env::consts::OS.to_string(),
    }
}

#[tauri::command]
fn get_config(state: State<'_, AppState>) -> AppConfig {
    state.config.lock().unwrap().clone()
}

#[tauri::command]
fn save_config(app: AppHandle, state: State<'_, AppState>, new_config: AppConfig) -> Result<AppConfig, String> {
    let old_hotkey = state.config.lock().unwrap().hotkey.clone();
    let old_autostart = state.config.lock().unwrap().auto_start;

    if new_config.hotkey != old_hotkey && !new_config.hotkey.trim().is_empty() {
        register_hotkey(&app, new_config.hotkey.trim())?;
    }
    if new_config.auto_start != old_autostart {
        autostart::set_autostart(new_config.auto_start, &state.paths.exe_path)
            .map_err(|e| format!("更新开机自启失败: {}", e))?;
    }

    new_config
        .save(&state.paths.config_path)
        .map_err(|e| e.to_string())?;
    *state.config.lock().unwrap() = new_config.clone();

    if let Some(win) = app.get_webview_window("main") {
        let _ = win.set_always_on_top(new_config.always_on_top);
    }

    Ok(new_config)
}

#[tauri::command]
fn set_window_mode(app: AppHandle, state: State<'_, AppState>, mode: String) -> Result<(), String> {
    if let Some(win) = app.get_webview_window("main") {
        apply_window_mode_size(&win, &mode)?;
    }
    let mut cfg = state.config.lock().unwrap();
    cfg.default_window_mode = mode;
    let _ = cfg.save(&state.paths.config_path);
    Ok(())
}

#[tauri::command]
fn set_always_on_top(app: AppHandle, state: State<'_, AppState>, pinned: bool) -> Result<(), String> {
    if let Some(win) = app.get_webview_window("main") {
        win.set_always_on_top(pinned).map_err(|e| e.to_string())?;
    }
    let mut cfg = state.config.lock().unwrap();
    cfg.always_on_top = pinned;
    let _ = cfg.save(&state.paths.config_path);
    Ok(())
}

#[tauri::command]
fn hide_to_tray(app: AppHandle, state: State<'_, AppState>) -> Result<(), String> {
    if let Some(win) = app.get_webview_window("main") {
        win.hide().map_err(|e| e.to_string())?;
    }
    *state.hidden_since.lock().unwrap() = Some(Instant::now());
    Ok(())
}

#[tauri::command]
async fn import_mdx_files(state: State<'_, AppState>, paths: Vec<String>) -> Result<Vec<DictionaryInfo>, String> {
    let db = state.db.clone();
    tokio::task::spawn_blocking(move || {
        let mut results = Vec::new();
        for p in paths {
            let path = PathBuf::from(&p);
            match db.import_mdx(&path) {
                Ok(info) => results.push(info),
                Err(e) => return Err(format!("导入 {} 失败: {}", p, e)),
            }
        }
        Ok(results)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn scan_local_dicts(state: State<'_, AppState>) -> Result<Vec<DictionaryInfo>, String> {
    let db = state.db.clone();
    tokio::task::spawn_blocking(move || Ok(db.scan_local_dicts_dir()))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
fn list_dictionaries(state: State<'_, AppState>) -> Result<Vec<DictionaryInfo>, String> {
    state.db.list_dictionaries().map_err(|e| e.to_string())
}

#[tauri::command]
fn set_dictionary_enabled(state: State<'_, AppState>, dict_id: i64, enabled: bool) -> Result<(), String> {
    state
        .db
        .set_dictionary_enabled(dict_id, enabled)
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn delete_dictionary(state: State<'_, AppState>, dict_id: i64) -> Result<(), String> {
    state
        .db
        .delete_dictionary(dict_id)
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn reorder_dictionaries(state: State<'_, AppState>, ordered_ids: Vec<i64>) -> Result<(), String> {
    state
        .db
        .reorder_dictionaries(&ordered_ids)
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn suggest_words(state: State<'_, AppState>, query: String, limit: Option<usize>) -> Result<Vec<SuggestionItem>, String> {
    state
        .db
        .suggest_words(&query, limit.unwrap_or(20))
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn lookup_word(state: State<'_, AppState>, word: String) -> Result<Vec<DefinitionResult>, String> {
    let db = state.db.clone();
    tokio::task::spawn_blocking(move || db.lookup_word(&word).map_err(|e| e.to_string()))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
fn get_history(state: State<'_, AppState>, limit: Option<usize>) -> Result<Vec<HistoryItem>, String> {
    state
        .db
        .get_history(limit.unwrap_or(50))
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn clear_history(state: State<'_, AppState>) -> Result<(), String> {
    state.db.clear_history().map_err(|e| e.to_string())
}

#[tauri::command]
fn toggle_vocab(state: State<'_, AppState>, word: String, note: Option<String>) -> Result<bool, String> {
    state
        .db
        .toggle_vocab(&word, note.as_deref().unwrap_or(""))
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn list_vocab(state: State<'_, AppState>) -> Result<Vec<VocabItem>, String> {
    state.db.list_vocab().map_err(|e| e.to_string())
}

#[tauri::command]
fn ask_ai_stream(
    app: AppHandle,
    state: State<'_, AppState>,
    request_id: String,
    query: String,
    bypass_cache: Option<bool>,
) -> Result<(), String> {
    let (cfg, net_cfg) = {
        let guard = state.config.lock().unwrap();
        (guard.ai.clone(), guard.network.clone())
    };
    let db = state.db.clone();
    let bypass = bypass_cache.unwrap_or(false);

    tauri::async_runtime::spawn(async move {
        if let Err(e) = ai::stream_ai_explanation(
            app.clone(),
            db,
            cfg,
            net_cfg,
            request_id.clone(),
            query,
            bypass,
        )
        .await
        {
            let _ = app.emit(
                "ai://error",
                ai::AiErrorEvent {
                    request_id,
                    message: e.to_string(),
                },
            );
        }
    });
    Ok(())
}

#[tauri::command]
async fn test_ai_config(
    state: State<'_, AppState>,
    ai_config: AiConfig,
    network_config: Option<NetworkConfig>,
) -> Result<String, String> {
    let net_cfg = network_config.unwrap_or_else(|| state.config.lock().unwrap().network.clone());
    ai::test_ai_connection(&ai_config, &net_cfg)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn test_network_proxy(network_config: NetworkConfig) -> Result<String, String> {
    net::test_proxy_connection(&network_config)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn clear_ai_cache(state: State<'_, AppState>) -> Result<(), String> {
    state.db.clear_ai_cache().map_err(|e| e.to_string())
}

#[tauri::command]
async fn check_update(state: State<'_, AppState>) -> Result<UpdateCheckResult, String> {
    let (cfg, net_cfg) = {
        let guard = state.config.lock().unwrap();
        (guard.updater.clone(), guard.network.clone())
    };
    let paths = state.paths.clone();
    updater::check_for_updates(&cfg, &net_cfg, &paths)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn install_portable_update(
    app: AppHandle,
    state: State<'_, AppState>,
    download_url: String,
    checksums_url: Option<String>,
    asset_name: Option<String>,
) -> Result<(), String> {
    let (cfg, net_cfg) = {
        let guard = state.config.lock().unwrap();
        (guard.updater.clone(), guard.network.clone())
    };
    let paths = state.paths.clone();
    updater::download_and_install_portable_update(
        app,
        &cfg,
        &net_cfg,
        &paths,
        &download_url,
        checksums_url.as_deref(),
        asset_name.as_deref(),
    )
    .await
    .map_err(|e| e.to_string())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run(paths: AppPaths, start_minimized_arg: bool) {
    let config = AppConfig::load(&paths.config_path);
    let db = Arc::new(Database::open(paths.clone()).expect("Failed to initialize LexBuddy database"));
    let db_for_protocol = db.clone();

    // Auto-scan portable dicts/ folder in background on startup
    let db_for_scan = db.clone();
    std::thread::spawn(move || {
        let _ = db_for_scan.scan_local_dicts_dir();
    });

    let initial_hotkey = config.hotkey.clone();
    let should_start_minimized = start_minimized_arg || config.start_minimized;
    let initial_mode = config.default_window_mode.clone();
    let initial_pinned = config.always_on_top;

    let app_state = AppState {
        paths,
        db,
        config: Mutex::new(config),
        hidden_since: Mutex::new(if should_start_minimized {
            Some(Instant::now())
        } else {
            None
        }),
        active_hotkey: Mutex::new(None),
        allow_exit: AtomicBool::new(false),
    };

    let app = tauri::Builder::default()
        .manage(app_state)
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            show_or_create_main_window(app, None);
        }))
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(
            tauri_plugin_global_shortcut::Builder::new()
                .with_handler(|app, _shortcut, event| {
                    if event.state() == ShortcutState::Pressed {
                        toggle_main_window(app);
                    }
                })
                .build(),
        )
        .register_uri_scheme_protocol("mdd", move |_ctx, request| {
            let raw_path = request.uri().path().trim_start_matches('/');
            let mut parts = raw_path.splitn(2, '/');
            let dict_id = parts.next().and_then(|s| s.parse::<i64>().ok());
            let rel_path = parts
                .next()
                .map(|s| percent_decode_str(s).decode_utf8_lossy().into_owned())
                .unwrap_or_default();

            if let Some(id) = dict_id {
                if let Ok(Some((bytes, mime))) = db_for_protocol.read_mdd_resource(id, &rel_path) {
                    return tauri::http::Response::builder()
                        .status(200)
                        .header("Content-Type", mime)
                        .header("Access-Control-Allow-Origin", "*")
                        .header("Cache-Control", "public, max-age=86400")
                        .body(bytes)
                        .unwrap();
                }
            }

            tauri::http::Response::builder()
                .status(404)
                .header("Access-Control-Allow-Origin", "*")
                .body(Vec::new())
                .unwrap()
        })
        .setup(move |app| {
            // 1. Setup System Tray
            let show_i = MenuItem::with_id(app, "show", "打开查词", true, None::<&str>)?;
            let mini_i = MenuItem::with_id(app, "mode_mini", "迷你卡片模式", true, None::<&str>)?;
            let work_i = MenuItem::with_id(app, "mode_workspace", "完整工作台", true, None::<&str>)?;
            let update_i = MenuItem::with_id(app, "check_update", "检查更新", true, None::<&str>)?;
            let quit_i = MenuItem::with_id(app, "quit", "退出 LexBuddy", true, None::<&str>)?;
            let menu = Menu::with_items(app, &[&show_i, &mini_i, &work_i, &update_i, &quit_i])?;

            let mut tray_builder = TrayIconBuilder::new()
                .menu(&menu)
                .tooltip("LexBuddy 词典（左键唤起查词）")
                .show_menu_on_left_click(false)
                .on_menu_event(|app, event| match event.id.as_ref() {
                    "show" => show_or_create_main_window(app, None),
                    "mode_mini" => show_or_create_main_window(app, Some("mini")),
                    "mode_workspace" => show_or_create_main_window(app, Some("workspace")),
                    "check_update" => {
                        show_or_create_main_window(app, Some("workspace"));
                        let _ = app.emit("app://open-settings", "updater");
                    }
                    "quit" => {
                        if let Some(state) = app.try_state::<AppState>() {
                            state.allow_exit.store(true, Ordering::SeqCst);
                        }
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
                        toggle_main_window(tray.app_handle());
                    }
                });

            if let Some(icon) = app.default_window_icon() {
                tray_builder = tray_builder.icon(icon.clone());
            }
            tray_builder.build(app)?;

            // 2. Register global hotkey
            if !initial_hotkey.trim().is_empty() {
                let _ = register_hotkey(app.handle(), initial_hotkey.trim());
            }

            // 3. Configure initial main window behavior
            if let Some(win) = app.get_webview_window("main") {
                attach_window_behaviors(&win, app.handle().clone());
                let _ = apply_window_mode_size(&win, &initial_mode);
                let _ = win.set_always_on_top(initial_pinned);
                if should_start_minimized {
                    let _ = win.hide();
                } else {
                    let _ = win.show();
                    let _ = win.set_focus();
                }
            }

            // 4. Background deep-sleep monitor: destroy hidden WebView after idle timeout to drop RAM to ~6-12MB
            let handle_for_sleep = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                let mut ticker = tokio::time::interval(Duration::from_secs(30));
                loop {
                    ticker.tick().await;
                    let state = handle_for_sleep.state::<AppState>();
                    let sleep_mins = state.config.lock().unwrap().sleep_after_minutes;
                    if sleep_mins == 0 {
                        continue;
                    }
                    let should_destroy = {
                        let guard = state.hidden_since.lock().unwrap();
                        guard
                            .map(|t| t.elapsed() >= Duration::from_secs(sleep_mins as u64 * 60))
                            .unwrap_or(false)
                    };
                    if should_destroy {
                        if let Some(win) = handle_for_sleep.get_webview_window("main") {
                            if !win.is_visible().unwrap_or(false) {
                                let _ = win.destroy();
                                *state.hidden_since.lock().unwrap() = None;
                            }
                        }
                    }
                }
            });

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_runtime_info,
            get_config,
            save_config,
            set_window_mode,
            set_always_on_top,
            hide_to_tray,
            import_mdx_files,
            scan_local_dicts,
            list_dictionaries,
            set_dictionary_enabled,
            delete_dictionary,
            reorder_dictionaries,
            suggest_words,
            lookup_word,
            get_history,
            clear_history,
            toggle_vocab,
            list_vocab,
            ask_ai_stream,
            test_ai_config,
            test_network_proxy,
            clear_ai_cache,
            check_update,
            install_portable_update,
        ])
        .build(tauri::generate_context!())
        .expect("Error while building LexBuddy");

    app.run(|app_handle, event| {
        if let RunEvent::ExitRequested { api, code, .. } = event {
            let explicit_exit = app_handle
                .try_state::<AppState>()
                .map(|s| s.allow_exit.load(Ordering::SeqCst))
                .unwrap_or(false);
            if code.is_none() && !explicit_exit {
                // Keep system-tray process alive when WebView window is destroyed during deep sleep
                api.prevent_exit();
            }
        }
    });
}
