use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub struct AppPaths {
    pub exe_path: PathBuf,
    pub exe_dir: PathBuf,
    pub data_dir: PathBuf,
    pub webview_dir: PathBuf,
    pub local_dicts_dir: PathBuf,
    pub db_path: PathBuf,
    pub config_path: PathBuf,
    pub is_portable: bool,
}

impl AppPaths {
    /// Resolve paths with Portable-First strategy:
    /// If the directory next to `LexBuddy.exe` is writable, store `data/` and `dicts/`
    /// right next to the executable. Otherwise fall back to the OS AppData directory.
    pub fn resolve() -> Self {
        let exe_path = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("LexBuddy"));
        let exe_dir = exe_path
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("."));

        let portable_data = exe_dir.join("data");
        let is_portable = can_write_dir(&portable_data);

        let data_dir = if is_portable {
            portable_data
        } else {
            directories::ProjectDirs::from("com", "wwyywzh", "LexBuddy")
                .map(|d| d.data_local_dir().to_path_buf())
                .unwrap_or_else(|| exe_dir.join("data"))
        };

        let _ = fs::create_dir_all(&data_dir);
        let webview_dir = data_dir.join("webview2");
        let _ = fs::create_dir_all(&webview_dir);

        let local_dicts_dir = if is_portable {
            exe_dir.join("dicts")
        } else {
            data_dir.join("dicts")
        };
        let _ = fs::create_dir_all(&local_dicts_dir);

        let db_path = data_dir.join("lexbuddy.db");
        let config_path = data_dir.join("config.json");

        Self {
            exe_path,
            exe_dir,
            data_dir,
            webview_dir,
            local_dicts_dir,
            db_path,
            config_path,
            is_portable,
        }
    }

    /// Clean up `.old` executable left behind after an in-place portable self-update.
    pub fn cleanup_old_binary(&self) {
        let mut old_name = self.exe_path.as_os_str().to_os_string();
        old_name.push(".old");
        let old_path = PathBuf::from(old_name);
        if old_path.exists() {
            let _ = fs::remove_file(&old_path);
        }
        let mut new_name = self.exe_path.as_os_str().to_os_string();
        new_name.push(".new");
        let new_path = PathBuf::from(new_name);
        if new_path.exists() {
            let _ = fs::remove_file(&new_path);
        }
    }

    /// Convert a dictionary file path to relative if it resides inside `exe_dir`,
    /// so moving the portable folder across drives preserves all local dictionaries.
    pub fn to_stored_path(&self, path: &Path) -> (String, bool) {
        if let Ok(rel) = path.strip_prefix(&self.exe_dir) {
            (rel.to_string_lossy().to_string(), true)
        } else {
            (path.to_string_lossy().to_string(), false)
        }
    }

    /// Resolve a stored path back to an absolute filesystem path.
    pub fn resolve_stored_path(&self, stored: &str, is_relative: bool) -> PathBuf {
        if is_relative {
            self.exe_dir.join(stored)
        } else {
            PathBuf::from(stored)
        }
    }
}

fn can_write_dir(dir: &Path) -> bool {
    if fs::create_dir_all(dir).is_err() {
        return false;
    }
    let probe = dir.join(".lexbuddy_write_probe");
    match fs::write(&probe, b"ok") {
        Ok(_) => {
            let _ = fs::remove_file(&probe);
            true
        }
        Err(_) => false,
    }
}
