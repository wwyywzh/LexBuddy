#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use lexbuddy_lib::paths::AppPaths;

fn main() {
    let paths = AppPaths::resolve();

    // Clean up any `.old` binary left over after an in-place portable update
    paths.cleanup_old_binary();

    // Keep WebView2 user cache strictly inside portable `data/webview2` on Windows
    // so moving/deleting the LexBuddy folder leaves zero clutter on C:\
    #[cfg(windows)]
    {
        if std::env::var_os("WEBVIEW2_USER_DATA_FOLDER").is_none() {
            // SAFETY: executed single-threaded at process startup before spawning threads/WebView2.
            unsafe {
                std::env::set_var("WEBVIEW2_USER_DATA_FOLDER", &paths.webview_dir);
            }
        }
    }

    let start_minimized = std::env::args().any(|a| a == "--minimized");
    lexbuddy_lib::run(paths, start_minimized);
}
