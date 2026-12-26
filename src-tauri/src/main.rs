#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use lexbuddy_lib::paths::AppPaths;

fn parse_wait_pid() -> Option<u32> {
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        if arg == "--wait-pid" {
            return args.next().and_then(|s| s.parse::<u32>().ok());
        }
        if let Some(rest) = arg.strip_prefix("--wait-pid=") {
            return rest.parse::<u32>().ok();
        }
    }
    None
}

#[cfg(windows)]
fn wait_for_parent_exit(pid: u32) {
    const SYNCHRONIZE: u32 = 0x0010_0000;
    #[link(name = "kernel32")]
    extern "system" {
        fn OpenProcess(
            dw_desired_access: u32,
            b_inherit_handle: i32,
            dw_process_id: u32,
        ) -> *mut std::ffi::c_void;
        fn WaitForSingleObject(h_handle: *mut std::ffi::c_void, dw_milliseconds: u32) -> u32;
        fn CloseHandle(h_object: *mut std::ffi::c_void) -> i32;
    }

    // SAFETY: standard Win32 synchronization APIs on a valid PID; handle checked for null before use.
    unsafe {
        let handle = OpenProcess(SYNCHRONIZE, 0, pid);
        if !handle.is_null() {
            let _ = WaitForSingleObject(handle, 10_000);
            let _ = CloseHandle(handle);
        }
    }
    // Brief settle time for Windows to release the single-instance lock & `.old` image handle.
    std::thread::sleep(std::time::Duration::from_millis(150));
}

#[cfg(not(windows))]
fn wait_for_parent_exit(_pid: u32) {
    std::thread::sleep(std::time::Duration::from_millis(200));
}

fn main() {
    // When relaunched by the in-place self-updater, wait for the old instance to exit
    // before cleaning up `.old` and acquiring the single-instance lock.
    if let Some(old_pid) = parse_wait_pid() {
        if old_pid != std::process::id() {
            wait_for_parent_exit(old_pid);
        }
    }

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
