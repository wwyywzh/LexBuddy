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
    mut cancel_rx: tokio::sync::watch::Receiver<String>,
) -> Result<()> {
    let trimmed = query.trim().to_string();
    if trimmed.is_empty() {
        bail!("查询内容不能为空");
    }

    let cache_key = make_ai_cache_key(&trimmed, &cfg.model, &cfg.system_prompt);
    if cfg.cache_enabled && !bypass_cache {
        if let Some(cached) = db.get_ai_cache(&cache_key) {
            if *cancel_rx.borrow() != request_id {
                return Ok(());
            }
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

    let resp = tokio::select! {
        res = req.send() => res?,
        _ = wait_until_cancelled(&mut cancel_rx, &request_id) => return Ok(()),
    };
    let status = resp.status();
    if !status.is_success() {
        let body = resp.text().await.unwrap_or_default();
        let preview: String = body.chars().take(240).collect();
        bail!("AI 接口返回错误 ({}): {}", status.as_u16(), preview);
    }

    let mut stream = resp.bytes_stream();
    let mut buffer: Vec<u8> = Vec::new();
    let mut full_text = String::new();
    let mut cancelled = false;

    'stream: loop {
        let next_item = tokio::select! {
            item = stream.next() => item,
            _ = wait_until_cancelled(&mut cancel_rx, &request_id) => {
                cancelled = true;
                break 'stream;
            }
        };

        let Some(chunk_res) = next_item else {
            break 'stream;
        };
        let chunk = chunk_res?;
        buffer.extend_from_slice(&chunk);

        while let Some(line_end) = buffer.iter().position(|&b| b == b'\n') {
            let line_bytes: Vec<u8> = buffer.drain(..=line_end).collect();
            let line_cow = String::from_utf8_lossy(&line_bytes);
            if process_sse_line(&app, &request_id, line_cow.trim(), &mut full_text) {
                break 'stream;
            }
        }
    }

    if cancelled {
        return Ok(());
    }

    // Flush any trailing SSE line without a terminating newline
    if !buffer.is_empty() {
        let line_cow = String::from_utf8_lossy(&buffer);
        let _ = process_sse_line(&app, &request_id, line_cow.trim(), &mut full_text);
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

async fn wait_until_cancelled(rx: &mut tokio::sync::watch::Receiver<String>, request_id: &str) {
    loop {
        if *rx.borrow() != request_id {
            return;
        }
        if rx.changed().await.is_err() {
            return;
        }
    }
}

/// Process a single trimmed SSE line. Returns `true` when `[DONE]` is received.
fn process_sse_line(app: &AppHandle, request_id: &str, line: &str, full_text: &mut String) -> bool {
    if line.is_empty() || line.starts_with(':') {
        return false;
    }
    if let Some(data) = line.strip_prefix("data:") {
        let data = data.trim();
        if data == "[DONE]" {
            return true;
        }
        if let Some(delta) = parse_sse_delta(data) {
            if !delta.is_empty() {
                full_text.push_str(&delta);
                let _ = app.emit(
                    "ai://chunk",
                    AiChunkEvent {
                        request_id: request_id.to_string(),
                        delta,
                    },
                );
            }
        }
    }
    false
}

fn parse_sse_delta(data: &str) -> Option<String> {
    let parsed = serde_json::from_str::<SsePayload>(data).ok()?;
    parsed
        .choices?
        .into_iter()
        .next()?
        .delta?
        .content
}

/// Quick connectivity test for OpenAI-compatible API settings.
pub async fn test_ai_connection(cfg: &AiConfig, net: &NetworkConfig) -> Result<String> {
    let base = cfg.base_url.trim().trim_end_matches('/');
    if base.is_empty() {
        bail!("Base URL 不能为空");
    }
    let model = cfg.model.trim();
    if model.is_empty() {
        bail!("模型名称（Model）不能为空");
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

    // Omit max_tokens for compatibility with OpenAI reasoning models (o1/o3/gpt-5).
    let mut req = client
        .post(&endpoint)
        .header("Content-Type", "application/json")
        .json(&json!({
            "model": model,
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
    Ok(format!("连接成功 ({} · {})", status.as_u16(), model))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_sse_utf8_byte_buffer_split() {
        // Simulate a 3-byte UTF-8 Chinese character ("词") split across two TCP chunks
        let payload = "data: {\"choices\":[{\"delta\":{\"content\":\"词典\"}}]}\n";
        let bytes = payload.as_bytes();
        let split_at = payload.find("词").unwrap() + 1;
        let mut buf: Vec<u8> = Vec::new();
        buf.extend_from_slice(&bytes[..split_at]);
        assert!(buf.iter().position(|&b| b == b'\n').is_none());
        buf.extend_from_slice(&bytes[split_at..]);
        let end = buf.iter().position(|&b| b == b'\n').unwrap();
        let line: Vec<u8> = buf.drain(..=end).collect();
        let text = String::from_utf8(line).unwrap();
        let data = text.trim().strip_prefix("data:").unwrap().trim();
        assert_eq!(parse_sse_delta(data).as_deref(), Some("词典"));
    }
}
