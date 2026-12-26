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
        let raw_exe = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("LexBuddy"));
        let canon_exe = fs::canonicalize(&raw_exe).unwrap_or(raw_exe);
        let exe_path = normalize_path(&canon_exe);
        let exe_dir = exe_path
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("."));

        // If an NSIS uninstaller resides next to the executable, treat this as a standard
        // installed build rather than a portable folder (NSIS currentUser installs under
        // %LOCALAPPDATA%, which is writable by the current user).
        let is_nsis_install = has_nsis_uninstaller(&exe_dir);
        let portable_data = exe_dir.join("data");
        let is_portable = !is_nsis_install && can_write_dir(&portable_data);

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
            for attempt in 0..5 {
                if fs::remove_file(&old_path).is_ok() || !old_path.exists() {
                    break;
                }
                if attempt < 4 {
                    std::thread::sleep(std::time::Duration::from_millis(120));
                }
            }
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
    /// Always strips Windows `\\?\` verbatim prefixes before comparison and normalizes
    /// relative path separators to `/`.
    pub fn to_stored_path(&self, path: &Path) -> (String, bool) {
        let norm_base = normalize_path(&self.exe_dir);
        let norm_target = normalize_path(path);
        if let Some(rel_str) = strip_prefix_portable(&norm_target, &norm_base) {
            (rel_str, true)
        } else {
            (norm_target.to_string_lossy().to_string(), false)
        }
    }

    /// Resolve a stored path back to an absolute filesystem path.
    pub fn resolve_stored_path(&self, stored: &str, is_relative: bool) -> PathBuf {
        let cleaned = strip_verbatim_prefix_str(stored);
        if is_relative {
            self.exe_dir.join(cleaned.replace('\\', "/"))
        } else {
            PathBuf::from(cleaned)
        }
    }
}

/// Strip Windows extended-length verbatim path prefixes (`\\?\` / `\\?\UNC\`) so
/// `strip_prefix` works consistently between `current_exe()` and `fs::canonicalize()`.
pub fn strip_verbatim_prefix_str(raw: &str) -> String {
    if let Some(rest) = raw.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{}", rest)
    } else if let Some(rest) = raw.strip_prefix(r"\\?\") {
        rest.to_string()
    } else {
        raw.to_string()
    }
}

pub fn normalize_path(path: &Path) -> PathBuf {
    let raw = path.to_string_lossy();
    let stripped = strip_verbatim_prefix_str(&raw);
    PathBuf::from(stripped)
}

fn has_nsis_uninstaller(exe_dir: &Path) -> bool {
    exe_dir.join("uninstall.exe").is_file() || exe_dir.join("Uninstall.exe").is_file()
}

/// Strip `base` from `target` returning a `/`-separated relative path string.
/// Handles case-insensitive drive/folder matching on Windows-style paths.
pub fn strip_prefix_portable(target: &Path, base: &Path) -> Option<String> {
    if let Ok(rel) = target.strip_prefix(base) {
        return Some(rel.to_string_lossy().replace('\\', "/"));
    }
    let base_norm = base
        .to_string_lossy()
        .replace('\\', "/")
        .trim_end_matches('/')
        .to_string();
    let target_norm = target.to_string_lossy().replace('\\', "/");
    if cfg!(windows) || is_windows_drive_path(&base_norm) {
        let base_lower = base_norm.to_ascii_lowercase();
        let target_lower = target_norm.to_ascii_lowercase();
        if target_lower == base_lower {
            return Some(String::new());
        }
        let prefix_with_slash = format!("{}/", base_lower);
        if target_lower.starts_with(&prefix_with_slash) {
            return Some(target_norm[prefix_with_slash.len()..].to_string());
        }
    }
    None
}

fn is_windows_drive_path(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':'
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_strip_verbatim_prefix() {
        assert_eq!(
            strip_verbatim_prefix_str(r"\\?\C:\LexBuddy\dicts\oxford.mdx"),
            r"C:\LexBuddy\dicts\oxford.mdx"
        );
        assert_eq!(
            strip_verbatim_prefix_str(r"\\?\UNC\server\share\oxford.mdx"),
            r"\\server\share\oxford.mdx"
        );
        assert_eq!(
            strip_verbatim_prefix_str("/home/user/LexBuddy/dicts/oxford.mdx"),
            "/home/user/LexBuddy/dicts/oxford.mdx"
        );
    }

    #[test]
    fn test_to_stored_path_with_verbatim_prefix() {
        let paths = AppPaths {
            exe_path: PathBuf::from("/app/LexBuddy"),
            exe_dir: PathBuf::from("/app"),
            data_dir: PathBuf::from("/app/data"),
            webview_dir: PathBuf::from("/app/data/webview2"),
            local_dicts_dir: PathBuf::from("/app/dicts"),
            db_path: PathBuf::from("/app/data/lexbuddy.db"),
            config_path: PathBuf::from("/app/data/config.json"),
            is_portable: true,
        };
        let (stored, is_rel) = paths.to_stored_path(Path::new("/app/dicts/test.mdx"));
        assert!(is_rel);
        assert_eq!(stored, "dicts/test.mdx");
    }

    #[test]
    fn test_strip_prefix_portable_windows_case_insensitive() {
        let rel = strip_prefix_portable(
            Path::new(r"C:\Tools\LexBuddy\dicts\Oxford.mdx"),
            Path::new(r"c:\tools\lexbuddy"),
        );
        assert_eq!(rel.as_deref(), Some("dicts/Oxford.mdx"));

        let unrelated = strip_prefix_portable(
            Path::new(r"C:\Tools\LexBuddyOther\dicts\Oxford.mdx"),
            Path::new(r"c:\tools\lexbuddy"),
        );
        assert_eq!(unrelated, None);
    }
}
