use anyhow::{bail, Result};
use futures_util::future::join_all;
use percent_encoding::{utf8_percent_encode, NON_ALPHANUMERIC};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::net::IpAddr;
use std::sync::Arc;
use std::time::Duration;

use crate::config::{NetworkConfig, OnlineDictConfig};
use crate::db::Database;
use crate::net::build_https_http_client;

const MAX_DICT_RESPONSE_BYTES: usize = 2 * 1024 * 1024;
const MAX_AUDIO_BYTES: usize = 2 * 1024 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OnlineDefinitionItem {
    pub definition: String,
    pub example: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OnlineMeaningGroup {
    pub part_of_speech: String,
    pub definitions: Vec<OnlineDefinitionItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OnlineEntry {
    pub headword: String,
    pub reading: Option<String>,
    pub phonetic: Option<String>,
    pub audio_url: Option<String>,
    pub tags: Vec<String>,
    pub meanings: Vec<OnlineMeaningGroup>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OnlineDictResult {
    pub source_id: String,
    pub source_name: String,
    pub lang: String,
    pub entries: Vec<OnlineEntry>,
    pub from_cache: bool,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OnlineLookupResponse {
    pub request_id: String,
    pub cancelled: bool,
    pub detected_lang: String,
    pub results: Vec<OnlineDictResult>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DetectedLang {
    Japanese,
    English,
    Unknown,
}

impl DetectedLang {
    pub fn as_str(self) -> &'static str {
        match self {
            DetectedLang::Japanese => "ja",
            DetectedLang::English => "en",
            DetectedLang::Unknown => "unknown",
        }
    }
}

/// Detect whether a lookup query is primarily Japanese (Kana / Kanji) or English (ASCII Latin).
pub fn detect_query_lang(query: &str) -> DetectedLang {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return DetectedLang::Unknown;
    }
    let has_ja = trimmed.chars().any(|c| {
        matches!(c,
            '\u{3040}'..='\u{309F}' // Hiragana
            | '\u{30A0}'..='\u{30FF}' // Katakana
            | '\u{31F0}'..='\u{31FF}' // Katakana Phonetic Extensions
            | '\u{FF65}'..='\u{FF9F}' // Halfwidth Katakana
            | '\u{4E00}'..='\u{9FFF}' // CJK Unified Ideographs
            | '\u{3400}'..='\u{4DBF}' // CJK Extension A
        )
    });
    if has_ja {
        return DetectedLang::Japanese;
    }
    let has_latin = trimmed.chars().any(|c| c.is_ascii_alphabetic());
    if has_latin {
        return DetectedLang::English;
    }
    DetectedLang::Unknown
}

pub fn begin_online_request(
    tx: &tokio::sync::watch::Sender<String>,
    request_id: &str,
) -> tokio::sync::watch::Receiver<String> {
    tx.send_replace(request_id.to_string());
    tx.subscribe()
}

pub fn cancel_active_online_request(tx: &tokio::sync::watch::Sender<String>) {
    tx.send_replace(String::new());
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

async fn read_bytes_limited(mut resp: reqwest::Response, max_bytes: usize) -> Result<Vec<u8>> {
    if let Some(len) = resp.content_length() {
        if len as usize > max_bytes {
            bail!("响应体积过大 ({} bytes)", len);
        }
    }
    let mut buf = Vec::new();
    while let Some(chunk) = resp.chunk().await? {
        if buf.len().saturating_add(chunk.len()) > max_bytes {
            bail!("响应体积超出上限 ({} bytes)", max_bytes);
        }
        buf.extend_from_slice(&chunk);
    }
    Ok(buf)
}

async fn read_text_limited(resp: reqwest::Response, max_bytes: usize) -> Result<String> {
    let bytes = read_bytes_limited(resp, max_bytes).await?;
    String::from_utf8(bytes).map_err(|e| anyhow::anyhow!("响应不是有效的 UTF-8 文本: {}", e))
}

/// Validate a remote audio URL (HTTPS only, no credentials, no loopback/private IPs).
pub fn is_safe_remote_audio_url(raw: &str) -> bool {
    let Ok(url) = reqwest::Url::parse(raw.trim()) else {
        return false;
    };
    if url.scheme() != "https" {
        return false;
    }
    if !url.username().is_empty() || url.password().is_some() {
        return false;
    }
    let Some(host) = url.host_str() else {
        return false;
    };
    if host.eq_ignore_ascii_case("localhost") || host.ends_with(".local") {
        return false;
    }
    if let Ok(ip) = host.parse::<IpAddr>() {
        let disallowed = match ip {
            IpAddr::V4(v4) => {
                v4.is_loopback()
                    || v4.is_private()
                    || v4.is_link_local()
                    || v4.is_unspecified()
                    || v4.is_broadcast()
            }
            IpAddr::V6(v6) => {
                v6.is_loopback() || v6.is_unspecified() || v6.is_unique_local() || v6.is_unicast_link_local()
            }
        };
        if disallowed {
            return false;
        }
    }
    true
}

/// Fetch a remote pronunciation audio clip through the configured proxy policy.
pub async fn fetch_online_audio(net: NetworkConfig, url: String) -> Result<(String, Vec<u8>)> {
    let trimmed = url.trim();
    if !is_safe_remote_audio_url(trimmed) {
        bail!("拒绝访问不安全的音频地址");
    }
    let client = build_https_http_client(
        &net,
        net.apply_to_online_dict,
        Duration::from_secs(10),
        Some(format!("LexBuddy/{}", env!("CARGO_PKG_VERSION"))),
    )?;
    let resp = client.get(trimmed).send().await?;
    if !resp.status().is_success() {
        bail!("音频加载失败 (HTTP {})", resp.status().as_u16());
    }
    let mime = resp
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.split(';').next().unwrap_or("").trim().to_ascii_lowercase())
        .unwrap_or_else(|| "audio/mpeg".to_string());
    if !mime.starts_with("audio/") && mime != "application/octet-stream" {
        bail!("远程资源不是有效的音频格式 ({})", mime);
    }
    let bytes = read_bytes_limited(resp, MAX_AUDIO_BYTES).await?;
    if bytes.is_empty() {
        bail!("音频内容为空");
    }
    let final_mime = if mime.starts_with("audio/") {
        mime
    } else {
        "audio/mpeg".to_string()
    };
    Ok((final_mime, bytes))
}

pub async fn lookup_online_dicts(
    db: Arc<Database>,
    cfg: OnlineDictConfig,
    net: NetworkConfig,
    request_id: String,
    query: String,
    bypass_cache: bool,
    mut cancel_rx: tokio::sync::watch::Receiver<String>,
) -> Result<OnlineLookupResponse> {
    let trimmed = query.trim().to_string();
    let lang = detect_query_lang(&trimmed);
    let detected_lang = lang.as_str().to_string();
    let cancelled_resp = |req_id: String| OnlineLookupResponse {
        request_id: req_id,
        cancelled: true,
        detected_lang: detected_lang.clone(),
        results: Vec::new(),
    };

    if trimmed.is_empty() || !cfg.enabled {
        return Ok(OnlineLookupResponse {
            request_id,
            cancelled: false,
            detected_lang,
            results: Vec::new(),
        });
    }

    let mut sources: Vec<(&'static str, &'static str, &'static str)> = Vec::new();
    match lang {
        DetectedLang::Japanese => {
            if cfg.enable_ja_api {
                sources.push(("jisho", "Jisho 日英词典", "ja"));
            }
            if cfg.enable_youdao_api {
                sources.push(("youdao_ja", "有道日汉", "ja"));
            }
        }
        DetectedLang::English => {
            if cfg.enable_en_api {
                sources.push(("free_dict", "Free Dictionary 英英", "en"));
            }
            if cfg.enable_youdao_api {
                sources.push(("youdao_en", "有道英汉", "en"));
            }
        }
        DetectedLang::Unknown => {
            if cfg.enable_en_api {
                sources.push(("free_dict", "Free Dictionary 英英", "en"));
            }
            if cfg.enable_youdao_api {
                sources.push(("youdao_en", "有道英汉", "en"));
            }
            if cfg.enable_ja_api {
                sources.push(("jisho", "Jisho 日英词典", "ja"));
            }
        }
    }

    if sources.is_empty() {
        return Ok(OnlineLookupResponse {
            request_id,
            cancelled: false,
            detected_lang,
            results: Vec::new(),
        });
    }

    let client = build_https_http_client(
        &net,
        net.apply_to_online_dict,
        Duration::from_secs(10),
        Some(format!("LexBuddy/{}", env!("CARGO_PKG_VERSION"))),
    )?;

    let lower = trimmed.to_lowercase();
    let cache_enabled = cfg.cache_enabled;

    let tasks = sources.into_iter().map(|(source_id, source_name, lang_code)| {
        let db = Arc::clone(&db);
        let client = client.clone();
        let trimmed = trimmed.clone();
        let lower = lower.clone();
        async move {
            if cache_enabled && !bypass_cache {
                let db_read = Arc::clone(&db);
                let sid = source_id.to_string();
                let key = lower.clone();
                let cached = tokio::task::spawn_blocking(move || {
                    db_read.get_online_dict_cache(&sid, &key)
                })
                .await
                .ok()
                .flatten();
                if let Some(cached_json) = cached {
                    if let Ok(entries) = serde_json::from_str::<Vec<OnlineEntry>>(&cached_json) {
                        if !entries.is_empty() {
                            return Some(OnlineDictResult {
                                source_id: source_id.to_string(),
                                source_name: source_name.to_string(),
                                lang: lang_code.to_string(),
                                entries,
                                from_cache: true,
                                error: None,
                            });
                        }
                    }
                }
            }

            match fetch_source(&client, source_id, &trimmed).await {
                Ok(entries) => {
                    if entries.is_empty() {
                        return None;
                    }
                    if cache_enabled {
                        if let Ok(json) = serde_json::to_string(&entries) {
                            let db_write = Arc::clone(&db);
                            let sid = source_id.to_string();
                            let key = lower.clone();
                            let _ = tokio::task::spawn_blocking(move || {
                                if let Err(e) = db_write.put_online_dict_cache(&sid, &key, &json) {
                                    eprintln!("[LexBuddy] put_online_dict_cache error: {}", e);
                                }
                            })
                            .await;
                        }
                    }
                    Some(OnlineDictResult {
                        source_id: source_id.to_string(),
                        source_name: source_name.to_string(),
                        lang: lang_code.to_string(),
                        entries,
                        from_cache: false,
                        error: None,
                    })
                }
                Err(e) => Some(OnlineDictResult {
                    source_id: source_id.to_string(),
                    source_name: source_name.to_string(),
                    lang: lang_code.to_string(),
                    entries: Vec::new(),
                    from_cache: false,
                    error: Some(e.to_string()),
                }),
            }
        }
    });

    let maybe_results = tokio::select! {
        res = join_all(tasks) => res,
        _ = wait_until_cancelled(&mut cancel_rx, &request_id) => {
            return Ok(cancelled_resp(request_id));
        }
    };

    if *cancel_rx.borrow() != request_id {
        return Ok(cancelled_resp(request_id));
    }

    let results = maybe_results.into_iter().flatten().collect();
    Ok(OnlineLookupResponse {
        request_id,
        cancelled: false,
        detected_lang,
        results,
    })
}

fn check_http_status(source_label: &str, status: reqwest::StatusCode) -> Result<()> {
    let code = status.as_u16();
    if code == 403 || code == 429 {
        bail!(
            "{}接口暂时限流或拒绝访问 (HTTP {})，请稍后再试或使用网页词典",
            source_label,
            code
        );
    }
    if !status.is_success() {
        bail!("{}返回异常状态 (HTTP {})", source_label, code);
    }
    Ok(())
}

async fn fetch_source(
    client: &reqwest::Client,
    source_id: &str,
    query: &str,
) -> Result<Vec<OnlineEntry>> {
    let encoded = utf8_percent_encode(query.trim(), NON_ALPHANUMERIC).to_string();
    match source_id {
        "free_dict" => {
            let url = format!("https://api.dictionaryapi.dev/api/v2/entries/en/{}", encoded);
            let resp = client.get(&url).send().await?;
            if resp.status().as_u16() == 404 {
                return Ok(Vec::new());
            }
            check_http_status("Free Dictionary ", resp.status())?;
            let body = read_text_limited(resp, MAX_DICT_RESPONSE_BYTES).await?;
            parse_free_dictionary_json(&body)
        }
        "jisho" => {
            let url = format!("https://jisho.org/api/v1/search/words?keyword={}", encoded);
            let resp = client.get(&url).send().await?;
            check_http_status("Jisho ", resp.status())?;
            let body = read_text_limited(resp, MAX_DICT_RESPONSE_BYTES).await?;
            parse_jisho_json(&body)
        }
        "youdao_en" => {
            let dicts = utf8_percent_encode(r#"{"count":1,"dicts":[["ec"]]}"#, NON_ALPHANUMERIC);
            let url = format!(
                "https://dict.youdao.com/jsonapi?jsonversion=2&client=mobile&q={}&le=eng&dicts={}",
                encoded, dicts
            );
            let resp = client.get(&url).send().await?;
            check_http_status("有道英汉", resp.status())?;
            let body = read_text_limited(resp, MAX_DICT_RESPONSE_BYTES).await?;
            parse_youdao_en_json(&body, query.trim())
        }
        "youdao_ja" => {
            let dicts =
                utf8_percent_encode(r#"{"count":1,"dicts":[["newjc","jc"]]}"#, NON_ALPHANUMERIC);
            let url = format!(
                "https://dict.youdao.com/jsonapi?jsonversion=2&client=mobile&q={}&le=jap&dicts={}",
                encoded, dicts
            );
            let resp = client.get(&url).send().await?;
            check_http_status("有道日汉", resp.status())?;
            let body = read_text_limited(resp, MAX_DICT_RESPONSE_BYTES).await?;
            parse_youdao_ja_json(&body, query.trim())
        }
        other => bail!("未知的在线词典源: {}", other),
    }
}

/// Parse Free Dictionary API JSON (`https://api.dictionaryapi.dev/api/v2/entries/en/{word}`).
pub fn parse_free_dictionary_json(body: &str) -> Result<Vec<OnlineEntry>> {
    let arr: Vec<serde_json::Value> = serde_json::from_str(body)?;
    let mut entries = Vec::new();
    for item in arr.into_iter().take(2) {
        let headword = item
            .get("word")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string();
        if headword.is_empty() {
            continue;
        }
        let mut phonetic = item
            .get("phonetic")
            .and_then(|v| v.as_str())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        let mut audio_url: Option<String> = None;

        if let Some(phonetics) = item.get("phonetics").and_then(|v| v.as_array()) {
            for p in phonetics {
                if phonetic.is_none() {
                    if let Some(t) = p.get("text").and_then(|v| v.as_str()) {
                        let t = t.trim();
                        if !t.is_empty() {
                            phonetic = Some(t.to_string());
                        }
                    }
                }
                if audio_url.is_none() {
                    if let Some(a) = p.get("audio").and_then(|v| v.as_str()) {
                        let a = a.trim();
                        if is_safe_remote_audio_url(a) {
                            audio_url = Some(a.to_string());
                        }
                    }
                }
            }
        }

        let mut meanings = Vec::new();
        if let Some(ms) = item.get("meanings").and_then(|v| v.as_array()) {
            for m in ms {
                let pos = m
                    .get("partOfSpeech")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .trim()
                    .to_string();
                let mut defs = Vec::new();
                if let Some(ds) = m.get("definitions").and_then(|v| v.as_array()) {
                    for d in ds.iter().take(4) {
                        let def_text = d
                            .get("definition")
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .trim()
                            .to_string();
                        if def_text.is_empty() {
                            continue;
                        }
                        let example = d
                            .get("example")
                            .and_then(|v| v.as_str())
                            .map(|s| s.trim().to_string())
                            .filter(|s| !s.is_empty());
                        defs.push(OnlineDefinitionItem {
                            definition: def_text,
                            example,
                        });
                    }
                }
                if !defs.is_empty() {
                    meanings.push(OnlineMeaningGroup {
                        part_of_speech: pos,
                        definitions: defs,
                    });
                }
            }
        }

        if !meanings.is_empty() {
            entries.push(OnlineEntry {
                headword,
                reading: None,
                phonetic,
                audio_url,
                tags: Vec::new(),
                meanings,
            });
        }
    }
    Ok(entries)
}

/// Parse Jisho API JSON (`https://jisho.org/api/v1/search/words?keyword={word}`).
pub fn parse_jisho_json(body: &str) -> Result<Vec<OnlineEntry>> {
    let root: serde_json::Value = serde_json::from_str(body)?;
    let Some(data) = root.get("data").and_then(|v| v.as_array()) else {
        return Ok(Vec::new());
    };
    let mut entries = Vec::new();
    for item in data.iter().take(4) {
        let mut headword = String::new();
        let mut reading: Option<String> = None;
        if let Some(jp_first) = item
            .get("japanese")
            .and_then(|v| v.as_array())
            .and_then(|arr| arr.first())
        {
            let w = jp_first
                .get("word")
                .and_then(|v| v.as_str())
                .map(|s| s.trim())
                .filter(|s| !s.is_empty());
            let r = jp_first
                .get("reading")
                .and_then(|v| v.as_str())
                .map(|s| s.trim())
                .filter(|s| !s.is_empty());
            match (w, r) {
                (Some(word_s), Some(read_s)) => {
                    headword = word_s.to_string();
                    if read_s != word_s {
                        reading = Some(read_s.to_string());
                    }
                }
                (Some(word_s), None) => headword = word_s.to_string(),
                (None, Some(read_s)) => headword = read_s.to_string(),
                (None, None) => {}
            }
        }
        if headword.is_empty() {
            continue;
        }

        let mut tags = Vec::new();
        if item.get("is_common").and_then(|v| v.as_bool()) == Some(true) {
            tags.push("常用".to_string());
        }
        if let Some(jlpt_arr) = item.get("jlpt").and_then(|v| v.as_array()) {
            for j in jlpt_arr.iter().take(2) {
                if let Some(s) = j.as_str() {
                    let clean = s.replace("jlpt-", "").to_ascii_uppercase();
                    if !clean.is_empty() {
                        tags.push(clean);
                    }
                }
            }
        }

        let mut meanings = Vec::new();
        if let Some(senses) = item.get("senses").and_then(|v| v.as_array()) {
            for sense in senses.iter().take(5) {
                let pos = sense
                    .get("parts_of_speech")
                    .and_then(|v| v.as_array())
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|p| p.as_str())
                            .take(2)
                            .collect::<Vec<_>>()
                            .join(" · ")
                    })
                    .unwrap_or_default();
                let eng_defs: Vec<String> = sense
                    .get("english_definitions")
                    .and_then(|v| v.as_array())
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|d| d.as_str())
                            .map(|s| s.trim().to_string())
                            .filter(|s| !s.is_empty())
                            .collect()
                    })
                    .unwrap_or_default();
                if !eng_defs.is_empty() {
                    meanings.push(OnlineMeaningGroup {
                        part_of_speech: pos,
                        definitions: vec![OnlineDefinitionItem {
                            definition: eng_defs.join("; "),
                            example: None,
                        }],
                    });
                }
            }
        }

        if !meanings.is_empty() {
            entries.push(OnlineEntry {
                headword,
                reading,
                phonetic: None,
                audio_url: None,
                tags,
                meanings,
            });
        }
    }
    Ok(entries)
}

fn collect_youdao_text(val: &serde_json::Value, out: &mut Vec<String>) {
    match val {
        serde_json::Value::String(s) => {
            let t = s.trim();
            if !t.is_empty() {
                out.push(t.to_string());
            }
        }
        serde_json::Value::Array(arr) => {
            for item in arr {
                collect_youdao_text(item, out);
            }
        }
        serde_json::Value::Object(map) => {
            for key in ["#text", "tran", "i"] {
                if let Some(inner) = map.get(key) {
                    collect_youdao_text(inner, out);
                }
            }
        }
        _ => {}
    }
}

fn extract_youdao_first_str(val: Option<&serde_json::Value>) -> Option<String> {
    let mut out = Vec::new();
    if let Some(v) = val {
        collect_youdao_text(v, &mut out);
    }
    out.into_iter().next()
}

fn split_leading_pos(line: &str) -> (String, String) {
    let trimmed = line.trim();
    // Handle compound POS prefixes such as "vt. & vi. ", "v./n. ", "adj./adv. "
    for sep in ["vt. & vi.", "vi. & vt.", "v. & n.", "n. & v.", "adj. & adv."] {
        if let Some(rest) = trimmed.strip_prefix(sep) {
            let rest = rest.trim();
            if !rest.is_empty() && rest.chars().next().is_some_and(|c| !c.is_ascii_alphanumeric() || c.is_ascii_lowercase()) {
                return (sep.to_string(), rest.to_string());
            }
        }
    }
    if let Some(dot_idx) = trimmed.find('.') {
        let prefix = &trimmed[..dot_idx];
        let rest = trimmed[dot_idx + 1..].trim();
        // Require lowercase ASCII letters (optionally separated by `/`) so abbreviations
        // like "Dr. Smith", "St. Louis", or "No. 1" are not misclassified as POS labels.
        let valid_pos = !prefix.is_empty()
            && prefix.len() <= 10
            && prefix
                .chars()
                .all(|c| c.is_ascii_lowercase() || c == '/');
        if valid_pos && !rest.is_empty() {
            return (format!("{}.", prefix), rest.to_string());
        }
    }
    (String::new(), trimmed.to_string())
}

fn check_youdao_error_code(root: &serde_json::Value) -> Result<()> {
    for key in ["errorCode", "code"] {
        if let Some(val) = root.get(key) {
            let is_err = match val {
                serde_json::Value::Number(n) => {
                    let i = n.as_i64().unwrap_or(0);
                    i != 0 && i != 200
                }
                serde_json::Value::String(s) => {
                    let t = s.trim();
                    !t.is_empty() && t != "0" && t != "200"
                }
                _ => false,
            };
            if is_err {
                bail!("有道接口返回错误码 ({}={})，请稍后再试或使用网页词典", key, val);
            }
        }
    }
    Ok(())
}

fn push_unique_meaning_def(meanings: &mut Vec<OnlineMeaningGroup>, pos: String, def: String) {
    let def_trim = def.trim();
    if def_trim.is_empty() {
        return;
    }
    if let Some(existing) = meanings.iter_mut().find(|m| m.part_of_speech == pos) {
        if !existing.definitions.iter().any(|d| d.definition == def_trim) {
            existing.definitions.push(OnlineDefinitionItem {
                definition: def_trim.to_string(),
                example: None,
            });
        }
    } else {
        meanings.push(OnlineMeaningGroup {
            part_of_speech: pos,
            definitions: vec![OnlineDefinitionItem {
                definition: def_trim.to_string(),
                example: None,
            }],
        });
    }
}

/// Parse Youdao unofficial `jsonapi` English-Chinese (`ec`) response.
pub fn parse_youdao_en_json(body: &str, fallback_query: &str) -> Result<Vec<OnlineEntry>> {
    let root: serde_json::Value = serde_json::from_str(body)?;
    check_youdao_error_code(&root)?;
    let Some(words) = root
        .get("ec")
        .and_then(|v| v.get("word"))
        .and_then(|v| v.as_array())
    else {
        return Ok(Vec::new());
    };

    let mut entries = Vec::new();
    for item in words.iter().take(2) {
        let headword = item
            .get("return-phrase")
            .and_then(|rp| extract_youdao_first_str(rp.get("l")))
            .or_else(|| {
                item.get("return-phrase")
                    .and_then(|v| v.as_str())
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
            })
            .unwrap_or_else(|| fallback_query.trim().to_string());
        if headword.is_empty() {
            continue;
        }

        let uk = item
            .get("ukphone")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let us = item
            .get("usphone")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let phonetic = match (uk, us) {
            (Some(k), Some(s)) if k == s => Some(format!("/{}/", k)),
            (Some(k), Some(s)) => Some(format!("英 /{}/  美 /{}/", k, s)),
            (Some(k), None) => Some(format!("英 /{}/", k)),
            (None, Some(s)) => Some(format!("美 /{}/", s)),
            (None, None) => None,
        };

        let mut meanings = Vec::new();
        if let Some(trs) = item.get("trs").and_then(|v| v.as_array()) {
            for tr_group in trs.iter().take(8) {
                let mut lines = Vec::new();
                if let Some(inner_trs) = tr_group.get("tr").and_then(|v| v.as_array()) {
                    for t in inner_trs {
                        if let Some(l_val) = t.get("l") {
                            collect_youdao_text(l_val, &mut lines);
                        } else if let Some(tran) = t.get("tran").and_then(|v| v.as_str()) {
                            let s = tran.trim();
                            if !s.is_empty() {
                                lines.push(s.to_string());
                            }
                        }
                    }
                } else if let Some(tran) = tr_group.get("tran").and_then(|v| v.as_str()) {
                    let s = tran.trim();
                    if !s.is_empty() {
                        lines.push(s.to_string());
                    }
                }

                let explicit_pos = tr_group
                    .get("pos")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty());

                for line in lines {
                    let (pos, def) = if let Some(p) = explicit_pos {
                        let cleaned = line
                            .strip_prefix(p)
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .unwrap_or_else(|| line.trim());
                        (p.to_string(), cleaned.to_string())
                    } else {
                        split_leading_pos(&line)
                    };
                    push_unique_meaning_def(&mut meanings, pos, def);
                }
            }
        }

        if !meanings.is_empty() {
            entries.push(OnlineEntry {
                headword,
                reading: None,
                phonetic,
                audio_url: None,
                tags: vec!["英汉".to_string()],
                meanings,
            });
        }
    }
    Ok(entries)
}

/// Parse Youdao unofficial `jsonapi` Japanese-Chinese (`newjc` / `jc`) response.
pub fn parse_youdao_ja_json(body: &str, fallback_query: &str) -> Result<Vec<OnlineEntry>> {
    let root: serde_json::Value = serde_json::from_str(body)?;
    check_youdao_error_code(&root)?;
    let words = root
        .get("newjc")
        .and_then(|v| v.get("word"))
        .and_then(|v| v.as_array())
        .filter(|arr| !arr.is_empty())
        .or_else(|| {
            root.get("jc")
                .and_then(|v| v.get("word"))
                .and_then(|v| v.as_array())
                .filter(|arr| !arr.is_empty())
        });
    let Some(words) = words else {
        return Ok(Vec::new());
    };

    let mut entries = Vec::new();
    for item in words.iter().take(4) {
        let headword = item
            .get("return-phrase")
            .and_then(|rp| extract_youdao_first_str(rp.get("l")))
            .or_else(|| {
                item.get("return-phrase")
                    .and_then(|v| v.as_str())
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
            })
            .or_else(|| extract_youdao_first_str(item.get("headword")))
            .or_else(|| extract_youdao_first_str(item.get("word")))
            .or_else(|| extract_youdao_first_str(item.get("jp")))
            .unwrap_or_else(|| fallback_query.trim().to_string());
        if headword.is_empty() {
            continue;
        }

        let reading = extract_youdao_first_str(item.get("kana"))
            .or_else(|| extract_youdao_first_str(item.get("reading")))
            .or_else(|| extract_youdao_first_str(item.get("spell")))
            .filter(|r| r != &headword);

        let phonetic = extract_youdao_first_str(item.get("tone"))
            .or_else(|| extract_youdao_first_str(item.get("accent")));

        let mut meanings = Vec::new();
        if let Some(trs) = item.get("trs").and_then(|v| v.as_array()) {
            for tr_group in trs.iter().take(8) {
                let pos = tr_group
                    .get("pos")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .unwrap_or("")
                    .to_string();

                let dedup_join = |texts: Vec<String>| -> String {
                    let mut seen = HashSet::new();
                    let mut unique = Vec::new();
                    for t in texts {
                        let s = t.trim();
                        if !s.is_empty() && seen.insert(s.to_string()) {
                            unique.push(s.to_string());
                        }
                    }
                    unique.join("；")
                };

                if let Some(inner_trs) = tr_group.get("tr").and_then(|v| v.as_array()) {
                    for t in inner_trs {
                        let mut texts = Vec::new();
                        if let Some(l_val) = t.get("l") {
                            collect_youdao_text(l_val, &mut texts);
                        }
                        if let Some(sens) = t.get("sens").and_then(|v| v.as_array()) {
                            for s in sens {
                                if let Some(st) = s.get("tr") {
                                    collect_youdao_text(st, &mut texts);
                                }
                            }
                        }
                        if texts.is_empty() {
                            if let Some(tran) = t.get("tran").and_then(|v| v.as_str()) {
                                let s = tran.trim();
                                if !s.is_empty() {
                                    texts.push(s.to_string());
                                }
                            }
                        }
                        let joined = dedup_join(texts);
                        push_unique_meaning_def(&mut meanings, pos.clone(), joined);
                    }
                } else {
                    let mut texts = Vec::new();
                    if let Some(tran) = tr_group.get("tran") {
                        collect_youdao_text(tran, &mut texts);
                    }
                    let joined = dedup_join(texts);
                    push_unique_meaning_def(&mut meanings, pos, joined);
                }
            }
        }

        if !meanings.is_empty() {
            entries.push(OnlineEntry {
                headword,
                reading,
                phonetic,
                audio_url: None,
                tags: vec!["日汉".to_string()],
                meanings,
            });
        }
    }
    Ok(entries)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_detect_query_lang() {
        assert_eq!(detect_query_lang("serendipity"), DetectedLang::English);
        assert_eq!(detect_query_lang("look up"), DetectedLang::English);
        assert_eq!(detect_query_lang("食べる"), DetectedLang::Japanese);
        assert_eq!(detect_query_lang("ありがとう"), DetectedLang::Japanese);
        assert_eq!(detect_query_lang("パソコン"), DetectedLang::Japanese);
        assert_eq!(detect_query_lang("ｶﾀｶﾅ"), DetectedLang::Japanese);
        assert_eq!(detect_query_lang("辞書"), DetectedLang::Japanese);
        assert_eq!(detect_query_lang("12345"), DetectedLang::Unknown);
        assert_eq!(detect_query_lang("   "), DetectedLang::Unknown);
    }

    #[test]
    fn test_is_safe_remote_audio_url() {
        assert!(is_safe_remote_audio_url(
            "https://api.dictionaryapi.dev/media/pronunciations/en/hello-us.mp3"
        ));
        assert!(!is_safe_remote_audio_url("http://example.com/a.mp3"));
        assert!(!is_safe_remote_audio_url("https://localhost/a.mp3"));
        assert!(!is_safe_remote_audio_url("https://127.0.0.1/a.mp3"));
        assert!(!is_safe_remote_audio_url("https://192.168.1.10/a.mp3"));
        assert!(!is_safe_remote_audio_url("https://user:pass@example.com/a.mp3"));
    }

    #[test]
    fn test_parse_free_dictionary_json() {
        let sample = r#"[
          {
            "word": "hello",
            "phonetic": "/həˈləʊ/",
            "phonetics": [
              {"text": "/həˈloʊ/", "audio": "https://api.dictionaryapi.dev/media/pronunciations/en/hello-us.mp3"}
            ],
            "meanings": [
              {
                "partOfSpeech": "exclamation",
                "definitions": [
                  {"definition": "Used as a greeting.", "example": "Hello there!"}
                ]
              }
            ]
          }
        ]"#;
        let entries = parse_free_dictionary_json(sample).unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].headword, "hello");
        assert_eq!(entries[0].phonetic.as_deref(), Some("/həˈləʊ/"));
        assert_eq!(
            entries[0].audio_url.as_deref(),
            Some("https://api.dictionaryapi.dev/media/pronunciations/en/hello-us.mp3")
        );
        assert_eq!(entries[0].meanings[0].part_of_speech, "exclamation");
        assert_eq!(
            entries[0].meanings[0].definitions[0].example.as_deref(),
            Some("Hello there!")
        );
    }

    #[test]
    fn test_parse_jisho_json() {
        let sample = r#"{
          "data": [
            {
              "is_common": true,
              "jlpt": ["jlpt-n5"],
              "japanese": [{"word": "食べる", "reading": "たべる"}],
              "senses": [
                {
                  "english_definitions": ["to eat"],
                  "parts_of_speech": ["Ichidan verb", "Transitive verb"]
                }
              ]
            }
          ]
        }"#;
        let entries = parse_jisho_json(sample).unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].headword, "食べる");
        assert_eq!(entries[0].reading.as_deref(), Some("たべる"));
        assert_eq!(entries[0].tags, vec!["常用", "N5"]);
        assert_eq!(entries[0].meanings[0].definitions[0].definition, "to eat");
    }

    #[test]
    fn test_parse_youdao_en_json() {
        let sample = r#"{
          "ec": {
            "word": [
              {
                "return-phrase": {"l": {"i": "apple"}},
                "ukphone": "ˈæp(ə)l",
                "usphone": "ˈæpəl",
                "trs": [
                  {"tr": [{"l": {"i": ["n. 苹果；苹果树"]}}]},
                  {"tr": [{"l": {"i": "n. 家伙（非正式）"}}]},
                  {"tr": [{"l": {"i": "n. 苹果；苹果树"}}]},
                  {"tr": [{"l": {"i": "vt. & vi. 测试复合词性"}}]},
                  {"pos": "n.", "tr": [{"l": {"i": "n. 重复词性前缀"}}]},
                  {"tr": [{"l": {"i": "Dr. Smith"}}]}
                ]
              }
            ]
          }
        }"#;
        let entries = parse_youdao_en_json(sample, "apple").unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].headword, "apple");
        assert_eq!(
            entries[0].phonetic.as_deref(),
            Some("英 /ˈæp(ə)l/  美 /ˈæpəl/")
        );
        assert_eq!(entries[0].tags, vec!["英汉"]);
        let n_group = entries[0]
            .meanings
            .iter()
            .find(|m| m.part_of_speech == "n.")
            .unwrap();
        assert_eq!(n_group.definitions.len(), 3);
        assert_eq!(n_group.definitions[2].definition, "重复词性前缀");
        assert!(entries[0]
            .meanings
            .iter()
            .any(|m| m.part_of_speech == "vt. & vi."));
        assert!(entries[0]
            .meanings
            .iter()
            .any(|m| m.part_of_speech.is_empty() && m.definitions[0].definition == "Dr. Smith"));
        assert!(parse_youdao_en_json(r#"{"errorCode": 401}"#, "apple").is_err());
    }

    #[test]
    fn test_parse_youdao_ja_json_newjc_and_jc() {
        let newjc = r##"{
          "newjc": {
            "word": [
              {
                "headword": "食べる",
                "kana": "たべる",
                "tone": "②",
                "trs": [
                  {
                    "pos": "他动2",
                    "tr": [
                      {"l": {"i": ["吃，食用"]}},
                      {"l": {"i": [{"#text": "生活，靠……谋生"}]}},
                      {"l": {"i": ["吃，食用"]}}
                    ]
                  }
                ]
              }
            ]
          }
        }"##;
        let entries = parse_youdao_ja_json(newjc, "食べる").unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].headword, "食べる");
        assert_eq!(entries[0].reading.as_deref(), Some("たべる"));
        assert_eq!(entries[0].phonetic.as_deref(), Some("②"));
        assert_eq!(entries[0].tags, vec!["日汉"]);
        assert_eq!(entries[0].meanings[0].part_of_speech, "他动2");
        assert_eq!(entries[0].meanings[0].definitions.len(), 2);
        assert_eq!(entries[0].meanings[0].definitions[0].definition, "吃，食用");
        assert_eq!(
            entries[0].meanings[0].definitions[1].definition,
            "生活，靠……谋生"
        );

        // Empty newjc.word array must fall back to jc.word, and support string return-phrase
        let fallback_jc = r#"{
          "newjc": { "word": [] },
          "jc": {
            "word": [
              {
                "return-phrase": "辞書",
                "kana": "じしょ",
                "trs": [
                  {"pos": "名", "tr": [{"l": {"i": ["词典，字典"]}}]}
                ]
              }
            ]
          }
        }"#;
        let jc_entries = parse_youdao_ja_json(fallback_jc, "辞書").unwrap();
        assert_eq!(jc_entries.len(), 1);
        assert_eq!(jc_entries[0].headword, "辞書");
        assert_eq!(jc_entries[0].reading.as_deref(), Some("じしょ"));
        assert_eq!(jc_entries[0].meanings[0].definitions[0].definition, "词典，字典");

        // Empty / missing sections return empty vec cleanly
        assert!(parse_youdao_ja_json("{}", "辞書").unwrap().is_empty());
        assert!(parse_youdao_en_json("{}", "apple").unwrap().is_empty());
    }
}
