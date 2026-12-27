use anyhow::{bail, Result};
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::sync::Arc;
use tauri::{AppHandle, Emitter};

use crate::config::{AiConfig, NetworkConfig};
use crate::db::Database;
use crate::net::{build_http_client, build_streaming_http_client};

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
    message: Option<SseDelta>,
}

#[derive(Debug, Deserialize)]
struct SseDelta {
    content: Option<String>,
}

/// Detect OpenAI reasoning models (o1/o3/o4/gpt-5 families) that reject custom `temperature`.
pub fn is_reasoning_model(model: &str) -> bool {
    let bare = model
        .trim()
        .rsplit('/')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    bare == "o1"
        || bare.starts_with("o1-")
        || bare == "o3"
        || bare.starts_with("o3-")
        || bare == "o4"
        || bare.starts_with("o4-")
        || bare == "gpt-5"
        || bare.starts_with("gpt-5-")
        || bare.starts_with("gpt-5.")
}

/// Apply provider/model-specific fields to disable thinking / reasoning tokens and speed up output.
/// Returns `true` if a thinking-control field was inserted into `payload`.
pub fn apply_disable_thinking_params(
    payload: &mut serde_json::Value,
    base_url: &str,
    model: &str,
) -> bool {
    let Some(obj) = payload.as_object_mut() else {
        return false;
    };
    let base_lower = base_url.trim().to_ascii_lowercase();
    let model_lower = model.trim().to_ascii_lowercase();
    let bare = model_lower.rsplit('/').next().unwrap_or("");

    if base_lower.contains("openrouter.ai") {
        obj.insert("reasoning".to_string(), json!({ "enabled": false }));
        return true;
    }

    if base_lower.contains(":11434") || base_lower.contains("ollama") {
        obj.insert("think".to_string(), json!(false));
        return true;
    }

    if base_lower.contains("siliconflow")
        || base_lower.contains("dashscope")
        || base_lower.contains("aliyuncs")
        || base_lower.contains("modelscope")
        || bare.starts_with("qwen3")
        || bare.starts_with("qwq")
    {
        obj.insert("enable_thinking".to_string(), json!(false));
        return true;
    }

    if base_lower.contains("bigmodel.cn")
        || base_lower.contains("zhipu")
        || base_lower.contains("volces.com")
        || base_lower.contains("deepseek.com")
        || bare.starts_with("glm-4.5")
        || bare.starts_with("glm-4.6")
        || bare.starts_with("glm-4.7")
        || bare.starts_with("glm-z")
        || bare.starts_with("doubao-")
        || bare.contains("deepseek")
    {
        obj.insert("thinking".to_string(), json!({ "type": "disabled" }));
        return true;
    }

    if base_lower.contains("generativelanguage.googleapis.com") || bare.starts_with("gemini-") {
        let effort = if bare.contains("2.5-pro") {
            "low"
        } else {
            "none"
        };
        obj.insert("reasoning_effort".to_string(), json!(effort));
        return true;
    }

    if is_reasoning_model(model) {
        let effort = if bare.starts_with("gpt-5.") {
            "none"
        } else if bare == "gpt-5" || bare.starts_with("gpt-5-") {
            "minimal"
        } else {
            "low"
        };
        obj.insert("reasoning_effort".to_string(), json!(effort));
        return true;
    }

    // Standard non-reasoning OpenAI models (e.g. gpt-4o / gpt-4.1 / gpt-3.5) have no thinking mode
    if bare.starts_with("gpt-4") || bare.starts_with("gpt-3.5") {
        return false;
    }

    // Generic custom OpenAI-compatible gateways/models: try `reasoning_effort: "none"`
    // (if the gateway rejects unknown fields with 400/422, caller falls back transparently).
    obj.insert("reasoning_effort".to_string(), json!("none"));
    true
}

pub fn build_chat_payload(
    cfg: &AiConfig,
    messages: serde_json::Value,
    stream: bool,
    allow_disable_thinking: bool,
) -> (serde_json::Value, bool) {
    let model = cfg.model.trim();
    let mut payload = json!({
        "model": model,
        "stream": stream,
        "messages": messages,
    });
    if !is_reasoning_model(model) {
        if let Some(obj) = payload.as_object_mut() {
            obj.insert("temperature".to_string(), json!(cfg.temperature));
        }
    }
    let applied_thinking = if allow_disable_thinking && cfg.disable_thinking {
        apply_disable_thinking_params(&mut payload, &cfg.base_url, model)
    } else {
        false
    };
    (payload, applied_thinking)
}

fn is_unsupported_thinking_param_error(status: reqwest::StatusCode, body: &str) -> bool {
    let code = status.as_u16();
    if code != 400 && code != 422 {
        return false;
    }
    let lower = body.to_ascii_lowercase();
    lower.contains("unknown")
        || lower.contains("unrecognized")
        || lower.contains("unexpected")
        || lower.contains("extra_forbidden")
        || lower.contains("enable_thinking")
        || lower.contains("reasoning_effort")
        || lower.contains("thinking")
        || lower.contains("think")
        || lower.contains("reasoning")
}

pub fn make_ai_cache_key(
    query: &str,
    model: &str,
    system_prompt: &str,
    disable_thinking: bool,
) -> String {
    let mut hasher = Sha256::new();
    hasher.update(query.trim().to_lowercase().as_bytes());
    hasher.update(b"|");
    hasher.update(model.trim().as_bytes());
    hasher.update(b"|");
    hasher.update(system_prompt.trim().as_bytes());
    if disable_thinking {
        hasher.update(b"|no_think");
    }
    hex::encode(hasher.finalize())
}

pub async fn stream_ai_explanation(
    app: AppHandle,
    db: Arc<Database>,
    cfg: AiConfig,
    net: NetworkConfig,
    cached_client: Option<reqwest::Client>,
    request_id: String,
    query: String,
    bypass_cache: bool,
    mut cancel_rx: tokio::sync::watch::Receiver<String>,
) -> Result<()> {
    let trimmed = query.trim().to_string();
    if trimmed.is_empty() {
        bail!("查询内容不能为空");
    }

    let cache_key = make_ai_cache_key(
        &trimmed,
        &cfg.model,
        &cfg.system_prompt,
        cfg.disable_thinking,
    );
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
    let model = cfg.model.trim();
    if model.is_empty() {
        bail!("请先在设置中配置模型名称（Model）");
    }
    let endpoint = if base.ends_with("/chat/completions") {
        base.to_string()
    } else {
        format!("{}/chat/completions", base)
    };

    let client = match cached_client {
        Some(c) => c,
        None => build_streaming_http_client(
            &net,
            net.apply_to_ai,
            std::time::Duration::from_secs(20),
            None,
        )?,
    };

    let messages = json!([
        { "role": "system", "content": cfg.system_prompt },
        { "role": "user", "content": trimmed }
    ]);

    let (payload, applied_thinking) = build_chat_payload(&cfg, messages.clone(), true, true);
    let send_once = |body_json: &serde_json::Value| {
        let mut req = client
            .post(&endpoint)
            .header("Content-Type", "application/json")
            .json(body_json);
        if !cfg.api_key.trim().is_empty() {
            req = req.bearer_auth(cfg.api_key.trim());
        }
        req.send()
    };

    let mut resp = tokio::select! {
        res = tokio::time::timeout(std::time::Duration::from_secs(60), send_once(&payload)) => {
            match res {
                Ok(r) => r?,
                Err(_) => bail!("AI 接口响应超时（60 秒未收到首包响应）"),
            }
        }
        _ = wait_until_cancelled(&mut cancel_rx, &request_id) => return Ok(()),
    };
    let mut status = resp.status();
    if !status.is_success() {
        let body = resp.text().await.unwrap_or_default();
        if applied_thinking && is_unsupported_thinking_param_error(status, &body) {
            let (fallback_payload, _) = build_chat_payload(&cfg, messages, true, false);
            resp = tokio::select! {
                res = tokio::time::timeout(std::time::Duration::from_secs(60), send_once(&fallback_payload)) => {
                    match res {
                        Ok(r) => r?,
                        Err(_) => bail!("AI 接口响应超时（60 秒未收到首包响应）"),
                    }
                }
                _ = wait_until_cancelled(&mut cancel_rx, &request_id) => return Ok(()),
            };
            status = resp.status();
            if !status.is_success() {
                let retry_body = resp.text().await.unwrap_or_default();
                let preview: String = retry_body.chars().take(240).collect();
                bail!("AI 接口返回错误 ({}): {}", status.as_u16(), preview);
            }
        } else {
            let preview: String = body.chars().take(240).collect();
            bail!("AI 接口返回错误 ({}): {}", status.as_u16(), preview);
        }
    }

    let content_type = resp
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_ascii_lowercase();

    let mut full_text = String::new();

    if content_type.contains("application/json") && !content_type.contains("text/event-stream") {
        // Fallback for OpenAI-compatible endpoints that ignore `stream: true` and return plain JSON
        let body = tokio::select! {
            res = tokio::time::timeout(std::time::Duration::from_secs(90), resp.text()) => {
                match res {
                    Ok(t) => t?,
                    Err(_) => bail!("读取 AI 响应超时"),
                }
            }
            _ = wait_until_cancelled(&mut cancel_rx, &request_id) => return Ok(()),
        };
        if let Some(content) = parse_non_stream_content(&body) {
            full_text = content;
        } else {
            bail!("AI 接口返回了无法解析的 JSON 响应");
        }
    } else {
        let mut stream = resp.bytes_stream();
        let mut buffer: Vec<u8> = Vec::new();
        let mut cancelled = false;

        'stream: loop {
            let next_item = tokio::select! {
                item = tokio::time::timeout(std::time::Duration::from_secs(90), stream.next()) => {
                    match item {
                        Ok(v) => v,
                        Err(_) => bail!("AI 流式输出超时（超过 90 秒未收到新内容）"),
                    }
                }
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

        // Flush any trailing SSE line without a terminating newline (or fallback JSON body)
        if !buffer.is_empty() {
            let line_cow = String::from_utf8_lossy(&buffer);
            let trimmed_tail = line_cow.trim();
            let _ = process_sse_line(&app, &request_id, trimmed_tail, &mut full_text);
            if full_text.is_empty() {
                if let Some(content) = parse_non_stream_content(trimmed_tail) {
                    full_text = content;
                }
            }
        }
    }

    if full_text.trim().is_empty() {
        bail!("AI 未返回有效内容，请检查模型名称与接口配置");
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
    let choice = parsed.choices?.into_iter().next()?;
    choice
        .delta
        .and_then(|d| d.content)
        .or_else(|| choice.message.and_then(|m| m.content))
}

fn parse_non_stream_content(body: &str) -> Option<String> {
    let parsed = serde_json::from_str::<SsePayload>(body).ok()?;
    let choice = parsed.choices?.into_iter().next()?;
    choice
        .message
        .and_then(|m| m.content)
        .or_else(|| choice.delta.and_then(|d| d.content))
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
    let messages = json!([
        { "role": "user", "content": "Reply with OK only." }
    ]);
    let mut payload = json!({
        "model": model,
        "messages": messages,
    });
    let applied_thinking = if cfg.disable_thinking {
        apply_disable_thinking_params(&mut payload, base, model)
    } else {
        false
    };

    let send_test = |body_json: &serde_json::Value| {
        let mut req = client
            .post(&endpoint)
            .header("Content-Type", "application/json")
            .json(body_json);
        if !cfg.api_key.trim().is_empty() {
            req = req.bearer_auth(cfg.api_key.trim());
        }
        req.send()
    };

    let resp = send_test(&payload).await?;
    let status = resp.status();
    if !status.is_success() {
        let body = resp.text().await.unwrap_or_default();
        if applied_thinking && is_unsupported_thinking_param_error(status, &body) {
            let fallback_payload = json!({
                "model": model,
                "messages": messages,
            });
            let retry_resp = send_test(&fallback_payload).await?;
            let retry_status = retry_resp.status();
            if !retry_status.is_success() {
                let retry_body = retry_resp.text().await.unwrap_or_default();
                let preview: String = retry_body.chars().take(200).collect();
                bail!("连接失败 ({}): {}", retry_status.as_u16(), preview);
            }
            return Ok(format!("连接成功 ({} · {})", retry_status.as_u16(), model));
        }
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

    #[test]
    fn test_is_reasoning_model() {
        assert!(is_reasoning_model("o1"));
        assert!(is_reasoning_model("o1-mini"));
        assert!(is_reasoning_model("o3-mini"));
        assert!(is_reasoning_model("openai/o4-mini"));
        assert!(is_reasoning_model("gpt-5"));
        assert!(is_reasoning_model("gpt-5-mini"));
        assert!(!is_reasoning_model("gpt-4o-mini"));
        assert!(!is_reasoning_model("deepseek-chat"));
    }

    #[test]
    fn test_parse_non_stream_json_fallback() {
        let json_body = r#"{"choices":[{"message":{"content":"Hello world"}}]}"#;
        assert_eq!(parse_non_stream_content(json_body).as_deref(), Some("Hello world"));
    }

    #[test]
    fn test_disable_thinking_payloads_by_provider() {
        let make_cfg = |base_url: &str, model: &str| AiConfig {
            base_url: base_url.to_string(),
            model: model.to_string(),
            disable_thinking: true,
            ..Default::default()
        };
        let msgs = json!([{"role": "user", "content": "hi"}]);

        let (p_or, applied) = build_chat_payload(
            &make_cfg("https://openrouter.ai/api/v1", "qwen/qwen3-32b"),
            msgs.clone(),
            true,
            true,
        );
        assert!(applied);
        assert_eq!(p_or["reasoning"]["enabled"], false);

        let (p_sf, applied) = build_chat_payload(
            &make_cfg("https://api.siliconflow.cn/v1", "Qwen/Qwen3-8B"),
            msgs.clone(),
            true,
            true,
        );
        assert!(applied);
        assert_eq!(p_sf["enable_thinking"], false);

        let (p_ds, applied) = build_chat_payload(
            &make_cfg("https://api.deepseek.com/v1", "deepseek-chat"),
            msgs.clone(),
            true,
            true,
        );
        assert!(applied);
        assert_eq!(p_ds["thinking"]["type"], "disabled");

        let (p_ol, applied) = build_chat_payload(
            &make_cfg("http://127.0.0.1:11434/v1", "qwen3:8b"),
            msgs.clone(),
            true,
            true,
        );
        assert!(applied);
        assert_eq!(p_ol["think"], false);

        let (p_gpt5, applied) = build_chat_payload(
            &make_cfg("https://api.openai.com/v1", "gpt-5-mini"),
            msgs.clone(),
            true,
            true,
        );
        assert!(applied);
        assert_eq!(p_gpt5["reasoning_effort"], "minimal");
        assert!(p_gpt5.get("temperature").is_none());

        let (p_gpt51, applied) = build_chat_payload(
            &make_cfg("https://api.openai.com/v1", "gpt-5.1"),
            msgs.clone(),
            true,
            true,
        );
        assert!(applied);
        assert_eq!(p_gpt51["reasoning_effort"], "none");

        let (p_4o, applied) = build_chat_payload(
            &make_cfg("https://api.openai.com/v1", "gpt-4o-mini"),
            msgs.clone(),
            true,
            true,
        );
        assert!(!applied);
        assert!(p_4o.get("reasoning_effort").is_none());

        let (p_4o_proxy, applied) = build_chat_payload(
            &make_cfg("https://proxy.example.com/v1", "gpt-4o-mini"),
            msgs,
            true,
            true,
        );
        assert!(!applied);
        assert!(p_4o_proxy.get("reasoning_effort").is_none());

        assert_ne!(
            make_ai_cache_key("hello", "gpt-5", "sys", false),
            make_ai_cache_key("hello", "gpt-5", "sys", true),
        );
    }
}
