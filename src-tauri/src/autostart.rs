use std::path::Path;

#[cfg(windows)]
pub fn set_autostart(enabled: bool, exe_path: &Path) -> anyhow::Result<()> {
    use winreg::enums::*;
    use winreg::RegKey;

    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let (run_key, _) = hkcu.create_subkey("Software\\Microsoft\\Windows\\CurrentVersion\\Run")?;
    if enabled {
        let cmd = format!("\"{}\" --minimized", exe_path.to_string_lossy());
        run_key.set_value("LexBuddy", &cmd)?;
    } else {
        let _ = run_key.delete_value("LexBuddy");
    }
    Ok(())
}

#[cfg(not(windows))]
pub fn set_autostart(_enabled: bool, _exe_path: &Path) -> anyhow::Result<()> {
    // macOS LaunchAgent / Linux desktop entry support can be added when targeting those OSes.
    Ok(())
}
