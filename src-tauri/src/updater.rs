use anyhow::{bail, Context, Result};
use futures_util::StreamExt;
use semver::Version;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs;
use std::io::Write;
use std::path::PathBuf;
use tauri::{AppHandle, Emitter};

use crate::config::{NetworkConfig, UpdaterConfig};
use crate::net::build_http_client;
use crate::paths::AppPaths;

pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateCheckResult {
    pub current_version: String,
    pub latest_version: String,
    pub has_update: bool,
    pub release_url: String,
    pub release_notes: String,
    pub published_at: String,
    pub portable_download_url: Option<String>,
    pub checksums_url: Option<String>,
    pub portable_asset_name: Option<String>,
    pub can_in_place_update: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct UpdateProgressEvent {
    pub stage: String,
    pub downloaded: u64,
    pub total: Option<u64>,
    pub message: String,
}

#[derive(Debug, Deserialize)]
struct GithubRelease {
    tag_name: String,
    html_url: String,
    body: Option<String>,
    published_at: Option<String>,
    assets: Vec<GithubAsset>,
}

#[derive(Debug, Deserialize)]
struct GithubAsset {
    name: String,
    browser_download_url: String,
}

fn apply_proxy(url: &str, proxy_prefix: &str) -> String {
    let prefix = proxy_prefix.trim();
    if prefix.is_empty() {
        url.to_string()
    } else if prefix.ends_with('/') {
        format!("{}{}", prefix, url)
    } else {
        format!("{}/{}", prefix, url)
    }
}

pub async fn check_for_updates(
    cfg: &UpdaterConfig,
    net: &NetworkConfig,
    paths: &AppPaths,
) -> Result<UpdateCheckResult> {
    let repo = cfg.repo.trim();
    if repo.is_empty() {
        bail!("未配置更新仓库地址");
    }

    let api_url = format!("https://api.github.com/repos/{}/releases/latest", repo);
    let client = build_http_client(
        net,
        net.apply_to_updater,
        std::time::Duration::from_secs(20),
        Some(format!("LexBuddy/{}", CURRENT_VERSION)),
    )?;

    let resp = client.get(&api_url).send().await?;
    if resp.status().as_u16() == 404 {
        return Ok(UpdateCheckResult {
            current_version: CURRENT_VERSION.to_string(),
            latest_version: CURRENT_VERSION.to_string(),
            has_update: false,
            release_url: format!("https://github.com/{}/releases", repo),
            release_notes: "当前仓库尚未发布 Release 版本。".to_string(),
            published_at: String::new(),
            portable_download_url: None,
            checksums_url: None,
            portable_asset_name: None,
            can_in_place_update: cfg!(windows) && paths.is_portable,
        });
    }
    if !resp.status().is_success() {
        bail!("检查更新失败 (HTTP {})", resp.status().as_u16());
    }

    let release: GithubRelease = resp.json().await?;
    let latest_clean = release.tag_name.trim_start_matches('v').to_string();

    let has_update = match (Version::parse(&latest_clean), Version::parse(CURRENT_VERSION)) {
        (Ok(latest), Ok(current)) => latest > current,
        _ => latest_clean != CURRENT_VERSION,
    };

    // Match portable Windows executable asset
    let portable_asset = release.assets.iter().find(|a| {
        let lower = a.name.to_ascii_lowercase();
        lower.ends_with(".exe") && lower.contains("portable")
    });
    let checksums_asset = release
        .assets
        .iter()
        .find(|a| a.name.eq_ignore_ascii_case("SHA256SUMS.txt"));

    Ok(UpdateCheckResult {
        current_version: CURRENT_VERSION.to_string(),
        latest_version: latest_clean,
        has_update,
        release_url: release.html_url,
        release_notes: release.body.unwrap_or_default(),
        published_at: release.published_at.unwrap_or_default(),
        portable_download_url: portable_asset.map(|a| a.browser_download_url.clone()),
        checksums_url: checksums_asset.map(|a| a.browser_download_url.clone()),
        portable_asset_name: portable_asset.map(|a| a.name.clone()),
        can_in_place_update: cfg!(windows) && paths.is_portable && portable_asset.is_some(),
    })
}

/// Perform portable in-place self-update on Windows:
/// 1. Download new `.exe` to `LexBuddy.exe.new`
/// 2. Verify SHA-256 against `SHA256SUMS.txt` (if published)
/// 3. Rename running `LexBuddy.exe` -> `LexBuddy.exe.old` (permitted on Windows!)
/// 4. Rename `LexBuddy.exe.new` -> `LexBuddy.exe`
/// 5. Spawn the updated executable and exit current process.
pub async fn download_and_install_portable_update(
    app: AppHandle,
    cfg: &UpdaterConfig,
    net: &NetworkConfig,
    paths: &AppPaths,
    download_url: &str,
    checksums_url: Option<&str>,
    asset_name: Option<&str>,
) -> Result<()> {
    if !cfg!(windows) {
        bail!("当前平台不支持便携单文件原地替换，请前往 GitHub Releases 页面下载更新。");
    }
    if !paths.is_portable {
        bail!("当前程序所在目录无写入权限，请前往 GitHub Releases 页面下载安装包升级。");
    }

    let client = build_http_client(
        net,
        net.apply_to_updater,
        std::time::Duration::from_secs(300),
        Some(format!("LexBuddy/{}", CURRENT_VERSION)),
    )?;

    let emit_progress = |stage: &str, downloaded: u64, total: Option<u64>, msg: &str| {
        let _ = app.emit(
            "updater://progress",
            UpdateProgressEvent {
                stage: stage.to_string(),
                downloaded,
                total,
                message: msg.to_string(),
            },
        );
    };

    // Optional SHA-256 lookup
    let mut expected_sha256: Option<String> = None;
    if let (Some(cs_url), Some(target_name)) = (checksums_url, asset_name) {
        emit_progress("checksum", 0, None, "正在获取 SHA-256 校验清单...");
        let proxied_cs = apply_proxy(cs_url, &cfg.proxy_prefix);
        if let Ok(resp) = client.get(&proxied_cs).send().await {
            if resp.status().is_success() {
                if let Ok(text) = resp.text().await {
                    expected_sha256 = parse_sha256_for_asset(&text, target_name);
                }
            }
        }
    }

    // Download new executable next to current executable
    let mut new_path_os = paths.exe_path.as_os_str().to_os_string();
    new_path_os.push(".new");
    let new_path = PathBuf::from(new_path_os);

    let proxied_dl = apply_proxy(download_url, &cfg.proxy_prefix);
    emit_progress("downloading", 0, None, "正在下载新版本...");

    let resp = client.get(&proxied_dl).send().await?;
    if !resp.status().is_success() {
        bail!("下载新版本失败 (HTTP {})", resp.status().as_u16());
    }
    let total = resp.content_length();
    let mut stream = resp.bytes_stream();
    let mut file = fs::File::create(&new_path)
        .with_context(|| format!("无法在目录中创建临时文件: {}", new_path.display()))?;
    let mut hasher = Sha256::new();
    let mut downloaded = 0u64;

    while let Some(chunk_res) = stream.next().await {
        let chunk = chunk_res?;
        file.write_all(&chunk)?;
        hasher.update(&chunk);
        downloaded += chunk.len() as u64;
        emit_progress("downloading", downloaded, total, "正在下载新版本...");
    }
    file.flush()?;
    drop(file);

    // Verify SHA-256 checksum
    let actual_sha = hex::encode(hasher.finalize());
    if let Some(expected) = expected_sha256 {
        emit_progress("verifying", downloaded, total, "正在校验文件完整性...");
        if !actual_sha.eq_ignore_ascii_case(&expected) {
            let _ = fs::remove_file(&new_path);
            bail!(
                "SHA-256 校验失败！期望 {}，实际 {}",
                expected,
                actual_sha
            );
        }
    }

    // Atomic-style rename swap on Windows
    emit_progress("applying", downloaded, total, "正在原地替换程序并重启...");
    let mut old_path_os = paths.exe_path.as_os_str().to_os_string();
    old_path_os.push(".old");
    let old_path = PathBuf::from(old_path_os);
    if old_path.exists() {
        let _ = fs::remove_file(&old_path);
    }

    fs::rename(&paths.exe_path, &old_path)
        .context("无法重命名当前程序文件，请确认文件未被杀毒软件锁定")?;
    if let Err(e) = fs::rename(&new_path, &paths.exe_path) {
        // Rollback
        let _ = fs::rename(&old_path, &paths.exe_path);
        return Err(e).context("替换新版本失败，已自动回滚");
    }

    // Spawn updated binary
    std::process::Command::new(&paths.exe_path)
        .spawn()
        .context("新版本启动失败")?;

    app.exit(0);
    Ok(())
}

pub fn parse_sha256_for_asset(checksums_text: &str, asset_name: &str) -> Option<String> {
    for line in checksums_text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let mut parts = trimmed.split_whitespace();
        let hash = parts.next()?;
        let name = parts.next()?.trim_start_matches('*');
        if name.eq_ignore_ascii_case(asset_name) && hash.len() == 64 {
            return Some(hash.to_lowercase());
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_sha256_manifest() {
        let txt = "\
a1b2c3d4e5f6a1b2c3d4e5f6a1b2c3d4e5f6a1b2c3d4e5f6a1b2c3d4e5f6a1b2  LexBuddy-0.2.0-windows-x64-portable.exe
1111111111111111111111111111111111111111111111111111111111111111 *LexBuddy-0.2.0-x64-setup.exe
";
        assert_eq!(
            parse_sha256_for_asset(txt, "LexBuddy-0.2.0-windows-x64-portable.exe").as_deref(),
            Some("a1b2c3d4e5f6a1b2c3d4e5f6a1b2c3d4e5f6a1b2c3d4e5f6a1b2c3d4e5f6a1b2")
        );
        assert_eq!(
            parse_sha256_for_asset(txt, "LexBuddy-0.2.0-x64-setup.exe").as_deref(),
            Some("1111111111111111111111111111111111111111111111111111111111111111")
        );
    }
}
