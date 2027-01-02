pub mod ai;
pub mod autostart;
pub mod config;
pub mod db;
pub mod mdx;
pub mod net;
pub mod online_dict;
pub mod paths;
pub mod theme_icon;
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

use crate::config::{AiConfig, AppConfig, NetworkConfig, UpdaterConfig};
use crate::db::{
    Database, DefinitionResult, DictionaryInfo, HistoryItem, SuggestionItem, VocabImportResult,
    VocabItem,
};
use crate::paths::AppPaths;
use crate::updater::{UpdateCheckResult, CURRENT_VERSION};

#[derive(Debug, Clone, Serialize, Default)]
pub struct PendingOpen {
    pub mode: Option<String>,
    pub settings_section: Option<String>,
}

pub struct AppState {
    pub paths: AppPaths,
    pub db: Arc<Database>,
    pub config: Mutex<AppConfig>,
    pub hidden_since: Mutex<Option<Instant>>,
    pub active_hotkey: Mutex<Option<String>>,
    pub hotkey_error: Mutex<Option<String>>,
    pub pending_open: Mutex<Option<PendingOpen>>,
    pub ai_cancel_tx: Mutex<tokio::sync::watch::Sender<String>>,
    pub online_cancel_tx: Mutex<tokio::sync::watch::Sender<String>>,
    pub ai_http_client: Mutex<Option<(NetworkConfig, reqwest::Client)>>,
    pub current_is_dark: AtomicBool,
    pub allow_exit: AtomicBool,
    /// Whether this launch is still in its initial hidden state (`--minimized` or
    /// `start_minimized`). Cleared as soon as the user explicitly opens the window.
    pub launch_minimized: AtomicBool,
    /// Set once the frontend has loaded config and painted its first themed frame.
    pub frontend_ready: AtomicBool,
    /// Ensures the initial reveal of a window happens at most once.
    pub startup_revealed: AtomicBool,
}

#[derive(Debug, Clone, Serialize)]
pub struct RuntimeInfo {
    pub version: String,
    pub is_portable: bool,
    pub data_dir: String,
    pub local_dicts_dir: String,
    pub exe_path: String,
    pub platform: String,
    pub hotkey_error: Option<String>,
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

const MINI_WINDOW_SIZE: (f64, f64) = (520.0, 560.0);
const WORKSPACE_WINDOW_SIZE: (f64, f64) = (900.0, 600.0);

fn window_size_for_mode(mode: &str) -> (f64, f64) {
    if mode == "workspace" {
        WORKSPACE_WINDOW_SIZE
    } else {
        MINI_WINDOW_SIZE
    }
}

fn build_tray_menu(app: &AppHandle, disable_mini_mode: bool) -> tauri::Result<Menu<tauri::Wry>> {
    let show_i = MenuItem::with_id(app, "show", "打开查词", true, None::<&str>)?;
    let work_i = MenuItem::with_id(app, "mode_workspace", "完整工作台", true, None::<&str>)?;
    let update_i = MenuItem::with_id(app, "check_update", "检查更新", true, None::<&str>)?;
    let quit_i = MenuItem::with_id(app, "quit", "退出 LexBuddy", true, None::<&str>)?;
    if disable_mini_mode {
        Menu::with_items(app, &[&show_i, &work_i, &update_i, &quit_i])
    } else {
        let mini_i = MenuItem::with_id(app, "mode_mini", "迷你卡片模式", true, None::<&str>)?;
        Menu::with_items(app, &[&show_i, &mini_i, &work_i, &update_i, &quit_i])
    }
}

fn window_bg_color(is_dark: bool) -> tauri::utils::config::Color {
    if is_dark {
        tauri::utils::config::Color(20, 23, 31, 255)
    } else {
        tauri::utils::config::Color(248, 250, 252, 255)
    }
}

/// Show/focus the window reliably. On Windows, background processes can be denied foreground
/// activation, and windows created with `visible: false` may not be painted or brought forward
/// by Tauri's `show()` alone, so also call Win32 directly on the main thread.
fn show_and_focus_window(win: &WebviewWindow, keep_on_top: bool) {
    let _ = win.unminimize();
    let _ = win.show();
    let _ = win.set_focus();
    #[cfg(windows)]
    {
        let win_clone = win.clone();
        let _ = win.run_on_main_thread(move || {
            if let Ok(hwnd) = win_clone.hwnd() {
                win32_show_and_bring_to_front(hwnd.0 as *mut std::ffi::c_void, keep_on_top);
            }
            let _ = win_clone.set_focus();
        });
    }
    #[cfg(not(windows))]
    {
        let _ = keep_on_top;
    }
}

#[cfg(windows)]
fn win32_show_and_bring_to_front(hwnd: *mut std::ffi::c_void, keep_on_top: bool) {
    const SW_SHOW: i32 = 5;
    const SW_RESTORE: i32 = 9;
    const SWP_NOSIZE: u32 = 0x0001;
    const SWP_NOMOVE: u32 = 0x0002;
    const SWP_SHOWWINDOW: u32 = 0x0040;
    const HWND_TOPMOST: *mut std::ffi::c_void = -1isize as *mut std::ffi::c_void;
    const HWND_NOTOPMOST: *mut std::ffi::c_void = -2isize as *mut std::ffi::c_void;

    #[link(name = "user32")]
    extern "system" {
        fn IsIconic(h_wnd: *mut std::ffi::c_void) -> i32;
        fn ShowWindow(h_wnd: *mut std::ffi::c_void, n_cmd_show: i32) -> i32;
        fn SetWindowPos(
            h_wnd: *mut std::ffi::c_void,
            h_wnd_insert_after: *mut std::ffi::c_void,
            x: i32,
            y: i32,
            cx: i32,
            cy: i32,
            u_flags: u32,
        ) -> i32;
        fn BringWindowToTop(h_wnd: *mut std::ffi::c_void) -> i32;
        fn SetForegroundWindow(h_wnd: *mut std::ffi::c_void) -> i32;
    }

    // SAFETY: `hwnd` is the valid Win32 handle of LexBuddy's main window on the UI thread.
    unsafe {
        if IsIconic(hwnd) != 0 {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        } else {
            let _ = ShowWindow(hwnd, SW_SHOW);
        }
        if !keep_on_top {
            // Briefly toggling TOPMOST raises a window from a background process above the
            // current foreground window, then restores the user's normal stacking state.
            let _ = SetWindowPos(
                hwnd,
                HWND_TOPMOST,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW,
            );
            let _ = SetWindowPos(
                hwnd,
                HWND_NOTOPMOST,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW,
            );
        }
        let _ = BringWindowToTop(hwnd);
        let _ = SetForegroundWindow(hwnd);
    }
}

/// Defer showing the window to the next event-loop turn. The single-instance callback runs
/// inside a Win32 WNDPROC (WM_COPYDATA); creating/showing a WebView2 window there can fail or
/// block the second instance, so schedule it as a task instead.
fn defer_show_or_create_main_window(app: &AppHandle) {
    let app = app.clone();
    std::thread::spawn(move || {
        let app_for_main = app.clone();
        let _ = app.run_on_main_thread(move || {
            show_or_create_main_window(&app_for_main, None, None);
        });
    });
}

/// Show the initial window exactly once, unless this is a still-unopened minimized launch
/// or the user has already hidden it to tray.
fn reveal_window_once(app: &AppHandle) {
    let Some(state) = app.try_state::<AppState>() else {
        return;
    };
    if state.launch_minimized.load(Ordering::SeqCst)
        || state.hidden_since.lock().unwrap().is_some()
    {
        return;
    }
    if state
        .startup_revealed
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        return;
    }
    if let Some(win) = app.get_webview_window("main") {
        let _ = win.set_background_color(Some(window_bg_color(
            state.current_is_dark.load(Ordering::SeqCst),
        )));
        let pinned = state.config.lock().unwrap().always_on_top;
        show_and_focus_window(&win, pinned);
    }
}

/// The main window is created hidden so no blank/white frame can flash on screen. Reveal it
/// once the frontend reports its first themed frame, or after a 2.5s safety timeout if the
/// frontend never signals (so a broken page cannot leave the app stuck in the tray).
fn schedule_startup_reveal(app: &AppHandle) {
    let app_handle = app.clone();
    tauri::async_runtime::spawn(async move {
        for _ in 0..50 {
            let ready = app_handle
                .try_state::<AppState>()
                .map(|s| {
                    s.frontend_ready.load(Ordering::SeqCst)
                        || s.launch_minimized.load(Ordering::SeqCst)
                        || s.startup_revealed.load(Ordering::SeqCst)
                })
                .unwrap_or(true);
            if ready {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        reveal_window_once(&app_handle);
    });
}

pub fn show_or_create_main_window(
    app: &AppHandle,
    target_mode: Option<&str>,
    settings_section: Option<&str>,
) {
    let disable_mini = app
        .try_state::<AppState>()
        .map(|s| s.config.lock().unwrap().disable_mini_mode)
        .unwrap_or(false);
    let pinned = app
        .try_state::<AppState>()
        .map(|s| s.config.lock().unwrap().always_on_top)
        .unwrap_or(false);
    let effective_target = target_mode.map(|m| if disable_mini { "workspace" } else { m });

    if let Some(state) = app.try_state::<AppState>() {
        state.launch_minimized.store(false, Ordering::SeqCst);
        *state.hidden_since.lock().unwrap() = None;
    }

    if let Some(win) = app.get_webview_window("main") {
        if let Some(state) = app.try_state::<AppState>() {
            state.startup_revealed.store(true, Ordering::SeqCst);
        }
        show_and_focus_window(&win, pinned);
        if let Some(mode) = effective_target {
            let _ = apply_window_mode_size(&win, mode);
            let _ = win.emit("app://set-mode", mode);
        } else if disable_mini {
            let _ = win.emit("app://set-mode", "workspace");
        }
        if let Some(section) = settings_section {
            let _ = win.emit("app://open-settings", section);
        } else {
            let _ = win.emit("app://focus-search", ());
        }
        return;
    }

    // Re-create WebView window after deep-sleep destruction
    let (default_mode, always_on_top, color_theme, is_dark) = app
        .try_state::<AppState>()
        .map(|s| {
            let cfg = s.config.lock().unwrap();
            let resolved_mode = if cfg.disable_mini_mode {
                "workspace".to_string()
            } else {
                effective_target
                    .map(|m| m.to_string())
                    .unwrap_or_else(|| cfg.default_window_mode.clone())
            };
            (
                resolved_mode,
                cfg.always_on_top,
                cfg.color_theme.clone(),
                s.current_is_dark.load(Ordering::SeqCst),
            )
        })
        .unwrap_or_else(|| ("mini".to_string(), false, "cobalt".to_string(), false));

    // Store one-shot target state so the freshly mounted React app applies the exact mode & tab
    if let Some(state) = app.try_state::<AppState>() {
        *state.pending_open.lock().unwrap() = Some(PendingOpen {
            mode: Some(default_mode.clone()),
            settings_section: settings_section.map(|s| s.to_string()),
        });
    }

    let (w, h) = window_size_for_mode(&default_mode);

    if let Ok(win) = WebviewWindowBuilder::new(app, "main", WebviewUrl::App("index.html".into()))
        .title("LexBuddy")
        .inner_size(w, h)
        .min_inner_size(420.0, 380.0)
        .decorations(false)
        .resizable(true)
        .center()
        .shadow(true)
        .always_on_top(always_on_top)
        .visible(false)
        .background_color(window_bg_color(is_dark))
        .build()
    {
        if let Some(state) = app.try_state::<AppState>() {
            state.frontend_ready.store(false, Ordering::SeqCst);
            state.startup_revealed.store(false, Ordering::SeqCst);
        }
        attach_window_behaviors(&win, app.clone());
        theme_icon::apply_app_icon(app, &color_theme, is_dark);
        // Reveal once the recreated WebView has painted instead of flashing a blank window.
        schedule_startup_reveal(app);
    }
}

pub fn toggle_main_window(app: &AppHandle) {
    if let Some(win) = app.get_webview_window("main") {
        let visible = win.is_visible().unwrap_or(false);
        let minimized = win.is_minimized().unwrap_or(false);
        let focused = win.is_focused().unwrap_or(false);
        if visible && !minimized && focused {
            let _ = win.hide();
            if let Some(state) = app.try_state::<AppState>() {
                *state.hidden_since.lock().unwrap() = Some(Instant::now());
            }
            return;
        }
    }
    show_or_create_main_window(app, None, None);
}

fn apply_window_mode_size(win: &WebviewWindow, mode: &str) -> Result<(), String> {
    let (w, h) = window_size_for_mode(mode);
    win.set_size(Size::Logical(LogicalSize::new(w, h)))
        .map_err(|e| e.to_string())?;
    Ok(())
}

fn unregister_hotkey(app: &AppHandle) {
    let state = app.state::<AppState>();
    let mut prev_guard = state.active_hotkey.lock().unwrap();
    if let Some(prev) = prev_guard.take() {
        if let Ok(prev_sc) = prev.parse::<Shortcut>() {
            let _ = app.global_shortcut().unregister(prev_sc);
        }
    }
}

fn register_hotkey(app: &AppHandle, hotkey_str: &str) -> Result<(), String> {
    let shortcut: Shortcut = hotkey_str
        .parse()
        .map_err(|e| format!("无效的快捷键 '{}': {}", hotkey_str, e))?;

    let state = app.state::<AppState>();
    let mut prev_guard = state.active_hotkey.lock().unwrap();
    let prev_opt = prev_guard.take();
    if let Some(ref prev) = prev_opt {
        if let Ok(prev_sc) = prev.parse::<Shortcut>() {
            let _ = app.global_shortcut().unregister(prev_sc);
        }
    }

    if let Err(e) = app.global_shortcut().register(shortcut) {
        // Restore previous hotkey so user is not left without a shortcut
        if let Some(prev) = prev_opt {
            if let Ok(prev_sc) = prev.parse::<Shortcut>() {
                if app.global_shortcut().register(prev_sc).is_ok() {
                    *prev_guard = Some(prev);
                }
            }
        }
        return Err(format!("注册全局快捷键 '{}' 失败（可能已被占用）: {}", hotkey_str, e));
    }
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
        hotkey_error: state.hotkey_error.lock().unwrap().clone(),
    }
}

#[tauri::command]
fn take_pending_open(state: State<'_, AppState>) -> Option<PendingOpen> {
    state.pending_open.lock().unwrap().take()
}

#[tauri::command]
fn get_config(state: State<'_, AppState>) -> AppConfig {
    state.config.lock().unwrap().clone()
}

#[tauri::command]
fn save_config(app: AppHandle, state: State<'_, AppState>, new_config: AppConfig) -> Result<AppConfig, String> {
    let new_config = new_config.normalized();
    let (old_hotkey, old_autostart, old_disable_mini) = {
        let guard = state.config.lock().unwrap();
        (guard.hotkey.clone(), guard.auto_start, guard.disable_mini_mode)
    };

    let new_hk = new_config.hotkey.trim();
    let hotkey_changed = new_hk != old_hotkey.trim();
    if hotkey_changed {
        if new_hk.is_empty() {
            unregister_hotkey(&app);
            *state.hotkey_error.lock().unwrap() = None;
        } else {
            register_hotkey(&app, new_hk)?;
            *state.hotkey_error.lock().unwrap() = None;
        }
    }

    let rollback_hotkey = || {
        if hotkey_changed {
            let old_trimmed = old_hotkey.trim();
            if old_trimmed.is_empty() {
                unregister_hotkey(&app);
            } else {
                let _ = register_hotkey(&app, old_trimmed);
            }
        }
    };

    let autostart_changed = new_config.auto_start != old_autostart;
    if autostart_changed {
        if let Err(e) = autostart::set_autostart(new_config.auto_start, &state.paths.exe_path) {
            rollback_hotkey();
            return Err(format!("更新开机自启失败: {}", e));
        }
    }

    {
        let mut guard = state.config.lock().unwrap();
        if let Err(e) = new_config.save(&state.paths.config_path) {
            drop(guard);
            if autostart_changed {
                let _ = autostart::set_autostart(old_autostart, &state.paths.exe_path);
            }
            rollback_hotkey();
            return Err(e.to_string());
        }
        *guard = new_config.clone();
    }

    if let Some(win) = app.get_webview_window("main") {
        let _ = win.set_always_on_top(new_config.always_on_top);
        if new_config.disable_mini_mode && !old_disable_mini {
            let _ = apply_window_mode_size(&win, "workspace");
        }
    }
    if new_config.disable_mini_mode != old_disable_mini {
        if let Some(tray) = app.tray_by_id("main-tray") {
            if let Ok(menu) = build_tray_menu(&app, new_config.disable_mini_mode) {
                let _ = tray.set_menu(Some(menu));
            }
        }
    }
    let is_dark = state.current_is_dark.load(Ordering::SeqCst);
    theme_icon::apply_app_icon(&app, &new_config.color_theme, is_dark);

    Ok(new_config)
}

#[tauri::command]
fn set_theme_icon(
    app: AppHandle,
    state: State<'_, AppState>,
    color_theme: String,
    is_dark: bool,
) {
    state.current_is_dark.store(is_dark, Ordering::SeqCst);
    theme_icon::apply_app_icon(&app, &color_theme, is_dark);
    if let Some(win) = app.get_webview_window("main") {
        let _ = win.set_background_color(Some(window_bg_color(is_dark)));
    }
}

#[tauri::command]
fn set_window_mode(app: AppHandle, state: State<'_, AppState>, mode: String) -> Result<(), String> {
    let mut cfg = state.config.lock().unwrap();
    let effective_mode = if cfg.disable_mini_mode {
        "workspace".to_string()
    } else if mode == "workspace" {
        "workspace".to_string()
    } else {
        "mini".to_string()
    };
    if let Some(win) = app.get_webview_window("main") {
        apply_window_mode_size(&win, &effective_mode)?;
    }
    cfg.default_window_mode = effective_mode;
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
fn show_window_system_menu(app: AppHandle) -> Result<(), String> {
    #[cfg(windows)]
    {
        let Some(win) = app.get_webview_window("main") else {
            return Ok(());
        };
        let win_clone = win.clone();
        win.run_on_main_thread(move || {
            let Ok(hwnd) = win_clone.hwnd() else {
                return;
            };
            show_win32_system_menu(hwnd.0 as *mut std::ffi::c_void);
        })
        .map_err(|e| e.to_string())?;
    }
    #[cfg(not(windows))]
    {
        let _ = app;
    }
    Ok(())
}

#[cfg(windows)]
fn show_win32_system_menu(hwnd: *mut std::ffi::c_void) {
    const MF_BYCOMMAND: u32 = 0x0000_0000;
    const MF_ENABLED: u32 = 0x0000_0000;
    const MF_GRAYED: u32 = 0x0000_0001;
    const TPM_LEFTALIGN: u32 = 0x0000;
    const TPM_TOPALIGN: u32 = 0x0000;
    const TPM_RIGHTBUTTON: u32 = 0x0002;
    const TPM_RETURNCMD: u32 = 0x0100;
    const WM_SYSCOMMAND: u32 = 0x0112;
    const WM_NULL: u32 = 0x0000;
    const SC_SIZE: u32 = 0xF000;
    const SC_MOVE: u32 = 0xF010;
    const SC_MINIMIZE: u32 = 0xF020;
    const SC_MAXIMIZE: u32 = 0xF030;
    const SC_CLOSE: u32 = 0xF060;
    const SC_RESTORE: u32 = 0xF120;

    #[repr(C)]
    struct Point {
        x: i32,
        y: i32,
    }

    #[link(name = "user32")]
    extern "system" {
        fn GetSystemMenu(h_wnd: *mut std::ffi::c_void, b_revert: i32) -> *mut std::ffi::c_void;
        fn EnableMenuItem(
            h_menu: *mut std::ffi::c_void,
            u_id_enable_item: u32,
            u_enable: u32,
        ) -> i32;
        fn GetCursorPos(lp_point: *mut Point) -> i32;
        fn SetForegroundWindow(h_wnd: *mut std::ffi::c_void) -> i32;
        fn IsZoomed(h_wnd: *mut std::ffi::c_void) -> i32;
        fn TrackPopupMenu(
            h_menu: *mut std::ffi::c_void,
            u_flags: u32,
            x: i32,
            y: i32,
            n_reserved: i32,
            h_wnd: *mut std::ffi::c_void,
            prc_rect: *const std::ffi::c_void,
        ) -> i32;
        fn PostMessageW(
            h_wnd: *mut std::ffi::c_void,
            msg: u32,
            w_param: usize,
            l_param: isize,
        ) -> i32;
    }

    // SAFETY: `hwnd` is a valid Win32 window handle owned by the main UI thread.
    unsafe {
        let h_menu = GetSystemMenu(hwnd, 0);
        if h_menu.is_null() {
            return;
        }
        let is_max = IsZoomed(hwnd) != 0;
        let _ = EnableMenuItem(
            h_menu,
            SC_RESTORE,
            MF_BYCOMMAND | if is_max { MF_ENABLED } else { MF_GRAYED },
        );
        let _ = EnableMenuItem(
            h_menu,
            SC_MOVE,
            MF_BYCOMMAND | if is_max { MF_GRAYED } else { MF_ENABLED },
        );
        let _ = EnableMenuItem(
            h_menu,
            SC_SIZE,
            MF_BYCOMMAND | if is_max { MF_GRAYED } else { MF_ENABLED },
        );
        let _ = EnableMenuItem(h_menu, SC_MINIMIZE, MF_BYCOMMAND | MF_ENABLED);
        let _ = EnableMenuItem(
            h_menu,
            SC_MAXIMIZE,
            MF_BYCOMMAND | if is_max { MF_GRAYED } else { MF_ENABLED },
        );
        let _ = EnableMenuItem(h_menu, SC_CLOSE, MF_BYCOMMAND | MF_ENABLED);

        let mut pt = Point { x: 0, y: 0 };
        if GetCursorPos(&mut pt) == 0 {
            return;
        }
        let _ = SetForegroundWindow(hwnd);
        let cmd = TrackPopupMenu(
            h_menu,
            TPM_LEFTALIGN | TPM_TOPALIGN | TPM_RETURNCMD | TPM_RIGHTBUTTON,
            pt.x,
            pt.y,
            0,
            hwnd,
            std::ptr::null(),
        );
        // Per TrackPopupMenu docs, post WM_NULL to finalize menu dismissal tracking.
        let _ = PostMessageW(hwnd, WM_NULL, 0, 0);
        if cmd > 0 {
            let _ = PostMessageW(hwnd, WM_SYSCOMMAND, cmd as usize, 0);
        }
    }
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
async fn delete_dictionary(state: State<'_, AppState>, dict_id: i64) -> Result<(), String> {
    let db = state.db.clone();
    tokio::task::spawn_blocking(move || db.delete_dictionary(dict_id).map_err(|e| e.to_string()))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
fn reorder_dictionaries(state: State<'_, AppState>, ordered_ids: Vec<i64>) -> Result<(), String> {
    state
        .db
        .reorder_dictionaries(&ordered_ids)
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn suggest_words(
    state: State<'_, AppState>,
    query: String,
    limit: Option<usize>,
) -> Result<Vec<SuggestionItem>, String> {
    let db = state.db.clone();
    let lim = limit.unwrap_or(20);
    tokio::task::spawn_blocking(move || db.suggest_words(&query, lim).map_err(|e| e.to_string()))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn lookup_word(
    state: State<'_, AppState>,
    word: String,
    record_history: Option<bool>,
) -> Result<Vec<DefinitionResult>, String> {
    let db = state.db.clone();
    let rec = record_history.unwrap_or(true);
    tokio::task::spawn_blocking(move || {
        db.lookup_word_with_options(&word, rec)
            .map_err(|e| e.to_string())
    })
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
async fn export_vocab_file(state: State<'_, AppState>, path: String) -> Result<usize, String> {
    let db = state.db.clone();
    tokio::task::spawn_blocking(move || {
        db.export_vocab_to_file(PathBuf::from(&path).as_path())
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn import_vocab_file(
    state: State<'_, AppState>,
    path: String,
) -> Result<VocabImportResult, String> {
    let db = state.db.clone();
    tokio::task::spawn_blocking(move || {
        db.import_vocab_from_file(PathBuf::from(&path).as_path())
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn ask_ai_stream(
    state: State<'_, AppState>,
    request_id: String,
    query: String,
    bypass_cache: Option<bool>,
    on_chunk: tauri::ipc::Channel<ai::AiChunkEvent>,
) -> Result<ai::AiAskResult, String> {
    let (cfg, net_cfg) = {
        let guard = state.config.lock().unwrap();
        (guard.ai.clone(), guard.network.clone())
    };
    let cancel_rx = {
        let tx = state.ai_cancel_tx.lock().unwrap();
        ai::begin_ai_request(&tx, &request_id)
    };
    let cached_client = {
        let mut guard = state.ai_http_client.lock().unwrap();
        if net_cfg.proxy_mode.trim().eq_ignore_ascii_case("system") {
            // Do not cache system-proxy clients across requests so live Windows proxy changes take effect.
            *guard = None;
            None
        } else {
            let existing = match *guard {
                Some((ref prev_net, ref client)) if prev_net == &net_cfg => Some(client.clone()),
                _ => None,
            };
            match existing {
                Some(client) => Some(client),
                None => match net::build_streaming_http_client(
                    &net_cfg,
                    net_cfg.apply_to_ai,
                    Duration::from_secs(20),
                    None,
                ) {
                    Ok(client) => {
                        *guard = Some((net_cfg.clone(), client.clone()));
                        Some(client)
                    }
                    Err(_) => None,
                },
            }
        }
    };
    let db = state.db.clone();
    let bypass = bypass_cache.unwrap_or(false);
    let req_id_for_chunk = request_id.clone();

    ai::stream_ai_explanation(
        db,
        cfg,
        net_cfg,
        cached_client,
        request_id,
        query,
        bypass,
        cancel_rx,
        move |delta| {
            let _ = on_chunk.send(ai::AiChunkEvent {
                request_id: req_id_for_chunk.clone(),
                delta,
            });
        },
    )
    .await
    .map_err(|e| e.to_string())
}

#[tauri::command]
fn cancel_ai_stream(state: State<'_, AppState>) {
    let tx = state.ai_cancel_tx.lock().unwrap();
    ai::cancel_active_ai_request(&tx);
}

/// Called by the frontend once the initial config has rendered and painted. Reveals the
/// window on normal launches (never for `--minimized`/`start_minimized` launches until the
/// user opens them, and never if already revealed or hidden to tray).
#[tauri::command]
fn ensure_main_window_visible(app: AppHandle, state: State<'_, AppState>) -> Result<(), String> {
    state.frontend_ready.store(true, Ordering::SeqCst);
    reveal_window_once(&app);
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
async fn lookup_online_dicts(
    state: State<'_, AppState>,
    request_id: String,
    query: String,
    bypass_cache: Option<bool>,
) -> Result<online_dict::OnlineLookupResponse, String> {
    let (cfg, net_cfg) = {
        let guard = state.config.lock().unwrap();
        (guard.online_dict.clone(), guard.network.clone())
    };
    let cancel_rx = {
        let tx = state.online_cancel_tx.lock().unwrap();
        online_dict::begin_online_request(&tx, &request_id)
    };
    let db = state.db.clone();
    let bypass = bypass_cache.unwrap_or(false);
    online_dict::lookup_online_dicts(db, cfg, net_cfg, request_id, query, bypass, cancel_rx)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn cancel_online_dict(state: State<'_, AppState>) {
    let tx = state.online_cancel_tx.lock().unwrap();
    online_dict::cancel_active_online_request(&tx);
}

#[tauri::command]
fn clear_online_dict_cache(state: State<'_, AppState>) -> Result<(), String> {
    state.db.clear_online_dict_cache().map_err(|e| e.to_string())
}

#[tauri::command]
async fn fetch_online_audio(
    state: State<'_, AppState>,
    url: String,
) -> Result<tauri::ipc::Response, String> {
    let net_cfg = state.config.lock().unwrap().network.clone();
    let (_mime, bytes) = online_dict::fetch_online_audio(net_cfg, url)
        .await
        .map_err(|e| e.to_string())?;
    Ok(tauri::ipc::Response::new(bytes))
}

#[tauri::command]
async fn check_update(
    state: State<'_, AppState>,
    updater_config: Option<UpdaterConfig>,
    network_config: Option<NetworkConfig>,
) -> Result<UpdateCheckResult, String> {
    let (saved_upd, saved_net) = {
        let guard = state.config.lock().unwrap();
        (guard.updater.clone(), guard.network.clone())
    };
    let cfg = updater_config.unwrap_or(saved_upd);
    let net_cfg = network_config.unwrap_or(saved_net);
    let paths = state.paths.clone();
    updater::check_for_updates(&cfg, &net_cfg, &paths)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn install_portable_update(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<(), String> {
    let (cfg, net_cfg) = {
        let guard = state.config.lock().unwrap();
        (guard.updater.clone(), guard.network.clone())
    };
    let paths = state.paths.clone();
    updater::download_and_install_portable_update(app, &cfg, &net_cfg, &paths)
        .await
        .map_err(|e| e.to_string())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run(paths: AppPaths, start_minimized_arg: bool) {
    let config = AppConfig::load(&paths.config_path);
    let db = Arc::new(Database::open(paths.clone()).expect("Failed to initialize LexBuddy database"));
    let db_for_protocol = db.clone();
    let db_for_scan = db.clone();

    let initial_hotkey = config.hotkey.clone();
    let should_start_minimized = start_minimized_arg || config.start_minimized;
    let initial_disable_mini = config.disable_mini_mode;
    let initial_mode = if initial_disable_mini {
        "workspace".to_string()
    } else {
        config.default_window_mode.clone()
    };
    let initial_pinned = config.always_on_top;
    let initial_color_theme = config.color_theme.clone();
    let initial_is_dark = config.theme == "dark";

    let (ai_cancel_tx, _) = tokio::sync::watch::channel(String::new());
    let (online_cancel_tx, _) = tokio::sync::watch::channel(String::new());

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
        hotkey_error: Mutex::new(None),
        pending_open: Mutex::new(None),
        ai_cancel_tx: Mutex::new(ai_cancel_tx),
        online_cancel_tx: Mutex::new(online_cancel_tx),
        ai_http_client: Mutex::new(None),
        current_is_dark: AtomicBool::new(initial_is_dark),
        allow_exit: AtomicBool::new(false),
        launch_minimized: AtomicBool::new(should_start_minimized),
        frontend_ready: AtomicBool::new(false),
        startup_revealed: AtomicBool::new(false),
    };

    let app = tauri::Builder::default()
        .manage(app_state)
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            defer_show_or_create_main_window(app);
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
            // 1. Auto-scan portable dicts/ folder in background and notify frontend if new dicts imported
            let handle_for_scan = app.handle().clone();
            std::thread::spawn(move || {
                let imported = db_for_scan.scan_local_dicts_dir();
                if !imported.is_empty() {
                    let _ = handle_for_scan.emit("dicts://changed", ());
                }
            });

            // 2. Setup System Tray
            let menu = build_tray_menu(app.handle(), initial_disable_mini)?;

            let mut tray_builder = TrayIconBuilder::with_id("main-tray")
                .menu(&menu)
                .tooltip("LexBuddy 词典（左键唤起查词）")
                .show_menu_on_left_click(false)
                .on_menu_event(|app, event| match event.id.as_ref() {
                    "show" => show_or_create_main_window(app, None, None),
                    "mode_mini" => show_or_create_main_window(app, Some("mini"), None),
                    "mode_workspace" => show_or_create_main_window(app, Some("workspace"), None),
                    "check_update" => show_or_create_main_window(app, Some("workspace"), Some("updater")),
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

            if let Some(icon) = theme_icon::build_themed_icon(&initial_color_theme, initial_is_dark)
                .or_else(|| app.default_window_icon().cloned())
            {
                tray_builder = tray_builder.icon(icon);
            }
            tray_builder.build(app)?;

            // 3. Register global hotkey (record conflict error for UI instead of silent swallow)
            if !initial_hotkey.trim().is_empty() {
                if let Err(err_msg) = register_hotkey(app.handle(), initial_hotkey.trim()) {
                    if let Some(state) = app.try_state::<AppState>() {
                        *state.hotkey_error.lock().unwrap() = Some(err_msg);
                    }
                }
            }

            // 4. Configure initial main window behavior
            if let Some(win) = app.get_webview_window("main") {
                attach_window_behaviors(&win, app.handle().clone());
                theme_icon::apply_app_icon(app.handle(), &initial_color_theme, initial_is_dark);
                let _ = apply_window_mode_size(&win, &initial_mode);
                let _ = win.set_always_on_top(initial_pinned);
                let _ = win.set_background_color(Some(window_bg_color(initial_is_dark)));
                if should_start_minimized {
                    let _ = win.hide();
                } else if initial_mode == "workspace" {
                    let _ = win.center();
                }
            }
            // Window is created hidden (`visible: false`) to avoid a blank/white flash; show it
            // once the frontend has painted, or via the 2.5s native fallback timer.
            schedule_startup_reveal(app.handle());

            // 5. Background deep-sleep monitor: destroy hidden WebView after idle timeout to drop RAM to ~6-12MB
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
                                crate::mdx::parser::clear_block_cache();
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
            take_pending_open,
            get_config,
            save_config,
            set_window_mode,
            set_always_on_top,
            set_theme_icon,
            show_window_system_menu,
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
            export_vocab_file,
            import_vocab_file,
            ask_ai_stream,
            cancel_ai_stream,
            ensure_main_window_visible,
            test_ai_config,
            test_network_proxy,
            clear_ai_cache,
            lookup_online_dicts,
            cancel_online_dict,
            clear_online_dict_cache,
            fetch_online_audio,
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
