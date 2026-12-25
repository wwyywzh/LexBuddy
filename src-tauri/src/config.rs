use serde::{Deserialize, Serialize};
use std::fs;
use std::path::Path;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AiConfig {
    pub enabled: bool,
    /// "manual" | "sentence_auto" | "always"
    pub trigger_mode: String,
    pub base_url: String,
    pub api_key: String,
    pub model: String,
    pub system_prompt: String,
    pub temperature: f32,
    pub cache_enabled: bool,
}

impl Default for AiConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            trigger_mode: "sentence_auto".to_string(),
            base_url: "https://api.openai.com/v1".to_string(),
            api_key: String::new(),
            model: "gpt-4o-mini".to_string(),
            system_prompt: "你是专业且简洁的双语词典助手。若用户输入单个词或短语，请按以下简洁结构输出 Markdown：\n1. **核心释义**（按词性分条，中英对照）\n2. **地道例句**（2 句带中文翻译）\n3. **常见搭配 / 近义辨析**（简明扼要）\n若用户输入完整句子或段落，请给出自然流畅的中文翻译，并简要拆解其中的关键词汇与语法结构。".to_string(),
            temperature: 0.3,
            cache_enabled: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct UpdaterConfig {
    pub repo: String,
    /// Optional GitHub mirror prefix, e.g. "https://gh-proxy.com/" (empty = direct)
    pub proxy_prefix: String,
    pub auto_check: bool,
}

impl Default for UpdaterConfig {
    fn default() -> Self {
        Self {
            repo: "wwyywzh/LexBuddy".to_string(),
            proxy_prefix: String::new(),
            auto_check: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    /// "system" | "light" | "dark"
    pub theme: String,
    /// Global shortcut to toggle lookup window
    pub hotkey: String,
    /// Minutes hidden in tray before destroying WebView to release RAM (0 = never destroy)
    pub sleep_after_minutes: u32,
    pub start_minimized: bool,
    pub auto_start: bool,
    /// "mini" | "workspace"
    pub default_window_mode: String,
    pub always_on_top: bool,
    pub ai: AiConfig,
    pub updater: UpdaterConfig,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            theme: "system".to_string(),
            hotkey: "Alt+Space".to_string(),
            sleep_after_minutes: 3,
            start_minimized: false,
            auto_start: false,
            default_window_mode: "mini".to_string(),
            always_on_top: false,
            ai: AiConfig::default(),
            updater: UpdaterConfig::default(),
        }
    }
}

impl AppConfig {
    pub fn load(path: &Path) -> Self {
        match fs::read_to_string(path) {
            Ok(raw) => serde_json::from_str(&raw).unwrap_or_default(),
            Err(_) => {
                let cfg = Self::default();
                let _ = cfg.save(path);
                cfg
            }
        }
    }

    pub fn save(&self, path: &Path) -> anyhow::Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let content = serde_json::to_string_pretty(self)?;
        fs::write(path, content)?;
        Ok(())
    }
}
