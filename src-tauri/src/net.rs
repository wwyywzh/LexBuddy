use anyhow::{bail, Context, Result};
use std::time::{Duration, Instant};

use crate::config::NetworkConfig;

fn apply_proxy_config(
    mut builder: reqwest::ClientBuilder,
    net: &NetworkConfig,
    enable_proxy_for_caller: bool,
    user_agent: Option<String>,
) -> Result<reqwest::ClientBuilder> {
    if let Some(ua) = user_agent {
        builder = builder.user_agent(ua);
    }

    let mode = net.proxy_mode.trim().to_ascii_lowercase();
    if !enable_proxy_for_caller || mode == "direct" {
        builder = builder.no_proxy();
    } else if mode == "custom" {
        let raw = net.proxy_url.trim();
        if raw.is_empty() {
            bail!("已选择自定义代理模式，但代理地址为空（例如 http://127.0.0.1:7890 或 socks5://127.0.0.1:10808）");
        }
        let proxy = reqwest::Proxy::all(raw)
            .with_context(|| format!("代理地址格式无效：{}", raw))?;
        builder = builder.no_proxy().proxy(proxy);
    }
    // mode == "system" (or default): reqwest automatically uses system/env proxy.

    Ok(builder)
}

/// Build a `reqwest::Client` with a total request timeout (for metadata / health-check calls).
/// Honors the user's proxy configuration (`system` | `direct` | `custom`).
pub fn build_http_client(
    net: &NetworkConfig,
    enable_proxy_for_caller: bool,
    timeout: Duration,
    user_agent: Option<String>,
) -> Result<reqwest::Client> {
    let builder = reqwest::Client::builder()
        .connect_timeout(timeout.min(Duration::from_secs(15)))
        .timeout(timeout);
    let builder = apply_proxy_config(builder, net, enable_proxy_for_caller, user_agent)?;
    builder.build().context("创建 HTTP 客户端失败")
}

/// Like `build_http_client`, but refuses redirects that downgrade from HTTPS to HTTP.
pub fn build_https_http_client(
    net: &NetworkConfig,
    enable_proxy_for_caller: bool,
    timeout: Duration,
    user_agent: Option<String>,
) -> Result<reqwest::Client> {
    let policy = reqwest::redirect::Policy::custom(|attempt| {
        if attempt.url().scheme() != "https" {
            attempt.error("拒绝非 HTTPS 重定向")
        } else if attempt.previous().len() >= 5 {
            attempt.error("重定向次数过多")
        } else {
            attempt.follow()
        }
    });
    let builder = reqwest::Client::builder()
        .connect_timeout(timeout.min(Duration::from_secs(15)))
        .timeout(timeout)
        .redirect(policy);
    let builder = apply_proxy_config(builder, net, enable_proxy_for_caller, user_agent)?;
    builder.build().context("创建 HTTPS 客户端失败")
}

/// Build a `reqwest::Client` for long-lived streaming responses (SSE / binary downloads):
/// applies a connect timeout without a short total timeout so large downloads or slow
/// streaming LLM responses are not aborted mid-stream.
pub fn build_streaming_http_client(
    net: &NetworkConfig,
    enable_proxy_for_caller: bool,
    connect_timeout: Duration,
    user_agent: Option<String>,
) -> Result<reqwest::Client> {
    let builder = reqwest::Client::builder()
        .connect_timeout(connect_timeout)
        .pool_idle_timeout(Duration::from_secs(15));
    let builder = apply_proxy_config(builder, net, enable_proxy_for_caller, user_agent)?;
    builder.build().context("创建流式 HTTP 客户端失败")
}

/// Test network connectivity through the supplied `NetworkConfig`.
pub async fn test_proxy_connection(net: &NetworkConfig) -> Result<String> {
    let client = build_http_client(
        net,
        true,
        Duration::from_secs(12),
        Some(format!("LexBuddy/{}", env!("CARGO_PKG_VERSION"))),
    )?;

    let start = Instant::now();
    let resp = client
        .get("https://api.github.com/zen")
        .send()
        .await
        .context("网络请求失败，请检查代理服务是否已启动及端口是否正确")?;
    let elapsed_ms = start.elapsed().as_millis();
    let status = resp.status();
    if !status.is_success() {
        bail!("网络可达但目标返回异常状态 (HTTP {} · {} ms)", status.as_u16(), elapsed_ms);
    }

    let mode_label = match net.proxy_mode.as_str() {
        "direct" => "直连",
        "custom" => "自定义代理",
        _ => "系统代理",
    };
    Ok(format!("{}连接正常 (HTTP {} · {} ms)", mode_label, status.as_u16(), elapsed_ms))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_build_http_client_modes() {
        let sys = NetworkConfig::default();
        assert!(build_http_client(&sys, true, Duration::from_secs(5), None).is_ok());

        let direct = NetworkConfig {
            proxy_mode: "direct".into(),
            ..Default::default()
        };
        assert!(build_http_client(&direct, true, Duration::from_secs(5), None).is_ok());

        let custom_http = NetworkConfig {
            proxy_mode: "custom".into(),
            proxy_url: "http://127.0.0.1:7890".into(),
            ..Default::default()
        };
        assert!(build_http_client(&custom_http, true, Duration::from_secs(5), None).is_ok());

        let custom_socks = NetworkConfig {
            proxy_mode: "custom".into(),
            proxy_url: "socks5h://127.0.0.1:10808".into(),
            ..Default::default()
        };
        assert!(build_http_client(&custom_socks, true, Duration::from_secs(5), None).is_ok());

        let custom_empty = NetworkConfig {
            proxy_mode: "custom".into(),
            proxy_url: "   ".into(),
            ..Default::default()
        };
        assert!(build_http_client(&custom_empty, true, Duration::from_secs(5), None).is_err());
        assert!(build_streaming_http_client(&sys, true, Duration::from_secs(10), None).is_ok());
        assert!(build_streaming_http_client(&custom_empty, true, Duration::from_secs(10), None).is_err());
    }
}
