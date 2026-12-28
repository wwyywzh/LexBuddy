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
use crate::net::{build_http_client, build_streaming_http_client};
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

pub fn is_valid_github_repo(repo: &str) -> bool {
    let trimmed = repo.trim();
    let Some((owner, name)) = trimmed.split_once('/') else {
        return false;
    };
    if name.contains('/') {
        return false;
    }
    let valid_seg = |s: &str| {
        !s.is_empty()
            && s != "."
            && s != ".."
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_' || b == b'.')
    };
    valid_seg(owner) && valid_seg(name)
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
    if !is_valid_github_repo(repo) {
        bail!("GitHub 仓库格式无效，应为 owner/repo（例如 wwyywzh/LexBuddy）");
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

    let safe_release_url = if release.html_url.starts_with("https://github.com/") {
        release.html_url
    } else {
        format!("https://github.com/{}/releases", repo)
    };

    Ok(UpdateCheckResult {
        current_version: CURRENT_VERSION.to_string(),
        latest_version: latest_clean,
        has_update,
        release_url: safe_release_url,
        release_notes: release.body.unwrap_or_default(),
        published_at: release.published_at.unwrap_or_default(),
        portable_download_url: portable_asset.map(|a| a.browser_download_url.clone()),
        checksums_url: checksums_asset.map(|a| a.browser_download_url.clone()),
        portable_asset_name: portable_asset.map(|a| a.name.clone()),
        can_in_place_update: cfg!(windows) && paths.is_portable && portable_asset.is_some(),
    })
}

/// Perform portable in-place self-update on Windows:
/// 1. Re-fetch official release metadata from the configured GitHub repository
///    (never trust URLs supplied by the frontend WebView)
/// 2. Fetch `SHA256SUMS.txt` and require a matching entry for the portable `.exe`
/// 3. Download new `.exe` to `LexBuddy.exe.new` and verify SHA-256
/// 4. Rename running `LexBuddy.exe` -> `LexBuddy.exe.old` (permitted on Windows!)
/// 5. Rename `LexBuddy.exe.new` -> `LexBuddy.exe`
/// 6. Spawn the updated executable and exit current process.
pub async fn download_and_install_portable_update(
    app: AppHandle,
    cfg: &UpdaterConfig,
    net: &NetworkConfig,
    paths: &AppPaths,
) -> Result<()> {
    if !cfg!(windows) {
        bail!("当前平台不支持便携单文件原地替换，请前往 GitHub Releases 页面下载更新。");
    }
    if !paths.is_portable {
        bail!("当前程序所在目录无写入权限，请前往 GitHub Releases 页面下载安装包升级。");
    }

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

    emit_progress("checking", 0, None, "正在验证官方最新版本信息...");
    let info = check_for_updates(cfg, net, paths).await?;
    if !info.has_update {
        bail!("当前已是最新版本 v{}", info.current_version);
    }

    let download_url = info
        .portable_download_url
        .context("最新 Release 中未找到便携单文件 .exe")?;
    let checksums_url = info
        .checksums_url
        .context("最新 Release 缺少 SHA256SUMS.txt 校验清单，出于安全原因已取消自动替换")?;
    let target_name = info
        .portable_asset_name
        .context("最新 Release 缺少便携文件名称信息")?;

    let expected_prefix = format!("https://github.com/{}/releases/download/", cfg.repo.trim());
    if !download_url.starts_with(&expected_prefix) || !checksums_url.starts_with(&expected_prefix) {
        bail!("更新资源地址不在预期的官方 GitHub Release 路径下，已中止升级");
    }

    let meta_client = build_http_client(
        net,
        net.apply_to_updater,
        std::time::Duration::from_secs(25),
        Some(format!("LexBuddy/{}", CURRENT_VERSION)),
    )?;

    // Mandatory SHA-256 lookup directly from GitHub (never through an untrusted third-party
    // download mirror `proxy_prefix`, preventing a compromised mirror from forging both file and hash).
    emit_progress("checksum", 0, None, "正在从 GitHub 官方获取 SHA-256 校验清单...");
    let cs_resp = meta_client
        .get(&checksums_url)
        .send()
        .await
        .context("从 GitHub 官方获取 SHA-256 校验清单失败（请检查网络或代理设置）")?;
    if !cs_resp.status().is_success() {
        bail!("获取 SHA-256 校验清单失败 (HTTP {})", cs_resp.status().as_u16());
    }
    let cs_text = cs_resp.text().await.context("读取 SHA-256 校验清单失败")?;
    let expected_sha256 = parse_sha256_for_asset(&cs_text, &target_name)
        .with_context(|| format!("校验清单中未找到 {} 的 SHA-256 哈希", target_name))?;

    // Download new executable next to current executable (streaming client with per-chunk idle timeout)
    let dl_client = build_streaming_http_client(
        net,
        net.apply_to_updater,
        std::time::Duration::from_secs(20),
        Some(format!("LexBuddy/{}", CURRENT_VERSION)),
    )?;
    let mut new_path_os = paths.exe_path.as_os_str().to_os_string();
    new_path_os.push(".new");
    let new_path = PathBuf::from(new_path_os);

    let proxied_dl = apply_proxy(&download_url, &cfg.proxy_prefix);
    emit_progress("downloading", 0, None, "正在下载新版本...");

    let resp = tokio::time::timeout(
        std::time::Duration::from_secs(30),
        dl_client.get(&proxied_dl).send(),
    )
    .await
    .context("下载新版本连接超时")??;
    if !resp.status().is_success() {
        bail!("下载新版本失败 (HTTP {})", resp.status().as_u16());
    }
    let total = resp.content_length();
    let mut stream = resp.bytes_stream();
    let mut file = fs::File::create(&new_path)
        .with_context(|| format!("无法在目录中创建临时文件: {}", new_path.display()))?;
    let mut hasher = Sha256::new();
    let mut downloaded = 0u64;
    let mut last_emit = std::time::Instant::now();

    loop {
        let next_chunk = match tokio::time::timeout(
            std::time::Duration::from_secs(60),
            stream.next(),
        )
        .await
        {
            Ok(item) => item,
            Err(_) => {
                drop(file);
                let _ = fs::remove_file(&new_path);
                bail!("下载新版本超时（超过 60 秒未收到数据）");
            }
        };
        let Some(chunk_res) = next_chunk else {
            break;
        };
        let chunk = match chunk_res {
            Ok(c) => c,
            Err(e) => {
                drop(file);
                let _ = fs::remove_file(&new_path);
                return Err(e.into());
            }
        };
        if let Err(e) = file.write_all(&chunk) {
            drop(file);
            let _ = fs::remove_file(&new_path);
            return Err(e.into());
        }
        hasher.update(&chunk);
        downloaded += chunk.len() as u64;
        if last_emit.elapsed() >= std::time::Duration::from_millis(80)
            || total.map(|t| downloaded >= t).unwrap_or(false)
        {
            emit_progress("downloading", downloaded, total, "正在下载新版本...");
            last_emit = std::time::Instant::now();
        }
    }
    file.flush()?;
    drop(file);

    // Mandatory SHA-256 verification
    emit_progress("verifying", downloaded, total, "正在校验文件完整性...");
    let actual_sha = hex::encode(hasher.finalize());
    if !actual_sha.eq_ignore_ascii_case(&expected_sha256) {
        let _ = fs::remove_file(&new_path);
        bail!(
            "SHA-256 校验失败！期望 {}，实际 {}",
            expected_sha256,
            actual_sha
        );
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

    // Spawn updated binary with `--wait-pid <current_pid>` so it waits for this process
    // to exit before acquiring the single-instance lock and deleting `.old`.
    std::process::Command::new(&paths.exe_path)
        .arg("--wait-pid")
        .arg(std::process::id().to_string())
        .spawn()
        .context("新版本启动失败")?;

    if let Some(state) = tauri::Manager::try_state::<crate::AppState>(&app) {
        state.allow_exit.store(true, std::sync::atomic::Ordering::SeqCst);
    }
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
        if name.eq_ignore_ascii_case(asset_name)
            && hash.len() == 64
            && hash.bytes().all(|b| b.is_ascii_hexdigit())
        {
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

        let bad_hex = "g1b2c3d4e5f6a1b2c3d4e5f6a1b2c3d4e5f6a1b2c3d4e5f6a1b2c3d4e5f6a1b2  LexBuddy-0.2.0-windows-x64-portable.exe";
        assert_eq!(
            parse_sha256_for_asset(bad_hex, "LexBuddy-0.2.0-windows-x64-portable.exe"),
            None
        );
    }

    #[test]
    fn test_is_valid_github_repo() {
        assert!(is_valid_github_repo("wwyywzh/LexBuddy"));
        assert!(is_valid_github_repo("org-1/my_repo.v2"));
        assert!(!is_valid_github_repo(""));
        assert!(!is_valid_github_repo("onlyowner"));
        assert!(!is_valid_github_repo("a/b/c"));
        assert!(!is_valid_github_repo("../evil"));
        assert!(!is_valid_github_repo("owner/.."));
        assert!(!is_valid_github_repo("owner/repo?foo=bar"));
    }
}
