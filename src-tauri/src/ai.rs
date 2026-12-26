use anyhow::{bail, Result};
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::sync::Arc;
use tauri::{AppHandle, Emitter};

use crate::config::{AiConfig, NetworkConfig};
use crate::db::Database;
use crate::net::build_http_client;

#[derive(Debug, Clone, Serialize)]
pub struct AiChunkEvent {
    pub request_id: String,
    pub delta: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct AiDoneEvent {
    pub request_id: String,
    pub full_text: String,
    pub from_cache: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct AiErrorEvent {
    pub request_id: String,
    pub message: String,
}

#[derive(Debug, Deserialize)]
struct SsePayload {
    choices: Option<Vec<SseChoice>>,
}

#[derive(Debug, Deserialize)]
struct SseChoice {
    delta: Option<SseDelta>,
}

#[derive(Debug, Deserialize)]
struct SseDelta {
    content: Option<String>,
}

pub fn make_ai_cache_key(query: &str, model: &str, system_prompt: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(query.trim().to_lowercase().as_bytes());
    hasher.update(b"|");
    hasher.update(model.trim().as_bytes());
    hasher.update(b"|");
    hasher.update(system_prompt.trim().as_bytes());
    hex::encode(hasher.finalize())
}

pub async fn stream_ai_explanation(
    app: AppHandle,
    db: Arc<Database>,
    cfg: AiConfig,
    net: NetworkConfig,
    request_id: String,
    query: String,
    bypass_cache: bool,
) -> Result<()> {
    let trimmed = query.trim().to_string();
    if trimmed.is_empty() {
        bail!("查询内容不能为空");
    }

    let cache_key = make_ai_cache_key(&trimmed, &cfg.model, &cfg.system_prompt);
    if cfg.cache_enabled && !bypass_cache {
        if let Some(cached) = db.get_ai_cache(&cache_key) {
            let _ = app.emit(
                "ai://done",
                AiDoneEvent {
                    request_id,
                    full_text: cached,
                    from_cache: true,
                },
            );
            return Ok(());
        }
    }

    let base = cfg.base_url.trim().trim_end_matches('/');
    if base.is_empty() {
        bail!("请先在设置中配置 OpenAI Compatible Base URL");
    }
    if cfg.model.trim().is_empty() {
        bail!("请先在设置中配置模型名称（Model）");
    }
    let endpoint = if base.ends_with("/chat/completions") {
        base.to_string()
    } else {
        format!("{}/chat/completions", base)
    };

    let client = build_http_client(
        &net,
        net.apply_to_ai,
        std::time::Duration::from_secs(90),
        None,
    )?;

    let mut req = client
        .post(&endpoint)
        .header("Content-Type", "application/json")
        .json(&json!({
            "model": cfg.model.trim(),
            "temperature": cfg.temperature,
            "stream": true,
            "messages": [
                { "role": "system", "content": cfg.system_prompt },
                { "role": "user", "content": trimmed }
            ]
        }));

    if !cfg.api_key.trim().is_empty() {
        req = req.bearer_auth(cfg.api_key.trim());
    }

    let resp = req.send().await?;
    let status = resp.status();
    if !status.is_success() {
        let body = resp.text().await.unwrap_or_default();
        let preview: String = body.chars().take(240).collect();
        bail!("AI 接口返回错误 ({}): {}", status.as_u16(), preview);
    }

    let mut stream = resp.bytes_stream();
    let mut buffer = String::new();
    let mut full_text = String::new();

    while let Some(chunk_res) = stream.next().await {
        let chunk = chunk_res?;
        buffer.push_str(&String::from_utf8_lossy(&chunk));

        while let Some(line_end) = buffer.find('\n') {
            let line = buffer[..line_end].trim().to_string();
            buffer.drain(..=line_end);

            if line.is_empty() || line.starts_with(':') {
                continue;
            }
            if let Some(data) = line.strip_prefix("data:") {
                let data = data.trim();
                if data == "[DONE]" {
                    break;
                }
                if let Ok(parsed) = serde_json::from_str::<SsePayload>(data) {
                    if let Some(choices) = parsed.choices {
                        if let Some(delta) = choices
                            .first()
                            .and_then(|c| c.delta.as_ref())
                            .and_then(|d| d.content.as_ref())
                        {
                            if !delta.is_empty() {
                                full_text.push_str(delta);
                                let _ = app.emit(
                                    "ai://chunk",
                                    AiChunkEvent {
                                        request_id: request_id.clone(),
                                        delta: delta.clone(),
                                    },
                                );
                            }
                        }
                    }
                }
            }
        }
    }

    if cfg.cache_enabled && !full_text.trim().is_empty() {
        let _ = db.put_ai_cache(&cache_key, &trimmed, &cfg.model, &full_text);
    }

    let _ = app.emit(
        "ai://done",
        AiDoneEvent {
            request_id,
            full_text,
            from_cache: false,
        },
    );

    Ok(())
}

/// Quick connectivity test for OpenAI-compatible API settings.
pub async fn test_ai_connection(cfg: &AiConfig, net: &NetworkConfig) -> Result<String> {
    let base = cfg.base_url.trim().trim_end_matches('/');
    if base.is_empty() {
        bail!("Base URL 不能为空");
    }
    let endpoint = if base.ends_with("/chat/completions") {
        base.to_string()
    } else {
        format!("{}/chat/completions", base)
    };
    let client = build_http_client(
        net,
        net.apply_to_ai,
        std::time::Duration::from_secs(20),
        None,
    )?;

    let mut req = client
        .post(&endpoint)
        .header("Content-Type", "application/json")
        .json(&json!({
            "model": cfg.model.trim(),
            "max_tokens": 16,
            "messages": [
                { "role": "user", "content": "Reply with OK only." }
            ]
        }));
    if !cfg.api_key.trim().is_empty() {
        req = req.bearer_auth(cfg.api_key.trim());
    }

    let resp = req.send().await?;
    let status = resp.status();
    if !status.is_success() {
        let body = resp.text().await.unwrap_or_default();
        let preview: String = body.chars().take(200).collect();
        bail!("连接失败 ({}): {}", status.as_u16(), preview);
    }
    Ok(format!("连接成功 ({} · {})", status.as_u16(), cfg.model.trim()))
}
